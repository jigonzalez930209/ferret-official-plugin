#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod page;
mod picture;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{
    Host, ImageFrame, PreviewBlock, Response, StyledSpan, free_name, html, image_frame,
    read_limited, run_plugin, save_new, tr, trn,
};
use ferret_plugin_table::{Table, beside, to_xlsx};

use crate::page::{Grid, Page, Place, place};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Pages that are saved as a table are read whole.
const MAX_WHOLE: u64 = 64 * 1024 * 1024;
const MAX_BLOCKS: usize = 600;
const MAX_PICTURES: usize = 30;
/// An older Ferret shows them all together over the text.
const MAX_LOOSE: usize = 4;
const MAX_ROWS: usize = 100;
const MAX_COLUMNS: usize = 30;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        let lang = params.ferret.language.as_str();
        if method == "preview/render" {
            let path = params.path.as_deref().ok_or("Missing params.path")?;
            return render(path, &params.ferret);
        }
        let [path] = params.paths.as_slice() else {
            return Err(tr(lang, "Select only one file", "Selecciona un solo archivo").into());
        };
        save_tables(path, &params.action, lang)
    });
}

fn render(path: &Path, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let cannot = |e| format!("Cannot read {}: {e}", path.display());
    let file = File::open(path).map_err(cannot)?;
    let size = file.metadata().map_err(cannot)?.len();
    let mut raw = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut raw).map_err(cannot)?;
    let page = Page::read(&page::decode(&raw));
    let (all, cut) = html::to_blocks(&page.body, MAX_BLOCKS);

    let mut blocks = about(&page, &all, lang);
    let mut frames: Vec<ImageFrame> = Vec::new();
    let placed = host.can("picture");
    let most = if placed { MAX_PICTURES } else { MAX_LOOSE };
    for block in all {
        match text_of(&block).and_then(place) {
            None => blocks.push(block),
            Some(Place::Table(n)) => blocks.extend(page.tables.get(n).map(|t| shown(t, lang))),
            Some(Place::Image(n)) => {
                let Some(image) = page.images.get(n) else {
                    continue;
                };
                let drawn = (frames.len() < most)
                    .then(|| picture::read(path, &image.src))
                    .flatten();
                let Some(drawn) = drawn else { continue };
                let label = (!placed && !image.alt.is_empty()).then(|| image.alt.clone());
                frames.push(image_frame("html", frames.len(), drawn, label)?);
                if placed {
                    blocks.push(PreviewBlock::Picture {
                        frame: frames.len() as u32 - 1,
                        text: image.alt.clone(),
                    });
                }
            }
        }
    }
    if blocks.is_empty() && frames.is_empty() {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "This page has no readable text.",
            "Esta página no tiene texto que se pueda leer.",
        )));
    } else if cut || size > MAX_BYTES {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "Only the beginning is shown: open the file to see the rest.",
            "Solo se ve el principio: abre el archivo para ver el resto.",
        )));
    }
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn text_of(block: &PreviewBlock) -> Option<&str> {
    match block {
        PreviewBlock::Heading { text, .. } => Some(text),
        PreviewBlock::Paragraph { spans } | PreviewBlock::Item { spans, .. } => match &spans[..] {
            [one] => Some(&one.text),
            _ => None,
        },
        _ => None,
    }
}

