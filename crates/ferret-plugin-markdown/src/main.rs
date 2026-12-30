#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod drawn;
mod formula;

use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use ferret_plugin_sdk::{Host, PreviewBlock, Response, StyledSpan, run_plugin, tr};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

const MAX_BYTES: usize = 512 * 1024;
const MAX_BLOCKS: usize = 400;

fn main() {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, params.dark, &params.ferret)
    });
}

fn render(path: &Path, dark: bool, ferret: &Host) -> Result<Response, String> {
    let raw = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let slice = if raw.len() > MAX_BYTES {
        &raw[..MAX_BYTES]
    } else {
        &raw
    };
    let text = String::from_utf8_lossy(slice);
    let mut resp = parse_markdown(&text, dark);
    if ferret.can("picture") {
        drawn::draw(&mut resp, dark, &ferret.language);
    }
    if raw.len() > MAX_BYTES || resp.blocks.len() >= MAX_BLOCKS {
        resp.blocks.push(PreviewBlock::note(tr(
            &ferret.language,
            "Preview truncated: show the source to read the rest.",
            "Vista previa cortada: muestra el texto original para leer el resto.",
        )));
    }
    Ok(resp)
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Loading the grammars takes a while: once per run, and only when there is code.
fn grammars() -> &'static (SyntaxSet, ThemeSet) {
    static SETS: OnceLock<(SyntaxSet, ThemeSet)> = OnceLock::new();
    SETS.get_or_init(|| {
        (
            two_face::syntax::extra_newlines(),
            ThemeSet::load_defaults(),
        )
    })
}

fn highlight_code(code: &str, lang: Option<&str>, dark: bool) -> PreviewBlock {
    let (ps, ts) = grammars();
    let theme_name = if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    };
    let syntax = lang
        .and_then(|l| ps.find_syntax_by_token(l))
        .unwrap_or_else(|| ps.find_syntax_plain_text());
    let mut lines = Vec::new();
    if let Some(theme) = ts
        .themes
        .get(theme_name)
        .or_else(|| ts.themes.values().next())
    {
        let mut hl = HighlightLines::new(syntax, theme);
        for line in LinesWithEndings::from(code) {
            let spans = match hl.highlight_line(line, ps) {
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
                Err(_) => vec![StyledSpan::plain(line.trim_end_matches(['\r', '\n']))],
            };
            lines.push(spans);
        }
    } else {
        for line in code.lines() {
            lines.push(vec![StyledSpan::plain(line)]);
        }
    }
    PreviewBlock::Code {
        language: lang.map(ToOwned::to_owned),
        lines,
    }
}

