//! Finds what is private in a file, and saves a copy without it.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod find;
mod office;
mod pdf;
mod photo;
mod plain;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{
    Host, Params, PreviewBlock, Response, free_name, read_limited, run_plugin, save_new, tr, trn,
};
use find::{Finder, Found, Kind, half};

const MAX_BYTES: u64 = 512 * 1024 * 1024;
/// How many of each kind are shown.
const EXAMPLES: usize = 4;

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

/// What was found in a file.
#[derive(Default)]
pub struct Report {
    kinds: BTreeMap<Kind, (usize, Vec<String>)>,
    hidden: BTreeMap<String, String>,
    people: usize,
    /// Parts that were not looked at.
    skipped: Vec<String>,
    /// Pages of a PDF with a picture in place of text.
    unread_pages: Vec<usize>,
    /// Pages that are a picture in the copy.
    pictures: usize,
}

impl Report {
    fn found(&mut self, text: &str, all: &[Found]) {
        for one in all {
            let (count, examples) = self.kinds.entry(one.kind).or_default();
            *count += 1;
            let shown = half(&text[one.at.clone()]);
            if examples.len() < EXAMPLES && !examples.contains(&shown) {
                examples.push(shown);
            }
        }
    }

    fn hidden(&mut self, name: &str, value: &str) {
        let value = value.chars().take(80).collect();
        self.hidden.entry(name.to_owned()).or_insert(value);
    }

    fn person(&mut self, name: &str) {
        self.people += usize::from(!name.trim().is_empty() && name != "Author");
    }

    fn skipped(&mut self, name: &str) {
        self.skipped.push(name.to_owned());
    }

    fn count(&self) -> usize {
        self.kinds.values().map(|k| k.0).sum()
    }

    fn is_clean(&self) -> bool {
        self.count() == 0 && self.hidden.is_empty() && self.people == 0
    }

    /// What could not be looked at, so that nobody trusts it more than it should.
    fn limits(&self, lang: &str) -> Vec<String> {
        let mut out = Vec::new();
        if !self.unread_pages.is_empty() {
            let pages: Vec<String> = self
                .unread_pages
                .iter()
                .take(12)
                .map(ToString::to_string)
                .collect();
            out.push(format!(
                "{}: {}{}",
                tr(
                    lang,
                    "These pages are pictures and their text was not read",
                    "Estas páginas son imágenes y su texto no se ha leído",
                ),
                pages.join(", "),
                if self.unread_pages.len() > 12 {
                    "…"
                } else {
                    ""
                },
            ));
        }
        if !self.skipped.is_empty() {
            out.push(trn(
                lang,
                self.skipped.len(),
                (
                    "file inside was not looked at",
                    "files inside were not looked at",
                ),
                (
                    "archivo de dentro no se ha mirado",
                    "archivos de dentro no se han mirado",
                ),
            ));
        }
        out
    }

    fn blocks(&self, lang: &str) -> Vec<PreviewBlock> {
        let mut out = Vec::new();
        if self.is_clean() {
            out.push(PreviewBlock::text(tr(
                lang,
                "Nothing private was found.",
                "No se ha encontrado nada privado.",
            )));
        }
        if !self.kinds.is_empty() {
            let rows = self.kinds.iter().map(|(kind, (count, examples))| {
                vec![
                    kind.text(lang).to_owned(),
                    count.to_string(),
                    examples.join(", "),
                ]
            });
            out.push(PreviewBlock::Table {
                title: Some(tr(lang, "In the text", "En el texto").into()),
                headers: vec![
                    tr(lang, "What", "Qué").into(),
                    tr(lang, "How many", "Cuántos").into(),
                    tr(lang, "Such as", "Como").into(),
                ],
                rows: rows.collect(),
            });
        }
        let mut hidden: Vec<Vec<String>> = self
            .hidden
            .iter()
            .map(|(n, v)| vec![n.clone(), v.clone()])
            .collect();
        if self.people > 0 {
            let name = tr(
                lang,
                "Names in comments and changes",
                "Nombres en comentarios y cambios",
            );
            hidden.push(vec![name.into(), self.people.to_string()]);
        }
        if !hidden.is_empty() {
            out.push(PreviewBlock::Table {
                title: Some(tr(lang, "Hidden in the file", "Oculto en el archivo").into()),
                headers: vec![
                    tr(lang, "What", "Qué").into(),
                    tr(lang, "It says", "Dice").into(),
                ],
                rows: hidden,
            });
        }
        out.extend(self.limits(lang).into_iter().map(PreviewBlock::note));
        out
    }
}

fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    if params.paths.is_empty() {
        return Err("Missing params.paths".into());
    }
    let words = params
        .form
        .get("words")
        .and_then(|w| w.as_str())
        .unwrap_or_default();
    let finder = Finder::new(words);
    match params.action.as_str() {
        "check" => check(&params.paths, &finder, &params.ferret),
        "clean-copy" => copy(&params.paths, &finder, &params.ferret, lang),
        other => Err(format!("Unknown action: {other}")),
    }
}

fn check(paths: &[PathBuf], finder: &Finder, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let mut blocks = Vec::new();
    for path in paths {
        blocks.push(PreviewBlock::heading(2, name(path)));
        match clean(path, false, finder, host) {
            Ok((_, report)) => blocks.extend(report.blocks(lang)),
            Err(e) => blocks.push(PreviewBlock::note(e)),
        }
    }
    blocks.push(PreviewBlock::note(tr(
        lang,
        "It does not know the names of people, their addresses or what is in pictures.",
        "No reconoce nombres de personas, ni direcciones, ni lo que hay en las imágenes.",
    )));
    Ok(Response {
        blocks,
        actions: vec!["clean-copy".into()],
        ..Default::default()
    })
}

fn copy(paths: &[PathBuf], finder: &Finder, host: &Host, lang: &str) -> Result<Response, String> {
    let (mut said, mut saved) = (Vec::new(), 0);
    for path in paths {
        let done = clean(path, true, finder, host).and_then(|(bytes, report)| {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let ext = path.extension().unwrap_or_default().to_string_lossy();
            let new = format!("{stem} ({}).{ext}", tr(lang, "clean", "limpio"));
            let new = free_name(&path.with_file_name(new));
            save_new(&new, &bytes)?;
            Ok((new, report))
        });
        match done {
            Ok((new, report)) => {
                saved += 1;
                let mut line = format!(
                    "{}: {}",
                    name(&new),
                    trn(
                        lang,
                        report.count() + report.hidden.len() + report.people,
                        ("thing removed", "things removed"),
                        ("dato quitado", "datos quitados"),
                    )
                );
                if report.pictures > 0 {
                    line.push_str(". ");
                    line.push_str(&trn(
                        lang,
                        report.pictures,
                        ("page is now a picture", "pages are now pictures"),
                        ("página es ahora una imagen", "páginas son ahora imágenes"),
                    ));
                }
                for limit in report.limits(lang) {
                    line.push_str(&format!(". {limit}"));
                }
                said.push(line);
            }
            Err(e) => said.push(format!("{}: {e}", name(path))),
        }
    }
    let message = said.join("\n");
    if saved == 0 {
        return Err(message);
    }
    Ok(Response {
        message: Some(format!(
            "{message}\n{}",
            tr(
                lang,
                "Look at it before you share it.",
                "Revísalo antes de compartirlo."
            )
        )),
        refresh: true,
        ..Default::default()
    })
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The file without what is private, and what it was.
fn clean(
    path: &Path,
    save: bool,
    finder: &Finder,
    host: &Host,
) -> Result<(Vec<u8>, Report), String> {
    let lang = host.language.as_str();
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let bytes = read_limited(file, MAX_BYTES, "This file")?;
    let mut report = Report::default();
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let new = match ext.as_str() {
        "pdf" => pdf::clean(&bytes, save, finder, &mut report, host)?,
        "jpg" | "jpeg" | "png" | "webp" => {
            photo::clean(&bytes, &mut report, lang).ok_or_else(|| {
                tr(
                    lang,
                    "It is damaged or it is of another kind",
                    "Está dañado o es de otro tipo",
                )
            })?
        }
        "docx" | "docm" | "xlsx" | "xlsm" | "pptx" | "odt" | "ods" | "odp" => {
            office::clean(&bytes, finder, &mut report, lang)?
        }
        // Something else with that name is not made worse.
        _ if bytes.iter().take(8000).any(|b| *b == 0)
            && !bytes.starts_with(&[0xff, 0xfe])
            && !bytes.starts_with(&[0xfe, 0xff]) =>
        {
            return Err(tr(lang, "It is not a text", "No es un texto").into());
        }
        json => plain::clean(
            &bytes,
            matches!(json, "json" | "jsonl"),
            finder,
            &mut report,
        ),
    };
    Ok((new, report))
}

#[cfg(test)]
mod tests;
