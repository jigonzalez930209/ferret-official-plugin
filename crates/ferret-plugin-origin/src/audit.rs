//! Many files at once, or a whole folder: a table that says which ones have something to tell.
use std::fs::File;
use std::path::{Path, PathBuf};

use c2pa::{Error, ValidationState};
use ferret_plugin_sdk::{Host, PreviewBlock, Response, tr, trn};

use crate::{actions, kind, labels, maker, read};

const MAX_FILES: usize = 5000;
const MAX_ROWS: usize = 500;
const MAX_DEPTH: usize = 20;
/// The same as those of the manifest.
const KINDS: [&str; 21] = [
    "jpg", "jpeg", "png", "webp", "avif", "heic", "heif", "jxl", "tif", "tiff", "dng", "gif",
    "svg", "mp4", "mov", "m4v", "m4a", "mp3", "wav", "avi", "pdf",
];

fn collect(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(all) = std::fs::read_dir(folder) else {
        return;
    };
    let mut all: Vec<_> = all.flatten().collect();
    all.sort_by_key(std::fs::DirEntry::file_name);
    for one in all {
        // A link may lead back here.
        let Ok(kind) = one.file_type() else { continue };
        let path = one.path();
        if out.len() >= MAX_FILES {
            return;
        }
        if kind.is_dir() && depth < MAX_DEPTH {
            collect(&path, depth + 1, out);
        } else if kind.is_file() {
            let ext = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if KINDS.contains(&ext.as_str()) {
                out.push(path);
            }
        }
    }
}

struct Told {
    name: String,
    state: &'static str,
    who: String,
    what: String,
    /// Those that say the most go first.
    order: u8,
    ai: bool,
}

fn look(path: &Path, name: String, lang: &str) -> Option<Told> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let labels = labels::find(path, lang).unwrap_or_default();
    let mut out = Told {
        name,
        state: "—",
        who: String::new(),
        what: labels.join(", "),
        order: 3,
        ai: false,
    };
    match read(&ext, File::open(path).ok()?) {
        Ok(found) => {
            (out.order, out.state) = match found.validation_state() {
                ValidationState::Invalid => (0, tr(lang, "Not valid", "No válida")),
                ValidationState::Valid => {
                    (1, tr(lang, "By someone unknown", "De alguien desconocido"))
                }
                ValidationState::Trusted => (2, tr(lang, "Signed", "Firmado")),
            };
            if let Some(manifest) = found.active_manifest() {
                let who = [manifest.issuer(), maker(manifest)];
                out.who = who.into_iter().flatten().collect::<Vec<_>>().join(" · ");
                if let Some(kind) = actions(manifest).and_then(|a| kind(&a, lang)) {
                    out.what = kind;
                }
            }
        }
        Err(Error::RemoteManifestUrl(_)) => {
            (out.order, out.state) = (2, tr(lang, "On the Internet", "En internet"));
        }
        Err(Error::JumbfNotFound | Error::UnsupportedType | Error::InvalidAsset(_)) => {}
        Err(_) => (out.order, out.state) = (0, tr(lang, "Damaged", "Dañada")),
    }
    let ai = [
        "trainedAlgorithmicMedia",
        "compositeWithTrainedAlgorithmicMedia",
    ];
    let ai = ai.iter().filter_map(|k| labels::source(k, lang));
    out.ai = ai.into_iter().any(|text| out.what.contains(&text));
    (out.order < 3 || !out.what.is_empty()).then_some(out)
}

