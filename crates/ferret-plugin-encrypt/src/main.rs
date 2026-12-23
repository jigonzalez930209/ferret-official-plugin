#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! Files and folders under a password, in the `age` format: the new file can also be
//! opened without Ferret. The originals are never touched.
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use age::armor::ArmoredReader;
use age::secrecy::SecretString;
use age::{DecryptError, Decryptor, Encryptor};
use ferret_plugin_sdk::{Params, Response, free_name, run_plugin, tr};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Shorter ones are found by trying.
const SHORTEST: usize = 8;

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    // As it is: a space can be part of it.
    let password = params.input.clone().unwrap_or_default();
    if password.is_empty() {
        return Err(tr(lang, "Write a password", "Escribe una contraseña").into());
    }
    let message = match params.action.as_str() {
        "encrypt" => {
            if password.chars().count() < SHORTEST {
                return Err(tr(
                    lang,
                    "That password is too short: use 8 characters or more, better several words",
                    "Esa contraseña es muy corta: usa 8 caracteres o más, mejor varias palabras",
                )
                .into());
            }
            let (new, links) = encrypt(&params.paths, SecretString::from(password), lang)?;
            let mut text = format!(
                "{} {}. {}",
                tr(lang, "Saved", "Guardado"),
                name(&new),
                tr(
                    lang,
                    "The original is still there, without a password",
                    "El original sigue ahí, sin contraseña"
                )
            );
            if links > 0 {
                text += tr(
                    lang,
                    ". The links in it were left out",
                    ". Los enlaces que contiene no se han incluido",
                );
            }
            text
        }
        "decrypt" => {
            let [path] = params.paths.as_slice() else {
                return Err(tr(lang, "Select only one file", "Selecciona un solo archivo").into());
            };
            let new = decrypt(path, SecretString::from(password), lang)?;
            format!("{} {}", tr(lang, "Saved", "Guardado"), name(&new))
        }
        other => return Err(format!("Unknown action: {other}")),
    };
    Ok(Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    })
}

/// A new file that is not left behind half made.
struct Part {
    path: PathBuf,
    whole: bool,
}

impl Part {
    fn new(last: &Path) -> io::Result<(Self, File)> {
        let mut path = last.as_os_str().to_owned();
        path.push(".part");
        let path = free_name(Path::new(&path));
        let file = File::create_new(&path)?;
        Ok((Self { path, whole: false }, file))
    }

