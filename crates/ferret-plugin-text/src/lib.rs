//! The text of a file, line by line: documents, sheets, PDFs and plain text.
use std::io::{Cursor, Read as _};
use std::path::Path;

use calamine::{Data, Reader as _};
use ferret_plugin_sdk::read_limited;
use quick_xml::events::Event;

const MAX_PART: u64 = 64 << 20;

pub enum Content {
    /// Paragraphs, that go on several lines.
    Prose(String),
    Lines(String),
    Binary,
}

pub fn read(path: &Path, bytes: &[u8]) -> Result<Content, String> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    Ok(match ext.as_str() {
        "pdf" => Content::Prose(pdf(bytes)?),
        "docx" | "docm" | "dotx" => Content::Prose(parts(bytes, |n| n == "word/document.xml")?),
        "odt" | "odp" | "ott" => Content::Prose(parts(bytes, |n| n == "content.xml")?),
        "pptx" | "pptm" => Content::Prose(parts(bytes, |n| {
            n.strip_prefix("ppt/slides/slide")
                .is_some_and(|n| n.ends_with(".xml"))
        })?),
        "xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => Content::Lines(sheets(bytes)?),
        _ => decode(bytes).map_or(Content::Binary, Content::Lines),
    })
}

/// Plain text, in any of the usual encodings.
fn decode(bytes: &[u8]) -> Option<String> {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return Some(encoding.decode(bytes).0.into_owned());
    }
    if bytes.iter().take(1 << 16).any(|b| *b == 0) {
        return None;
    }
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    };
    // A program or a picture without zeros at its beginning.
    let odd = text
        .chars()
        .filter(|c| c.is_control() && !c.is_whitespace())
        .count();
    (odd * 50 <= text.len()).then_some(text)
}

fn pdf(bytes: &[u8]) -> Result<String, String> {
    let doc = lopdf::Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() {
        return Err("password".into());
    }
    let mut out = String::new();
    for page in doc.get_pages().keys() {
        out += &doc.extract_text(&[*page]).unwrap_or_default();
        out.push('\n');
    }
    Ok(out)
}

/// The paragraphs of the parts of a Word, PowerPoint or LibreOffice file.
fn parts(bytes: &[u8], wanted: impl Fn(&str) -> bool) -> Result<String, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| wanted(n))
        .map(std::borrow::Cow::into_owned)
        .collect();
    // `slide10` goes after `slide9`.
    names.sort_by_key(|n| (n.len(), n.clone()));
    if names.is_empty() {
        return Err("no text".into());
    }
    let mut out = String::new();
    for name in names {
        let file = zip.by_name(&name).map_err(|e| e.to_string())?;
        let xml = read_limited(file.take(MAX_PART + 1), MAX_PART, &name)?;
        paragraphs(&xml, &mut out)?;
    }
    Ok(out)
}

fn paragraphs(xml: &[u8], out: &mut String) -> Result<(), String> {
    let mut reader = quick_xml::Reader::from_reader(xml);
    // Word has its text only in `t`; LibreOffice, in anything inside a paragraph.
    let (mut inside, mut text, mut skip) = (0u32, 0u32, 0u32);
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        match &event {
            Event::Start(e) => match e.name().as_ref() {
                b"text:p" | b"text:h" => inside += 1,
                b"w:t" | b"a:t" => text += 1,
                b"office:annotation" => skip += 1,
                _ => {}
            },
            Event::End(e) => match e.name().as_ref() {
                b"text:p" | b"text:h" => {
                    inside = inside.saturating_sub(1);
                    out.push('\n');
                }
                b"w:p" | b"a:p" => out.push('\n'),
                b"w:t" | b"a:t" => text = text.saturating_sub(1),
                b"office:annotation" => skip = skip.saturating_sub(1),
                _ => {}
            },
            Event::Empty(e) => match e.name().as_ref() {
                b"w:tab" | b"text:tab" => out.push('\t'),
                b"w:br" | b"a:br" | b"text:line-break" | b"text:s" => out.push(' '),
                _ => {}
            },
            Event::Text(t) if (inside > 0 || text > 0) && skip == 0 => {
                out.push_str(&t.decode().map_err(|e| e.to_string())?);
            }
            Event::GeneralRef(r) if (inside > 0 || text > 0) && skip == 0 => {
                let name = r.decode().map_err(|e| e.to_string())?;
                let number = r.resolve_char_ref().ok().flatten();
                let known = quick_xml::escape::resolve_predefined_entity(&name);
                match (number, known) {
                    (Some(c), _) => out.push(c),
                    (_, Some(s)) => out.push_str(s),
                    _ => {}
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

/// Each row with something, with its sheet and its number.
fn sheets(bytes: &[u8]) -> Result<String, String> {
    let mut book =
        calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut out = String::new();
    for name in book.sheet_names() {
        let range = book.worksheet_range(&name).map_err(|e| e.to_string())?;
        let first = range.start().map_or(0, |s| s.0);
        for (row, n) in range.rows().zip(first + 1..) {
            let cells: Vec<_> = row
                .iter()
                .map(|c| match c {
                    Data::Empty => String::new(),
                    other => other.to_string().replace(['\n', '\r'], " "),
                })
                .collect();
            let cells = cells.join(" | ");
            let cells = cells.trim_end_matches([' ', '|']);
            if !cells.is_empty() {
                out += &format!("{name} {n}: {cells}\n");
            }
        }
    }
    Ok(out)
}
