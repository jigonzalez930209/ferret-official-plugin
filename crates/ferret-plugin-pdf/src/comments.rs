//! The comments of a PDF: to see them, and to add some in a copy.
use std::path::Path;
use std::sync::Arc;

use craft_pdf::syntax::Pdf;
use ferret_plugin_letters::{Rect, letters, on_paper};
use ferret_plugin_sdk::{PreviewBlock, tr};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::fill::{decode, paper};
use crate::pages::{self, array_of};

const MOST: usize = 1000;
/// Of what is highlighted: past it, somebody has written one letter.
const MOST_MARKS: usize = 5000;

/// What each kind is called. Links, fields and the windows of the comments are not comments.
fn kind(name: &[u8], lang: &str) -> Option<String> {
    let (english, spanish) = match name {
        b"Text" => ("Note", "Nota"),
        b"FreeText" => ("Text", "Texto"),
        b"Highlight" => ("Highlighted", "Subrayado"),
        b"Underline" => ("Underlined", "Con línea debajo"),
        b"Squiggly" => ("Underlined", "Con línea debajo"),
        b"StrikeOut" => ("Crossed out", "Tachado"),
        b"Ink" => ("Drawn by hand", "Dibujado a mano"),
        b"Stamp" => ("Stamp", "Sello"),
        b"Caret" => ("Insert here", "Insertar aquí"),
        b"Line" | b"Square" | b"Circle" | b"Polygon" | b"PolyLine" => ("Shape", "Figura"),
        b"FileAttachment" => ("Attached file", "Archivo adjunto"),
        _ => return None,
    };
    Some(tr(lang, english, spanish).to_owned())
}

fn all<'a>(
    doc: &'a Document,
    lang: &'a str,
) -> impl Iterator<Item = (usize, String, &'a Dictionary)> {
    (1..)
        .zip(pages::pages(doc))
        .flat_map(move |(number, page)| {
            let list = doc.get_dictionary(page).ok();
            let list = array_of(doc, list.and_then(|p| p.get(b"Annots").ok()));
            list.iter().filter_map(move |one| {
                let one = doc.dereference(one).ok()?.1.as_dict().ok()?;
                let kind = kind(one.get(b"Subtype").ok()?.as_name().ok()?, lang)?;
                Some((number, kind, one))
            })
        })
}

pub fn any(doc: &Document) -> bool {
    all(doc, "en").next().is_some()
}

pub fn list(doc: &Document, lang: &str) -> Vec<PreviewBlock> {
    let text = |of: &Dictionary, key: &[u8]| -> String {
        let value = of.get(key).ok().and_then(|o| doc.dereference(o).ok());
        value
            .and_then(|v| v.1.as_str().ok())
            .map(decode)
            .unwrap_or_default()
    };
    let rows: Vec<Vec<String>> = all(doc, lang)
        .take(MOST)
        .map(|(page, kind, one)| {
            vec![
                page.to_string(),
                kind,
                text(one, b"T"),
                text(one, b"Contents"),
            ]
        })
        .collect();
    if rows.is_empty() {
        let none = tr(lang, "It has no comments", "No tiene comentarios");
        return vec![PreviewBlock::text(none)];
    }
    let titles = [
        ("Page", "Página"),
        ("What", "Qué es"),
        ("Who", "Quién"),
        ("Comment", "Comentario"),
    ];
    vec![PreviewBlock::Table {
        title: None,
        headers: titles.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
        rows,
    }]
}

fn number(v: f64) -> Object {
    Object::Real(v)
}

/// Puts one in a page, with what it looks like: not every reader draws them by itself.
fn add(doc: &mut Document, page: ObjectId, area: Rect, mut one: Dictionary, look: &str) {
    let rect: Vec<Object> = [area.x0, area.y0, area.x1, area.y1].map(number).to_vec();
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Form", "BBox" => rect.clone(),
        "Resources" => dictionary! {
            "ExtGState" => dictionary! { "M" => dictionary! { "BM" => "Multiply" } },
        },
    };
    let look = doc.add_object(Stream::new(dict, look.as_bytes().to_vec()));
    one.set("Type", "Annot");
    one.set("Rect", rect);
    // It is printed.
    one.set("F", 4);
    one.set("P", page);
    one.set("AP", dictionary! { "N" => look });
    let one = doc.add_object(one);
    let own = doc.get_dictionary(page).ok();
    let mut list = array_of(doc, own.and_then(|p| p.get(b"Annots").ok())).to_vec();
    list.push(one.into());
    if let Ok(page) = doc.get_dictionary_mut(page) {
        page.set("Annots", list);
    }
}

/// `2: check this date`, at the top of the page. Without a number, in the first one.
pub fn note(doc: &mut Document, input: &str, lang: &str) -> Result<(), String> {
    let (page, text): (usize, &str) = match input.split_once(':') {
        Some((n, text)) if n.trim().parse::<usize>().is_ok() => {
            (n.trim().parse().unwrap_or(0), text)
        }
        _ => (1, input),
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(tr(lang, "Write the comment", "Escribe el comentario").into());
    }
    let all = pages::pages(doc);
    let Some(id) = page.checked_sub(1).and_then(|i| all.get(i).copied()) else {
        let total = all.len();
        return Err(match lang {
            "es" => format!("No hay página {page} (hay {total})"),
            _ => format!("There is no page {page} (there are {total})"),
        });
    };
    let [_, _, right, top] = paper(doc, id).map(f64::from);
    // One under the other.
    let before = {
        let own = doc.get_dictionary(id).ok();
        array_of(doc, own.and_then(|p| p.get(b"Annots").ok())).len() as f64
    };
    let (x, y) = (right - 32.0, top - 32.0 - (before % 20.0) * 26.0);
    let one = dictionary! {
        "Subtype" => "Text", "Name" => "Comment", "Contents" => lopdf::text_string(text),
        "C" => vec![number(1.0), number(0.82), number(0.2)],
    };
    let look = format!(
        "1 .82 .2 rg .35 .28 0 RG 1 w {x} {y} 20 20 re B \
         {0} {1} m {2} {1} l {0} {3} m {2} {3} l {0} {4} m {5} {4} l S",
        x + 4.0,
        y + 14.0,
        x + 16.0,
        y + 10.0,
        y + 6.0,
        x + 11.0,
    );
    add(doc, id, Rect::new(x, y, x + 20.0, y + 20.0), one, &look);
    Ok(())
}

