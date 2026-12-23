//! Models answer in Markdown, more or less.
use ferret_plugin_sdk::{PreviewBlock, StyledSpan};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

pub fn blocks(text: &str) -> Vec<PreviewBlock> {
    let mut out = Vec::new();
    let mut spans: Vec<StyledSpan> = Vec::new();
    let (mut bold, mut italic) = (0, 0);
    // Of each open list, the number that comes next, if it has them.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut item: Option<(Option<u32>, u8)> = None;
    let mut table: Option<Vec<Vec<String>>> = None;
    for event in Parser::new_ext(&plain(text), Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::List(first)) => {
                close(&mut spans, &mut item, &mut out);
                lists.push(first);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                let depth = u8::try_from(lists.len().saturating_sub(1)).unwrap_or(8);
                let number = lists.last_mut().and_then(Option::as_mut).map(|n| {
                    *n += 1;
                    u32::try_from(*n - 1).unwrap_or(1)
                });
                item = Some((number, depth));
            }
            Event::End(TagEnd::Item | TagEnd::Paragraph) => close(&mut spans, &mut item, &mut out),
            Event::End(TagEnd::Heading(level)) => {
                let text: String = spans.drain(..).map(|s| s.text).collect();
                // Under the name of the file.
                out.push(PreviewBlock::heading((level as u8).max(3), text));
            }
            Event::Start(Tag::Table(_)) => table = Some(Vec::new()),
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                if let Some(rows) = &mut table {
                    rows.push(Vec::new());
                }
            }
            Event::End(TagEnd::TableCell) => {
                let cell = spans.drain(..).map(|s| s.text).collect();
                if let Some(row) = table.as_mut().and_then(|t| t.last_mut()) {
                    row.push(cell);
                }
            }
            Event::End(TagEnd::Table) => {
                let mut rows = table.take().unwrap_or_default().into_iter();
                out.push(PreviewBlock::Table {
                    title: None,
                    headers: rows.next().unwrap_or_default(),
                    rows: rows.collect(),
                });
            }
            Event::Text(t) | Event::Code(t) | Event::Html(t) | Event::InlineHtml(t) => {
                spans.push(StyledSpan {
                    text: t.into_string(),
                    bold: bold > 0,
                    italic: italic > 0,
                    ..Default::default()
                });
            }
            Event::SoftBreak | Event::HardBreak => spans.push(StyledSpan::plain(" ")),
            Event::Rule => out.push(PreviewBlock::Rule),
            Event::End(TagEnd::CodeBlock) => close(&mut spans, &mut item, &mut out),
            _ => {}
        }
    }
    close(&mut spans, &mut item, &mut out);
    out
}

fn close(
    spans: &mut Vec<StyledSpan>,
    item: &mut Option<(Option<u32>, u8)>,
    out: &mut Vec<PreviewBlock>,
) {
    if spans.is_empty() {
        return;
    }
    let spans = std::mem::take(spans);
    out.push(match item.take() {
        Some((index, depth)) => PreviewBlock::Item {
            ordered: index.is_some(),
            index,
            checked: None,
            spans,
            depth,
        },
        None => PreviewBlock::Paragraph { spans },
    });
}

/// Without emoji, which the letters of Ferret do not have.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{fe0f}'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_models_write() {
        let shown = blocks(
            "# Resumen\nEs un **contrato** \u{1f600}.\n\n- uno\n  - dos\n- tres\n\n1. a\n2. b\n\n| x | y |\n|---|---|\n| 1 | 2 |",
        );
        let kinds: Vec<_> = shown
            .iter()
            .map(|b| match b {
                PreviewBlock::Heading { level, text } => format!("h{level} {text}"),
                PreviewBlock::Paragraph { spans } => {
                    format!(
                        "p {}",
                        spans.iter().map(|s| s.text.as_str()).collect::<String>()
                    )
                }
                PreviewBlock::Item {
                    index,
                    depth,
                    spans,
                    ..
                } => {
                    format!("{index:?} {depth} {}", spans[0].text)
                }
                PreviewBlock::Table { headers, rows, .. } => format!("{headers:?} {rows:?}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                "h3 Resumen",
                "p Es un contrato .",
                "None 0 uno",
                "None 1 dos",
                "None 0 tres",
                "Some(1) 0 a",
                "Some(2) 0 b",
                r#"["x", "y"] [["1", "2"]]"#,
            ]
        );
    }
}
