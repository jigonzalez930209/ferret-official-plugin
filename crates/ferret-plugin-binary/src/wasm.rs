//! WebAssembly: programs for web pages and others.
use ferret_plugin_sdk::{PreviewBlock, human_size, tr};
use object::ReadRef;

use crate::{MAX_ROWS, Read, cut};

/// Above this a section of names is not one.
const MAX_SECTION: u64 = 64 * 1024 * 1024;

/// Reads one number after another.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }
    /// LEB128, up to 64 bits.
    fn number(&mut self) -> Option<u64> {
        let mut out = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.byte()?;
            out |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(out);
            }
        }
        None
    }
    fn text(&mut self) -> Option<String> {
        let len = usize::try_from(self.number()?).ok()?;
        let (text, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(String::from_utf8_lossy(text).into_owned())
    }
    /// The least and the most of a memory or a table: gives the least.
    fn limits(&mut self) -> Option<u64> {
        let flags = self.number()?;
        let least = self.number()?;
        if flags & 1 != 0 {
            self.number()?;
        }
        Some(least)
    }
}

pub fn show(data: Read<'_>, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let damaged = || tr(lang, "It is damaged", "Está dañado").to_owned();
    let start = data.read_bytes_at(4, 4).map_err(|()| damaged())?;
    // A component holds modules and says what they are with other sections.
    if start[2] != 0 {
        return Ok(vec![
            PreviewBlock::heading(
                1,
                tr(lang, "WebAssembly component", "Componente de WebAssembly"),
            ),
            PreviewBlock::note(tr(
                lang,
                "What it has inside is not read yet.",
                "Lo que lleva dentro todavía no se lee.",
            )),
        ]);
    }
    let len = data.len().map_err(|()| damaged())?;
    let (mut imports, mut exports, mut extra) = (Vec::new(), Vec::new(), Vec::new());
    let (mut functions, mut memory, mut starts) = (0, None, false);
    let mut at = 8;
    while at < len {
        let head = data
            .read_bytes_at(at, (len - at).min(11))
            .map_err(|()| damaged())?;
        let mut head_bytes = Bytes(head);
        let id = head_bytes.byte().ok_or_else(damaged)?;
        let size = head_bytes.number().ok_or_else(damaged)?;
        at += (head.len() - head_bytes.0.len()) as u64;
        if size > len - at {
            return Err(damaged());
        }
        let body = || {
            let size = if id == 0 { size.min(300) } else { size };
            let bytes = data.read_bytes_at(at, size.min(MAX_SECTION)).ok()?;
            Some(Bytes(bytes))
        };
        match id {
            0 => extra.extend(body().and_then(|mut b| b.text())),
            2 => {
                imports = body()
                    .and_then(|b| read_imports(b, lang))
                    .ok_or_else(damaged)?
            }
            3 => functions = body().and_then(|mut b| b.number()).ok_or_else(damaged)?,
            5 => {
                let least = |mut b: Bytes<'_>| (b.number()? > 0).then(|| b.limits())?;
                memory = body().and_then(least);
            }
            7 => {
                exports = body()
                    .and_then(|b| read_exports(b, lang))
                    .ok_or_else(damaged)?
            }
            8 => starts = true,
            _ => {}
        }
        at += size;
    }
    let wasi = imports.iter().any(|i| i[0].starts_with("wasi"));
    let mut out = vec![
        PreviewBlock::heading(
            1,
            if wasi {
                tr(
                    lang,
                    "WebAssembly program for outside the browser (WASI)",
                    "Programa de WebAssembly para fuera del navegador (WASI)",
                )
            } else {
                tr(lang, "WebAssembly module", "Módulo de WebAssembly")
            },
        ),
        PreviewBlock::field(
            tr(lang, "Its own functions", "Funciones propias"),
            functions.to_string(),
        ),
    ];
    if let Some(pages) = memory {
        out.push(PreviewBlock::field(
            tr(lang, "Memory at the start", "Memoria al empezar"),
            human_size(pages.saturating_mul(64 * 1024)),
        ));
    }
    if starts {
        out.push(PreviewBlock::note(tr(
            lang,
            "It does something as soon as it is loaded.",
            "Hace algo en cuanto se carga.",
        )));
    }
    if !extra.is_empty() {
        extra.truncate(40);
        out.push(PreviewBlock::field(
            tr(lang, "Also has", "También lleva"),
            extra.join(", "),
        ));
    }
    let (from, name, kind) = (
        tr(lang, "From", "De"),
        tr(lang, "Name", "Nombre"),
        tr(lang, "Kind", "Tipo"),
    );
    let mut table = |title: &str, headers: &[&str], mut rows: Vec<Vec<String>>| {
        let count = rows.len();
        if count == 0 {
            return;
        }
        rows.truncate(MAX_ROWS);
        out.push(PreviewBlock::Table {
            title: Some(title.into()),
            headers: headers.iter().map(|h| (*h).to_owned()).collect(),
            rows,
        });
        cut(&mut out, count, lang);
    };
    table(
        tr(lang, "What it needs", "Lo que necesita"),
        &[from, name, kind],
        imports,
    );
    table(
        tr(lang, "What it offers", "Lo que ofrece"),
        &[name, kind],
        exports,
    );
    Ok(out)
}

fn kind_of(kind: u8, lang: &str) -> String {
    match kind {
        0 => tr(lang, "Function", "Función"),
        1 => tr(lang, "Table", "Tabla"),
        2 => tr(lang, "Memory", "Memoria"),
        3 => tr(lang, "Value", "Valor"),
        _ => tr(lang, "Tag", "Etiqueta"),
    }
    .into()
}

fn read_imports(mut b: Bytes<'_>, lang: &str) -> Option<Vec<Vec<String>>> {
    let count = b.number()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let (from, name, kind) = (b.text()?, b.text()?, b.byte()?);
        match kind {
            0 => drop(b.number()?),
            1 => {
                reference(&mut b)?;
                b.limits()?;
            }
            2 => drop(b.limits()?),
            3 => {
                reference(&mut b)?;
                b.byte()?;
            }
            4 => {
                b.byte()?;
                b.number()?;
            }
            _ => return None,
        }
        out.push(vec![from, name, kind_of(kind, lang)]);
    }
    Some(out)
}

/// The type of a value: those of references with their own type have one more number.
fn reference(b: &mut Bytes<'_>) -> Option<()> {
    if matches!(b.byte()?, 0x63 | 0x64) {
        b.number()?;
    }
    Some(())
}

fn read_exports(mut b: Bytes<'_>, lang: &str) -> Option<Vec<Vec<String>>> {
    let count = b.number()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let (name, kind) = (b.text()?, b.byte()?);
        b.number()?;
        out.push(vec![name, kind_of(kind, lang)]);
    }
    Some(out)
}
