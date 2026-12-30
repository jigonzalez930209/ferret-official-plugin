//! PDF. Black over a text does not remove it, so a page with something private becomes a
//! picture, already with its boxes, and nothing is left of what it was.
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options, RenderCache, render};
use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::page::Page;
use ferret_plugin_letters::letters;
use ferret_plugin_sdk::{Host, tr};
use kurbo::Rect;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::find::Finder;
use crate::{Report, photo};

const DPI: f32 = 200.0;
/// The most points of a picture of a page.
const MOST: f32 = 40_000_000.0;

/// The page as it is seen, with the boxes in it.
fn picture(page: &Page<'_>, boxes: &[Rect]) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h) = page.render_dimensions();
    let by = (DPI / 72.0).min((MOST / (w * h).max(1.0)).sqrt());
    let size = [
        (w * by).round().max(1.0) as u32,
        (h * by).round().max(1.0) as u32,
    ];
    let options = Options {
        scale: [by, by],
        size: Some(size),
        offset: [0.0, 0.0],
        background: [255, 255, 255, 255],
        ..Options::default()
    };
    let raster = render(
        page,
        &RenderCache::new(),
        &InterpreterSettings::default(),
        &options,
    )
    .map_err(|e| format!("{e:?}"))?;
    let (w, h) = (raster.width, raster.height);
    let mut rgb: Vec<u8> = raster
        .bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    for one in boxes {
        let edge = |v: f64, most: u32| (v * f64::from(by)).clamp(0.0, f64::from(most)) as usize;
        let (x0, x1) = (edge(one.x0, w), edge(one.x1 + 1.0, w));
        for y in edge(one.y0, h)..edge(one.y1 + 1.0, h) {
            let line = y * w as usize;
            if let Some(part) = rgb.get_mut((line + x0) * 3..(line + x1) * 3) {
                part.fill(0);
            }
        }
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok((w, h, out))
}

fn open(bytes: &[u8], lang: &str) -> Result<Pdf, String> {
    craft_pdf::open(Arc::new(bytes.to_vec()), None).map_err(|e| {
        if format!("{e:?}").contains("Password") {
            let why = tr(
                lang,
                "It is protected with a password. Remove it first with PDF Tools…",
                "Está protegido con contraseña. Quítasela antes con Herramientas PDF…",
            );
            return why.to_owned();
        }
        format!("{}: {e}", tr(lang, "It cannot be read", "No se puede leer"))
    })
}

/// How a text of a PDF is read.
fn decode(bytes: &[u8]) -> String {
    match bytes.strip_prefix(b"\xfe\xff") {
        Some(wide) => {
            let letters = wide
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c));
            String::from_utf16_lossy(&letters.collect::<Vec<_>>())
        }
        None => String::from_utf8(bytes.to_vec())
            .unwrap_or_else(|_| bytes.iter().map(|b| char::from(*b)).collect()),
    }
}

