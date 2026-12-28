//! Libraries for developers: many pieces in one file.
use ferret_plugin_sdk::{PreviewBlock, human_size, tr, trn};
use object::read::archive::ArchiveFile;
use object::{File, Object};

use crate::{MAX_ROWS, Read, cut, names, processor, text};

pub fn show(data: Read<'_>, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let damaged = |e: object::Error| format!("{}: {e}", tr(lang, "It is damaged", "Está dañado"));
    let file = ArchiveFile::parse(data).map_err(damaged)?;
    let (mut rows, mut count, mut arch) = (Vec::new(), 0, String::new());
    for member in file.members() {
        let member = member.map_err(damaged)?;
        count += 1;
        if arch.is_empty()
            && let Ok(bytes) = member.data(data)
        {
            arch = File::parse(bytes).map_or(String::new(), |f| processor(f.architecture()));
        }
        if rows.len() < MAX_ROWS {
            rows.push(vec![text(member.name()), human_size(member.size())]);
        }
    }
    let mut out = vec![
        PreviewBlock::heading(
            1,
            tr(
                lang,
                "Library to build programs",
                "Biblioteca para crear programas",
            ),
        ),
        PreviewBlock::field(
            tr(lang, "It has", "Tiene"),
            trn(
                lang,
                count,
                ("{} piece", "{} pieces"),
                ("{} pieza", "{} piezas"),
            ),
        ),
    ];
    if !arch.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Processor", "Procesador"),
            arch,
        ));
    }
    let mut offered = Vec::new();
    if let Some(symbols) = file.symbols().map_err(damaged)? {
        for symbol in symbols {
            offered.push(text(symbol.map_err(damaged)?.name()));
        }
    }
    offered.sort();
    offered.dedup();
    out.push(PreviewBlock::Table {
        title: Some(tr(lang, "Pieces", "Piezas").into()),
        headers: vec![
            tr(lang, "Name", "Nombre").into(),
            tr(lang, "Size", "Tamaño").into(),
        ],
        rows,
    });
    cut(&mut out, count, lang);
    names(
        &mut out,
        offered,
        tr(lang, "What it offers", "Lo que ofrece"),
        lang,
    );
    Ok(out)
}
