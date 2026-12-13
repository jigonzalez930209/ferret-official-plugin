#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, StyledSpan, run_preview_plugin};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::SyntaxSet;
use syntect::util::LinesWithEndings;

const MAX_BYTES: usize = 512 * 1024;
const MAX_BLOCKS: usize = 400;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, dark: bool) -> Result<Response, String> {
    let raw = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let slice = if raw.len() > MAX_BYTES {
        &raw[..MAX_BYTES]
    } else {
        &raw
    };
    let text = String::from_utf8_lossy(slice);
    Ok(parse_markdown(&text, dark))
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

fn highlight_code(code: &str, lang: Option<&str>, dark: bool) -> PreviewBlock {
    let ps = SyntaxSet::load_defaults_newlines();
    let ts = ThemeSet::load_defaults();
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
            let spans = match hl.highlight_line(line, &ps) {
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
        | Options::ENABLE_FOOTNOTES;
    let parser = Parser::new_ext(input, opts);

    let mut blocks: Vec<PreviewBlock> = Vec::new();
    let mut bold = false;
    let mut italic = false;
    let mut in_heading: Option<u8> = None;
    let mut heading_text = String::new();
    let mut in_quote = false;
    let mut quote_text = String::new();
    let mut in_code: Option<(Option<String>, String)> = None;
    let mut para_spans: Vec<StyledSpan> = Vec::new();
    let mut in_para = false;

    let mut list_stack: Vec<(bool, u32)> = Vec::new();
    let mut in_item = false;
    let mut item_checked: Option<bool> = None;
    let mut item_spans: Vec<StyledSpan> = Vec::new();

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
                if !in_item && !in_quote {
                    in_para = true;
                    para_spans.clear();
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if in_para {
                    in_para = false;
                    let spans = std::mem::take(&mut para_spans);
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
                let ordered = start.is_some();
                let first = start.unwrap_or(1) as u32;
                list_stack.push((ordered, first));
            }
            Event::End(TagEnd::List(_)) => {
                list_stack.pop();
            }
            Event::Start(Tag::Item) => {
                in_item = true;
                item_checked = None;
                item_spans.clear();
            }
            Event::End(TagEnd::Item) => {
                in_item = false;
                let spans = std::mem::take(&mut item_spans);
                let (ordered, idx) = match list_stack.last_mut() {
                    Some((ordered, next)) => {
                        let current = *next;
                        *next += 1;
                        (*ordered, Some(current))
                    }
                    None => (false, None),
                };
                blocks.push(PreviewBlock::Item {
                    ordered,
                    index: if ordered { idx } else { None },
                    checked: item_checked.take(),
                    spans,
                });
            }
            Event::TaskListMarker(checked) => {
                item_checked = Some(checked);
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
            Event::Rule => blocks.push(PreviewBlock::Rule),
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
                    };
                    if in_item {
                        item_spans.push(span);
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
                    };
                    if in_item {
                        item_spans.push(span);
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
                } else if in_item {
                    item_spans.push(StyledSpan::plain(" "));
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
}