fn parse_markdown(input: &str, dark: bool) -> Response {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH;
    let parser = Parser::new_ext(input, opts);

    let mut blocks: Vec<PreviewBlock> = Vec::new();
    let mut bold = false;
    let mut italic = false;
    let mut link_url: Option<String> = None;
    let mut in_heading: Option<u8> = None;
    let mut heading_text = String::new();
    let mut in_quote = false;
    let mut quote_text = String::new();
    let mut in_code: Option<(Option<String>, String)> = None;
    let mut para_spans: Vec<StyledSpan> = Vec::new();
    let mut in_para = false;

    let mut list_stack: Vec<(bool, u32)> = Vec::new();
    // Text of the innermost item not shown yet: pushed when the item ends, or before
    // whatever is nested in it.
    let mut items: Vec<Item> = Vec::new();

    let mut in_table = false;
    let mut in_table_head = false;
    let mut table_headers: Vec<String> = Vec::new();
    let mut table_rows: Vec<Vec<String>> = Vec::new();
    let mut current_row: Vec<String> = Vec::new();
    let mut current_cell = String::new();
    let mut in_cell = false;

    let inline_code_color = if dark { "#79c0ff" } else { "#0550ae" };

    for event in parser {
        if blocks.len() >= MAX_BLOCKS {
            break;
        }
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                in_heading = Some(heading_level(level));
                heading_text.clear();
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(level) = in_heading.take() {
                    let text = std::mem::take(&mut heading_text);
                    if !text.is_empty() {
                        blocks.push(PreviewBlock::Heading { level, text });
                    }
                }
            }
            Event::Start(Tag::Paragraph) => {
                if items.is_empty() && !in_quote {
                    in_para = true;
                    para_spans.clear();
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if in_para {
                    in_para = false;
                    let spans = finalize_spans(std::mem::take(&mut para_spans));
                    if !spans.is_empty() {
                        blocks.push(PreviewBlock::Paragraph { spans });
                    }
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                in_quote = true;
                quote_text.clear();
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                in_quote = false;
                let text = std::mem::take(&mut quote_text).trim().to_owned();
                if !text.is_empty() {
                    blocks.push(PreviewBlock::Quote { text });
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush_item(&mut items, &mut blocks);
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => {
                        let tok = info.split_whitespace().next().unwrap_or("");
                        (!tok.is_empty()).then(|| tok.to_owned())
                    }
                    CodeBlockKind::Indented => None,
                };
                in_code = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, code)) = in_code.take() {
                    blocks.push(highlight_code(&code, lang.as_deref(), dark));
                }
            }
            Event::Start(Tag::List(start)) => {
                flush_item(&mut items, &mut blocks);
                let ordered = start.is_some();
                let first = start.unwrap_or(1) as u32;
                list_stack.push((ordered, first));
            }
            Event::End(TagEnd::List(_)) => {
                list_stack.pop();
            }
            Event::Start(Tag::Item) => {
                let depth = list_stack.len().saturating_sub(1).min(8) as u8;
                let (ordered, index) = match list_stack.last_mut() {
                    Some((ordered, next)) => {
                        *next = next.saturating_add(1);
                        (*ordered, *next - 1)
                    }
                    None => (false, 1),
                };
                items.push(Item {
                    index: ordered.then_some(index),
                    depth,
                    ..Default::default()
                });
            }
            Event::End(TagEnd::Item) => {
                flush_item(&mut items, &mut blocks);
                items.pop();
            }
            Event::TaskListMarker(checked) => {
                if let Some(item) = items.last_mut() {
                    item.checked = Some(checked);
                }
            }
            Event::Start(Tag::Table(_)) => {
                in_table = true;
                table_headers.clear();
                table_rows.clear();
            }
            Event::End(TagEnd::Table) => {
                in_table = false;
                blocks.push(PreviewBlock::Table {
                    title: None,
                    headers: std::mem::take(&mut table_headers),
                    rows: std::mem::take(&mut table_rows),
                });
            }
            Event::Start(Tag::TableHead) => {
                in_table_head = true;
                current_row.clear();
            }
            Event::End(TagEnd::TableHead) => {
                in_table_head = false;
                table_headers = std::mem::take(&mut current_row);
            }
            Event::Start(Tag::TableRow) => {
                current_row.clear();
            }
            Event::End(TagEnd::TableRow) => {
                if in_table && !in_table_head {
                    table_rows.push(std::mem::take(&mut current_row));
                }
            }
            Event::Start(Tag::TableCell) => {
                in_cell = true;
                current_cell.clear();
            }
            Event::End(TagEnd::TableCell) => {
                in_cell = false;
                current_row.push(std::mem::take(&mut current_cell));
            }
            Event::Start(Tag::Strong) => bold = true,
            Event::End(TagEnd::Strong) => bold = false,
            Event::Start(Tag::Emphasis) => italic = true,
            Event::End(TagEnd::Emphasis) => italic = false,
            Event::Start(Tag::Link { dest_url, .. }) => {
                let url = dest_url.trim();
                link_url = is_safe_url(url).then(|| url.to_owned());
            }
            Event::End(TagEnd::Link) => link_url = None,
            Event::Rule => blocks.push(PreviewBlock::Rule),
            // Alone in its line where it can be; inside of a table or a title it is read.
            Event::DisplayMath(tex) if !in_cell && in_heading.is_none() && !in_quote => {
                if in_para {
                    let spans = finalize_spans(std::mem::take(&mut para_spans));
                    if spans.iter().any(|s| !s.text.trim().is_empty()) {
                        blocks.push(PreviewBlock::Paragraph { spans });
                    }
                }
                flush_item(&mut items, &mut blocks);
                blocks.push(PreviewBlock::code(Some(drawn::FORMULA), tex.trim().lines()));
            }
            Event::InlineMath(tex) | Event::DisplayMath(tex) => {
                let s = formula::read(&tex);
                if in_cell {
                    current_cell.push_str(&s);
                } else if in_heading.is_some() {
                    heading_text.push_str(&s);
                } else if in_quote {
                    quote_text.push_str(&s);
                } else {
                    let span = StyledSpan {
                        text: s,
                        bold,
                        italic: true,
                        url: link_url.clone(),
                        ..Default::default()
                    };
                    if let Some(item) = items.last_mut() {
                        item.spans.push(span);
                    } else if in_para {
                        para_spans.push(span);
                    }
                }
            }
            Event::Code(text) => {
                let s = text.as_ref();
                if in_cell {
                    current_cell.push_str(s);
                } else if in_heading.is_some() {
                    heading_text.push_str(s);
                } else if in_quote {
                    quote_text.push_str(s);
                } else {
                    let span = StyledSpan {
                        text: format!("`{s}`"),
                        color: Some(inline_code_color.to_owned()),
                        bold,
                        italic,
                        url: link_url.clone(),
                        ..Default::default()
                    };
                    if let Some(item) = items.last_mut() {
                        item.spans.push(span);
                    } else if in_para {
                        para_spans.push(span);
                    }
                }
            }
            Event::Text(text) => {
                let s = text.as_ref();
                if let Some((_, buf)) = &mut in_code {
                    buf.push_str(s);
                } else if in_cell {
                    current_cell.push_str(s);
                } else if in_heading.is_some() {
                    heading_text.push_str(s);
                } else if in_quote {
                    quote_text.push_str(s);
                } else {
                    let span = StyledSpan {
                        text: s.to_owned(),
                        color: None,
                        bold,
                        italic,
                        url: link_url.clone(),
                        ..Default::default()
                    };
                    if let Some(item) = items.last_mut() {
                        item.spans.push(span);
                    } else if in_para {
                        para_spans.push(span);
                    }
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some((_, buf)) = &mut in_code {
                    buf.push('\n');
                } else if in_quote {
                    quote_text.push(' ');
                } else if let Some(item) = items.last_mut() {
                    item.spans.push(StyledSpan::plain(" "));
                } else if in_para {
                    para_spans.push(StyledSpan::plain(" "));
                }
            }
            _ => {}
        }
    }

    Response {
        blocks,
        ..Default::default()
    }
}