/// Only looks when `save` is false.
pub fn clean(
    bytes: &[u8],
    save: bool,
    finder: &Finder,
    report: &mut Report,
    host: &Host,
) -> Result<Vec<u8>, String> {
    let lang = host.language.as_str();
    let pdf = open(bytes, lang)?;
    let pages = pdf.pages();
    let mut replaced = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        host.progress(
            Some(i as f32 / pages.len() as f32),
            &format!("{} {}/{}", tr(lang, "Page", "Página"), i + 1, pages.len()),
        );
        let own = letters(page);
        if own.text.trim().is_empty() && own.pictures > 0 || own.unknown * 4 > own.boxes.len() {
            report.unread_pages.push(i + 1);
        }
        let found = finder.find(&own.text);
        report.found(&own.text, &found);
        if found.is_empty() || !save {
            continue;
        }
        let is_in = |at: usize| found.iter().any(|f| f.at.contains(&at));
        let boxes: Vec<Rect> = own
            .boxes
            .iter()
            .filter(|(at, _)| is_in(*at))
            .map(|(_, b)| *b)
            .collect();
        replaced.push((i, picture(page, &boxes)?));
    }
    let mut doc = Document::load_mem(bytes)
        .map_err(|e| format!("{}: {e}", tr(lang, "It cannot be read", "No se puede leer")))?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err(tr(
            lang,
            "It is protected. Remove the protection first with PDF Tools…",
            "Está protegido. Quítale antes la protección con Herramientas PDF…",
        )
        .into());
    }
    hidden(&mut doc, report, lang);
    let ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if !replaced.is_empty() && ids.len() != pages.len() {
        return Err(tr(lang, "It is damaged", "Está dañado").into());
    }
    report.pictures = replaced.len();
    for (i, (w, h, jpeg)) in replaced {
        let (across, down) = pages[i].render_dimensions();
        // The fields of a form are in another list too, each with its own drawing.
        for note in notes(&doc, ids[i]) {
            doc.objects.insert(note, Object::Null);
        }
        put(&mut doc, ids[i], [w, h], [across, down], jpeg);
    }
    strings(&mut doc, finder, report);
    if !save {
        return Ok(Vec::new());
    }
    doc.prune_objects();
    doc.renumber_objects();
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| e.to_string())?;
    // It is not given until it is seen that nothing is left.
    let again = open(&out, lang)?;
    let left = again
        .pages()
        .iter()
        .any(|p| !finder.find(&letters(p).text).is_empty());
    if left || again.pages().len() != pages.len() {
        return Err(tr(
            lang,
            "Something private would still be in the copy, so it was not saved",
            "En la copia quedaría algo privado, así que no se ha guardado",
        )
        .into());
    }
    Ok(out)
}

fn notes(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    let all = doc
        .get_dictionary(page)
        .and_then(|p| p.get_deref(b"Annots", doc))
        .and_then(Object::as_array);
    all.into_iter()
        .flatten()
        .filter_map(|o| o.as_reference().ok())
        .collect()
}

/// A picture in place of all that a page has.
fn put(
    doc: &mut Document,
    id: ObjectId,
    [w, h]: [u32; 2],
    [across, down]: [f32; 2],
    jpeg: Vec<u8>,
) {
    let dict = dictionary! {
        "Type" => "XObject", "Subtype" => "Image", "Width" => i64::from(w), "Height" => i64::from(h),
        "ColorSpace" => "DeviceRGB", "BitsPerComponent" => 8, "Filter" => "DCTDecode",
    };
    let picture = doc.add_object(Stream::new(dict, jpeg).with_compression(false));
    let draw = format!("q {across} 0 0 {down} 0 0 cm /P Do Q");
    let draw = doc.add_object(Stream::new(dictionary! {}, draw.into_bytes()));
    let parent = doc
        .get_dictionary(id)
        .and_then(|p| p.get(b"Parent"))
        .cloned();
    let area = vec![0.into(), 0.into(), across.into(), down.into()];
    let mut page = dictionary! {
        "Type" => "Page",
        "MediaBox" => area.clone(),
        // Its own, so that it does not take that of the others.
        "CropBox" => area,
        "Rotate" => 0,
        "Resources" => dictionary! { "XObject" => dictionary! { "P" => picture } },
        "Contents" => draw,
    };
    if let Ok(parent) = parent {
        page.set("Parent", parent);
    }
    doc.objects.insert(id, Object::Dictionary(page));
}

