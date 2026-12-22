//! Smaller PDFs: large photos are made the size a page needs, and the rest is packed.
use image::codecs::jpeg::{JpegDecoder, JpegEncoder};
use image::{DynamicImage, ImageDecoder, ImageEncoder, imageops::FilterType};
use lopdf::{Dictionary, Document, Object, Stream};

/// Longest side of a picture: a whole A4 page at 150 dots per inch.
const SIDE: u32 = 1754;
const QUALITY: u8 = 72;
/// What a picture may take once unpacked.
const MAX_PICTURE: usize = 400 * 1024 * 1024;

pub fn shrink(doc: &mut Document) {
    let pictures: Vec<_> = doc
        .objects
        .iter()
        .filter(|(_, o)| {
            o.as_stream()
                .is_ok_and(|s| is(&s.dict, b"Subtype", b"Image"))
        })
        .map(|(id, _)| *id)
        .collect();
    for id in pictures {
        let small = doc
            .get_object(id)
            .ok()
            .and_then(|o| smaller(doc, o.as_stream().ok()?));
        if let Some(small) = small {
            doc.objects.insert(id, Object::Stream(small));
        }
    }
    doc.prune_objects();
    doc.compress();
}

fn is(d: &Dictionary, key: &[u8], name: &[u8]) -> bool {
    d.get(key)
        .and_then(Object::as_name)
        .is_ok_and(|n| n == name)
}

/// The number of colors of a picture that can be made a JPEG as it is.
fn colors(doc: &Document, d: &Dictionary) -> Option<u8> {
    let space = doc.dereference(d.get(b"ColorSpace").ok()?).ok()?.1;
    match space {
        Object::Name(n) if n == b"DeviceRGB" => Some(3),
        Object::Name(n) if n == b"DeviceGray" => Some(1),
        Object::Array(a) if a.first()?.as_name().ok()? == b"ICCBased" => {
            let profile = doc.dereference(a.get(1)?).ok()?.1.as_stream().ok()?;
            match profile.dict.get(b"N").ok()?.as_i64().ok()? {
                n @ (1 | 3) => Some(n as u8),
                _ => None,
            }
        }
        _ => None,
    }
}

fn smaller(doc: &Document, s: &Stream) -> Option<Stream> {
    let d = &s.dict;
    // What gives the numbers another meaning.
    if d.has(b"Decode") || d.has(b"Mask") || d.has(b"ImageMask") || d.has(b"SMaskInData") {
        return None;
    }
    let number = |key: &[u8]| doc.dereference(d.get(key).ok()?).ok()?.1.as_i64().ok();
    if number(b"BitsPerComponent")? != 8 {
        return None;
    }
    let colors = colors(doc, d)?;
    let (w, h) = (number(b"Width")? as u32, number(b"Height")? as u32);
    let filters = s.filters().ok()?;
    let photo = filters.as_slice() == [b"DCTDecode"];
    let img = if photo {
        let decoder = JpegDecoder::new(std::io::Cursor::new(&s.content)).ok()?;
        if decoder.total_bytes() > MAX_PICTURE as u64 || decoder.dimensions() != (w, h) {
            return None;
        }
        DynamicImage::from_decoder(decoder).ok()?
    } else {
        let bytes = s.decompressed_content_with_limit(MAX_PICTURE).ok()?;
        let len = u64::from(w) * u64::from(h) * u64::from(colors);
        if filters.contains(&b"DCTDecode".as_slice()) || bytes.len() as u64 != len {
            return None;
        }
        match colors {
            1 => DynamicImage::ImageLuma8(image::GrayImage::from_raw(w, h, bytes)?),
            _ => DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, bytes)?),
        }
    };
    if img.color().channel_count() != colors {
        return None;
    }
    let img = if w.max(h) > SIDE {
        img.resize(SIDE, SIDE, FilterType::Lanczos3)
    } else {
        img
    };
    let mut content = Vec::new();
    JpegEncoder::new_with_quality(&mut content, QUALITY)
        .write_image(
            img.as_bytes(),
            img.width(),
            img.height(),
            img.color().into(),
        )
        .ok()?;
    // A drawing packs well as it is, and a JPEG would blur it: only for a clear gain.
    let least = if photo { 0.85 } else { 0.5 };
    if content.len() as f64 > s.content.len() as f64 * least {
        return None;
    }
    let mut dict = d.clone();
    dict.remove(b"DecodeParms");
    dict.set("Filter", "DCTDecode");
    dict.set("Width", i64::from(img.width()));
    dict.set("Height", i64::from(img.height()));
    dict.set("Length", content.len() as i64);
    Some(Stream::new(dict, content).with_compression(false))
}