#[derive(Default)]
struct Item {
    index: Option<u32>,
    checked: Option<bool>,
    depth: u8,
    spans: Vec<StyledSpan>,
    /// Its bullet is already there: later text is a paragraph of the same item.
    shown: bool,
}

fn flush_item(items: &mut [Item], blocks: &mut Vec<PreviewBlock>) {
    let Some(item) = items.last_mut() else {
        return;
    };
    let spans = finalize_spans(std::mem::take(&mut item.spans));
    if spans.iter().all(|s| s.text.trim().is_empty()) {
        return;
    }
    blocks.push(if item.shown {
        PreviewBlock::Paragraph { spans }
    } else {
        PreviewBlock::Item {
            ordered: item.index.is_some(),
            index: item.index,
            checked: item.checked,
            spans,
            depth: item.depth,
        }
    });
    item.shown = true;
}

fn is_safe_url(url: &str) -> bool {
    let u = url.trim();
    u.starts_with("https://") || u.starts_with("http://") || u.starts_with("mailto:")
}

fn finalize_spans(raw: Vec<StyledSpan>) -> Vec<StyledSpan> {
    let mut with_hl = Vec::with_capacity(raw.len());
    for span in raw {
        split_highlights(&span, &mut with_hl);
    }
    let mut out = Vec::with_capacity(with_hl.len());
    for span in with_hl {
        if span.url.is_some() {
            out.push(span);
            continue;
        }
        split_autolinks(&span, &mut out);
    }
    out.retain(|s| !s.text.is_empty());
    out
}

fn split_highlights(span: &StyledSpan, out: &mut Vec<StyledSpan>) {
    let mut rest = span.text.as_str();
    while let Some(open) = rest.find("==") {
        let before = &rest[..open];
        let after_open = &rest[open + 2..];
        if let Some(close) = after_open.find("==")
            && close > 0
        {
            if !before.is_empty() {
                out.push(StyledSpan {
                    text: before.to_owned(),
                    ..span.clone()
                });
            }
            out.push(StyledSpan {
                text: after_open[..close].to_owned(),
                highlight: true,
                ..span.clone()
            });
            rest = &after_open[close + 2..];
        } else {
            break;
        }
    }
    if !rest.is_empty() {
        out.push(StyledSpan {
            text: rest.to_owned(),
            ..span.clone()
        });
    }
}

fn split_autolinks(span: &StyledSpan, out: &mut Vec<StyledSpan>) {
    let mut rest = span.text.as_str();
    while let Some(pos) = find_http_start(rest) {
        let before = &rest[..pos];
        if !before.is_empty() {
            out.push(StyledSpan {
                text: before.to_owned(),
                ..span.clone()
            });
        }
        let candidate = &rest[pos..];
        let raw_end = candidate
            .find(char::is_whitespace)
            .unwrap_or(candidate.len());
        let raw_url = &candidate[..raw_end];
        let url = raw_url.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
        if url.len() > "https://".len()
            || (url.starts_with("http://") && url.len() > "http://".len())
        {
            out.push(StyledSpan {
                text: url.to_owned(),
                url: Some(url.to_owned()),
                ..span.clone()
            });
            let trail = &raw_url[url.len()..];
            if !trail.is_empty() {
                out.push(StyledSpan {
                    text: trail.to_owned(),
                    ..span.clone()
                });
            }
        } else {
            out.push(StyledSpan {
                text: raw_url.to_owned(),
                ..span.clone()
            });
        }
        rest = &candidate[raw_end..];
    }
    if !rest.is_empty() {
        out.push(StyledSpan {
            text: rest.to_owned(),
            ..span.clone()
        });
    }
}