/// Who made it, what programs left in it, and the files and programs inside.
fn hidden(doc: &mut Document, report: &mut Report, lang: &str) {
    if let Ok(info) = doc.trailer.get(b"Info").cloned() {
        let about = match &info {
            Object::Reference(id) => doc.get_dictionary(*id).ok().cloned(),
            Object::Dictionary(d) => Some(d.clone()),
            _ => None,
        };
        for (key, name) in [
            (&b"Author"[..], tr(lang, "Author", "Autor")),
            (b"Title", tr(lang, "Title and notes", "Título y notas")),
            (b"Creator", tr(lang, "Program", "Programa")),
            (
                b"CreationDate",
                tr(lang, "When it was made", "Cuándo se hizo"),
            ),
        ] {
            let said = about
                .as_ref()
                .and_then(|a| a.get(key).ok())
                .and_then(|o| o.as_str().ok());
            let said = said.map(decode).map(|t| match t.strip_prefix("D:") {
                // `20261228131518-03'00'`: only the day.
                Some(day) if day.len() >= 8 && day.is_ascii() => {
                    format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..8])
                }
                _ => t,
            });
            if let Some(text) = said.filter(|t| !t.trim().is_empty()) {
                report.hidden(name, &text);
            }
        }
        doc.trailer.remove(b"Info");
    }
    let root = doc.trailer.get(b"Root").and_then(Object::as_reference);
    if let Ok(root) = root
        .and_then(|id| doc.get_object_mut(id))
        .and_then(Object::as_dict_mut)
    {
        for key in [
            &b"OpenAction"[..],
            b"AA",
            b"AF",
            b"StructTreeRoot",
            b"MarkInfo",
            b"Perms",
            b"Collection",
        ] {
            root.remove(key);
        }
    }
    let mut inside = false;
    for object in doc.objects.values_mut() {
        let dict = match object {
            Object::Dictionary(d) => d,
            Object::Stream(s) => {
                // The photos keep where they were taken.
                let is = |f: &Object| f.as_name().is_ok_and(|n| n == b"DCTDecode");
                if s.dict.get(b"Filter").is_ok_and(is)
                    && let Some(new) = photo::clean(&s.content, report, lang)
                {
                    s.set_content(new);
                }
                &mut s.dict
            }
            _ => continue,
        };
        for key in [&b"Metadata"[..], b"PieceInfo", b"LastModified", b"XFA"] {
            dict.remove(key);
        }
        for key in [&b"EmbeddedFiles"[..], b"JavaScript", b"EF", b"JS"] {
            inside |= dict.remove(key).is_some();
        }
        if let Ok(names) = dict.get_mut(b"Names").and_then(Object::as_dict_mut) {
            for key in [&b"EmbeddedFiles"[..], b"JavaScript"] {
                inside |= names.remove(key).is_some();
            }
        }
        // Who wrote a note. In the fields of a form it is their name.
        let kind = dict
            .get(b"Subtype")
            .and_then(Object::as_name)
            .unwrap_or_default();
        let note = dict.has(b"Rect") && kind != b"Widget" && !kind.is_empty();
        if note && let Some(Object::String(name, _)) = dict.remove(b"T") {
            report.person(&decode(&name));
        }
    }
    if inside {
        report.hidden(
            tr(lang, "Inside", "Dentro"),
            tr(
                lang,
                "Files or programs, which are removed",
                "Archivos o programas, que se quitan",
            ),
        );
    }
}

/// Notes, links, titles and what is written in forms.
fn strings(doc: &mut Document, finder: &Finder, report: &mut Report) {
    fn go(object: &mut Object, finder: &Finder, report: &mut Report) {
        match object {
            Object::String(bytes, _) if !bytes.is_empty() => {
                let text = decode(bytes);
                let found = finder.find(&text);
                if !found.is_empty() {
                    report.found(&text, &found);
                    let new = crate::plain::replace(&text, &found, false);
                    *bytes = if new.is_ascii() {
                        new.into_bytes()
                    } else {
                        [0xfe, 0xff]
                            .into_iter()
                            .chain(new.encode_utf16().flat_map(u16::to_be_bytes))
                            .collect()
                    };
                }
            }
            Object::Array(all) => all.iter_mut().for_each(|o| go(o, finder, report)),
            Object::Dictionary(d) => in_dict(d, finder, report),
            Object::Stream(s) => in_dict(&mut s.dict, finder, report),
            _ => {}
        }
    }
    fn in_dict(dict: &mut Dictionary, finder: &Finder, report: &mut Report) {
        dict.iter_mut().for_each(|(_, o)| go(o, finder, report));
    }
    // Only what is still used: what was in the pages that are pictures now is counted already.
    doc.prune_objects();
    doc.objects.values_mut().for_each(|o| go(o, finder, report));
}
