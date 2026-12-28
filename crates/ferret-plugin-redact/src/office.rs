//! Documents, sheets and slides: a ZIP with XML.
use std::io::{Cursor, Read, Write};
use std::ops::Range;

use ferret_plugin_sdk::{read_limited, tr};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::find::Finder;
use crate::{Report, photo};

const MAX_PART: u64 = 256 * 1024 * 1024;
const MAX_ALL: u64 = 1024 * 1024 * 1024;

pub fn clean(
    bytes: &[u8],
    finder: &Finder,
    report: &mut Report,
    lang: &str,
) -> Result<Vec<u8>, String> {
    let bad = |e: &dyn std::fmt::Display| {
        format!("{}: {e}", tr(lang, "It cannot be read", "No se puede leer"))
    };
    let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| bad(&e))?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    let mut total = 0;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| bad(&e))?;
        let name = file.name().map_err(|e| bad(&e))?.into_owned();
        if file.encrypted() {
            return Err(tr(
                lang,
                "It is protected with a password",
                "Está protegido con contraseña",
            )
            .into());
        }
        if file.is_dir() {
            continue;
        }
        let stored = file.compression() == CompressionMethod::Stored;
        let body = read_limited(Read::by_ref(&mut file), MAX_PART, "A part")?;
        total += body.len() as u64;
        if total > MAX_ALL {
            return Err(bad(&tr(lang, "it is too large", "es demasiado grande")));
        }
        let Some(body) = part(&name, body, finder, report, lang) else {
            continue;
        };
        let how = if stored {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        // Without the hour in which each part was saved.
        let options = SimpleFileOptions::default().compression_method(how);
        out.start_file(&name, options).map_err(|e| bad(&e))?;
        out.write_all(&body).map_err(|e| bad(&e))?;
    }
    Ok(out.finish().map_err(|e| bad(&e))?.into_inner())
}

/// None for a part that is left out.
fn part(
    name: &str,
    body: Vec<u8>,
    finder: &Finder,
    report: &mut Report,
    lang: &str,
) -> Option<Vec<u8>> {
    let low = name.to_lowercase();
    // A small picture of the first page, with everything in it.
    if low.starts_with("docprops/thumbnail") || low.starts_with("thumbnails/") {
        return None;
    }
    if low.contains("embeddings/") || low.ends_with("vbaproject.bin") || low.starts_with("object ")
    {
        report.skipped(name);
        return Some(body);
    }
    if !(low.ends_with(".xml") || low.ends_with(".rels") || low.ends_with(".vml")) {
        return Some(photo::clean(&body, report, lang).unwrap_or(body));
    }
    let Ok(mut xml) = String::from_utf8(body) else {
        report.skipped(name);
        return None;
    };
    if low == "_rels/.rels" || low == "meta-inf/manifest.xml" {
        xml = without(&xml, |tag| tag.to_lowercase().contains("thumbnail"));
    }
    if matches!(
        low.as_str(),
        "docprops/core.xml" | "docprops/app.xml" | "docprops/custom.xml" | "meta.xml"
    ) {
        return Some(about(&xml, report, lang).into_bytes());
    }
    Some(texts(&xml, &low, finder, report).into_bytes())
}

/// Takes away the tags without anything inside that are like these.
fn without(xml: &str, is: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(xml.len());
    for piece in xml.split_inclusive('>') {
        match piece.rfind('<') {
            Some(at) if piece.ends_with("/>") && is(&piece[at..]) => out.push_str(&piece[..at]),
            _ => out.push_str(piece),
        }
    }
    out
}

/// The name of a tag, without where it comes from.
fn local(tag: &str) -> &str {
    let name = tag.trim_start_matches(['<', '/']);
    let end = name
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .unwrap_or(name.len());
    let name = &name[..end];
    name.rsplit_once(':').map_or(name, |(_, n)| n)
}

