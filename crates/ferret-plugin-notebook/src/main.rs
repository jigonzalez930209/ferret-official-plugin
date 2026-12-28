#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod outputs;
mod save;

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{
    Host, PreviewBlock, Response, StyledSpan, image_frame, read_limited, run_plugin, tr, trn,
};
use outputs::Output;
use serde_json::Value;

/// Notebooks carry their pictures inside, so they get big.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const MAX_CELLS: usize = 400;
const MAX_LINES: usize = 400;
/// Pictures are drawn before anything is seen.
const MAX_PICTURES: usize = 80;
/// Ferret shows no more than these of its own accord.
const MAX_LOOSE: usize = 40;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "action/run" {
            return save::run(params);
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, &params.ferret)
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Markdown,
    Code,
    Raw,
}

struct Cell {
    kind: Kind,
    source: String,
    outputs: Vec<Output>,
}

struct Notebook {
    /// Of its code, as `python`.
    language: String,
    /// Of a file with its code, without the dot.
    extension: String,
    cells: Vec<Cell>,
}

fn read(path: &Path) -> Result<Notebook, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let raw = read_limited(file, MAX_BYTES, "This notebook")?;
    let nb: Value = serde_json::from_slice(&raw).map_err(|e| format!("Notebook JSON: {e}"))?;
    // Version 3 keeps the cells inside a worksheet.
    let cells = nb
        .get("cells")
        .or_else(|| nb.pointer("/worksheets/0/cells"))
        .and_then(Value::as_array)
        .ok_or("Notebook has no cells")?;
    let text = |p: &str| nb.pointer(p).and_then(Value::as_str);
    let language = text("/metadata/language_info/name")
        .or_else(|| text("/metadata/kernelspec/language"))
        .unwrap_or("python");
    let extension = text("/metadata/language_info/file_extension")
        .map(|e| e.trim_start_matches('.'))
        .filter(|e| (1..=5).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or(if language == "python" { "py" } else { "txt" });
    let cells = cells.iter().map(|cell| {
        let text = |key| cell.get(key).and_then(Value::as_str);
        let source = join_source(cell.get("source").or_else(|| cell.get("input")));
        match text("cell_type").unwrap_or("code") {
            // Those of version 3.
            "heading" => {
                let level = cell.get("level").and_then(Value::as_u64).unwrap_or(1);
                let marks = "#".repeat(level.clamp(1, 6) as usize);
                Cell {
                    kind: Kind::Markdown,
                    source: format!("{marks} {source}"),
                    outputs: Vec::new(),
                }
            }
            "markdown" => Cell {
                kind: Kind::Markdown,
                source,
                outputs: Vec::new(),
            },
            "code" => {
                let outputs = cell.get("outputs").and_then(Value::as_array);
                Cell {
                    kind: Kind::Code,
                    source,
                    outputs: outputs
                        .into_iter()
                        .flatten()
                        .filter_map(outputs::read)
                        .collect(),
                }
            }
            _ => Cell {
                kind: Kind::Raw,
                source,
                outputs: Vec::new(),
            },
        }
    });
    Ok(Notebook {
        language: language.to_owned(),
        extension: extension.to_owned(),
        cells: cells.collect(),
    })
}

