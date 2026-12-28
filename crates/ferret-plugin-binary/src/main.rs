//! What a program or a library is, without running it.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod archive;
mod elf;
mod libraries;
mod pe;
mod wasm;

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, run_plugin, tr, trn};
use object::{Architecture, FileKind, ReadCache, ReadRef};

/// Of the longest lists, which nobody reads whole.
const MAX_ROWS: usize = 300;

type Read<'a> = &'a ReadCache<File>;

fn main() {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        let blocks = render(path, &params.ferret.language)?;
        Ok(Response {
            blocks,
            ..Default::default()
        })
    });
}

fn render(path: &Path, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let cache = ReadCache::new(file);
    let data = &cache;
    let start = data.read_bytes_at(0, 8).unwrap_or_default();
    if start.starts_with(b"\0asm") {
        return wasm::show(data, lang);
    }
    let about = match FileKind::parse(data) {
        Ok(FileKind::Archive) => return archive::show(data, lang),
        Ok(FileKind::Elf32) => elf::read::<object::elf::FileHeader32<_>>(data, path, lang),
        Ok(FileKind::Elf64) => elf::read::<object::elf::FileHeader64<_>>(data, path, lang),
        Ok(FileKind::Pe32) => pe::read::<object::pe::ImageNtHeaders32>(data, path, lang),
        Ok(FileKind::Pe64) => pe::read::<object::pe::ImageNtHeaders64>(data, path, lang),
        _ if start.starts_with(b"MZ") => {
            return Ok(vec![
                PreviewBlock::heading(1, tr(lang, "Program for MS-DOS", "Programa para MS-DOS")),
                PreviewBlock::note(tr(
                    lang,
                    "It is from before Windows 95, or the file is damaged.",
                    "Es anterior a Windows 95, o el archivo está dañado.",
                )),
            ]);
        }
        _ => {
            return Err(tr(
                lang,
                "This is not a program or a library that can be read",
                "No es un programa ni una biblioteca que se pueda leer",
            )
            .into());
        }
    };
    about
        .map(|a| a.blocks(lang))
        .map_err(|e| format!("{}: {e}", tr(lang, "It is damaged", "Está dañado")))
}

/// What there is to say of a program.
#[derive(Default)]
struct About {
    title: String,
    fields: Vec<(&'static str, String)>,
    /// The name of each library, how many functions it takes from it when that is known, and
    /// whether it is here.
    needs: Vec<(String, Option<usize>, Option<libraries::Found>)>,
    protections: Vec<(&'static str, String)>,
    exports: Vec<String>,
    notes: Vec<String>,
}

impl About {
    fn blocks(mut self, lang: &str) -> Vec<PreviewBlock> {
        let mut out = vec![PreviewBlock::heading(1, self.title)];
        for (label, value) in self.fields {
            if !value.trim().is_empty() {
                out.push(PreviewBlock::field(label, value));
            }
        }
        out.extend(self.notes.into_iter().map(PreviewBlock::note));
        let missing = |f: &Option<libraries::Found>| *f == Some(libraries::Found::No);
        let lost = self.needs.iter().filter(|n| missing(&n.2)).count();
        if lost > 0 {
            out.push(PreviewBlock::note(trn(
                lang,
                lost,
                (
                    "{} library is not in this computer: it may not open.",
                    "{} libraries are not in this computer: it may not open.",
                ),
                (
                    "Falta {} biblioteca en este equipo: puede que no se abra.",
                    "Faltan {} bibliotecas en este equipo: puede que no se abra.",
                ),
            )));
            // What is wrong goes first.
            self.needs.sort_by_key(|n| !missing(&n.2));
        }
        if !self.needs.is_empty() {
            let (counted, looked) = (
                self.needs.iter().any(|n| n.1.is_some()),
                self.needs.iter().any(|n| n.2.is_some()),
            );
            let mut headers = vec![tr(lang, "Library", "Biblioteca").to_owned()];
            if counted {
                headers.push(tr(lang, "Functions", "Funciones").into());
            }
            if looked {
                headers.push(tr(lang, "In this computer", "En este equipo").into());
            }
            let rows = self
                .needs
                .into_iter()
                .take(MAX_ROWS)
                .map(|(name, n, found)| {
                    let mut row = vec![name];
                    if counted {
                        row.push(n.map(|n| n.to_string()).unwrap_or_default());
                    }
                    if looked {
                        row.push(found.map(|f| f.text(lang).to_owned()).unwrap_or_default());
                    }
                    row
                });
            out.push(PreviewBlock::Table {
                title: Some(tr(lang, "Libraries it needs", "Bibliotecas que necesita").into()),
                headers,
                rows: rows.collect(),
            });
        }
        if !self.protections.is_empty() {
            let rows = self.protections.into_iter();
            out.push(PreviewBlock::Table {
                title: Some(tr(lang, "Protections", "Protecciones").into()),
                headers: vec![
                    tr(lang, "Protection", "Protección").into(),
                    tr(lang, "It has it", "La tiene").into(),
                ],
                rows: rows.map(|(what, has)| vec![what.to_owned(), has]).collect(),
            });
        }
        names(
            &mut out,
            self.exports,
            tr(lang, "What it offers", "Lo que ofrece"),
            lang,
        );
        out
    }
}

/// A list of names, up to some.
fn names(out: &mut Vec<PreviewBlock>, mut names: Vec<String>, title: &str, lang: &str) {
    let count = names.len();
    if count == 0 {
        return;
    }
    names.sort();
    names.truncate(MAX_ROWS);
    out.push(PreviewBlock::Table {
        title: Some(title.to_owned()),
        headers: vec![tr(lang, "Name", "Nombre").into()],
        rows: names.into_iter().map(|n| vec![n]).collect(),
    });
    cut(out, count, lang);
}

/// Says that a list is not whole.
fn cut(out: &mut Vec<PreviewBlock>, count: usize, lang: &str) {
    if count > MAX_ROWS {
        out.push(PreviewBlock::note(format!(
            "{} {count}.",
            tr(
                lang,
                "Only the first 300 are shown, of",
                "Solo se muestran los 300 primeros, de"
            )
        )));
    }
}

fn yes(lang: &str, has: bool) -> String {
    tr(
        lang,
        if has { "Yes" } else { "No" },
        if has { "Sí" } else { "No" },
    )
    .into()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// How a processor is called by those who buy it.
fn processor(arch: Architecture) -> String {
    match arch {
        Architecture::X86_64 => "x86-64 (64 bits)".into(),
        Architecture::X86_64_X32 => "x86-64 (x32)".into(),
        Architecture::I386 => "x86 (32 bits)".into(),
        Architecture::Aarch64 => "ARM (64 bits)".into(),
        Architecture::Arm => "ARM (32 bits)".into(),
        Architecture::Riscv64 => "RISC-V (64 bits)".into(),
        Architecture::Riscv32 => "RISC-V (32 bits)".into(),
        Architecture::Unknown => String::new(),
        other => format!("{other:?}"),
    }
}

/// Whether a program for it opens in this computer.
fn is_ours(arch: Architecture) -> bool {
    matches!(
        (arch, std::env::consts::ARCH),
        (Architecture::X86_64, "x86_64") | (Architecture::Aarch64, "aarch64")
    )
}

/// How many functions come from each library.
fn by_library(imports: &[object::Import<'_>]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for import in imports {
        *out.entry(text(import.library())).or_default() += 1;
    }
    out
}

#[cfg(test)]
mod tests;