/// What the page says of itself. Its title only when it is not over the text already.
fn about(page: &Page, blocks: &[PreviewBlock], lang: &str) -> Vec<PreviewBlock> {
    let mut out = Vec::new();
    let title = page.title.as_deref().filter(|t| !t.is_empty());
    if let Some(title) = page.about(&["og:title"]).or(title) {
        let same = |b: &PreviewBlock| matches!(b, PreviewBlock::Heading { text, .. } if title.contains(text.as_str()));
        if !blocks.iter().take(20).any(same) {
            out.push(PreviewBlock::heading(1, title));
        }
    }
    let mut field = |label: &str, names: &[&str]| {
        if let Some(value) = page.about(names) {
            out.push(PreviewBlock::field(label, value));
        }
    };
    field(
        tr(lang, "Site", "Sitio"),
        &["og:site_name", "application-name"],
    );
    field(
        tr(lang, "Description", "Descripción"),
        &["description", "og:description", "twitter:description"],
    );
    field(
        tr(lang, "Author", "Autor"),
        &["author", "article:author", "dc.creator", "twitter:creator"],
    );
    field(
        tr(lang, "Published", "Publicada"),
        &["article:published_time", "date", "dc.date"],
    );
    if let Some(address) = page.about(&["saved", "canonical", "og:url"]) {
        let link = address.starts_with("https://") || address.starts_with("http://");
        let label = format!("{}: ", tr(lang, "Address", "Dirección"));
        out.push(PreviewBlock::Paragraph {
            spans: vec![
                StyledSpan {
                    bold: true,
                    ..StyledSpan::plain(label)
                },
                StyledSpan {
                    url: link.then(|| address.to_owned()),
                    ..StyledSpan::plain(address)
                },
            ],
        });
    }
    if !out.is_empty() && !blocks.is_empty() {
        out.push(PreviewBlock::Rule);
    }
    out
}

fn shown(grid: &Grid, lang: &str) -> PreviewBlock {
    let part = |row: &Vec<String>| row.iter().take(MAX_COLUMNS).cloned().collect();
    let mut title = grid.title.clone();
    let rows = grid.rows.len() - 1;
    if rows > MAX_ROWS {
        let count = trn(lang, rows, ("row", "rows"), ("fila", "filas"));
        let first = tr(lang, "the first ones of", "las primeras de");
        let more = format!("{first} {count}");
        title = Some(title.map_or(more.clone(), |t| format!("{t} ({more})")));
    }
    PreviewBlock::Table {
        title,
        headers: part(&grid.rows[0]),
        rows: grid.rows[1..].iter().take(MAX_ROWS).map(part).collect(),
    }
}

fn save_tables(path: &Path, kind: &str, lang: &str) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let raw = read_limited(file, MAX_WHOLE, "This page")?;
    let page = Page::read(&page::decode(&raw));
    let tables: Vec<(String, Table)> = page
        .tables
        .iter()
        .enumerate()
        .map(|(i, grid)| {
            let name = format!("{} {}", tr(lang, "Table", "Tabla"), i + 1);
            let mut table = Table::new(grid.rows[0].clone());
            for row in &grid.rows[1..] {
                table.push(row.iter().map(Some));
            }
            (grid.title.clone().unwrap_or(name), table)
        })
        .collect();
    let folder = path.parent().unwrap_or(Path::new("."));
    match (tables.as_slice(), kind) {
        ([], _) => Err(tr(
            lang,
            "This page has no tables",
            "Esta página no tiene tablas",
        )
        .into()),
        (all, "xlsx") => {
            let all: Vec<(String, &Table)> = all.iter().map(|(n, t)| (n.clone(), t)).collect();
            beside(path, "xlsx", &to_xlsx(&all, folder)?, lang)
        }
        ([(_, one)], "csv") => beside(path, "csv", &one.save("csv", path)?, lang),
        (all, "csv") => {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            for (i, (_, table)) in all.iter().enumerate() {
                let word = tr(lang, "table", "tabla");
                let to: PathBuf = folder.join(format!("{stem} - {word} {}.csv", i + 1));
                save_new(&free_name(&to), &table.save("csv", path)?)?;
            }
            let count = trn(lang, all.len(), ("table", "tables"), ("tabla", "tablas"));
            Ok(Response {
                message: Some(format!("{count} {}", tr(lang, "saved", "guardadas"))),
                refresh: true,
                ..Default::default()
            })
        }
        (_, other) => Err(format!("Unknown action: {other}")),
    }
}
