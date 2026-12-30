//! The forms of a PDF: what can be written in them, and a copy with it.
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use craft_pdf::fonts::{fits_win_ansi, win_ansi};
use ferret_plugin_sdk::{Fill, FillField, FillKind, FillOption};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};

use crate::pages::{array_of, dict_of, inherited, text};

const MOST_FIELDS: usize = 5000;
const DEEPEST: usize = 32;
/// What Ferret calls this font inside the drawings of the fields.
const FONT: &str = "FerretHelv";

/// Bits of `Ff`.
const READ_ONLY: i64 = 1;
const REQUIRED: i64 = 1 << 1;
const MULTILINE: i64 = 1 << 12;
const PASSWORD: i64 = 1 << 13;
const RADIO: i64 = 1 << 15;
const PUSH: i64 = 1 << 16;
const COMBO: i64 = 1 << 17;
const FILE: i64 = 1 << 20;
const COMB: i64 = 1 << 24;

/// A field that can be filled in, with the places where it is seen.
struct Entry {
    id: ObjectId,
    kind: FillKind,
    label: String,
    value: String,
    flags: i64,
    longest: Option<usize>,
    options: Vec<(String, String)>,
    /// How its text is written: `/Helv 12 Tf 0 g`.
    look: String,
    align: i64,
    /// Each with the value that a button gives when it is on.
    widgets: Vec<(ObjectId, String)>,
}

fn string(doc: &Document, object: &Object) -> Option<String> {
    let object = doc.dereference(object).ok()?.1;
    match object {
        Object::Name(n) => Some(String::from_utf8_lossy(n).into_owned()),
        Object::Stream(s) => {
            let bytes = s
                .decompressed_content()
                .unwrap_or_else(|_| s.content.clone());
            Some(decode(&bytes))
        }
        Object::String(bytes, _) => Some(decode(bytes)),
        _ => None,
    }
}

pub fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFE, 0xFF, rest @ ..] => {
            let units = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect()
        }
        [0xFF, 0xFE, rest @ ..] => {
            let units = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c));
            char::decode_utf16(units)
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect()
        }
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes
            .iter()
            .map(|b| craft_pdf::crypt::pdfdoc_char(*b))
            .collect(),
    }
}

/// A name that is a value: `Off` is none.
fn on_state(doc: &Document, widget: &Dictionary) -> Option<String> {
    let looks = dict_of(doc, widget.get(b"AP").ok())?;
    let normal = dict_of(doc, looks.get(b"N").ok())?;
    let mut names = normal.iter().map(|(k, _)| k);
    names
        .find(|k| *k != b"Off")
        .map(|k| String::from_utf8_lossy(k).into_owned())
}

/// All the fields that somebody can fill in.
fn entries(doc: &Document) -> Vec<Entry> {
    let mut out = Vec::new();
    let Some(form) = form_of(doc) else { return out };
    let default_look = form.get(b"DA").ok().and_then(|o| string(doc, o));
    let mut pending: Vec<(ObjectId, usize)> = array_of(doc, form.get(b"Fields").ok())
        .iter()
        .rev()
        .filter_map(|f| Some((f.as_reference().ok()?, 0)))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    while let Some((id, depth)) = pending.pop() {
        if depth > DEEPEST || !seen.insert(id) || out.len() >= MOST_FIELDS {
            continue;
        }
        let Ok(field) = doc.get_dictionary(id) else {
            continue;
        };
        let kids: Vec<ObjectId> = array_of(doc, field.get(b"Kids").ok())
            .iter()
            .filter_map(|k| k.as_reference().ok())
            .collect();
        // The kids of a field are other fields, or the places where it is seen.
        let names = |k: &ObjectId| doc.get_dictionary(*k).is_ok_and(|d| d.has(b"T"));
        if kids.iter().any(names) {
            pending.extend(kids.into_iter().rev().map(|k| (k, depth + 1)));
            continue;
        }
        let widgets = if kids.is_empty() { vec![id] } else { kids };
        out.extend(entry(doc, id, field, widgets, default_look.as_deref()));
    }
    out
}

fn form_of(doc: &Document) -> Option<&Dictionary> {
    dict_of(doc, doc.catalog().ok()?.get(b"AcroForm").ok())
}

