//! The pictures that design files carry so that they can be looked at.

use std::io::{Cursor, Read};

use base64::Engine;
use image::{DynamicImage, GrayImage, ImageFormat, ImageReader, Limits};

/// The most pictures taken from one file.
const MOST: usize = 24;
const MAX_ENTRY: u64 = 64 * 1024 * 1024;

fn decode(data: &[u8], format: ImageFormat) -> Option<DynamicImage> {
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// The thumbnails of Adobe, in the XMP description of the file: JPEG written in base64. The
/// bigger ones first.
pub fn thumbnails(data: &[u8]) -> Vec<DynamicImage> {
    const OPEN: &[u8] = b"<xmpGImg:image>";
    let mut found: Vec<DynamicImage> = Vec::new();
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut rest = data;
    while let Some(at) = find(rest, OPEN) {
        rest = &rest[at + OPEN.len()..];
        let Some(end) = find(rest, b"</xmpGImg:image>") else {
            break;
        };
        let text = String::from_utf8_lossy(&rest[..end]);
        // The line breaks are written as entities.
        let clean: String = text
            .replace("&#xA;", "")
            .replace("&#10;", "")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        rest = &rest[end..];
        let Ok(jpeg) = base64::engine::general_purpose::STANDARD.decode(clean) else {
            continue;
        };
        // InDesign repeats them each time it saves the description.
        if !seen.contains(&jpeg)
            && let Some(picture) = decode(&jpeg, ImageFormat::Jpeg)
        {
            found.push(picture);
            seen.push(jpeg);
        }
        if found.len() >= MOST {
            break;
        }
    }
    found.sort_by_key(|p| std::cmp::Reverse(u64::from(p.width()) * u64::from(p.height())));
    found
}

/// The picture of a ZIP under one of these names.
pub fn zipped(data: &[u8], names: &[&str]) -> Option<DynamicImage> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).ok()?;
    names.iter().find_map(|name| {
        let entry = zip.by_name(name).ok()?;
        let mut png = Vec::new();
        entry.take(MAX_ENTRY).read_to_end(&mut png).ok()?;
        decode(&png, ImageFormat::Png)
    })
}

/// The TIFF of an EPS written for DOS and Windows, which puts it beside the program.
pub fn eps_tiff(data: &[u8]) -> Option<DynamicImage> {
    if !data.starts_with(b"\xc5\xd0\xd3\xc6") {
        return None;
    }
    let long = |at: usize| {
        let b = data.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let (start, length) = (long(20)?, long(24)?);
    if length == 0 {
        return None;
    }
    decode(
        data.get(start..start.checked_add(length)?)?,
        ImageFormat::Tiff,
    )
}

/// The preview written as text between the comments of an EPS, in grays or black and white.
pub fn eps_epsi(data: &[u8]) -> Option<DynamicImage> {
    let at = find(data, b"%%BeginPreview:")?;
    let text = &data[at..];
    let end = find(text, b"%%EndPreview")?;
    let text = String::from_utf8_lossy(&text[..end]);
    let mut lines = text.lines();
    let mut head = lines.next()?.split_once(':')?.1.split_whitespace();
    let mut number = || head.next()?.parse::<u32>().ok();
    let (width, height, depth) = (number()?, number()?, number()?);
    if width == 0 || height == 0 || width > 4096 || height > 4096 || ![1, 2, 4, 8].contains(&depth)
    {
        return None;
    }
    let digits: Vec<u8> = lines
        .flat_map(|l| l.trim_start_matches('%').chars())
        .filter_map(|c| c.to_digit(16).map(|d| d as u8))
        .collect();
    let row = (width * depth).div_ceil(8) as usize;
    let bytes: Vec<u8> = digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|d| d[0] << 4 | d[1])
        .collect();
    if bytes.len() < row * height as usize {
        return None;
    }
    let most = (1u32 << depth) - 1;
    let picture = GrayImage::from_fn(width, height, |x, y| {
        let bit = x * depth;
        let byte = bytes[y as usize * row + (bit / 8) as usize];
        let value = u32::from(byte >> (8 - depth - bit % 8)) & most;
        // The more, the darker: it is ink.
        image::Luma([(255 - value * 255 / most) as u8])
    });
    Some(picture.into())
}
