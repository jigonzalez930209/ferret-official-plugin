#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, StyledSpan, read_limited, run_preview_plugin};
use serde_json::Value;

/// Notebooks carry their pictures inside, so they get big.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CELLS: usize = 60;
const MAX_LINES: usize = 80;
const MAX_OUTPUTS: usize = 4;
const MAX_OUTPUT_CHARS: usize = 800;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let raw = read_limited(file, MAX_BYTES, "This notebook")?;
    let nb: Value = serde_json::from_slice(&raw).map_err(|e| format!("Notebook JSON: {e}"))?;
    // Version 3 keeps the cells inside a worksheet.
    let cells = nb
        .get("cells")
        .or_else(|| nb.pointer("/worksheets/0/cells"))
        .and_then(Value::as_array)
        .ok_or("Notebook has no cells")?;
    let language = [
        "/metadata/language_info/name",
        "/metadata/kernelspec/language",
    ]
    .iter()
    .find_map(|p| nb.pointer(p).and_then(Value::as_str))
    .unwrap_or("python");
    let mut blocks = vec![PreviewBlock::heading(
        1,
        match cells.len() {
            1 => "1 cell".to_owned(),
            n => format!("{n} cells"),
        },
    )];
    for cell in cells.iter().take(MAX_CELLS) {
        let kind = cell
            .get("cell_type")
            .and_then(Value::as_str)
            .unwrap_or("code");
        let source = join_source(cell.get("source").or_else(|| cell.get("input")));
        match kind {
            "markdown" => markdown(&source, &mut blocks),
            "code" => {
                blocks.push(PreviewBlock::code(
                    Some(language),
                    source.lines().take(MAX_LINES),
                ));
                let outputs = cell.get("outputs").and_then(Value::as_array);
                for out in outputs.into_iter().flatten().take(MAX_OUTPUTS) {
                    if let Some(text) = output_text(out) {
                        blocks.push(PreviewBlock::note(text));
                    }
                }
            }
            _ => blocks.push(PreviewBlock::code(None, source.lines().take(MAX_LINES))),
        }
    }
    if cells.len() > MAX_CELLS {
        blocks.push(PreviewBlock::note(format!(
            "Only the first {MAX_CELLS} cells are shown."
        )));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// The Markdown people write in notebooks: headings, lists and paragraphs.
fn markdown(source: &str, blocks: &mut Vec<PreviewBlock>) {
    for line in source.lines().take(MAX_LINES) {
        let text = line.trim();
        let level = text.bytes().take_while(|b| *b == b'#').count();
        if (1..=6).contains(&level) && text[level..].starts_with(' ') {
            blocks.push(PreviewBlock::heading(level as u8, text[level..].trim()));
        } else if let Some(item) = ["- ", "* ", "+ "].iter().find_map(|m| text.strip_prefix(m)) {
            blocks.push(PreviewBlock::Item {
                ordered: false,
                index: None,
                checked: None,
                spans: vec![StyledSpan::plain(item)],
                depth: ((line.len() - line.trim_start().len()) / 2).min(8) as u8,
            });
        } else if !text.is_empty() {
            blocks.push(PreviewBlock::text(text));
        }
    }
}

fn output_text(out: &Value) -> Option<String> {
    if out.get("output_type").and_then(Value::as_str) == Some("error")
        || out.get("output_type").and_then(Value::as_str) == Some("pyerr")
    {
        let part = |key| out.get(key).and_then(Value::as_str).unwrap_or("");
        return Some(format!("{}: {}", part("ename"), part("evalue")));
    }
    let data = out.get("data");
    let text = join_source(
        out.get("text")
            .or_else(|| data.and_then(|d| d.get("text/plain"))),
    );
    if data
        .and_then(Value::as_object)
        .is_some_and(|d| d.keys().any(|k| k.starts_with("image/")))
    {
        return Some("[image]".into());
    }
    let text = strip_ansi(text.trim_end());
    let mut chars = text.chars();
    let mut shown: String = chars.by_ref().take(MAX_OUTPUT_CHARS).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    (!shown.trim().is_empty()).then_some(shown)
}

/// Drops terminal color codes (`ESC [ … m`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

fn join_source(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str()).collect(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn renders_markdown_and_code_cells() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("n.ipynb");
        fs::write(
            &path,
            r##"{"cells":[{"cell_type":"markdown","source":["# Hello\n"]},{"cell_type":"code","source":["print(1)\n"],"outputs":[{"text":["1\n"]}]}]}"##,
        )
        .unwrap();
        let resp = render(&path, false).unwrap();
        assert!(
            resp.blocks
                .iter()
                .any(|b| matches!(b, PreviewBlock::Heading { text, .. } if text == "Hello"))
        );
        assert!(
            resp.blocks
                .iter()
                .any(|b| matches!(b, PreviewBlock::Code { .. }))
        );
        assert!(
            resp.blocks
                .iter()
                .any(|b| matches!(b, PreviewBlock::Quote { text } if text.contains('1')))
        );
    }

    #[test]
    fn language_errors_images_and_nested_lists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("n.ipynb");
        fs::write(
            &path,
            r###"{"metadata":{"language_info":{"name":"julia"}},"cells":[
                {"cell_type":"markdown","source":"## Two\n- a\n  - b\n#tag"},
                {"cell_type":"code","source":"x","outputs":[
                    {"output_type":"error","ename":"KeyError","evalue":"'k'"},
                    {"output_type":"display_data","data":{"image/png":"AAAA","text/plain":"<Figure>"}},
                    {"output_type":"stream","text":["\u001b[31mred\u001b[0m\n"]}]}]}"###,
        )
        .unwrap();
        let blocks = render(&path, false).unwrap().blocks;
        assert_eq!(blocks[1], PreviewBlock::heading(2, "Two"));
        assert!(matches!(&blocks[3], PreviewBlock::Item { depth: 1, .. }));
        assert_eq!(blocks[4], PreviewBlock::text("#tag"));
        assert_eq!(blocks[5], PreviewBlock::code(Some("julia"), ["x"]));
        assert_eq!(
            blocks[6..],
            ["KeyError: 'k'", "[image]", "red"].map(PreviewBlock::note)
        );
    }
}