fn entry(
    doc: &Document,
    id: ObjectId,
    field: &Dictionary,
    widgets: Vec<ObjectId>,
    default_look: Option<&str>,
) -> Option<Entry> {
    let of = |key: &[u8]| inherited(doc, id, key);
    let number = |key: &[u8]| of(key).and_then(|o| doc.dereference(&o).ok()?.1.as_i64().ok());
    let flags = number(b"Ff").unwrap_or(0);
    if flags & READ_ONLY != 0 {
        return None;
    }
    let kind = match string(doc, &of(b"FT")?)?.as_str() {
        "Tx" if flags & (PASSWORD | FILE) == 0 => FillKind::Text,
        "Btn" if flags & PUSH != 0 => return None,
        "Btn" if flags & RADIO != 0 => FillKind::Radio,
        "Btn" => FillKind::Checkbox,
        "Ch" => FillKind::Select,
        _ => return None,
    };
    let label = field.get(b"TU").ok().and_then(|o| string(doc, o));
    let label = label.filter(|l| !l.trim().is_empty());
    let label = label.or_else(|| field.get(b"T").ok().and_then(|o| string(doc, o)));
    let value = of(b"V").and_then(|v| match doc.dereference(&v).ok()?.1 {
        Object::Array(all) => string(doc, all.first()?),
        one => string(doc, one),
    });
    let mut value = value
        .unwrap_or_default()
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let options = of(b"Opt").map_or_else(Vec::new, |all| {
        array_of(doc, Some(&all))
            .iter()
            .filter_map(|o| match doc.dereference(o).ok()?.1 {
                Object::Array(pair) => {
                    Some((string(doc, pair.first()?)?, string(doc, pair.get(1)?)?))
                }
                one => {
                    let one = string(doc, one)?;
                    Some((one.clone(), one))
                }
            })
            .collect()
    });
    let mut places = Vec::new();
    for widget in widgets {
        let d = doc.get_dictionary(widget).ok()?;
        // Hidden, or not to be seen on screen.
        let hidden = d.get(b"F").and_then(Object::as_i64).unwrap_or(0) & 0b10_0010 != 0;
        if hidden {
            continue;
        }
        let on = match kind {
            FillKind::Checkbox | FillKind::Radio => {
                on_state(doc, d).unwrap_or_else(|| "Yes".into())
            }
            _ => String::new(),
        };
        places.push((widget, on));
    }
    if matches!(kind, FillKind::Checkbox | FillKind::Radio) {
        // What is seen counts more than what is written: some programs forget the value.
        let state = |(w, on): &(ObjectId, String)| {
            let state = doc
                .get_dictionary(*w)
                .ok()?
                .get(b"AS")
                .ok()?
                .as_name()
                .ok()?;
            (state == on.as_bytes()).then(|| on.clone())
        };
        value = places.iter().find_map(state).unwrap_or_default();
    }
    let look = of(b"DA").and_then(|o| string(doc, &o));
    (!places.is_empty()).then(|| Entry {
        id,
        kind,
        label: label.unwrap_or_default(),
        value,
        flags,
        longest: number(b"MaxLen")
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0),
        options,
        look: look.or(default_look.map(Into::into)).unwrap_or_default(),
        align: number(b"Q").unwrap_or(0),
        widgets: places,
    })
}

/// Left, bottom, right and top.
fn rect_of(doc: &Document, object: Option<&Object>) -> Option<[f32; 4]> {
    let all = array_of(doc, object);
    let mut out = [0.0; 4];
    for (n, o) in out.iter_mut().zip(all) {
        *n = doc.dereference(o).ok()?.1.as_float().ok()?;
    }
    let [a, b, c, d] = out;
    (all.len() == 4).then_some([a.min(c), b.min(d), a.max(c), b.max(d)])
}