fn render(path: &Path, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let nb = read(path)?;
    let count = trn(lang, nb.cells.len(), ("cell", "cells"), ("celda", "celdas"));
    let mut blocks = vec![PreviewBlock::heading(1, count)];
    let mut frames = Vec::new();
    // An older Ferret has no place for them among the blocks.
    let placed = host.can("picture");
    let most = if placed { MAX_PICTURES } else { MAX_LOOSE };
    let mut left = 0;
    for (n, cell) in nb.cells.iter().take(MAX_CELLS).enumerate() {
        let lines = || cell.source.lines().take(MAX_LINES);
        match cell.kind {
            Kind::Markdown => markdown(&cell.source, &mut blocks),
            Kind::Raw => blocks.push(PreviewBlock::code(None, lines())),
            Kind::Code => {
                if !cell.source.trim().is_empty() {
                    blocks.push(PreviewBlock::code(Some(&nb.language), lines()));
                }
                for output in &cell.outputs {
                    let picture = match output {
                        Output::Text(text) => {
                            blocks.push(PreviewBlock::note(outputs::shorter(text)));
                            continue;
                        }
                        Output::Table { headers, rows } => {
                            blocks.push(outputs::table(headers, rows));
                            continue;
                        }
                        Output::Picture(picture) => picture,
                    };
                    if frames.len() >= most {
                        left += 1;
                        continue;
                    }
                    let name = format!("{} {}", tr(lang, "Cell", "Celda"), n + 1);
                    match picture.draw() {
                        Ok(image) => {
                            let label = (!placed).then_some(name.clone());
                            frames.push(image_frame("notebook", frames.len(), image, label)?);
                            if placed {
                                blocks.push(PreviewBlock::Picture {
                                    frame: frames.len() as u32 - 1,
                                    text: name,
                                });
                            }
                        }
                        Err(why) => {
                            let what = tr(
                                lang,
                                "A picture that cannot be shown",
                                "Una imagen que no se puede mostrar",
                            );
                            blocks.push(PreviewBlock::note(format!("{what}: {why}")));
                        }
                    }
                }
            }
        }
    }
    if nb.cells.len() > MAX_CELLS {
        let first = tr(
            lang,
            "Only the first cells are shown:",
            "Solo se ven las primeras celdas:",
        );
        blocks.push(PreviewBlock::note(format!("{first} {MAX_CELLS}")));
    }
    if left > 0 {
        let more = tr(
            lang,
            "Pictures that are not shown here:",
            "Imágenes que no se ven aquí:",
        );
        blocks.push(PreviewBlock::note(format!("{more} {left}")));
    }
    Ok(Response {
        blocks,
        frames,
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
        let resp = render(&path, &Host::default()).unwrap();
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
        let blocks = render(&path, &Host::default()).unwrap().blocks;
        assert_eq!(blocks[1], PreviewBlock::heading(2, "Two"));
        assert!(matches!(&blocks[3], PreviewBlock::Item { depth: 1, .. }));
        assert_eq!(blocks[4], PreviewBlock::text("#tag"));
        assert_eq!(blocks[5], PreviewBlock::code(Some("julia"), ["x"]));
        assert_eq!(
            blocks[6..],
            [
                "KeyError: 'k'",
                "A picture that cannot be shown: it is damaged",
                "red"
            ]
            .map(PreviewBlock::note)
        );
    }

    #[test]
    fn plots_and_tables_are_under_their_cell() {
        use base64::Engine as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("n.ipynb");
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(9, 5)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        // Jupyter cuts them in lines.
        let png = base64::engine::general_purpose::STANDARD.encode(png.get_ref());
        let png = format!("{}\n{}\n", &png[..20], &png[20..]);
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='40' height='30'><rect width='9' height='9'/></svg>";
        let html = "<style>td{}</style><table><thead><tr><th></th><th>fruit</th></tr></thead>\
            <tbody><tr><th>0</th><td>kiwi &amp; <b>lime</b></td></tr></tbody></table>";
        let nb = serde_json::json!({
            "metadata": {"language_info": {"name": "R", "file_extension": ".r"}},
            "cells": [
                {"cell_type": "markdown", "source": "# Fruit <script>alert(1)</script>"},
                {"cell_type": "code", "source": "plot(</script>)", "outputs": [
                    {"output_type": "display_data", "data": {"image/png": png, "text/plain": "<Figure>"}},
                    {"output_type": "display_data", "data": {"image/svg+xml": [svg]}},
                    {"output_type": "execute_result", "data": {"text/html": [html], "text/plain": "x"}}]},
                {"cell_type": "raw", "source": "a\nb"}]});
        fs::write(&path, nb.to_string()).unwrap();
        let old = render(&path, &Host::default()).unwrap();
        assert_eq!(old.frames[0].label.as_deref(), Some("Cell 2"));
        assert!(
            !old.blocks
                .iter()
                .any(|b| matches!(b, PreviewBlock::Picture { .. }))
        );
        let host = Host {
            capabilities: vec!["picture".into()],
            ..Default::default()
        };
        let new = render(&path, &host).unwrap();
        let sizes: Vec<_> = new.frames.iter().map(|f| (f.width, f.height)).collect();
        assert_eq!(sizes[0], (9, 5));
        assert!(
            matches!(&new.blocks[3], PreviewBlock::Picture { frame: 0, text } if text == "Cell 2")
        );
        assert!(matches!(
            &new.blocks[4],
            PreviewBlock::Picture { frame: 1, .. }
        ));
        assert!(
            matches!(&new.blocks[5], PreviewBlock::Table { headers, rows, .. }
                if headers == &["", "fruit"] && rows == &[["0", "kiwi & lime"]])
        );

        let mut params = ferret_plugin_sdk::Params {
            paths: vec![path.clone()],
            ..Default::default()
        };
        for action in ["html", "md", "code"] {
            params.action = action.into();
            save::run(&params).unwrap();
        }
        let page = fs::read_to_string(path.with_extension("html")).unwrap();
        assert!(page.contains("Content-Security-Policy") && page.contains("plot(&lt;/script&gt;)"));
        assert!(!page.contains("<script>") && page.contains("data:image/png;base64,iVBOR"));
        let text = fs::read_to_string(path.with_extension("md")).unwrap();
        assert!(
            text.contains("```r\nplot") && text.contains("](<n files/1.png>)"),
            "{text}"
        );
        assert!(text.contains("| 0 | kiwi & lime |"));
        assert!(dir.path().join("n files/2.svg").is_file());
        let code = fs::read_to_string(path.with_extension("r")).unwrap();
        assert!(code.contains("# %% [markdown]\n# # Fruit") && code.contains("# %%\nplot("));
    }
}
