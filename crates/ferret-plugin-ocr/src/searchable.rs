//! The same document with its text under it, not seen: it can be searched, selected and copied.
use std::collections::BTreeMap;
use std::path::Path;

use ferret_plugin_sdk::tr;
use image::codecs::jpeg::JpegDecoder;
use image::metadata::Orientation;
use image::{ExtendedColorType, ImageDecoder, RgbImage};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use crate::alphabet::turned;
use crate::find::Told;

/// The longest side of a sheet, in points, for a picture: that of an A4.
const SHEET: f32 = 842.0;
/// Its name among the letters of a page. Nobody else calls one like this.
const FONT: &str = "FerretText";
/// Every letter of Courier is as wide as this part of its height.
const WIDE: f32 = 0.6;
/// The first code that is not the space.
const FIRST: u8 = 33;

/// How many codes there are after the space.
const CODES: usize = 256 - FIRST as usize;

/// The codes of the letters that a document has. They are only for who reads the text, and
/// so there can be any letter in them. A Chinese one has more than fit in one font.
#[derive(Default)]
struct Letters(BTreeMap<char, usize>);

impl Letters {
    /// The font of a letter and its code there. A space has the font of what goes before it.
    fn code(&mut self, c: char, last: usize) -> (usize, u8) {
        if c.is_whitespace() {
            return (last, b' ');
        }
        let next = self.0.len();
        let n = *self.0.entry(c).or_insert(next);
        let code = u8::try_from(n % CODES + usize::from(FIRST)).unwrap_or(b' ');
        (n / CODES, code)
    }

    /// Each font by its name.
    fn fonts(&self, doc: &mut Document) -> Vec<(String, ObjectId)> {
        let mut all: Vec<(usize, char)> = self.0.iter().map(|(c, n)| (*n, *c)).collect();
        all.sort_unstable();
        let some = all.chunks(CODES).enumerate();
        some.map(|(i, letters)| (format!("{FONT}{i}"), font(doc, letters)))
            .collect()
    }
}

fn font(doc: &mut Document, letters: &[(usize, char)]) -> ObjectId {
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         /CMapName /FerretText def /CMapType 2 def\n\
         1 begincodespacerange <00> <FF> endcodespacerange\n",
    );
    let mut all = vec![(usize::from(b' '), ' ')];
    all.extend(
        letters
            .iter()
            .map(|(n, c)| (n % CODES + usize::from(FIRST), *c)),
    );
    for some in all.chunks(100) {
        map += &format!("{} beginbfchar\n", some.len());
        for (code, c) in some {
            let units: String = c
                .encode_utf16(&mut [0; 2])
                .iter()
                .map(|u| format!("{u:04X}"))
                .collect();
            map += &format!("<{code:02X}> <{units}>\n");
        }
        map += "endbfchar\n";
    }
    map += "endcmap CMapName currentdict /CMap defineresource pop end end";
    let map = doc.add_object(Stream::new(dictionary! {}, map.into_bytes()));
    let widths = vec![Object::Integer((WIDE * 1000.0) as i64); 224];
    doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier",
        "FirstChar" => 32, "LastChar" => 255, "Widths" => widths,
        "ToUnicode" => map,
    })
}

/// A line that is read from the right is written in a page as it is seen, from the left:
/// those who read the page turn it round.
fn as_seen(text: &str) -> String {
    let from_the_right = |c: char| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}');
    if text.chars().any(from_the_right) {
        turned(text)
    } else {
        text.to_owned()
    }
}

/// How a page is seen: its corner of above at the left, and where its sides go.
struct View {
    corner: [f32; 2],
    right: [f32; 2],
    down: [f32; 2],
}

impl View {
    /// Of an area as `[left, bottom, right, top]` that is turned to the right.
    fn of([x0, y0, x1, y1]: [f32; 4], turned: i64) -> Self {
        let (w, h) = (x1 - x0, y1 - y0);
        let (corner, right, down) = match turned.rem_euclid(360) {
            90 => ([x0, y0], [0.0, h], [w, 0.0]),
            180 => ([x1, y0], [-w, 0.0], [0.0, h]),
            270 => ([x1, y1], [0.0, -h], [-w, 0.0]),
            _ => ([x0, y1], [w, 0.0], [0.0, -h]),
        };
        Self {
            corner,
            right,
            down,
        }
    }

