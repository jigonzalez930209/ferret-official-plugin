//! What a photo has and does not show. The picture itself is not touched.
use exif::{In, Tag};
use ferret_plugin_sdk::tr;

use crate::Report;

/// Only how it has to be turned.
fn turned(orientation: u16) -> Vec<u8> {
    let mut out = b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    out.extend(orientation.to_be_bytes());
    out.extend([0; 6]);
    out
}

/// Writes down what the hidden data says, and gives how it is turned.
fn hidden(raw: &[u8], report: &mut Report, lang: &str) -> Option<u16> {
    let exif = exif::Reader::new().read_raw(raw.to_vec()).ok()?;
    let said = |tag| {
        let field = exif.get_field(tag, In::PRIMARY)?;
        let text = field.display_value().to_string();
        let text = text
            .trim_matches(|c: char| c == '"' || c.is_whitespace())
            .to_owned();
        (!text.is_empty()).then_some(text)
    };
    if exif.get_field(Tag::GPSLatitude, In::PRIMARY).is_some() {
        report.hidden(
            tr(lang, "Where it was taken", "Dónde se hizo"),
            tr(lang, "The exact place", "El lugar exacto"),
        );
    }
    for (name, tags) in [
        (
            tr(lang, "When it was taken", "Cuándo se hizo"),
            &[Tag::DateTimeOriginal, Tag::DateTime][..],
        ),
        (tr(lang, "Camera", "Cámara"), &[Tag::Model, Tag::Make]),
        (
            tr(lang, "Number of the camera", "Número de la cámara"),
            &[Tag::BodySerialNumber],
        ),
        (
            tr(lang, "Author", "Autor"),
            &[Tag::Artist, Tag::CameraOwnerName, Tag::Copyright],
        ),
        (tr(lang, "Program", "Programa"), &[Tag::Software]),
    ] {
        if let Some(text) = tags.iter().find_map(|t| said(*t)) {
            report.hidden(name, &text);
        }
    }
    let field = exif.get_field(Tag::Orientation, In::PRIMARY)?;
    field
        .value
        .get_uint(0)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|n| (2..=8).contains(n))
}

fn other(report: &mut Report, lang: &str) {
    report.hidden(
        tr(lang, "Notes of programs", "Notas de programas"),
        tr(lang, "Yes", "Sí"),
    );
}

/// None when it is not one of these, or it is damaged.
pub fn clean(bytes: &[u8], report: &mut Report, lang: &str) -> Option<Vec<u8>> {
    if bytes.starts_with(b"\xff\xd8") {
        jpeg(bytes, report, lang)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(bytes, report, lang)
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        webp(bytes, report, lang)
    } else {
        None
    }
}

fn jpeg(bytes: &[u8], report: &mut Report, lang: &str) -> Option<Vec<u8>> {
    let mut out = bytes[..2].to_vec();
    let mut at = 2;
    loop {
        while bytes.get(at..at + 2)? == [0xff, 0xff] {
            at += 1;
        }
        let [0xff, mark] = bytes.get(at..at + 2)? else {
            return None;
        };
        let len = usize::from(u16::from_be_bytes(
            bytes.get(at + 2..at + 4)?.try_into().ok()?,
        ));
        let whole = bytes.get(at..at + 2 + len.max(2))?;
        let body = &whole[4..];
        let keep = match mark {
            0xe1 => {
                match body.strip_prefix(b"Exif\0\0") {
                    Some(raw) => {
                        if let Some(n) = hidden(raw, report, lang) {
                            let own = turned(n);
                            out.extend([0xff, 0xe1]);
                            out.extend((own.len() as u16 + 8).to_be_bytes());
                            out.extend(b"Exif\0\0");
                            out.extend(own);
                        }
                    }
                    None => other(report, lang),
                }
                false
            }
            // Only that of its colors.
            0xe2 => body.starts_with(b"ICC_PROFILE\0"),
            // What the format itself is, and how its colors are kept.
            0xe0 | 0xee => true,
            0xe3..=0xef | 0xfe => {
                other(report, lang);
                false
            }
            _ => true,
        };
        if keep {
            out.extend(whole);
        }
        at += whole.len();
        if *mark == 0xda {
            break;
        }
    }
    // The picture, up to its end: phones put a video or a second picture after it.
    let start = at;
    loop {
        let next = at + bytes.get(at..)?.iter().position(|b| *b == 0xff)?;
        match bytes.get(next + 1)? {
            0xd9 => {
                out.extend(&bytes[start..next + 2]);
                if bytes.len() > next + 2 {
                    report.hidden(
                        tr(lang, "After the picture", "Después de la imagen"),
                        tr(
                            lang,
                            "Another file (a video, or a second picture)",
                            "Otro archivo (un vídeo o una segunda imagen)",
                        ),
                    );
                }
                return Some(out);
            }
            0x00 | 0xd0..=0xd7 | 0xff => at = next + 1,
            // Those that come in many passes have more tables between them.
            _ => {
                let len = usize::from(u16::from_be_bytes(
                    bytes.get(next + 2..next + 4)?.try_into().ok()?,
                ));
                at = next + 2 + len.max(2);
            }
        }
    }
}