pub fn run(paths: &[PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let mut files = Vec::new();
    let root = match paths {
        [] => return Err("Missing params.paths".into()),
        [one] if one.is_dir() => one.clone(),
        [one, ..] => one.parent().unwrap_or(Path::new("")).to_owned(),
    };
    for path in paths {
        if path.is_dir() {
            collect(path, 0, &mut files);
        } else {
            files.push(path.clone());
        }
    }
    if files.is_empty() {
        return Err(tr(
            lang,
            "There are no pictures, videos, sounds or PDFs here",
            "Aquí no hay imágenes, vídeos, sonidos ni PDF",
        )
        .into());
    }
    let mut told = Vec::new();
    for (i, path) in files.iter().enumerate() {
        let name = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .display()
            .to_string();
        host.progress(Some(i as f32 / files.len() as f32), &name);
        told.extend(look(path, name, lang));
    }
    told.sort_by_key(|t| t.order);
    let signed = told.iter().filter(|t| t.order < 3).count();
    let ai = told.iter().filter(|t| t.ai).count();
    let files_text = trn(
        lang,
        files.len(),
        ("file", "files"),
        ("archivo", "archivos"),
    );
    let mut blocks = vec![
        PreviewBlock::heading(1, files_text),
        PreviewBlock::field(
            tr(lang, "With credentials", "Con credenciales"),
            signed.to_string(),
        ),
        PreviewBlock::field(
            tr(
                lang,
                "They say that they are by artificial intelligence",
                "Dicen ser de inteligencia artificial",
            ),
            ai.to_string(),
        ),
        PreviewBlock::field(
            tr(lang, "They say nothing", "No dicen nada"),
            (files.len() - told.len()).to_string(),
        ),
    ];
    if !told.is_empty() {
        let rows = told.iter().take(MAX_ROWS);
        blocks.push(PreviewBlock::Table {
            title: (told.len() > MAX_ROWS).then(|| format!("{MAX_ROWS} / {}", told.len())),
            headers: vec![
                tr(lang, "File", "Archivo").into(),
                tr(lang, "Signature", "Firma").into(),
                tr(lang, "Who", "Quién").into(),
                tr(lang, "What it says", "Qué dice").into(),
            ],
            rows: rows
                .map(|t| {
                    vec![
                        t.name.clone(),
                        t.state.into(),
                        t.who.clone(),
                        t.what.clone(),
                    ]
                })
                .collect(),
        });
    }
    if files.len() >= MAX_FILES {
        blocks.push(PreviewBlock::note(format!(
            "{} {MAX_FILES}",
            tr(
                lang,
                "Only the first files were looked at:",
                "Solo se han mirado los primeros archivos:"
            )
        )));
    }
    blocks.push(PreviewBlock::note(tr(
        lang,
        "Saying nothing proves nothing: most files have no credentials, and social networks remove them. Labels are not signed.",
        "No decir nada no demuestra nada: casi ningún archivo tiene credenciales, y las redes sociales las quitan. Las etiquetas no van firmadas.",
    )));
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_says_which_files_have_something_to_tell() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("in");
        std::fs::create_dir(&sub).unwrap();
        let signed = include_bytes!("../tests/signed.jpg");
        std::fs::write(sub.join("signed.jpg"), signed).unwrap();
        let mut bad = signed.to_vec();
        let near_the_end = bad.len() - 2000;
        bad[near_the_end] ^= 0x55;
        std::fs::write(sub.join("touched.jpg"), bad).unwrap();
        std::fs::write(dir.path().join("plain.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        std::fs::write(
            dir.path().join("made.svg"),
            "<svg DigitalSourceType='http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia'/>",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        let shown = run(&[dir.path().to_owned()], &Host::default())
            .unwrap()
            .blocks;
        let Some(PreviewBlock::Table { rows, .. }) = shown
            .iter()
            .find(|b| matches!(b, PreviewBlock::Table { .. }))
        else {
            panic!("{shown:?}")
        };
        let states: Vec<_> = rows.iter().map(|r| r[1].as_str()).collect();
        assert_eq!(states, ["Not valid", "By someone unknown", "—"], "{rows:?}");
        assert!(rows[2][3].contains("artificial intelligence"));
        assert!(format!("{shown:?}").contains("4 files"));
        assert!(run(&[dir.path().join("nothing")], &Host::default()).is_ok());
    }
}