    /// The orders that write the lines where they are, without painting them.
    fn write(&self, told: &Told, letters: &mut Letters) -> String {
        let long = |[x, y]: [f32; 2]| x.hypot(y);
        let (across, high) = (long(self.right), long(self.down));
        let mut out = String::from("q BT 3 Tr\n");
        for ([x, y, w, h], text) in &told.places {
            let count = text.chars().count() as f32;
            // Letters go down a little from their line.
            let size = (h * high * 0.8).max(1.0);
            let base = y + h * 0.8;
            let at = |i: usize| self.corner[i] + self.right[i] * x + self.down[i] * base;
            let stretch = (w * across / (count * WIDE)).max(0.1);
            let [a, b] = self.right.map(|n| n / across * stretch);
            let [c, d] = self.down.map(|n| -n / high * size);
            out += &format!("{a:.4} {b:.4} {c:.4} {d:.4} {:.2} {:.2} Tm", at(0), at(1));
            let mut now = None;
            for letter in as_seen(text).chars() {
                let (font, code) = letters.code(letter, now.unwrap_or(0));
                if now != Some(font) {
                    out += if now.is_some() { "> Tj" } else { "" };
                    out += &format!(" /{FONT}{font} 1 Tf <");
                    now = Some(font);
                }
                out += &format!("{code:02X}");
            }
            out += if now.is_some() { "> Tj\n" } else { "\n" };
        }
        out + "ET Q\n"
    }
}

/// What a page has of its own or from those over it.
fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut dict = doc.get_dictionary(page).ok()?;
    // Those that go round in circles have an end.
    for _ in 0..50 {
        if let Ok(found) = dict.get(key) {
            return doc.dereference(found).ok().map(|(_, o)| o);
        }
        dict = doc
            .get_dictionary(dict.get(b"Parent").ok()?.as_reference().ok()?)
            .ok()?;
    }
    None
}

fn area(doc: &Document, page: ObjectId, key: &[u8]) -> Option<[f32; 4]> {
    let sides = inherited(doc, page, key)?.as_array().ok()?;
    let number = |i: usize| {
        let (_, n) = doc.dereference(sides.get(i)?).ok()?;
        n.as_float().ok()
    };
    let (a, b, c, d) = (number(0)?, number(1)?, number(2)?, number(3)?);
    Some([a.min(c), b.min(d), a.max(c), b.max(d)])
}

fn view(doc: &Document, page: ObjectId) -> View {
    let whole = area(doc, page, b"MediaBox").unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let seen = area(doc, page, b"CropBox")
        .map(|c| {
            [
                c[0].max(whole[0]),
                c[1].max(whole[1]),
                c[2].min(whole[2]),
                c[3].min(whole[3]),
            ]
        })
        .filter(|c| c[2] > c[0] && c[3] > c[1]);
    let turned = inherited(doc, page, b"Rotate").and_then(|r| r.as_i64().ok());
    View::of(seen.unwrap_or(whole), turned.unwrap_or(0))
}

/// Whether a page has letters already, and not only pictures of them.
pub fn has_text(doc: &Document, number: u32) -> bool {
    doc.extract_text(&[number])
        .is_ok_and(|t| t.chars().filter(|c| c.is_alphanumeric()).count() > 8)
}

pub fn open(bytes: &[u8], lang: &str) -> Result<Document, String> {
    let doc = Document::load_mem(bytes).map_err(|e| e.to_string())?;
    if doc.is_encrypted() || doc.was_encrypted() {
        return Err(tr(
            lang,
            "It has a password: save a copy without it first",
            "Tiene contraseña: guarda antes una copia sin ella",
        )
        .into());
    }
    Ok(doc)
}