/// Where something of a page is seen, as parts of it: left, top, width and height.
fn area(
    [a, b, c, d]: [f32; 4],
    [left, bottom, right, top]: [f32; 4],
    turn: i64,
) -> Option<[f32; 4]> {
    let (w, h) = (right - left, top - bottom);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // From the left and from the bottom, before the page is turned.
    let (x0, x1) = ((a - left) / w, (c - left) / w);
    let (y0, y1) = ((b - bottom) / h, (d - bottom) / h);
    let [x0, y0, x1, y1] = match turn.rem_euclid(360) {
        90 => [y0, x0, y1, x1],
        180 => [1.0 - x1, y0, 1.0 - x0, y1],
        270 => [1.0 - y1, 1.0 - x1, 1.0 - y0, 1.0 - x0],
        _ => [x0, 1.0 - y1, x1, 1.0 - y0],
    };
    let [x0, y0, x1, y1] = [x0, y0, x1, y1].map(|v| v.clamp(0.0, 1.0));
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// The part of the page that is seen.
pub fn paper(doc: &Document, page: ObjectId) -> [f32; 4] {
    let of = |key: &[u8]| inherited(doc, page, key).and_then(|o| rect_of(doc, Some(&o)));
    let media = of(b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let Some(crop) = of(b"CropBox") else {
        return media;
    };
    let both = [
        crop[0].max(media[0]),
        crop[1].max(media[1]),
        crop[2].min(media[2]),
        crop[3].min(media[3]),
    ];
    if both[2] > both[0] && both[3] > both[1] {
        both
    } else {
        media
    }
}

/// The size and the color of a look: `/Helv 12 Tf 0 g`.
fn style(look: &str) -> (f32, String) {
    let words: Vec<&str> = look.split_whitespace().collect();
    let (mut size, mut color) = (0.0_f32, String::from("0 g"));
    for (i, word) in words.iter().enumerate() {
        let take = match *word {
            "Tf" if i >= 1 => {
                size = words[i - 1].parse().unwrap_or(0.0);
                continue;
            }
            "g" => 1,
            "rg" => 3,
            "k" => 4,
            _ => continue,
        };
        if let Some(from) = i.checked_sub(take)
            && words[from..i].iter().all(|n| n.parse::<f32>().is_ok())
        {
            color = words[from..=i].join(" ");
        }
    }
    (size.abs().min(300.0), color)
}

/// The fields as Ferret shows them over the pages; none when there is nothing to fill in.
pub fn read(doc: &Document, action: &str) -> Option<Fill> {
    let mut page_of: HashMap<ObjectId, usize> = HashMap::new();
    let pages = crate::pages::pages(doc);
    for (i, page) in pages.iter().enumerate() {
        let Ok(d) = doc.get_dictionary(*page) else {
            continue;
        };
        for note in array_of(doc, d.get(b"Annots").ok()) {
            if let Ok(id) = note.as_reference() {
                page_of.entry(id).or_insert(i);
            }
        }
    }
    let mut fields = Vec::new();
    for e in entries(doc) {
        for (widget, on) in &e.widgets {
            let Some(page) = page_of.get(widget) else {
                continue;
            };
            let id = pages[*page];
            let turn = inherited(doc, id, b"Rotate");
            let turn = turn.and_then(|r| doc.dereference(&r).ok()?.1.as_i64().ok());
            let paper = paper(doc, id);
            let rect = doc.get_dictionary(*widget).ok();
            let rect = rect.and_then(|d| rect_of(doc, d.get(b"Rect").ok()));
            let Some(place) = rect.and_then(|r| area(r, paper, turn.unwrap_or(0))) else {
                continue;
            };
            let high = if turn.unwrap_or(0) % 180 == 0 {
                paper[3] - paper[1]
            } else {
                paper[2] - paper[0]
            };
            fields.push(FillField {
                id: format!("{}-{}", e.id.0, e.id.1),
                page: *page as u32 + 1,
                area: place,
                kind: e.kind,
                label: e.label.clone(),
                value: e.value.clone(),
                option: on.clone(),
                options: e
                    .options
                    .iter()
                    .map(|(id, label)| FillOption {
                        id: id.clone(),
                        label: label.clone(),
                    })
                    .collect(),
                multiline: e.flags & MULTILINE != 0,
                required: e.flags & REQUIRED != 0,
                longest: e.longest.unwrap_or(0) as u32,
                size: match style(&e.look).0 {
                    // As they will be written.
                    0.0 if e.flags & MULTILINE != 0 => 12.0,
                    0.0 => (place[3] * high * 0.7).clamp(4.0, 12.0),
                    size => size,
                } / high.max(1.0),
            });
        }
    }
    (!fields.is_empty()).then(|| Fill {
        action: action.into(),
        fields,
    })
}

/// Whether somebody has signed it.
pub fn is_signed(doc: &Document) -> bool {
    doc.objects.values().any(|o| {
        let range = o.as_dict().ok().and_then(|d| d.get(b"ByteRange").ok());
        range.is_some_and(|r| r.as_array().is_ok())
    })
}

/// What was wrong with what came to be written.
pub enum Wrong {
    /// It is not a field of this document.
    Gone,
    /// It is not one of its options, or is too long.
    Value(String),
}

/// Writes in the fields. The answer says whether some text has letters that this program
/// cannot draw: the reader has to do it.
pub fn write(
    doc: &mut Document,
    values: &BTreeMap<String, serde_json::Value>,
) -> Result<bool, Wrong> {
    let all = entries(doc);
    let mut foreign = false;
    let mut font = None;
    for (id, value) in values {
        let entry = all.iter().find(|e| format!("{}-{}", e.id.0, e.id.1) == *id);
        let entry = entry.ok_or(Wrong::Gone)?;
        let value = value.as_str().ok_or(Wrong::Gone)?;
        let wrong = || Wrong::Value(entry.label.clone());
        match entry.kind {
            FillKind::Text => {
                if entry.longest.is_some_and(|n| value.chars().count() > n) {
                    return Err(wrong());
                }
                put(doc, entry.id, "V", written(value));
                foreign |= draw_text(doc, entry, value, &mut font);
            }
            FillKind::Select => {
                let option = entry.options.iter().find(|(id, _)| id == value);
                if option.is_none() && !value.is_empty() {
                    return Err(wrong());
                }
                put(doc, entry.id, "V", written(value));
                if let Ok(d) = doc.get_dictionary_mut(entry.id) {
                    // Which one it was, in another way.
                    d.remove(b"I");
                }
                let shown = option.map_or("", |(_, label)| label);
                foreign |= draw_text(doc, entry, shown, &mut font);
            }
            FillKind::Checkbox | FillKind::Radio => {
                if !value.is_empty() && !entry.widgets.iter().any(|(_, on)| on == value) {
                    return Err(wrong());
                }
                let state = if value.is_empty() { "Off" } else { value };
                put(doc, entry.id, "V", Object::Name(state.into()));
                for (widget, on) in &entry.widgets {
                    let state = if on == value { on.as_str() } else { "Off" };
                    draw_mark(doc, *widget, on);
                    put(doc, *widget, "AS", Object::Name(state.into()));
                }
            }
        }
    }
    let catalog = doc.catalog().ok();
    let place = catalog.and_then(|c| c.get(b"AcroForm").ok()?.as_reference().ok());
    let form = match place {
        Some(id) => doc.get_dictionary_mut(id).ok(),
        None => doc
            .catalog_mut()
            .ok()
            .and_then(|c| c.get_mut(b"AcroForm").ok()?.as_dict_mut().ok()),
    };
    if let Some(form) = form {
        // The same form in another language, that would go on empty.
        form.remove(b"XFA");
        if foreign {
            form.set("NeedAppearances", true);
        } else {
            // The drawings made here are good, and those of the rest were already.
            form.remove(b"NeedAppearances");
        }
    }
    Ok(foreign)
}

fn put(doc: &mut Document, id: ObjectId, key: &str, value: Object) {
    if let Ok(d) = doc.get_dictionary_mut(id) {
        d.set(key, value);
    }
}

fn written(value: &str) -> Object {
    if value.is_ascii() {
        let value = value.replace('\n', "\r");
        Object::String(value.into_bytes(), StringFormat::Literal)
    } else {
        text(&value.replace('\n', "\r"))
    }
}

/// The widths of the letters of Helvetica, from the space to the tilde, in thousandths.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

fn letter(c: char) -> f32 {
    // Those with an accent are as wide as without it.
    let plain = match c {
        'À'..='Å' => 'A',
        'È'..='Ë' => 'E',
        'Ì'..='Ï' => 'I',
        'Ò'..='Ö' => 'O',
        'Ù'..='Ü' => 'U',
        'à'..='å' => 'a',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ò'..='ö' => 'o',
        'ù'..='ü' => 'u',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ç' => 'c',
        'Ç' => 'C',
        'ý' | 'ÿ' => 'y',
        'Ý' => 'Y',
        '¿' => '?',
        '¡' => '!',
        c => c,
    };
    let at = (plain as usize).checked_sub(32);
    let width = at.and_then(|i| WIDTHS.get(i)).copied().unwrap_or(556);
    f32::from(width) / 1000.0
}

fn wide(s: &str) -> f32 {
    s.chars().map(letter).sum()
}

/// The lines of a text that fit in `room` letters-high units.
fn wrap(value: &str, room: f32) -> Vec<String> {
    let mut out = Vec::new();
    for line in value.split('\n') {
        let mut now = String::new();
        for word in line.split_inclusive(' ') {
            if !now.is_empty() && wide(&now) + wide(word.trim_end()) > room {
                out.push(std::mem::take(&mut now));
            }
            // One that does not fit in a line goes on in the next one.
            for c in word.chars() {
                if !now.is_empty() && c != ' ' && wide(&now) + letter(c) > room {
                    out.push(std::mem::take(&mut now));
                }
                now.push(c);
            }
        }
        out.push(now);
    }
    out
}

/// `(text)`, as it is written inside a drawing.
fn quoted(s: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for b in win_ansi(s) {
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    out.push(b')');
    out
}

/// The size of a place, its turn, and what is behind the text: its color and its border.
fn canvas(doc: &Document, widget: ObjectId) -> Option<(f32, f32, i64, String)> {
    let d = doc.get_dictionary(widget).ok()?;
    let [a, b, c, e] = rect_of(doc, d.get(b"Rect").ok())?;
    let about = dict_of(doc, d.get(b"MK").ok());
    let get = |key: &[u8]| about.and_then(|m| m.get(key).ok());
    let turn = get(b"R")
        .and_then(|r| r.as_i64().ok())
        .unwrap_or(0)
        .rem_euclid(360);
    let (w, h) = if turn % 180 == 0 {
        (c - a, e - b)
    } else {
        (e - b, c - a)
    };
    let color = |key: &[u8], ops: [&str; 3]| {
        let parts = array_of(doc, get(key));
        let op = match parts.len() {
            1 => ops[0],
            3 => ops[1],
            4 => ops[2],
            _ => return None,
        };
        let parts = parts.iter().filter_map(|p| p.as_float().ok());
        let parts: Vec<String> = parts.map(|p| p.to_string()).collect();
        Some(format!("{} {op}", parts.join(" ")))
    };
    let mut back = String::new();
    if let Some(color) = color(b"BG", ["g", "rg", "k"]) {
        let _ = writeln!(back, "q {color} 0 0 {w} {h} re f Q");
    }
    let line = dict_of(doc, d.get(b"BS").ok()).and_then(|s| s.get(b"W").ok()?.as_float().ok());
    let line = line.unwrap_or(1.0).clamp(0.0, 20.0);
    if let Some(color) = color(b"BC", ["G", "RG", "K"]).filter(|_| line > 0.0) {
        let (half, w, h) = (line / 2.0, w - line, h - line);
        let _ = writeln!(back, "q {color} {line} w {half} {half} {w} {h} re S Q");
    }
    Some((w, h, turn, back))
}

fn drawing(w: f32, h: f32, turn: i64, font: Option<ObjectId>, content: Vec<u8>) -> Stream {
    let matrix: [f32; 6] = match turn {
        90 => [0.0, 1.0, -1.0, 0.0, h, 0.0],
        180 => [-1.0, 0.0, 0.0, -1.0, w, h],
        270 => [0.0, -1.0, 1.0, 0.0, 0.0, w],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let matrix: Vec<Object> = matrix.iter().map(|n| (*n).into()).collect();
    let mut resources = Dictionary::new();
    if let Some(font) = font {
        resources.set("Font", dictionary! { FONT => font });
    }
    Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), w.into(), h.into()],
            "Matrix" => matrix,
            "Resources" => resources,
        },
        content,
    )
}

