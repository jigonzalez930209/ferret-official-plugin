#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::Path;

use craft_pptx::{Plain, Presentation};
use craft_sheet::Value;
use ferret_plugin_sdk::{PreviewBlock, Response, run_preview_plugin};

const MAX_SHEETS: usize = 8;
const MAX_ROWS: usize = 60;
const MAX_COLS: usize = 16;
const MAX_SLIDES: usize = 40;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let blocks = match ext.as_str() {
        "xlsx" | "xlsm" => render_xlsx(&bytes)?,
        "xls" => render_xls(&bytes)?,
        "ods" => render_ods(&bytes)?,
        "pptx" => {
            let pres =
                craft_pptx::import(&bytes, &Plain).map_err(|e| format!("PPTX error: {e}"))?;
            presentation_to_blocks(&pres)
        }
        "ppt" => {
            let pres =
                craft_ppt_binary::import(&bytes, &Plain).map_err(|e| format!("PPT error: {e}"))?;
            presentation_to_blocks(&pres)
        }
        "odp" => render_odp(&bytes)?,
        _ => return Err(format!("Unsupported Office extension: .{ext}")),
    };
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

fn format_sheet_value(val: &Value) -> String {
    match val {
        Value::Empty => String::new(),
        Value::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{n:.0}")
            } else {
                format!("{n}")
            }
        }
        Value::Text(s) => s.to_string(),
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_owned(),
        Value::Error(e) => format!("{e:?}"),
    }
}

fn grid_to_table(title: String, grid: Vec<Vec<String>>) -> PreviewBlock {
    let mut iter = grid.into_iter();
    let headers = iter.next().unwrap_or_default();
    let rows: Vec<Vec<String>> = iter.collect();
    PreviewBlock::Table {
        title: Some(title),
        headers,
        rows,
    }
}

fn sparse_cells_to_grid(cells: impl Iterator<Item = (u32, u32, String)>) -> Vec<Vec<String>> {
    let mut row_map: BTreeMap<u32, BTreeMap<u32, String>> = BTreeMap::new();
    let mut max_col = 0usize;
    for (r, c, text) in cells {
        if (r as usize) >= MAX_ROWS || (c as usize) >= MAX_COLS || text.is_empty() {
            continue;
        }
        max_col = max_col.max(c as usize + 1);
        row_map.entry(r).or_default().insert(c, text);
    }
    if max_col == 0 {
        return Vec::new();
    }
    row_map
        .into_values()
        .map(|cols| {
            let mut row = vec![String::new(); max_col];
            for (c, val) in cols {
                if let Some(slot) = row.get_mut(c as usize) {
                    *slot = val;
                }
            }
            row
        })
        .collect()
}

fn render_xlsx(bytes: &[u8]) -> Result<Vec<PreviewBlock>, String> {
    let mut pkg = craft_xlsx::Package::open(bytes, &craft_xlsx::Limits::default())
        .map_err(|e| format!("XLSX error: {e}"))?;
    let wb = pkg
        .workbook()
        .map_err(|e| format!("XLSX workbook error: {e}"))?;
    let shared = pkg.shared_strings().unwrap_or_default();
    let date_1904 = wb.date_1904;

    let mut blocks = Vec::new();
    for entry in wb.sheets.iter().take(MAX_SHEETS) {
        let mut cells = Vec::new();
        let _ = pkg.sheet(entry, |row| {
            if (row.index as usize) < MAX_ROWS {
                for cell in row.cells {
                    let text = format_sheet_value(&cell.value.resolve(&shared, date_1904));
                    cells.push((cell.at.row, cell.at.col, text));
                }
            }
            Ok(())
        });
        let grid = sparse_cells_to_grid(cells.into_iter());
        blocks.push(grid_to_table(entry.name.clone(), grid));
    }
    Ok(blocks)
}

fn render_xls(bytes: &[u8]) -> Result<Vec<PreviewBlock>, String> {
    let read = craft_xls::read(bytes).map_err(|e| format!("XLS error: {e}"))?;
    let mut blocks = Vec::new();
    for sheet in read.workbook.sheets.iter().take(MAX_SHEETS) {
        let grid = sparse_cells_to_grid(
            sheet
                .cells
                .iter()
                .map(|(pos, cell)| (pos.row, pos.col, format_sheet_value(&cell.value))),
        );
        blocks.push(grid_to_table(sheet.name.clone(), grid));
    }
    Ok(blocks)
}

fn render_ods(bytes: &[u8]) -> Result<Vec<PreviewBlock>, String> {
    let wb = craft_ods::read(bytes, &craft_ods::Options::default())
        .map_err(|e| format!("ODS error: {e}"))?;
    let mut blocks = Vec::new();
    for sheet in wb.sheets.iter().take(MAX_SHEETS) {
        let grid = sparse_cells_to_grid(
            sheet
                .cells
                .iter()
                .map(|(pos, cell)| (pos.row, pos.col, cell.text.clone())),
        );
        blocks.push(grid_to_table(sheet.name.clone(), grid));
    }
    Ok(blocks)
}

fn presentation_to_blocks(pres: &Presentation) -> Vec<PreviewBlock> {
    pres.slides
        .iter()
        .take(MAX_SLIDES)
        .enumerate()
        .map(|(idx, slide)| {
            let mut lines = Vec::new();
            for shape in &slide.shapes {
                if let Some(body) = &shape.text {
                    let txt = body.text();
                    for line in txt.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            lines.push(trimmed.to_owned());
                        }
                    }
                }
            }
            let title = if !slide.name.trim().is_empty() {
                Some(slide.name.trim().to_owned())
            } else {
                lines.first().cloned()
            };
            let notes = {
                let n = slide.notes.text();
                let trimmed = n.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            };
            PreviewBlock::Slide {
                number: (idx + 1) as u32,
                title,
                lines,
                notes,
            }
        })
        .collect()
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
    fn parses_odp_xml_slides_and_sparse_grid() {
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

        let grid = sparse_cells_to_grid(
            [
                (0, 0, "Name".to_owned()),
                (0, 1, "Score".to_owned()),
                (1, 0, "Alice".to_owned()),
                (1, 1, "99".to_owned()),
            ]
            .into_iter(),
        );
        let table = grid_to_table("Sheet1".to_owned(), grid);
        assert!(
            matches!(table, PreviewBlock::Table { title: Some(t), headers, rows } if t == "Sheet1" && headers == ["Name", "Score"] && rows.len() == 1)
        );
    }
}
