//! HTML as readable blocks: headings, paragraphs, list items and code. Scripts,
//! styles and comments are dropped. Shared by the HTML and EPUB plugins.
use crate::{PreviewBlock, StyledSpan};

/// Decodes the common named entities and numeric references.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let decoded = after
            .find(';')
            .filter(|&i| i <= 10)
            .and_then(|semi| Some((entity(&after[1..semi])?, semi)));
        match decoded {
            Some((c, semi)) => {
                out.push(c);
                rest = &after[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => num.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "euro" => '€',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "iexcl" => '¡',
        "iquest" => '¿',
        "deg" => '°',
        "times" => '×',
        "aacute" => 'á',
        "eacute" => 'é',
        "iacute" => 'í',
        "oacute" => 'ó',
        "uacute" => 'ú',
        "ntilde" => 'ñ',
        "uuml" => 'ü',
        "ccedil" => 'ç',
        "Aacute" => 'Á',
        "Eacute" => 'É',
        "Iacute" => 'Í',
        "Oacute" => 'Ó',
        "Uacute" => 'Ú',
        "Ntilde" => 'Ñ',
        _ => return None,
    })
}

/// End of the tag starting at `s[0] == '<'`: the first `>` outside quotes.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    let mut after_eq = false;
    for (i, b) in s.bytes().enumerate().skip(1) {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') if after_eq => quote = Some(b),
            (None, b'>') => return Some(i),
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            after_eq = b == b'=';
        }
    }
    // An unclosed quote: settle for the first `>`.
    s.find('>')
}

/// Position just after `</name ...>`, ignoring case.
fn skip_raw(s: &str, name: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut from = 0;
    while let Some(p) = s[from..].find("</") {
        let start = from + p + 2;
        let end = start + name.len();
        if bytes
            .get(start..end)
            .is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes()))
            && !bytes.get(end).is_some_and(u8::is_ascii_alphanumeric)
        {
            return Some(s[end..].find('>').map_or(s.len(), |gt| end + gt + 1));
        }
        from = start;
    }
    None
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Heading(u8),
    Item {
        ordered: bool,
        index: u32,
        depth: u8,
    },
}

#[derive(Default)]
struct Builder {
    blocks: Vec<PreviewBlock>,
    buf: String,
}