/// Draws what a field has in each of its places. True when it has letters that cannot be
/// drawn here.
fn draw_text(doc: &mut Document, entry: &Entry, value: &str, font: &mut Option<ObjectId>) -> bool {
    let known = value
        .chars()
        .all(|c| c == '\n' || fits_win_ansi(c.encode_utf8(&mut [0; 4])));
    for (widget, _) in &entry.widgets {
        if !known {
            if let Ok(d) = doc.get_dictionary_mut(*widget) {
                d.remove(b"AP");
            }
            continue;
        }
        let Some((w, h, turn, back)) = canvas(doc, *widget) else {
            continue;
        };
        let look = doc.get_dictionary(*widget).ok();
        let look = look.and_then(|d| string(doc, d.get(b"DA").ok()?));
        let (size, color) = style(look.as_deref().unwrap_or(&entry.look));
        let content = text_drawing(entry, value, [w, h], size, &color);
        let font = *font.get_or_insert_with(|| {
            doc.add_object(dictionary! {
                "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
                "Encoding" => "WinAnsiEncoding",
            })
        });
        let content = [back.into_bytes(), content].concat();
        let look = doc.add_object(drawing(w, h, turn, Some(font), content));
        put(doc, *widget, "AP", dictionary! { "N" => look }.into());
    }
    !known
}