    fn done(mut self, last: PathBuf) -> io::Result<PathBuf> {
        let last = free_name(&last);
        std::fs::rename(&self.path, &last)?;
        self.whole = true;
        Ok(last)
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.whole {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// One file as it is; a folder, or several things, inside a ZIP. Also gives how many
/// links were left out.
fn encrypt(
    paths: &[PathBuf],
    password: SecretString,
    lang: &str,
) -> Result<(PathBuf, usize), String> {
    let first = paths.first().ok_or("Missing params.paths")?;
    let folder = first.parent().unwrap_or(Path::new("."));
    let alone = paths.len() == 1;
    let bundle = !alone || first.is_dir();
    let mut last = match (alone, bundle) {
        (true, false) => first.clone().into_os_string(),
        (true, true) => {
            let mut n = first.clone().into_os_string();
            n.push(".zip");
            n
        }
        (false, _) => folder
            .join(tr(lang, "Encrypted.zip", "Cifrado.zip"))
            .into_os_string(),
    };
    last.push(".age");
    let fail = |e: io::Error| e.to_string();
    let (part, file) = Part::new(Path::new(&last)).map_err(fail)?;
    let mut out = Encryptor::with_user_passphrase(password)
        .wrap_output(BufWriter::new(file))
        .map_err(fail)?;
    let mut links = 0;
    if bundle {
        let mut zip = ZipWriter::new_stream(&mut out);
        for path in paths {
            add(&mut zip, path, &name(path), &mut links)
                .map_err(|e| format!("{}: {e}", name(path)))?;
        }
        zip.finish().map_err(|e| e.to_string())?;
    } else {
        io::copy(&mut File::open(first).map_err(fail)?, &mut out).map_err(fail)?;
    }
    let mut file = out.finish().map_err(fail)?;
    file.flush().map_err(fail)?;
    // On the disk before saying that it is saved: the original may be deleted next.
    file.get_ref().sync_all().map_err(fail)?;
    drop(file);
    Ok((part.done(last.into()).map_err(fail)?, links))
}

fn add<W: Write>(
    zip: &mut ZipWriter<zip::write::StreamWriter<W>>,
    path: &Path,
    inside: &str,
    links: &mut usize,
) -> io::Result<()> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    let kind = path.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        // It could lead anywhere, and even back here.
        *links += 1;
    } else if kind.is_dir() {
        zip.add_directory(inside, options)?;
        let mut items: Vec<_> = path.read_dir()?.collect::<io::Result<_>>()?;
        items.sort_by_key(std::fs::DirEntry::file_name);
        for item in items {
            let inside = format!("{inside}/{}", item.file_name().to_string_lossy());
            add(zip, &item.path(), &inside, links)?;
        }
    } else if kind.is_file() {
        zip.start_file(inside, options)?;
        io::copy(&mut File::open(path)?, zip)?;
    }
    Ok(())
}

fn decrypt(path: &Path, password: SecretString, lang: &str) -> Result<PathBuf, String> {
    let explain = |e: DecryptError| match e {
        DecryptError::DecryptionFailed | DecryptError::NoMatchingKeys => {
            tr(lang, "That is not the password", "Esa no es la contraseña").to_owned()
        }
        DecryptError::InvalidHeader | DecryptError::UnknownFormat | DecryptError::Io(_) => tr(
            lang,
            "It is not an age file, or it is damaged",
            "No es un archivo age, o está dañado",
        )
        .to_owned(),
        other => other.to_string(),
    };
    let fail = |e: io::Error| e.to_string();
    let file = BufReader::new(File::open(path).map_err(fail)?);
    let input = Decryptor::new_buffered(ArmoredReader::new(file)).map_err(explain)?;
    if !input.is_scrypt() {
        return Err(tr(
            lang,
            "It was not encrypted with a password but with a key, which Ferret cannot use",
            "No se cifró con una contraseña sino con una clave, que Ferret no puede usar",
        )
        .into());
    }
    let identity = age::scrypt::Identity::new(password);
    let mut input = input
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(explain)?;
    // `letter.pdf.age` gives `letter.pdf`.
    let last = path.with_extension("");
    let (part, file) = Part::new(&last).map_err(fail)?;
    let mut file = BufWriter::new(file);
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = input.read(&mut buf).map_err(|_| {
            tr(
                lang,
                "The file is damaged or not whole: nothing was saved",
                "El archivo está dañado o incompleto: no se ha guardado nada",
            )
        })?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(fail)?;
    }
    file.flush().map_err(fail)?;
    drop(file);
    part.done(last).map_err(fail)
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(action: &str, paths: &[PathBuf], password: &str) -> Result<Response, String> {
        run(&Params {
            action: action.into(),
            paths: paths.to_vec(),
            input: Some(password.into()),
            ..Default::default()
        })
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| name(&e.unwrap().path()))
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_file_goes_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("letter.txt");
        let body = "secret ".repeat(30_000);
        std::fs::write(&file, &body).unwrap();
        assert!(act("encrypt", std::slice::from_ref(&file), "short").is_err());
        act("encrypt", std::slice::from_ref(&file), "a long password").unwrap();
        let locked = dir.path().join("letter.txt.age");
        let bytes = std::fs::read(&locked).unwrap();
        assert!(bytes.starts_with(b"age-encryption.org/v1\n-> scrypt "));
        assert!(!bytes.windows(7).any(|w| w == b"secret "));

        let wrong = act("decrypt", std::slice::from_ref(&locked), "another password").unwrap_err();
        assert_eq!(wrong, "That is not the password");
        act("decrypt", std::slice::from_ref(&locked), "a long password").unwrap();
        // The first one was there, and is not replaced.
        assert_eq!(
            files(dir.path()),
            ["letter (2).txt", "letter.txt", "letter.txt.age"]
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("letter (2).txt")).unwrap(),
            body
        );

        // Cut short, it leaves nothing.
        std::fs::write(&locked, &bytes[..bytes.len() - 100]).unwrap();
        assert!(
            act("decrypt", &[locked], "a long password")
                .unwrap_err()
                .contains("damaged")
        );
        assert_eq!(files(dir.path()).len(), 3);
    }

    #[test]
    fn a_folder_goes_in_a_zip() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("My papers");
        std::fs::create_dir_all(folder.join("in")).unwrap();
        std::fs::write(folder.join("in/a.txt"), "A").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/", folder.join("link")).unwrap();
        let shown = act("encrypt", &[folder], "a long password").unwrap();
        assert_eq!(cfg!(unix), shown.message.unwrap().contains("links"));
        act(
            "decrypt",
            &[dir.path().join("My papers.zip.age")],
            "a long password",
        )
        .unwrap();
        let zip = File::open(dir.path().join("My papers.zip")).unwrap();
        let mut zip = zip::ZipArchive::new(zip).unwrap();
        let mut body = String::new();
        zip.by_name("My papers/in/a.txt")
            .unwrap()
            .read_to_string(&mut body)
            .unwrap();
        assert_eq!(body, "A");
        assert!(zip.by_name("My papers/link").is_err());
    }

    #[test]
    fn what_is_not_age_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.age");
        std::fs::write(&file, "hello").unwrap();
        assert!(
            act("decrypt", &[file], "a long password")
                .unwrap_err()
                .contains("age")
        );
    }
}