/// Every place where the words are, in capitals or not.
pub fn highlight(path: &Path, doc: &mut Document, words: &str, lang: &str) -> Result<(), String> {
    let wanted = words.to_lowercase();
    if wanted.trim().is_empty() {
        return Err(tr(lang, "Write the words", "Escribe las palabras").into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let pdf: Pdf = craft_pdf::open(Arc::new(bytes), None).map_err(|e| e.to_string())?;
    let ids = pages::pages(doc);
    let seen = pdf.pages();
    if ids.len() != seen.len() {
        return Err(tr(lang, "It is damaged", "Está dañado").into());
    }
    let mut count = 0;
    for (id, page) in ids.into_iter().zip(seen.iter()) {
        let own = letters(page);
        for lines in places(&own.text, &own.boxes, &wanted) {
            count += 1;
            if count > MOST_MARKS {
                break;
            }
            let lines: Vec<Rect> = lines.into_iter().map(|r| on_paper(page, r)).collect();
            let Some(area) = lines.iter().copied().reduce(|a, b| a.union(b)) else {
                continue;
            };
            let corners = |r: &Rect| [r.x0, r.y1, r.x1, r.y1, r.x0, r.y0, r.x1, r.y0].map(number);
            let one = dictionary! {
                "Subtype" => "Highlight",
                "QuadPoints" => lines.iter().flat_map(corners).collect::<Vec<_>>(),
                "C" => vec![number(1.0), number(0.9), number(0.2)],
            };
            let mut look = String::from("/M gs 1 .9 .2 rg ");
            for r in &lines {
                look += &format!("{} {} {} {} re f ", r.x0, r.y0, r.width(), r.height());
            }
            add(doc, id, area, one, &look);
        }
    }
    if count == 0 {
        return Err(tr(
            lang,
            "Those words are not in it. If its pages are pictures, their text cannot be found",
            "No tiene esas palabras. Si sus páginas son imágenes, su texto no se puede encontrar",
        )
        .into());
    }
    Ok(())
}

/// Where the words are, one box for each line they take.
fn places(text: &str, boxes: &[(usize, Rect)], wanted: &str) -> Vec<Vec<Rect>> {
    // Small letters can take another number of bytes: each one says where it was. The end of
    // a line is a space.
    let mut small = String::new();
    let mut from = Vec::new();
    for (at, c) in text.char_indices() {
        let c = if c.is_whitespace() { ' ' } else { c };
        for l in c.to_lowercase() {
            small.push(l);
            from.resize(small.len(), at);
        }
    }
    let wanted = wanted.split_whitespace().collect::<Vec<_>>().join(" ");
    small
        .match_indices(&wanted)
        .map(|(at, found)| {
            let (first, last) = (from[at], from[at + found.len() - 1]);
            let mut lines: Vec<Rect> = Vec::new();
            for (_, one) in boxes.iter().filter(|(b, _)| (first..=last).contains(b)) {
                match lines.last_mut() {
                    Some(line) if (line.center().y - one.center().y).abs() < one.height() / 2.0 => {
                        *line = line.union(*one);
                    }
                    _ => lines.push(*one),
                }
            }
            lines
        })
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(path: &Path) -> (String, image::RgbaImage) {
        let doc = Document::load(path).unwrap();
        let table = format!("{:?}", list(&doc, "en"));
        let open = crate::view::Open::new(path, "en").unwrap();
        (table, open.at_dpi(1, 72.0).unwrap())
    }

    #[test]
    fn a_comment_and_a_highlight_are_seen_after_they_are_added() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::copy("../../e2e/fixtures/sample.pdf", &path).unwrap();
        let mut doc = Document::load(&path).unwrap();
        assert!(!any(&doc));
        note(&mut doc, "1: revisar el año", "en").unwrap();
        assert!(note(&mut doc, "99: no", "en").is_err());
        assert!(note(&mut doc, "1: ", "en").is_err());
        highlight(&path, &mut doc, "KIWI", "en").unwrap();
        assert!(highlight(&path, &mut doc, "nowhere to be found", "en").is_err());
        let to = dir.path().join("b.pdf");
        doc.save(&to).unwrap();
        let (table, picture) = seen(&to);
        assert!(
            table.contains("revisar el año") && table.contains("Highlighted"),
            "{table}"
        );
        let has = |c: [u8; 3]| {
            let near = |p: &image::Rgba<u8>| p.0.iter().zip(c).all(|(a, b)| a.abs_diff(b) < 12);
            picture.pixels().filter(|p| near(p)).count()
        };
        assert!(has([255, 209, 51]) > 100, "the note");
        assert!(has([255, 230, 51]) > 50, "the highlight");
    }
}
