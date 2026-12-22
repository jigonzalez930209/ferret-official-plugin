#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, StyledSpan, run_preview_plugin};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::util::LinesWithEndings;

const MAX_BYTES: usize = 256 * 1024;
const MAX_LINES: usize = 2000;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, dark: bool) -> Result<Response, String> {
    let raw = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let truncated_bytes = raw.len() > MAX_BYTES;
    let slice = if truncated_bytes {
        &raw[..MAX_BYTES]
    } else {
        &raw
    };
    let text = String::from_utf8_lossy(slice);
    Ok(highlight_source(path, &text, dark, truncated_bytes))
}

fn highlight_source(path: &Path, source: &str, dark: bool, truncated_bytes: bool) -> Response {
    let ps = two_face::syntax::extra_newlines();
    let ts = ThemeSet::load_defaults();
    let theme_name = if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    };
    let theme = ts
        .themes
        .get(theme_name)
        .or_else(|| ts.themes.values().next());

    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let syntax = ps
        .find_syntax_by_extension(ext)
        .or_else(|| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            ps.find_syntax_by_extension(&name.to_ascii_lowercase())
        })
        .or_else(|| {
            source
                .lines()
                .next()
                .and_then(|line| ps.find_syntax_by_first_line(line))
        })
        .unwrap_or_else(|| ps.find_syntax_plain_text());

    let mut lines_out = Vec::new();
    let mut line_count = 0usize;
    let mut truncated = truncated_bytes;

    if let Some(theme) = theme {
        let mut h = HighlightLines::new(syntax, theme);
        for line in LinesWithEndings::from(source) {
            if line_count >= MAX_LINES {
                truncated = true;
                break;
            }
            line_count += 1;
            let trimmed = line.trim_end_matches(['\r', '\n']);
            let spans = match h.highlight_line(line, &ps) {
                Ok(ranges) => ranges
                    .into_iter()
                    .filter_map(|(style, part)| {
                        let clean = part.trim_end_matches(['\r', '\n']);
                        if clean.is_empty() {
                            return None;
                        }
                        let fg = style.foreground;
                        Some(StyledSpan {
                            text: clean.to_owned(),
                            color: Some(format!("#{:02x}{:02x}{:02x}", fg.r, fg.g, fg.b)),
                            bold: style.font_style.contains(FontStyle::BOLD),
                            italic: style.font_style.contains(FontStyle::ITALIC),
                            ..Default::default()
                        })
                    })
                    .collect(),
                Err(_) => vec![StyledSpan::plain(trimmed)],
            };
            lines_out.push(spans);
        }
    } else {
        for line in source.lines().take(MAX_LINES) {
            lines_out.push(vec![StyledSpan::plain(line)]);
        }
    }

    let mut blocks = vec![PreviewBlock::Code {
        language: Some(syntax.name.clone()),
        lines: lines_out,
    }];
    if truncated {
        blocks.push(PreviewBlock::Quote {
            text: format!("Preview truncated at {MAX_LINES} lines."),
        });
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
    fn highlights_rust_and_python() {
        let dir = tempfile::tempdir().unwrap();
        let rs = dir.path().join("main.rs");
        fs::write(
            &rs,
            "pub fn greet(name: &str) {\n    println!(\"hi {name}\");\n}\n",
        )
        .unwrap();
        let resp = render(&rs, true).unwrap();
        let PreviewBlock::Code { language, lines } = &resp.blocks[0] else {
            panic!("expected code block");
        };
        assert_eq!(language.as_deref(), Some("Rust"));
        assert_eq!(lines.len(), 3);
        assert!(lines[0].iter().any(|s| s.color.is_some()));

        let py = dir.path().join("app.py");
        fs::write(&py, "def add(a, b):\n    return a + b\n").unwrap();
        let resp_py = render(&py, false).unwrap();
        let PreviewBlock::Code { language, lines } = &resp_py.blocks[0] else {
            panic!("expected code block");
        };
        assert_eq!(language.as_deref(), Some("Python"));
        assert_eq!(lines.len(), 2);
    }
}