fn png(bytes: &[u8], report: &mut Report, lang: &str) -> Option<Vec<u8>> {
    let mut out = bytes[..8].to_vec();
    let mut at = 8;
    loop {
        let len = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let whole = bytes.get(at..at.checked_add(len)?.checked_add(12)?)?;
        let (kind, body) = (&whole[4..8], &whole[8..8 + len]);
        match kind {
            b"eXIf" => {
                if let Some(n) = hidden(body, report, lang) {
                    let own = turned(n);
                    let mut part = b"eXIf".to_vec();
                    part.extend(&own);
                    out.extend((own.len() as u32).to_be_bytes());
                    out.extend(&part);
                    out.extend(crc(&part).to_be_bytes());
                }
            }
            b"tEXt" | b"zTXt" | b"iTXt" | b"tIME" | b"caBX" => other(report, lang),
            // Those that everybody knows, and those of animations.
            b"IHDR" | b"PLTE" | b"IDAT" | b"IEND" | b"tRNS" | b"gAMA" | b"cHRM" | b"sRGB"
            | b"iCCP" | b"sBIT" | b"bKGD" | b"pHYs" | b"cICP" | b"mDCV" | b"cLLI" | b"acTL"
            | b"fcTL" | b"fdAT" => out.extend(whole),
            _ => other(report, lang),
        }
        at += whole.len();
        if kind == b"IEND" {
            if bytes.len() > at {
                other(report, lang);
            }
            return Some(out);
        }
    }
}

fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |mut n, b| {
        n ^= u32::from(*b);
        for _ in 0..8 {
            n = if n & 1 == 1 {
                n >> 1 ^ 0xedb8_8320
            } else {
                n >> 1
            };
        }
        n
    })
}

fn webp(bytes: &[u8], report: &mut Report, lang: &str) -> Option<Vec<u8>> {
    let end = (u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize).checked_add(8)?;
    let all = bytes.get(..end)?;
    if bytes.len() > end + 1 {
        other(report, lang);
    }
    let mut out = bytes[..12].to_vec();
    let (mut at, mut flags) = (12, None);
    while let Some(head) = all.get(at..at + 8) {
        let len = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let body = all.get(at + 8..(at + 8).checked_add(len)?)?;
        let next = (at + 8 + len).next_multiple_of(2);
        match &head[..4] {
            b"EXIF" => {
                let raw = body.strip_prefix(b"Exif\0\0").unwrap_or(body);
                if let Some(n) = hidden(raw, report, lang) {
                    let own = turned(n);
                    out.extend(b"EXIF");
                    out.extend((own.len() as u32).to_le_bytes());
                    out.extend(own);
                    if let Some(place) = flags {
                        let flag: &mut u8 = out.get_mut::<usize>(place)?;
                        *flag |= 8;
                    }
                }
            }
            b"VP8X" => {
                flags = Some(out.len() + 8);
                out.extend(all.get(at..next.min(all.len()))?);
                // It says whether there is hidden data.
                let place = out.len() - (next.min(all.len()) - at - 8);
                *out.get_mut::<usize>(place)? &= !(8 | 4);
            }
            b"VP8 " | b"VP8L" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP" => {
                out.extend(all.get(at..next.min(all.len()))?);
            }
            _ => other(report, lang),
        }
        at = next;
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Some(out)
}