fn find_http_start(s: &str) -> Option<usize> {
    match (s.find("https://"), s.find("http://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_headings_tasks_tables_and_code() {
        let md = "\
# Hello

- [x] Done
- [ ] Todo

| Name | Role |
| --- | --- |
| Ferret | App |

```rust
fn main() {}
```
";
        let resp = parse_markdown(md, true);
        assert!(
            matches!(&resp.blocks[0], PreviewBlock::Heading { level: 1, text } if text == "Hello")
        );
        assert!(matches!(
            &resp.blocks[1],
            PreviewBlock::Item {
                checked: Some(true),
                ..
            }
        ));
        assert!(matches!(
            &resp.blocks[2],
            PreviewBlock::Item {
                checked: Some(false),
                ..
            }
        ));
        assert!(
            matches!(&resp.blocks[3], PreviewBlock::Table { headers, rows, .. } if headers == &["Name", "Role"] && rows.len() == 1)
        );
        assert!(
            matches!(&resp.blocks[4], PreviewBlock::Code { language: Some(l), .. } if l == "rust")
        );
    }

    #[test]
    fn links_autolinks_and_highlights() {
        let resp = parse_markdown(
            "See [Ferret](https://example.com) and https://docs.rs/ and ==important== with **bold**.",
            true,
        );
        let PreviewBlock::Paragraph { spans } = &resp.blocks[0] else {
            panic!("expected paragraph");
        };
        assert!(
            spans
                .iter()
                .any(|s| s.text == "Ferret" && s.url.as_deref() == Some("https://example.com"))
        );
        assert!(
            spans
                .iter()
                .any(|s| s.text == "https://docs.rs/"
                    && s.url.as_deref() == Some("https://docs.rs/"))
        );
        assert!(spans.iter().any(|s| s.text == "important" && s.highlight));
        assert!(spans.iter().any(|s| s.text == "bold" && s.bold));
    }

    #[test]
    fn formulas_are_read_in_a_line_and_drawn_alone() {
        let md = "It is $E = mc^2$, for $5 or 6 dollars.\n\n$$\\frac{a}{b}$$\n\n| a |\n|---|\n| $x_1$ |\n";
        let mut resp = parse_markdown(md, true);
        let PreviewBlock::Paragraph { spans } = &resp.blocks[0] else {
            panic!("{:?}", resp.blocks);
        };
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, "It is E = mc², for $5 or 6 dollars.");
        drawn::draw(&mut resp, true, "en");
        assert!(
            matches!(&resp.blocks[1], PreviewBlock::Picture { frame: 0, text } if text == "\\frac{a}{b}")
        );
        assert!(matches!(&resp.blocks[2], PreviewBlock::Table { rows, .. } if rows[0][0] == "x₁"));
        let picture = image::open(&resp.frames[0].path).unwrap().to_rgba8();
        std::fs::remove_file(&resp.frames[0].path).unwrap();
        assert!(
            picture.pixels().any(|p| p[3] > 200 && p[0] > 200),
            "light letters"
        );
        assert_eq!(picture.get_pixel(0, 0)[3], 0, "on the color of the window");
    }

    #[test]
    fn diagrams_are_drawn_and_a_wrong_one_is_left_as_it_is_written() {
        let md = "```mermaid\nflowchart TD\n  A --> B\n```\n\n```mermaid\nflowchart TD\n  A[kiwi\n```\n\n$$\\nothing$$\n";
        let mut resp = parse_markdown(md, false);
        drawn::draw(&mut resp, false, "en");
        assert!(
            matches!(&resp.blocks[0], PreviewBlock::Picture { .. }),
            "{:?}",
            resp.blocks
        );
        assert!(matches!(&resp.blocks[1], PreviewBlock::Code { .. }));
        assert!(matches!(&resp.blocks[2], PreviewBlock::Code { .. }));
        assert_eq!(resp.frames.len(), 1);
        std::fs::remove_file(&resp.frames[0].path).unwrap();
    }

    #[test]
    fn nested_items_keep_their_text() {
        let resp = parse_markdown("1. a\n   - b\n     ```sh\n     x\n     ```\n2. c\n", true);
        let shown: Vec<_> = resp
            .blocks
            .iter()
            .map(|b| match b {
                PreviewBlock::Item {
                    index,
                    spans,
                    depth,
                    ..
                } => (spans[0].text.as_str(), *index, *depth),
                PreviewBlock::Code { .. } => ("code", None, 0),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("a", Some(1), 0),
                ("b", None, 1),
                ("code", None, 0),
                ("c", Some(2), 0)
            ]
        );
    }
}
