//! How a photo was taken: the camera, the lens and the light.
use std::io::Cursor;

use exif::experimental::Writer;
use exif::{Context, Exif, Field, In, Reader, Tag, Value};
use ferret_plugin_sdk::{PreviewBlock, tr};
use image::metadata::Orientation;

/// What is taken to the copies as JPEG, besides how it stands.
const KEPT: [Tag; 9] = [
    Tag::Make,
    Tag::Model,
    Tag::DateTimeOriginal,
    Tag::ExposureTime,
    Tag::FNumber,
    Tag::PhotographicSensitivity,
    Tag::FocalLength,
    Tag::FocalLengthIn35mmFilm,
    Tag::LensModel,
];

/// The places of the file that say it, the best one first.
pub struct Taken(Vec<Exif>);

/// Olympus and Panasonic changed the number after the byte order mark.
pub fn as_tiff(head: &mut [u8]) {
    match head.get(..4) {
        Some(b"IIRO" | b"IIRS" | b"IIU\0") => head[2..4].copy_from_slice(&[42, 0]),
        Some(b"MMOR") => head[2..4].copy_from_slice(&[0, 42]),
        _ => {}
    }
}

/// The small TIFF in one of the boxes of a CR3.
pub fn canon_box<'a>(head: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let at = head.windows(4).position(|w| w == name)?;
    let size = head.get(at.checked_sub(4)?..at)?;
    let size = u32::from_be_bytes(size.try_into().ok()?) as usize;
    let end = (at - 4).saturating_add(size).clamp(at + 4, head.len());
    head.get(at + 4..end)
}

impl Taken {
    pub fn read(mut bytes: Vec<u8>, picture: Option<Vec<u8>>) -> Self {
        let read = |raw: Vec<u8>| {
            let mut reader = Reader::new();
            reader.continue_on_error(true);
            let exif = reader.read_raw(raw);
            exif.or_else(|e| e.distill_partial_result(|_| {})).ok()
        };
        let mut all = Vec::new();
        if bytes.get(4..8) == Some(b"ftyp") {
            let head = &bytes[..bytes.len().min(1 << 20)];
            let boxes = [b"CMT1", b"CMT2"].map(|name| canon_box(head, name));
            all.extend(boxes.into_iter().flatten().map(|b| read(b.to_vec())));
        } else {
            as_tiff(&mut bytes);
            if matches!(bytes.get(..4), Some(b"II*\0" | b"MM\0*")) {
                all.push(read(bytes));
            }
        }
        all.push(picture.and_then(read));
        Self(all.into_iter().flatten().collect())
    }

    /// Canon has those of the photo where others have those of the file, and only their
    /// number tells them.
    fn field(&self, tag: Tag) -> Option<&Field> {
        self.0.iter().find_map(|exif| {
            exif.get_field(tag, In::PRIMARY).or_else(|| {
                exif.fields()
                    .find(|f| f.ifd_num == In::PRIMARY && f.tag.number() == tag.number())
            })
        })
    }

    fn text(&self, tag: Tag) -> Option<String> {
        let Value::Ascii(parts) = &self.field(tag)?.value else {
            return None;
        };
        let text = String::from_utf8_lossy(parts.first()?);
        let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
        (!text.is_empty()).then(|| text.to_owned())
    }

    fn number(&self, tag: Tag) -> Option<f64> {
        let value = match &self.field(tag)?.value {
            Value::Rational(v) => v.first()?.to_f64(),
            other => f64::from(other.get_uint(0)?),
        };
        (value.is_finite() && value > 0.0).then_some(value)
    }

    pub fn blocks(&self, lang: &str) -> Vec<PreviewBlock> {
        let mut out = Vec::new();
        let mut say = |en, es, value: Option<String>| {
            out.extend(value.map(|v| PreviewBlock::field(tr(lang, en, es), v)));
        };
        let (make, model) = (self.text(Tag::Make), self.text(Tag::Model));
        let camera = match (make, model) {
            // `Canon` and `Canon EOS R5`: the maker is not said twice, nor what kind of company
            // it is.
            (Some(make), Some(model)) => {
                let first = make.split(' ').next().unwrap_or("");
                Some(if model.to_lowercase().starts_with(&first.to_lowercase()) {
                    model
                } else {
                    format!("{first} {model}")
                })
            }
            (make, model) => model.or(make),
        };
        say("Camera", "Cámara", camera);
        say("Lens", "Objetivo", self.text(Tag::LensModel));
        let decimal = |n: f64| {
            let n = ((n * 10.0).round() / 10.0).to_string();
            if lang == "es" { n.replace('.', ",") } else { n }
        };
        let exposure = self.number(Tag::ExposureTime).map(|s| {
            if s < 0.3 {
                format!("1/{} s", (1.0 / s).round())
            } else {
                format!("{} s", decimal(s))
            }
        });
        let light: Vec<String> = [
            exposure,
            self.number(Tag::FNumber)
                .map(|n| format!("f/{}", decimal(n))),
            self.number(Tag::PhotographicSensitivity)
                .map(|n| format!("ISO {n}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        say(
            "Exposure",
            "Exposición",
            (!light.is_empty()).then(|| light.join(" · ")),
        );
        let focal = self.number(Tag::FocalLength).map(|mm| {
            let whole = self.number(Tag::FocalLengthIn35mmFilm);
            match whole.filter(|w| (w - mm).abs() >= 1.0) {
                Some(w) => format!(
                    "{} mm ({} {w} mm)",
                    decimal(mm),
                    tr(lang, "as one of", "como uno de")
                ),
                None => format!("{} mm", decimal(mm)),
            }
        });
        say("Focal length", "Distancia focal", focal);
        // `2026:12:28 10:20:30`
        let date = self
            .text(Tag::DateTimeOriginal)
            .filter(|d| !d.starts_with("0000"));
        say("Taken", "Tomada", date.map(|d| d.replacen(':', "-", 2)));
        out
    }

    /// The same for a JPEG, so that it stands up and has its date.
    pub fn exif(&self, orientation: Option<Orientation>) -> Option<Vec<u8>> {
        let kept = KEPT.iter().filter_map(|tag| {
            Some(Field {
                tag: *tag,
                ifd_num: In::PRIMARY,
                value: self.field(*tag)?.value.clone(),
            })
        });
        let mut fields: Vec<Field> = kept.collect();
        fields.extend(orientation.map(|o| Field {
            tag: Tag(Context::Tiff, Tag::Orientation.number()),
            ifd_num: In::PRIMARY,
            value: Value::Short(vec![u16::from(o.to_exif())]),
        }));
        if fields.is_empty() {
            return None;
        }
        let mut writer = Writer::new();
        fields.iter().for_each(|f| writer.push_field(f));
        let mut out = Cursor::new(Vec::new());
        writer.write(&mut out, false).ok()?;
        Some(out.into_inner())
    }
}
