//! The same data with other spaces. Each number and text stays letter by letter as it was:
//! reading it and writing it again would round the long numbers and lose repeated names.
use roxmltree::{Document, Node, ParsingOptions};

const INDENT: &str = "  ";
/// Elements inside others that are put in order. Those further in stay as they are.
const MAX_DEPTH: usize = 200;

/// `text` has to be good JSON.
pub fn json(text: &str, indent: bool) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut depth = 0usize;
    let line = |out: &mut String, depth: usize| {
        if indent {
            out.push('\n');
            (0..depth).for_each(|_| out.push_str(INDENT));
        }
    };
    let mut rest = text.trim_start();
    while let Some(c) = rest.chars().next() {
        let mut len = c.len_utf8();
        match c {
            '{' | '[' => {
                out.push(c);
                let next = rest[1..].trim_start();
                if next.starts_with(['}', ']']) {
                    out.push_str(&next[..1]);
                    len = rest.len() - next.len() + 1;
                } else {
                    depth += 1;
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                line(&mut out, depth);
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(if indent { ": " } else { ":" }),
            '"' => {
                len = text_end(rest);
                out.push_str(&rest[..len]);
            }
            _ => out.push(c),
        }
        rest = rest[len..].trim_start();
    }
    if indent {
        out.push('\n');
    }
    out
}

/// How long the text at the start of `s` is, with its quotes.
fn text_end(s: &str) -> usize {
    let mut escaped = false;
    for (i, b) in s.bytes().enumerate().skip(1) {
        match b {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return i + 1,
            _ => {}
        }
    }
    s.len()
}

pub fn xml(text: &str, indent: bool) -> Result<String, String> {
    // What they stand for could be whole elements.
    if text.contains("<!ENTITY") {
        return Err("This file has entities of its own, and cannot be put in order".into());
    }
    let options = ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = Document::parse_with_options(text, options).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let line = if indent { "\n" } else { "" };
    let mut out = String::with_capacity(text.len() * 2);
    let before = text[..root.range().start].trim();
    if !before.is_empty() {
        out.push_str(before);
        out.push_str(line);
    }
    element(text, root, 0, indent, &mut out);
    let after = text[root.range().end..].trim();
    if !after.is_empty() {
        out.push_str(line);
        out.push_str(after);
    }
    out.push_str(line);
    Ok(out)
}

fn element(text: &str, node: Node, depth: usize, indent: bool, out: &mut String) {
    let source = |n: Node| &text[n.range()];
    let (first, last) = (node.first_child(), node.last_child());
    // Spaces next to words are part of what it says.
    let only_elements = node
        .children()
        .all(|c| !c.is_text() || source(c).trim_matches([' ', '\t', '\r', '\n']).is_empty());
    let keeps = node
        .attribute(("http://www.w3.org/XML/1998/namespace", "space"))
        .is_some_and(|v| v == "preserve");
    let (Some(first), Some(last), true) = (
        first,
        last,
        only_elements && !keeps && depth < MAX_DEPTH && node.children().any(|c| !c.is_text()),
    ) else {
        out.push_str(source(node));
        return;
    };
    let line = |out: &mut String, depth: usize| {
        if indent {
            out.push('\n');
            (0..depth).for_each(|_| out.push_str(INDENT));
        }
    };
    out.push_str(&text[node.range().start..first.range().start]);
    for child in node.children().filter(|c| !c.is_text()) {
        line(out, depth + 1);
        if child.is_element() {
            element(text, child, depth + 1, indent, out);
        } else {
            out.push_str(source(child));
        }
    }
    line(out, depth);
    out.push_str(&text[last.range().end..node.range().end]);
}