/// Who made it and when: the tags stay, empty, so that it opens as before.
fn about(xml: &str, report: &mut Report, lang: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut last = "";
    for (tag, text) in pieces(xml) {
        if tag {
            last = if text.starts_with("</") {
                ""
            } else {
                local(text)
            };
            out.push_str(text);
            continue;
        }
        if text.trim().is_empty() {
            out.push_str(text);
            continue;
        }
        let name = match last {
            "creator" | "initial-creator" => tr(lang, "Author", "Autor"),
            "lastModifiedBy" => tr(lang, "Last changed by", "Último cambio de"),
            "Company" => tr(lang, "Company", "Empresa"),
            "Manager" => tr(lang, "Manager", "Responsable"),
            "title" | "subject" | "description" | "keywords" | "keyword" => {
                tr(lang, "Title and notes", "Título y notas")
            }
            "Template" => tr(lang, "Template", "Plantilla"),
            // Dates have to be dates.
            "created" | "modified" | "date" | "creation-date" | "print-date" | "lastPrinted" => {
                out.push_str("2000-01-01T00:00:00Z");
                continue;
            }
            // How many pages and words it has.
            _ if text.trim().parse::<f64>().is_ok() || matches!(text.trim(), "true" | "false") => {
                out.push_str(text);
                continue;
            }
            _ => continue,
        };
        report.hidden(name, &unescape(text).0);
    }
    out
}

/// The tags (true) and the texts between them.
fn pieces(xml: &str) -> impl Iterator<Item = (bool, &str)> {
    let mut rest = xml;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let tag = rest.starts_with('<');
        let end = if tag {
            // A `>` between quotes does not end it.
            let mut quote = None;
            let found = rest.char_indices().find(|(_, c)| match (quote, c) {
                (None, '>') => true,
                (None, '"' | '\'') => {
                    quote = Some(*c);
                    false
                }
                (Some(q), c) if q == *c => {
                    quote = None;
                    false
                }
                _ => false,
            });
            found.map_or(rest.len(), |(i, _)| i + 1)
        } else {
            rest.find('<').unwrap_or(rest.len())
        };
        let (one, after) = rest.split_at(end);
        rest = after;
        Some((tag, one))
    })
}

/// The text, and where each of its bytes was.
fn unescape(raw: &str) -> (String, Vec<Range<usize>>) {
    let (mut out, mut places) = (String::new(), Vec::new());
    let mut at = 0;
    while let Some(c) = raw[at..].chars().next() {
        let mut len = c.len_utf8();
        let mut letter = c;
        if c == '&'
            && let Some(end) = raw[at..].bytes().take(12).position(|b| b == b';')
        {
            let name = &raw[at + 1..at + end];
            let code = name
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => n.parse().ok(),
                });
            let known = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => code.and_then(char::from_u32),
            };
            if let Some(known) = known {
                letter = known;
                len = end + 1;
            }
        }
        out.push(letter);
        places.extend(std::iter::repeat_n(at..at + len, letter.len_utf8()));
        at += len;
    }
    (out, places)
}