/// Puts under each page, by its number from 1, what was read in it.
pub fn write_in(doc: &mut Document, told: &BTreeMap<u32, Told>) -> Result<Vec<u8>, String> {
    let mut letters = Letters::default();
    let pages = doc.get_pages();
    let mut texts = Vec::new();
    for (number, told) in told {
        if let Some(page) = pages.get(number) {
            texts.push((*page, view(doc, *page).write(told, &mut letters)));
        }
    }
    let new = letters.fonts(doc);
    // What was there can leave the paper turned or moved.
    let before = doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec()));
    for (page, text) in texts {
        let text = [b"\nQ\n", text.as_bytes()].concat();
        let after = doc.add_object(Stream::new(dictionary! {}, text));
        let mut all = vec![Object::Reference(before)];
        let old = doc.get_page_contents(page);
        all.extend(old.into_iter().map(Object::Reference));
        all.push(Object::Reference(after));

        let resources = inherited(doc, page, b"Resources").and_then(|r| r.as_dict().ok());
        let mut resources = resources.cloned().unwrap_or_default();
        let fonts = resources.get(b"Font").ok();
        let fonts = fonts.and_then(|f| doc.dereference(f).ok()?.1.as_dict().ok());
        let mut fonts: Dictionary = fonts.cloned().unwrap_or_default();
        for (name, font) in &new {
            fonts.set(name.as_str(), *font);
        }
        resources.set("Font", fonts);
        let page = doc.get_dictionary_mut(page).map_err(|e| e.to_string())?;
        page.set("Contents", all);
        page.set("Resources", resources);
    }
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// A JPEG that can go in a PDF as it is: standing up, and with colors that are not of a press.
fn as_it_is(bytes: &[u8]) -> Option<(u32, u32, &'static str)> {
    let mut decoder = JpegDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let standing = decoder.orientation().ok()? == Orientation::NoTransforms;
    let color = match decoder.original_color_type() {
        ExtendedColorType::Rgb8 => "DeviceRGB",
        ExtendedColorType::L8 => "DeviceGray",
        _ => return None,
    };
    let (w, h) = decoder.dimensions();
    standing.then_some((w, h, color))
}

/// A document with a page for each picture, still without its text.
#[derive(Default)]
pub struct Sheets(Vec<(Stream, f32, f32)>);

impl Sheets {
    /// `seen` is the picture of `path` as it was read.
    pub fn push(&mut self, path: &Path, seen: &RgbImage) -> Result<(), String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let own = as_it_is(&bytes).filter(|(w, h, _)| (*w, *h) == seen.dimensions());
        let (w, h) = seen.dimensions();
        let mut dict = dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "BitsPerComponent" => 8,
            "Width" => i64::from(w), "Height" => i64::from(h),
            "ColorSpace" => own.map_or("DeviceRGB", |o| o.2),
        };
        let stream = if own.is_some() {
            dict.set("Filter", "DCTDecode");
            Stream::new(dict, bytes).with_compression(false)
        } else if bytes.starts_with(&[0xFF, 0xD8]) {
            // It was a photo: without losing nothing it would be many times larger.
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92)
                .encode_image(seen)
                .map_err(|e| e.to_string())?;
            dict.set("Filter", "DCTDecode");
            Stream::new(dict, jpeg).with_compression(false)
        } else {
            let mut stream = Stream::new(dict, seen.as_raw().clone());
            stream.compress().map_err(|e| e.to_string())?;
            stream
        };
        let by = SHEET / w.max(h).max(1) as f32;
        self.0.push((stream, w as f32 * by, h as f32 * by));
        Ok(())
    }

    pub fn document(self) -> Document {
        let mut doc = Document::with_version("1.5");
        let tree = doc.new_object_id();
        let mut kids = Vec::new();
        for (picture, w, h) in self.0 {
            let picture = doc.add_object(picture);
            let draw = format!("{w} 0 0 {h} 0 0 cm /P Do");
            let draw = doc.add_object(Stream::new(dictionary! {}, draw.into_bytes()));
            kids.push(Object::Reference(doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => tree,
                "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
                "Resources" => dictionary! { "XObject" => dictionary! { "P" => picture } },
                "Contents" => draw,
            })));
        }
        let count = kids.len() as i64;
        let pages = dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count };
        doc.objects.insert(tree, pages.into());
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", catalog);
        doc
    }
}
