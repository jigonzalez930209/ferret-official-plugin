//! Markdown as a document, with the pictures that are next to it.
use std::path::{Component, Path};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use wordcraft_doc::Document;
use wordcraft_geom::Region;

/// More text than any note has.
const MOST: u64 = 16 * 1024 * 1024;
/// Of all the pictures together.
const PICTURES: u64 = 128 * 1024 * 1024;

pub fn is_it(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    ["md", "markdown"]
        .iter()
        .any(|e| ext.eq_ignore_ascii_case(e))
}

pub fn open(path: &Path, lang: &str) -> Result<Document, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MOST {
        return Err("The text is too large".into());
    }
    let raw = std::fs::read(path).map_err(|e| e.to_string())?;
    let page = as_page(&String::from_utf8_lossy(&raw));
    let page = with_pictures(&page, path.parent().unwrap_or(Path::new("")));
    // On the paper that is used here: A4 almost everywhere.
    let region =
        Region::from_locale_vars(|name| std::env::var(name).ok(), || Some(lang.to_owned()));
    wordcraft_engine::io::open_bytes_in("note.html", page.as_bytes(), None, &region)
        .map(|(doc, _)| doc)
}

fn as_page(text: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    // What is before the text is for other programs.
    let mut about = false;
    let mut code: Option<String> = None;
    let events = Parser::new_ext(text, options).filter_map(|event| match event {
        Event::Start(Tag::MetadataBlock(_)) => {
            about = true;
            None
        }
        Event::End(TagEnd::MetadataBlock(_)) => {
            about = false;
            None
        }
        _ if about => None,
        Event::Start(Tag::CodeBlock(_)) => {
            code = Some(String::new());
            None
        }
        Event::End(TagEnd::CodeBlock) => Some(Event::Html(code_block(&code.take()?).into())),
        Event::Text(text) if code.is_some() => {
            code.as_mut()?.push_str(&text);
            None
        }
        Event::TaskListMarker(done) => Some(Event::Text(if done { "☑ " } else { "☐ " }.into())),
        other => Some(other),
    });
    let mut body = String::new();
    html::push_html(&mut body, events);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><style>{STYLE}</style></head><body>{body}</body></html>"
    )
}

/// All its lines in one paragraph, so that they are together.
fn code_block(code: &str) -> String {
    let mut lines = String::new();
    for (i, line) in code.trim_end().lines().enumerate() {
        if i > 0 {
            lines.push_str("<br>");
        }
        for c in line.chars() {
            match c {
                '&' => lines.push_str("&amp;"),
                '<' => lines.push_str("&lt;"),
                '>' => lines.push_str("&gt;"),
                ' ' => lines.push('\u{a0}'),
                '\t' => lines.push_str("\u{a0}\u{a0}\u{a0}\u{a0}"),
                c => lines.push(c),
            }
        }
    }
    format!("<p class=\"code\"><code>{lines}</code></p>")
}

const STYLE: &str = "body{font-family:Arial,sans-serif;font-size:11pt}\
a{color:#0b5cad;text-decoration:underline}\
code{font-family:'Courier New',monospace;font-size:10pt}\
.code{background:#f3f4f6;margin-top:6pt;margin-bottom:12pt}\
blockquote{color:#57606a;text-align:left}\
table{margin-top:6pt;margin-bottom:10pt}\
th{background:#eef1f5;border:1px solid #c9d0d8;padding:3pt 6pt}\
td{border:1px solid #c9d0d8;padding:3pt 6pt}";

/// The pictures of the folder inside the page. Those of the web stay as their text: a
/// document is not a reason to go out to the network.
fn with_pictures(page: &str, folder: &Path) -> String {
    let mut out = String::with_capacity(page.len());
    let mut left = PICTURES;
    let mut rest = page;
    while let Some(at) = rest.find("<img") {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        let end = tag.find('>').map_or(tag.len(), |e| e + 1);
        let (tag, after) = tag.split_at(end);
        rest = after;
        let source = tag.find("src=\"").and_then(|s| {
            let from = s + 5;
            let to = from + tag.get(from..)?.find('"')?;
            Some((from, to))
        });
        let picture = source.and_then(|(from, to)| {
            let bytes = picture(&tag[from..to], folder, &mut left)?;
            Some(format!(
                "{}data:image/png;base64,{}{}",
                &tag[..from],
                STANDARD.encode(bytes),
                &tag[to..]
            ))
        });
        out.push_str(picture.as_deref().unwrap_or(tag));
    }
    out.push_str(rest);
    out
}

fn picture(source: &str, folder: &Path, left: &mut u64) -> Option<Vec<u8>> {
    let source = source.replace("&amp;", "&");
    let name = percent(source.split(['#', '?']).next()?)?;
    let name = Path::new(&name);
    // Only by a path from here.
    let near = |c: Component<'_>| {
        matches!(
            c,
            Component::Normal(_) | Component::CurDir | Component::ParentDir
        )
    };
    if source.contains(':') || !name.components().all(near) {
        return None;
    }
    let path = folder.join(name);
    let about = std::fs::metadata(&path).ok()?;
    if !about.is_file() || about.len() > *left {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    image::guess_format(&bytes).ok()?;
    *left = left.saturating_sub(bytes.len() as u64);
    Some(bytes)
}

/// `%20` as a space.
fn percent(name: &str) -> Option<String> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        out.push((digit(bytes.next())? * 16 + digit(bytes.next())?) as u8);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_with_its_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let blue = image::RgbaImage::from_pixel(3000, 200, image::Rgba([0, 0, 255, 255]));
        blue.save(dir.path().join("a pic.png")).unwrap();
        std::fs::write(dir.path().join("secret.txt"), "hidden").unwrap();
        let text = "---\ntitle: No\n---\n# Año\n\n![blue](a%20pic.png)\n\n<img src=\"./a pic.png\" width=\"20\">\n\n\
            ![web](https://example.com/a.png) ![other](secret.txt)\n\n- [x] done\n- [ ] later\n\n```\nif a < b {\n    c\n```\n";
        let path = dir.path().join("note.md");
        std::fs::write(&path, text).unwrap();
        let page = with_pictures(&as_page(text), dir.path());
        assert_eq!(page.matches("data:image").count(), 2);
        assert!(page.contains("https://example.com/a.png") && page.contains("src=\"secret.txt\""));
        let doc = open(&path, "es").unwrap();
        assert_eq!(doc.media.len(), 1, "the same picture is there once");
        let plain: String = doc
            .para_paths(wordcraft_doc::StoryRef::Body)
            .into_iter()
            .filter_map(|p| Some(doc.para(wordcraft_doc::StoryRef::Body, &p)?.plain_text()))
            .collect();
        assert!(plain.contains("Año") && plain.contains("☑ done") && plain.contains("☐ later"));
        assert!(!plain.contains("title"));
        assert!(plain.contains("if\u{a0}a\u{a0}<\u{a0}b"), "{plain}");
    }
}