fn text_drawing(entry: &Entry, value: &str, [w, h]: [f32; 2], size: f32, color: &str) -> Vec<u8> {
    const EDGE: f32 = 2.0;
    let several = entry.kind == FillKind::Text && entry.flags & MULTILINE != 0;
    let list = entry.kind == FillKind::Select && entry.flags & COMBO == 0;
    let cells = entry
        .longest
        .filter(|_| entry.flags & COMB != 0 && !several);
    let room = (w - 2.0 * EDGE).max(1.0);
    let mut out = format!(
        "/Tx BMC\nq 1 1 {} {} re W n\n",
        (w - 2.0).max(0.0),
        (h - 2.0).max(0.0)
    )
    .into_bytes();
    let mut size = size;
    let mut lines = Vec::new();
    if list {
        if size == 0.0 {
            size = 12.0;
        }
        lines = entry
            .options
            .iter()
            .map(|(_, label)| label.replace('\n', " "))
            .collect();
        let fit = (h / (size * 1.15)).floor().max(1.0) as usize;
        // The chosen one is always seen.
        let chosen = lines.iter().position(|l| l == value);
        let first = chosen.map_or(0, |i| (i + 1).saturating_sub(fit));
        lines = lines.into_iter().skip(first).take(fit).collect();
        if let Some(i) = chosen {
            let top = h - EDGE - (i - first + 1) as f32 * size * 1.15;
            let _ = std::io::Write::write_fmt(
                &mut out,
                format_args!(
                    "q 0.6 0.75 0.85 rg 1 {top} {} {} re f Q\n",
                    w - 2.0,
                    size * 1.15
                ),
            );
        }
    } else if several {
        if size == 0.0 {
            // As large as it can be read whole.
            size = 12.0;
            while size > 4.0 && wrap(value, room / size).len() as f32 * size * 1.15 > h - 2.0 * EDGE
            {
                size -= 0.5;
            }
        }
        lines = wrap(value, room / size);
    } else {
        let value = value.replace('\n', " ");
        if size == 0.0 {
            size = (h * 0.7).clamp(4.0, 12.0);
            if cells.is_none() {
                size = size.min(room / wide(&value).max(0.01)).max(4.0);
            }
        }
        lines.push(value);
    }
    out.extend(format!("BT {color} /{FONT} {size} Tf\n").into_bytes());
    let mut y = if several || list {
        h - EDGE - size * 0.93
    } else {
        // Between the top of the capitals and what hangs from the line.
        (h - size * 0.72) / 2.0
    };
    for line in &lines {
        let put = |out: &mut Vec<u8>, x: f32, piece: &str| {
            out.extend(format!("1 0 0 1 {x} {y} Tm ").into_bytes());
            out.extend(quoted(piece));
            out.extend(b" Tj\n");
        };
        if let Some(cells) = cells {
            let cell = w / cells as f32;
            for (i, c) in line.chars().enumerate() {
                let x = cell * i as f32 + (cell - letter(c) * size) / 2.0;
                put(&mut out, x, c.encode_utf8(&mut [0; 4]));
            }
        } else {
            let left = room - wide(line.trim_end()) * size;
            let x = match entry.align {
                1 => EDGE + (left / 2.0).max(0.0),
                2 => EDGE + left.max(0.0),
                _ => EDGE,
            };
            put(&mut out, x, line);
        }
        y -= size * 1.15;
    }
    out.extend(b"ET Q\nEMC\n");
    out
}

