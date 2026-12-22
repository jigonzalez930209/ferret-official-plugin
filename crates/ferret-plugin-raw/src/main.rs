#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, image_frame, read_limited, run_preview_plugin};
use image::codecs::jpeg::JpegDecoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder};

const MAX_BYTES: u64 = 512 * 1024 * 1024;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = read_limited(file, MAX_BYTES, "This photo")?;
    let mut candidates = jpegs(&bytes);
    candidates.sort_by_key(|j| std::cmp::Reverse(j.pixels));
    let (img, own_orientation) = candidates
        .iter()
        .find_map(|j| decode(&bytes[j.start..j.end]))
        .ok_or("No embedded JPEG preview found in this RAW file")?;
    let mut img = img;
    if let Some(orientation) = own_orientation.or_else(|| file_orientation(&bytes)) {
        img.apply_orientation(orientation);
    }
    let size = format!("{} × {} px", img.width(), img.height());
    Ok(Response {
        blocks: vec![PreviewBlock::field("Embedded preview", size)],
        frames: vec![image_frame("raw", 0, img, None)?],
        ..Default::default()
    })
}

fn decode(jpeg: &[u8]) -> Option<(DynamicImage, Option<Orientation>)> {
    let mut decoder = JpegDecoder::new(Cursor::new(jpeg)).ok()?;
    let orientation = decoder
        .exif_metadata()
        .ok()
        .flatten()
        .and_then(|exif| Orientation::from_exif_chunk(&exif));
    Some((DynamicImage::from_decoder(decoder).ok()?, orientation))
}

/// The orientation the camera wrote for the photo itself: most RAW formats are TIFF
/// files, and CR3 keeps a small TIFF in its `CMT1` box.
fn file_orientation(bytes: &[u8]) -> Option<Orientation> {
    if bytes.get(4..8) == Some(b"ftyp") {
        let head = &bytes[..bytes.len().min(1 << 20)];
        let at = head.windows(4).position(|w| w == b"CMT1")?;
        return Orientation::from_exif_chunk(&head[at + 4..]);
    }
    let mut head = bytes[..bytes.len().min(1 << 20)].to_vec();
    // Olympus and Panasonic changed the number after the byte order mark.
    match head.get(..4)? {
        b"IIRO" | b"IIRS" | b"IIU\0" => head[2..4].copy_from_slice(&[42, 0]),
        b"MMOR" => head[2..4].copy_from_slice(&[0, 42]),
        _ => {}
    }
    Orientation::from_exif_chunk(&head)
}

struct Jpeg {
    start: usize,
    end: usize,
    pixels: u64,
}

/// Every complete, ordinary JPEG in the file. The thumbnail inside a JPEG's own EXIF
/// block is not its end, and the sensor data of some cameras is a lossless JPEG that is
/// not a picture.
fn jpegs(bytes: &[u8]) -> Vec<Jpeg> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(p) = find(&bytes[i..], &[0xFF, 0xD8, 0xFF]) {
        let start = i + p;
        match parse(&bytes[start..]) {
            Some((len, pixels)) => {
                if pixels > 0 {
                    out.push(Jpeg {
                        start,
                        end: start + len,
                        pixels,
                    });
                }
                i = start + len;
            }
            None => i = start + 2,
        }
    }
    out
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Walks the segments of the JPEG at the start of `b`: its length, and its pixels
/// (0 when it is not a kind that can be shown).
fn parse(b: &[u8]) -> Option<(usize, u64)> {
    let mut i = 2;
    let mut pixels = 0;
    loop {
        if *b.get(i)? != 0xFF {
            return None;
        }
        let marker = *b.get(i + 1)?;
        match marker {
            0xFF => {
                i += 1;
                continue;
            }
            0xD9 => return Some((i + 2, pixels)),
            0x01 | 0xD0..=0xD7 => {
                i += 2;
                continue;
            }
            0x00 | 0xD8 => return None,
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]));
        if len < 2 {
            return None;
        }
        // Baseline, extended and progressive: the ones people see.
        if matches!(marker, 0xC0..=0xC2) {
            let side = |at| {
                Some(u64::from(u16::from_be_bytes([
                    *b.get(at)?,
                    *b.get(at + 1)?,
                ])))
            };
            pixels = side(i + 5)? * side(i + 7)?;
        }
        i += 2 + len;
        if marker == 0xDA {
            // Compressed data: up to a marker that is not stuffing or a restart.
            loop {
                let next = b.get(i..)?.iter().position(|x| *x == 0xFF)?;
                i += next;
                match *b.get(i + 1)? {
                    0x00 | 0xD0..=0xD7 => i += 2,
                    0xFF => i += 1,
                    _ => break,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbImage::from_fn(w, h, |x, y| image::Rgb([x as u8, y as u8, 7]))
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
            .unwrap();
        out
    }

    fn preview(name: &str, content: &[u8]) -> Result<(u32, u32), String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        let resp = render(&path, false)?;
        Ok((resp.frames[0].width, resp.frames[0].height))
    }

    #[test]
    fn thumbnail_inside_the_preview_does_not_cut_it() {
        let thumb = jpeg(16, 12);
        let big = jpeg(64, 48);
        // SOI, an APP1 segment holding a whole thumbnail, the rest of the big one.
        let mut nested = vec![0xFF, 0xD8, 0xFF, 0xE1];
        nested.extend_from_slice(&(thumb.len() as u16 + 2).to_be_bytes());
        nested.extend_from_slice(&thumb);
        nested.extend_from_slice(&big[2..]);
        let raw = [b"RAWDATA", &thumb[..], b"..", &nested, b"\xFF\xD8\xFFjunk"].concat();
        assert_eq!(preview("a.nef", &raw).unwrap(), (64, 48));
        assert!(preview("b.nef", b"no pictures \xFF\xD8\xFF\xC0").is_err());
    }

    #[test]
    fn portrait_photos_stand_up() {
        // A TIFF with one entry: orientation 6 (rotate 90 degrees).
        let mut raw = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
        raw.extend_from_slice(&jpeg(64, 48));
        assert_eq!(preview("a.dng", &raw).unwrap(), (48, 64));
        raw[2..4].copy_from_slice(b"RO");
        assert_eq!(preview("a.orf", &raw).unwrap(), (48, 64));
    }
}
