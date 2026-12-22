#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs;
use std::path::Path;

use craft_wordmodel::{Block, Document, Paragraph, Table};
use ferret_plugin_sdk::{PreviewBlock, Response, StyledSpan, run_preview_plugin};

const MAX_BLOCKS: usize = 200;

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
    let doc = parse_document(&ext, &bytes)?;
    Ok(document_to_response(&doc))
}

fn parse_document(ext: &str, bytes: &[u8]) -> Result<Document, String> {
    match ext {
        "docx" => {
            craft_docx::read_with_password(bytes, None).map_err(|e| format!("DOCX error: {e}"))
        }
        "doc" => craft_doc_binary::read(bytes).map_err(|e| format!("DOC error: {e}")),
        "odt" => craft_odf::text::import(bytes),
        "fodt" => craft_odf::text::import_flat(bytes),
        "rtf" => craft_rtf::doc::import(bytes),
        _ => Err(format!("Unsupported document extension: .{ext}")),
    }
}

fn heading_level(para: &Paragraph) -> Option<u8> {
    if let Some(lvl) = para.props.outline_level {
        return Some(lvl.saturating_add(1).min(6));
    }
    let style = para.props.style.as_deref()?;
    let lower = style.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("heading") {
        let num = rest.trim().parse::<u8>().unwrap_or(1);
        return Some(num.clamp(1, 6));
    }
    if lower == "title" {
        return Some(1);
    }
    if lower == "subtitle" {
        return Some(2);
    }
    None
}

fn paragraph_spans(para: &Paragraph) -> Vec<StyledSpan> {
    if para.runs.is_empty() {
        let text = para.plain_text();
        if text.is_empty() {
            return Vec::new();
        }
        return vec![StyledSpan::plain(text)];
    }
    let text = para.plain_text();
    let mut spans = Vec::new();
    let mut offset = 0usize;
    for run in &para.runs {
        let end = offset.saturating_add(run.len).min(text.len());
        if end > offset {
            let slice = &text[offset..end];
            if !slice.is_empty() {
                spans.push(StyledSpan {
                    text: slice.to_owned(),
                    color: None,
                    bold: run.props.bold.unwrap_or(false),
                    italic: run.props.italic.unwrap_or(false),
                    ..Default::default()
                });
            }
        }
        offset = end;
    }
    if offset < text.len() {
        let tail = &text[offset..];
        if !tail.is_empty() {
            spans.push(StyledSpan::plain(tail));
        }
    }
    spans
}

fn table_to_block(table: &Table) -> PreviewBlock {
    let mut headers = Vec::new();
    let mut rows = Vec::new();
    for (r_idx, row) in table.rows.iter().take(60).enumerate() {
        let cells: Vec<String> = row
            .cells
            .iter()
            .take(16)
            .map(|cell| {
                cell.blocks
                    .iter()
                    .filter_map(|b| b.as_para().map(Paragraph::plain_text))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        if r_idx == 0 {
            headers = cells;
        } else {
            rows.push(cells);
        }
    }
    PreviewBlock::Table {
        title: None,
        headers,
        rows,
    }
}

fn document_to_response(doc: &Document) -> Response {
    let mut blocks = Vec::new();
    for block in doc.body.iter().take(MAX_BLOCKS) {
        match block.as_ref() {
            Block::Para(para) => {
                let plain = para.plain_text();
                if plain.trim().is_empty() {
                    continue;
                }
                if let Some(level) = heading_level(para) {
                    blocks.push(PreviewBlock::Heading { level, text: plain });
                } else if para.props.numbering.is_some() || para.props.list_item.is_some() {
                    blocks.push(PreviewBlock::Item {
                        ordered: false,
                        index: None,
                        checked: None,
                        spans: paragraph_spans(para),
                        depth: 0,
                    });
                } else {
                    blocks.push(PreviewBlock::Paragraph {
                        spans: paragraph_spans(para),
                    });
                }
            }
            Block::Table(table) => {
                blocks.push(table_to_block(table));
            }
        }
    }
    Response {
        blocks,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rtf_into_styled_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let rtf = dir.path().join("sample.rtf");
        fs::write(&rtf, r"{\rtf1\ansi Hello \b Bold\b0  World}").unwrap();
        let resp = render(&rtf, false).unwrap();
        assert!(!resp.blocks.is_empty());
        let PreviewBlock::Paragraph { spans } = &resp.blocks[0] else {
            panic!("expected paragraph");
        };
        let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert!(joined.contains("Hello"), "got: {joined}");
        assert!(joined.contains("Bold"), "got: {joined}");
    }
}