/// A button without the drawing of its mark gets one.
fn draw_mark(doc: &mut Document, widget: ObjectId, on: &str) {
    let has = doc
        .get_dictionary(widget)
        .ok()
        .and_then(|d| on_state(doc, d));
    if has.is_some() {
        return;
    }
    let Some((w, h, turn, back)) = canvas(doc, widget) else {
        return;
    };
    let line = (w.min(h) * 0.12).max(0.5);
    let point = |x: f32, y: f32| format!("{} {}", w * x, h * y);
    let mark = format!(
        "{back}q 0 G {line} w 1 J 1 j {} m {} l {} l S Q\n",
        point(0.22, 0.5),
        point(0.42, 0.27),
        point(0.8, 0.76)
    );
    let yes = doc.add_object(drawing(w, h, turn, None, mark.into_bytes()));
    let no = doc.add_object(drawing(w, h, turn, None, back.into_bytes()));
    let looks = dictionary! { "N" => dictionary! { on => yes, "Off" => no } };
    put(doc, widget, "AP", looks.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_in_a_page_that_is_turned() {
        let paper = [0.0, 0.0, 100.0, 200.0];
        // At the top left, as it is written.
        let rect = [0.0, 180.0, 50.0, 200.0];
        let near = |turn, want: [f32; 4]| {
            let got = area(rect, paper, turn).unwrap();
            assert!(
                got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.001),
                "{turn}: {got:?}"
            );
        };
        near(0, [0.0, 0.0, 0.5, 0.1]);
        near(90, [0.9, 0.0, 0.1, 0.5]);
        near(180, [0.5, 0.9, 0.5, 0.1]);
        near(270, [0.0, 0.5, 0.1, 0.5]);
        assert!(area([0.0, 300.0, 50.0, 320.0], paper, 0).is_none());
    }

    #[test]
    fn the_look_of_a_text() {
        assert_eq!(style("/Helv 12 Tf 0 0 1 rg"), (12.0, "0 0 1 rg".into()));
        assert_eq!(style("0.2 g /F1 0 Tf"), (0.0, "0.2 g".into()));
        assert_eq!(style(""), (0.0, "0 g".into()));
        assert_eq!(style("rg Tf g"), (0.0, "0 g".into()));
    }

    #[test]
    fn long_lines_go_on_in_the_next_one() {
        assert_eq!(wrap("uno dos\ntres", 100.0), ["uno dos", "tres"]);
        assert_eq!(wrap("uno dos", 2.0), ["uno ", "dos"]);
        assert_eq!(wrap("aaaa", 1.2).len(), 2);
        assert_eq!(wrap("", 5.0), [""]);
    }

    /// A page turned to the right with one field of each kind, and a push button.
    pub fn sample(path: &std::path::Path) {
        let mut doc = Document::with_version("1.7");
        let (tree, page) = (doc.new_object_id(), doc.new_object_id());
        let mut fields: Vec<Object> = Vec::new();
        let mut notes: Vec<Object> = Vec::new();
        let rect = |y: i64, h: i64| -> Object {
            let all: [i64; 4] = [20, y, 180, y + h];
            all.map(Object::from).to_vec().into()
        };
        let named = |name: &str| Object::string_literal(name);
        let mut add = |doc: &mut Document, mut d: Dictionary| {
            d.set("Type", "Annot");
            d.set("Subtype", "Widget");
            let id = doc.add_object(d);
            fields.push(id.into());
            notes.push(id.into());
        };
        add(
            &mut doc,
            dictionary! { "FT" => "Tx", "T" => named("name"), "TU" => named("Your name"),
            "V" => named("Ana"), "Rect" => rect(260, 20), "Ff" => REQUIRED },
        );
        add(
            &mut doc,
            dictionary! { "FT" => "Tx", "T" => named("notes"), "Rect" => rect(200, 50),
            "Ff" => MULTILINE, "DA" => named("/Helv 10 Tf 0 0 1 rg") },
        );
        add(
            &mut doc,
            dictionary! { "FT" => "Tx", "T" => named("code"), "Rect" => rect(170, 20),
            "Ff" => COMB, "MaxLen" => 4 },
        );
        add(
            &mut doc,
            dictionary! { "FT" => "Btn", "T" => named("agree"), "Rect" => rect(140, 20),
            "MK" => dictionary! { "BC" => vec![0.into()] } },
        );
        add(
            &mut doc,
            dictionary! { "FT" => "Ch", "T" => named("color"), "Rect" => rect(110, 20), "Ff" => COMBO,
            "Opt" => vec![vec![named("r"), named("Red")].into(), named("Blue")] },
        );
        add(
            &mut doc,
            dictionary! { "FT" => "Tx", "T" => named("fixed"), "Rect" => rect(80, 20), "Ff" => READ_ONLY },
        );
        add(
            &mut doc,
            dictionary! { "FT" => "Btn", "T" => named("send"), "Rect" => rect(80, 20), "Ff" => PUSH },
        );
        let look = doc.add_object(Stream::new(
            dictionary! { "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 9.into(), 9.into()] },
            Vec::new(),
        ));
        let radio = doc.new_object_id();
        let kids: Vec<Object> = ["a", "b"]
            .iter()
            .zip([20, 45])
            .map(|(on, y)| {
                let state = if *on == "a" { *on } else { "Off" };
                let kid = doc.add_object(
                    dictionary! { "Type" => "Annot", "Subtype" => "Widget", "Parent" => radio,
                    "AS" => state, "Rect" => rect(y, 20),
                    "AP" => dictionary! { "N" => dictionary! { *on => look, "Off" => look } } },
                );
                notes.push(kid.into());
                kid.into()
            })
            .collect();
        doc.objects.insert(
            radio,
            dictionary! { "FT" => "Btn", "T" => named("size"), "Ff" => RADIO, "V" => "a",
            "Kids" => kids }
            .into(),
        );
        fields.push(radio.into());
        doc.objects.insert(
            page,
            dictionary! { "Type" => "Page", "Parent" => tree, "Annots" => notes,
            "MediaBox" => vec![0.into(), 0.into(), 200.into(), 300.into()] }
            .into(),
        );
        doc.objects.insert(
            tree,
            dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into(),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree,
            "AcroForm" => dictionary! { "Fields" => fields, "XFA" => named("x"), "NeedAppearances" => true,
                "DA" => named("/Helv 0 Tf 0 g") } });
        doc.trailer.set("Root", catalog);
        doc.save(path).unwrap();
    }

    fn at<'a>(fill: &'a Fill, label: &str) -> &'a FillField {
        fill.fields.iter().find(|f| f.label == label).unwrap()
    }

    #[test]
    fn a_form_is_read_filled_in_and_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("form.pdf");
        sample(&file);
        let mut doc = Document::load(&file).unwrap();
        let fill = read(&doc, "fill").unwrap();
        let labels: Vec<_> = fill.fields.iter().map(|f| f.label.as_str()).collect();
        // What nobody can change is not there.
        assert_eq!(
            labels,
            [
                "Your name",
                "notes",
                "code",
                "agree",
                "color",
                "size",
                "size"
            ]
        );
        let name = at(&fill, "Your name");
        assert!(name.value == "Ana" && name.required && name.size > 0.0);
        assert_eq!(
            (at(&fill, "code").longest, at(&fill, "size").value.as_str()),
            (4, "a")
        );
        assert!((at(&fill, "notes").size - 10.0 / 300.0).abs() < 0.0001);

        let write_in = |doc: &mut Document, all: &[(&str, &str)]| {
            let values = all
                .iter()
                .map(|(label, v)| (at(&fill, label).id.clone(), (*v).into()));
            write(doc, &values.collect())
        };
        for bad in [("code", "12345"), ("color", "Green"), ("size", "c")] {
            assert!(
                matches!(write_in(&mut doc, &[bad]), Err(Wrong::Value(_))),
                "{bad:?}"
            );
        }
        let all = [
            ("Your name", "Íñigo (a) \\ €"),
            ("notes", "uno\ndos"),
            ("code", "12"),
            ("agree", "Yes"),
            ("color", "r"),
            ("size", "b"),
        ];
        assert!(matches!(write_in(&mut doc, &all), Ok(false)));
        let copy = dir.path().join("copy.pdf");
        doc.save(&copy).unwrap();
        let mut doc = Document::load(&copy).unwrap();
        let again = read(&doc, "fill").unwrap();
        for (label, value) in all {
            assert_eq!(at(&again, label).value, value, "{label}");
        }
        let form = form_of(&doc).unwrap();
        assert!(!form.has(b"XFA") && !form.has(b"NeedAppearances"));
        // What was written is seen: the page is not white any more.
        let shown = crate::render(&copy, "en").unwrap();
        let page = image::open(&shown.frames[0].path).unwrap().to_rgba8();
        assert!(page.pixels().filter(|p| p.0[0] < 128).count() > 500);
        std::fs::remove_file(&shown.frames[0].path).unwrap();

        // Letters that Helvetica does not have are left for the reader.
        assert!(matches!(
            write_in(&mut doc, &[("Your name", "Анна")]),
            Ok(true)
        ));
        assert_eq!(at(&read(&doc, "fill").unwrap(), "Your name").value, "Анна");
        assert!(matches!(
            write(&mut doc, &[("9-9".into(), "x".into())].into()),
            Err(Wrong::Gone)
        ));
    }
}
