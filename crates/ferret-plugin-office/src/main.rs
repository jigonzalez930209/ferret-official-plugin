#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::io::{Cursor, Read};
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, draw_pages, paged_text, run_plugin, tr};
use gridcraft_core::{CellRef, Region, region};
use gridcraft_model::sheet::{Sheet, Visibility};
use image::{DynamicImage, RgbaImage};

const MAX_SHEETS: usize = 12;
const MAX_ROWS: u32 = 200;
const MAX_COLS: u32 = 24;
const MAX_SLIDES: usize = 40;
/// Pixels of the width of a slide.
const WIDTH: f64 = 1200.0;

fn main() {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, &params.ferret.language)
    });
}

fn render(path: &Path, lang: &str) -> Result<Response, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    match ext.to_ascii_lowercase().as_str() {
        "xlsx" | "xlsm" | "xls" | "ods" => Ok(Response {
            blocks: sheets(&name, &bytes, lang)?,
            ..Default::default()
        }),
        "pptx" | "ppt" => slides(&name, &bytes),
        "odp" => Ok(Response {
            blocks: render_odp(&bytes)?,
            ..Default::default()
        }),
        _ => Err(format!("Unsupported Office extension: .{ext}")),
    }
}

/// The slides as they are seen, drawn by the engine of DeckCraft.
fn slides(name: &str, bytes: &[u8]) -> Result<Response, String> {
    let show =
        deckcraft_engine::cmd::file::open_presentation(name, bytes).map_err(|e| e.to_string())?;
    let total = show.slides.len();
    let scale = (WIDTH / show.slide_size.width.max(1.0)).clamp(0.1, 4.0);
    let frames = draw_pages("slides", total.min(MAX_SLIDES), |i| {
        let options = deckcraft_render::RenderOpts {
            scale,
            ..Default::default()
        };
        let drawn = deckcraft_render::render_slide(&show, i, &options);
        RgbaImage::from_raw(drawn.width, drawn.height, drawn.pixels)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| "Cannot draw a slide".into())
    })?;
    let text = show.slides.iter().map(|slide| {
        let mut lines = Vec::new();
        deckcraft_model::walk(&slide.shapes, &mut |shape, _| {
            lines.extend(shape.text.as_ref().map(|t| t.text()));
        });
        lines.push(slide.notes_text());
        lines.retain(|l| !l.trim().is_empty());
        lines.join("\n")
    });
    Ok(Response {
        text: Some(paged_text(text)),
        frames,
        total_pages: u32::try_from(total).ok(),
        ..Default::default()
    })
}

/// A table for each sheet, with dates, money and percentages as they are seen in it.
fn sheets(name: &str, bytes: &[u8], lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let (book, _) = gridcraft_engine::io::open_bytes(name, bytes).map_err(|e| e.to_string())?;
    let region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
    let mut out = Vec::new();
    let seen = |s: &&std::sync::Arc<Sheet>| s.visibility == Visibility::Visible;
    let total = book.sheets.iter().filter(seen).count();
    for sheet in book.sheets.iter().filter(seen).take(MAX_SHEETS) {
        out.push(table(&book, sheet, region));
        let used = sheet.used_range();
        let (rows, cols) = used.map_or((0, 0), |r| (r.end.row + 1, r.end.col + 1));
        if rows > MAX_ROWS || cols > MAX_COLS {
            out.push(PreviewBlock::note(match lang {
                "es" => format!("La hoja completa tiene {rows} filas y {cols} columnas."),
                _ => format!("The whole sheet has {rows} rows and {cols} columns."),
            }));
        }
    }
    if total > MAX_SHEETS {
        let more = tr(lang, "more sheets", "hojas más");
        out.push(PreviewBlock::note(format!(
            "+ {} {more}",
            total - MAX_SHEETS
        )));
    }
    Ok(out)
}

fn table(book: &gridcraft_model::Workbook, sheet: &Sheet, region: &Region) -> PreviewBlock {
    let mut rows: Vec<Vec<String>> = Vec::new();
    if let Some(used) = sheet.used_range() {
        let last = used.end.col.min(used.start.col + MAX_COLS - 1);
        for row in used.start.row..=used.end.row.min(used.start.row + MAX_ROWS - 1) {
            let text = |col| {
                gridcraft_engine::display::cell_text_in(book, sheet, CellRef { row, col }, region)
            };
            rows.push((used.start.col..=last).map(text).collect());
        }
    }
    let headers = if rows.is_empty() {
        Vec::new()
    } else {
        rows.remove(0)
    };
    PreviewBlock::Table {
        title: Some(sheet.name.clone()),
        headers,
        rows,
    }
}

fn render_odp(bytes: &[u8]) -> Result<Vec<PreviewBlock>, String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("ODP zip error: {e}"))?;
    let mut xml = String::new();
    archive
        .by_name("content.xml")
        .map_err(|e| format!("ODP missing content.xml: {e}"))?
        .read_to_string(&mut xml)
        .map_err(|e| format!("ODP read error: {e}"))?;
    parse_odp_xml(&xml)
}

fn parse_odp_xml(xml: &str) -> Result<Vec<PreviewBlock>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("ODP XML error: {e}"))?;
    let mut slides = Vec::new();
    for node in doc.descendants().filter(|n| n.tag_name().name() == "page") {
        if slides.len() >= MAX_SLIDES {
            break;
        }
        let num = (slides.len() + 1) as u32;
        let name = node
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let mut lines = Vec::new();
        for p in node
            .descendants()
            .filter(|n| matches!(n.tag_name().name(), "p" | "h"))
        {
            let text: String = p
                .descendants()
                .filter(|d| d.is_text())
                .filter_map(|d| d.text())
                .collect();
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                lines.push(trimmed.to_owned());
            }
        }
        slides.push(PreviewBlock::Slide {
            number: num,
            title: name.or_else(|| lines.first().cloned()),
            lines,
            notes: None,
        });
    }
    Ok(slides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_odp_xml_slides() {
        let xml = r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:presentation><draw:page draw:name="Intro"><draw:frame><draw:text-box><text:p>Welcome to Ferret</text:p><text:p>Fast explorer</text:p></draw:text-box></draw:frame></draw:page></office:presentation></office:body></office:document-content>"#;
        let slides = parse_odp_xml(xml).unwrap();
        assert_eq!(slides.len(), 1);
        let PreviewBlock::Slide {
            number,
            title,
            lines,
            ..
        } = &slides[0]
        else {
            panic!("expected slide");
        };
        assert_eq!(*number, 1);
        assert_eq!(title.as_deref(), Some("Intro"));
        assert_eq!(lines, &["Welcome to Ferret", "Fast explorer"]);
    }
}