/// A paragraph is in many pieces, and a number may be in two of them.
fn texts(xml: &str, part: &str, finder: &Finder, report: &mut Report) -> String {
    struct Piece {
        /// Where it goes in `out`, and in the paragraph.
        at: usize,
        from: usize,
        places: Vec<Range<usize>>,
        number: bool,
        formula: bool,
    }
    fn end(
        out: &mut String,
        text: &mut String,
        pieces: &mut Vec<Piece>,
        finder: &Finder,
        report: &mut Report,
    ) {
        let found = finder.find(text);
        report.found(text, &found);
        // From the last one, so that the places of the others do not change.
        for one in found.iter().rev() {
            for piece in pieces.iter().rev() {
                let (from, len) = (piece.from, piece.places.len());
                let start = one.at.start.max(from);
                let stop = one.at.end.min(from + len);
                if start >= stop {
                    continue;
                }
                let raw = piece.at + piece.places[start - from].start
                    ..piece.at + piece.places[stop - 1 - from].end;
                let own = &text[one.at.clone()];
                let digits = own.bytes().all(|b| b.is_ascii_digit() || b == b'+');
                let new = if start != one.at.start {
                    ""
                } else if piece.formula && digits && own.starts_with('+') {
                    "+0"
                } else if piece.number || piece.formula && digits {
                    "0"
                } else {
                    one.kind.mark()
                };
                out.replace_range(raw, new);
            }
        }
        text.clear();
        pieces.clear();
    }
    let mut out = String::with_capacity(xml.len());
    let (mut text, mut all) = (String::new(), Vec::new());
    let (mut last, mut shared) = ("", false);
    for (tag, piece) in pieces(xml) {
        if !tag {
            // The number of a text that is in another part.
            if last == "v" && shared {
                out.push_str(piece);
                continue;
            }
            // Who wrote a note.
            if matches!(last, "author" | "creator" | "creator-initials") && !piece.trim().is_empty()
            {
                report.person(piece);
                out.push_str("Author");
                continue;
            }
            let (own, places) = unescape(piece);
            all.push(Piece {
                at: out.len(),
                from: text.len(),
                places,
                number: last == "v" && own.trim().parse::<f64>().is_ok(),
                formula: last == "f",
            });
            text.push_str(&own);
            out.push_str(piece);
            continue;
        }
        let name = local(piece);
        // Where one ends, or where there is a space between two.
        if matches!(
            name,
            "p" | "si" | "is" | "h" | "v" | "f" | "c" | "comment" | "table-cell"
        ) {
            end(&mut out, &mut text, &mut all, finder, report);
        } else if matches!(name, "tab" | "br" | "s" | "line-break" | "cr")
            && !piece.starts_with("</")
        {
            text.push(' ');
        }
        if name == "c" {
            shared = piece.contains(" t=\"s\"");
        }
        last = if piece.starts_with("</") { "" } else { name };
        // What is left of a text may start with a space.
        if matches!(piece, "<w:t>" | "<t>") {
            out.push_str(piece.trim_end_matches('>'));
            out.push_str(" xml:space=\"preserve\">");
            continue;
        }
        out.push_str(&attributes(piece, name, part, finder, report));
    }
    end(&mut out, &mut text, &mut all, finder, report);
    out
}

/// Links, and who wrote each comment and each change.
fn attributes(tag: &str, name: &str, part: &str, finder: &Finder, report: &mut Report) -> String {
    if !tag.contains('=') || tag.starts_with("<?") || tag.starts_with("<!") {
        return tag.to_owned();
    }
    let mut out = String::with_capacity(tag.len());
    let mut rest = tag;
    while let Some(at) = rest.find("=\"") {
        let key = rest[..at]
            .rsplit(|c: char| c.is_whitespace())
            .next()
            .unwrap_or_default();
        let from = at + 2;
        let Some(len) = rest[from..].find('"') else {
            break;
        };
        let value = &rest[from..from + len];
        out.push_str(&rest[..from]);
        let key = key.rsplit_once(':').map_or(key, |(_, k)| k);
        let person = matches!(
            key,
            "author" | "initials" | "displayName" | "userId" | "providerId"
        ) || part.contains("commentauthors") && key == "name";
        if person && !value.is_empty() {
            report.person(value);
            out.push_str("Author");
        } else if matches!(
            key,
            "Target" | "href" | "descr" | "title" | "alt" | "tooltip" | "display" | "string-value"
        ) || name == "docVar"
        {
            let (own, places) = unescape(value);
            let found = finder.find(&own);
            report.found(&own, &found);
            let mut new = value.to_owned();
            for one in found.iter().rev() {
                new.replace_range(
                    places[one.at.start].start..places[one.at.end - 1].end,
                    one.kind.mark(),
                );
            }
            out.push_str(&new);
        } else {
            out.push_str(value);
        }
        rest = &rest[from + len..];
    }
    out.push_str(rest);
    out
}
