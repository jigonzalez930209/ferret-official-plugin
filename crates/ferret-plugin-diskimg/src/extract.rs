//! Takes the files out to a new folder next to the image.
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{Host, Params, Response, free_name, human_size, tr, trn};

use crate::disk::{Disk, Volume};
use crate::files::{self, Copy, Visitor};
use crate::{parts, problem, title};

pub fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    if params.action != "extract" {
        return Err(format!("Unknown action: {}", params.action));
    }
    let path = params
        .paths
        .first()
        .or(params.path.as_ref())
        .ok_or("Missing params.paths")?;
    let (to, done) = extract(path, &params.ferret)?;
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let mut message = format!(
        "{} ({}) → {name}",
        trn(
            lang,
            done.files,
            ("{} file taken out", "{} files taken out"),
            ("{} archivo extraído", "{} archivos extraídos"),
        ),
        human_size(done.bytes),
    );
    for (count, english, spanish) in [
        (
            done.failed,
            ("{} could not be read", "{} could not be read"),
            ("{} no se pudo leer", "{} no se pudieron leer"),
        ),
        (
            done.others,
            ("{} link left out", "{} links left out"),
            ("{} enlace omitido", "{} enlaces omitidos"),
        ),
    ] {
        if count > 0 {
            message.push_str(&format!(". {}", trn(lang, count, english, spanish)));
        }
    }
    Ok(Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    })
}

pub fn extract(path: &Path, host: &Host) -> Result<(PathBuf, Out), String> {
    let lang = host.language.as_str();
    let disk = Disk::open(path).map_err(|e| problem(&e, lang))?;
    let most = disk.len.saturating_mul(4);
    let layout = parts::read(&Volume::whole(disk)).map_err(|e| problem(&e, lang))?;
    let readable = |p: &&parts::Part| p.system.is_some_and(files::known);
    let count = layout.parts.iter().filter(readable).count();
    if count == 0 {
        return Err(tr(
            lang,
            "There are no files here that can be taken out",
            "Aquí no hay archivos que se puedan sacar",
        )
        .into());
    }
    let to = free_name(&path.with_extension(""));
    std::fs::create_dir(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut out = Out {
        folder: to.clone(),
        most,
        host: host.clone(),
        files: 0,
        bytes: 0,
        failed: 0,
        others: 0,
    };
    for (i, part) in (1..).zip(&layout.parts).filter(|(_, p)| readable(p)) {
        if count > 1 {
            out.folder = to.join(safe(&title(part, i)));
        }
        let done = std::fs::create_dir_all(&out.folder)
            .and_then(|()| files::walk(part.system.unwrap_or_default(), &part.volume, &mut out));
        if let Err(e) = done {
            // It is ours: it was made here. What is half done is not left behind.
            let _ = std::fs::remove_dir_all(&to);
            return Err(problem(&e, lang));
        }
    }
    Ok((to, out))
}

pub struct Out {
    folder: PathBuf,
    /// More than this is a trick, and would fill the disk.
    most: u64,
    host: Host,
    pub files: usize,
    pub bytes: u64,
    pub failed: usize,
    pub others: usize,
}

/// A name that every system takes, and that stays in its folder.
pub fn safe(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            let bad =
                c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
            if bad { '_' } else { c }
        })
        .collect();
    let clean = clean.trim_end_matches(['.', ' ']);
    let stem = clean.split('.').next().unwrap_or_default().to_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"));
    if clean.is_empty() || device {
        format!("_{clean}")
    } else {
        clean.to_owned()
    }
}

/// Stops when there is more than there can be.
struct Counted<'a, W> {
    to: W,
    left: &'a mut u64,
}

impl<W: Write> Write for Counted<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.to.write(bytes)?;
        *self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

impl Out {
    fn place(&self, path: &[String]) -> PathBuf {
        path.iter()
            .fold(self.folder.clone(), |p, name| p.join(safe(name)))
    }
}

impl Visitor for Out {
    fn folder(&mut self, path: &[String]) -> io::Result<bool> {
        std::fs::create_dir_all(self.place(path))?;
        Ok(true)
    }

    fn file(&mut self, path: &[String], size: u64, copy: Copy<'_>) -> io::Result<()> {
        let name = path.last().map_or("", String::as_str);
        self.host
            .progress(None, &format!("{name} · {}", human_size(size)));
        // Two names that only differ in their capitals are one in Windows.
        let place = free_name(&self.place(path));
        let mut to = Counted {
            to: BufWriter::new(File::create_new(&place)?),
            left: &mut self.most,
        };
        let before = *to.left;
        let done = copy(&mut to).and_then(|()| to.flush());
        let wrote = before.saturating_sub(*to.left);
        drop(to);
        match done {
            Ok(()) => {
                self.files += 1;
                self.bytes += wrote;
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(&place);
                match e.kind() {
                    // The computer is full, or it is a trick: the others would fail too.
                    io::ErrorKind::StorageFull
                    | io::ErrorKind::FileTooLarge
                    | io::ErrorKind::PermissionDenied => Err(e),
                    _ => {
                        self.failed += 1;
                        Ok(())
                    }
                }
            }
        }
    }

    fn other(&mut self) {
        self.others += 1;
    }

    fn failed(&mut self) {
        self.failed += 1;
    }
}