impl Builder {
    fn flush(&mut self, kind: Kind, pre: bool) {
        let text = if pre {
            self.buf.trim_matches('\n').to_owned()
        } else {
            self.buf.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        self.buf.clear();
        if text.trim().is_empty() {
            return;
        }
        self.blocks.push(if pre {
            PreviewBlock::code(None, text.lines())
        } else {
            match kind {
                Kind::Text => PreviewBlock::text(text),
                Kind::Heading(level) => PreviewBlock::heading(level, text),
                Kind::Item {
                    ordered,
                    index,
                    depth,
                } => PreviewBlock::Item {
                    ordered,
                    index: ordered.then_some(index),
                    checked: None,
                    spans: vec![StyledSpan::plain(text)],
                    depth,
                },
            }
        });
    }
}

/// Converts `html` into at most `max_blocks` blocks. The flag says whether any were cut.
pub fn to_blocks(html: &str, max_blocks: usize) -> (Vec<PreviewBlock>, bool) {
    let mut b = Builder::default();
    let mut kind = Kind::Text;
    let mut pre = false;
    let mut lists: Vec<(bool, u32)> = Vec::new();
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        b.buf.push_str(&decode_entities(&rest[..lt]));
        rest = &rest[lt..];
        if b.blocks.len() > max_blocks {
            break;
        }
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        // `a < b` is text, not a tag.
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
        {
            b.buf.push('<');
            rest = &rest[1..];
            continue;
        }
        let Some(gt) = tag_end(rest) else {
            rest = "";
            break;
        };
        let tag = rest[1..gt].to_ascii_lowercase();
        let self_closing = tag.ends_with('/');
        rest = &rest[gt + 1..];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        match name {
            "script" | "style" | "noscript" | "template" | "title" | "svg"
                if !closing && !self_closing =>
            {
                rest = skip_raw(rest, name).map_or("", |end| &rest[end..]);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                b.flush(kind, pre);
                kind = if closing {
                    Kind::Text
                } else {
                    Kind::Heading(name.as_bytes()[1] - b'0')
                };
            }
            "ul" | "ol" => {
                b.flush(kind, pre);
                kind = Kind::Text;
                if closing {
                    lists.pop();
                } else {
                    lists.push((name == "ol", 0));
                }
            }
            "li" => {
                b.flush(kind, pre);
                kind = Kind::Text;
                if !closing {
                    let depth = lists.len().saturating_sub(1).min(8) as u8;
                    let (ordered, index) = match lists.last_mut() {
                        Some((ordered, n)) => {
                            *n += 1;
                            (*ordered, *n)
                        }
                        None => (false, 1),
                    };
                    kind = Kind::Item {
                        ordered,
                        index,
                        depth,
                    };
                }
            }
            "pre" => {
                b.flush(kind, pre);
                pre = !closing;
            }
            "br" => b.buf.push('\n'),
            "p" | "div" | "tr" | "section" | "article" | "blockquote" | "table" | "header"
            | "footer" | "nav" | "main" | "aside" | "dt" | "dd" | "figure" | "figcaption"
            | "body" | "head" => {
                // `<li><p>text</p></li>` keeps its bullet.
                b.flush(kind, pre);
            }
            "hr" => {
                b.flush(kind, pre);
                b.blocks.push(PreviewBlock::Rule);
            }
            "td" | "th" if closing => b.buf.push_str("  "),
            _ => {}
        }
    }
    b.buf.push_str(&decode_entities(rest));
    b.flush(kind, pre);
    let cut = b.blocks.len() > max_blocks;
    b.blocks.truncate(max_blocks);
    (b.blocks, cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(text: &str, ordered: bool, index: Option<u32>, depth: u8) -> PreviewBlock {
        PreviewBlock::Item {
            ordered,
            index,
            checked: None,
            spans: vec![StyledSpan::plain(text)],
            depth,
        }
    }

    #[test]
    fn entities() {
        assert_eq!(
            decode_entities("a &lt;b&gt; &#233; &#x41; &bogus; & &ntilde; &#; ñ&é"),
            "a <b> é A &bogus; & ñ &#; ñ&é"
        );
    }

    #[test]
    fn html_to_blocks() {
        let html = "<html><head><title>x</title><style>p{}</style></head><body><h1>Title</h1><p>Some <b>bold</b>\n text.</p><ul><li>one</li><li>two</li></ul><script>alert(1)</script><pre>code\n  here</pre></body></html>";
        assert_eq!(
            to_blocks(html, 100).0,
            vec![
                PreviewBlock::heading(1, "Title"),
                PreviewBlock::text("Some bold text."),
                item("one", false, None, 0),
                item("two", false, None, 0),
                PreviewBlock::code(None, ["code", "  here"]),
            ]
        );
    }

    #[test]
    fn tricky_markup() {
        // A `<` inside a script must not hide its closing tag, `>` may appear in
        // comments and attributes, and nested lists keep every item.
        let html = "<script>if (a<b) x()</script><!-- a > b <p>no</p> --><p title=\"1 > 0\">1 < 2</p>\
                    <ol><li>a<ul><li>b</li></ul></li><li>c</li></ol><p>it's > fine</p>";
        assert_eq!(
            to_blocks(html, 100).0,
            vec![
                PreviewBlock::text("1 < 2"),
                item("a", true, Some(1), 0),
                item("b", false, None, 1),
                item("c", true, Some(2), 0),
                PreviewBlock::text("it's > fine"),
            ]
        );
        let (blocks, cut) = to_blocks("<p>a</p><p>b</p><p>c</p>", 2);
        assert!(cut && blocks.len() == 2);
    }
}
