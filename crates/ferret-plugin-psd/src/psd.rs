//! Photoshop files (PSD and PSB): the merged picture saved after the layers, or the
//! JPEG thumbnail when there is none that can be shown.
use image::{DynamicImage, RgbaImage};

use crate::bytes::Reader;
use crate::{Flat, MAX_PIXELS};

pub struct Header {
    pub big: bool,
    channels: usize,
    pub width: u32,
    pub height: u32,
    pub depth: u16,
    pub mode: u16,
}

/// The parts of the file, up to its merged picture.
pub struct Parts<'a> {
    pub head: Header,
    palette: &'a [u8],
    resources: &'a [u8],
    pub layers: &'a [u8],
    rest: Reader<'a>,
}

pub fn parts(data: &[u8]) -> Result<Parts<'_>, String> {
    let mut r = Reader::at(data, 4);
    let version = r.u16()?;
    r.take(6)?;
    let head = Header {
        big: version == 2,
        channels: usize::from(r.u16()?),
        height: r.u32()?,
        width: r.u32()?,
        depth: r.u16()?,
        mode: r.u16()?,
    };
    let len = r.size(false)?;
    let palette = r.take(len)?;
    let len = r.size(false)?;
    let resources = r.take(len)?;
    let len = r.size(head.big)?;
    let layers = r.take(len)?;
    Ok(Parts {
        head,
        palette,
        resources,
        layers,
        rest: r,
    })
}

pub fn flatten(data: &[u8]) -> Result<Flat, String> {
    let Parts {
        head,
        palette,
        resources,
        layers,
        rest: mut r,
    } = parts(data)?;
    let (count, transparent) = layer_count(layers, head.big);

    let merged = if u64::from(head.width) * u64::from(head.height) > MAX_PIXELS {
        Err("the picture is too big".to_owned())
    } else if has_merged(resources) == Some(false) {
        Err("it was saved without \"Maximize Compatibility\"".to_owned())
    } else {
        merged(&mut r, &head, palette, transparent)
    };
    let (image, note) = match merged {
        Ok(img) => (DynamicImage::ImageRgba8(img), None),
        Err(why) => (
            thumbnail(resources).ok_or_else(|| format!("No picture to show: {why}"))?,
            Some(format!("Small preview: {why}.")),
        ),
    };
    Ok(Flat {
        image,
        size: (head.width, head.height),
        layers: Some(count),
        note,
    })
}

/// Number of layers, and whether the merged picture's extra channel is transparency
/// (a negative count) rather than a saved selection.
fn layer_count(section: &[u8], big: bool) -> (usize, bool) {
    let Some(mut r) = layer_info(section, big) else {
        return (0, false);
    };
    let n = r.u16().unwrap_or(0) as i16;
    (usize::from(n.unsigned_abs()), n < 0)
}

/// Where the layers are described, from their count on.
pub fn layer_info(section: &[u8], big: bool) -> Option<Reader<'_>> {
    let mut r = Reader::at(section, 0);
    match r.size(big) {
        Ok(len) if len > 0 => Some(r),
        // 16 and 32-bit files keep their layers in a tagged block instead.
        _ => {
            for tag in [b"Lr16", b"Lr32", b"Layr"] {
                if let Some(at) = section.windows(4).position(|w| w == tag) {
                    let mut r = Reader::at(section, at + 4);
                    if r.size(big).is_ok_and(|len| len > 0) {
                        return Some(r);
                    }
                }
            }
            None
        }
    }
}

/// Finds an image resource by its number.
fn resource(resources: &[u8], wanted: &[u16]) -> Option<Vec<u8>> {
    let mut r = Reader::at(resources, 0);
    while r.take(4).ok()? == b"8BIM" {
        let id = r.u16().ok()?;
        let name = usize::from(r.u8().ok()?);
        // Name (with its length byte) and data are padded to even sizes.
        r.take(name + (name + 1) % 2).ok()?;
        let len = r.size(false).ok()?;
        let body = r.take(len).ok()?;
        if wanted.contains(&id) {
            return Some(body.to_vec());
        }
        r.take(len % 2).ok()?;
    }
    None
}

/// The version resource says whether the merged picture is real or a blank filler.
fn has_merged(resources: &[u8]) -> Option<bool> {
    resource(resources, &[1057])?.get(4).map(|b| *b != 0)
}

fn thumbnail(resources: &[u8]) -> Option<DynamicImage> {
    let body = resource(resources, &[1036])?;
    image::load_from_memory_with_format(body.get(28..)?, image::ImageFormat::Jpeg).ok()
}

fn merged(
    r: &mut Reader<'_>,
    head: &Header,
    palette: &[u8],
    transparent: bool,
) -> Result<RgbaImage, String> {
    // Bitmap, gray, indexed, RGB, CMYK, duotone.
    let colors = match head.mode {
        0 | 1 | 2 | 8 => 1,
        3 => 3,
        4 => 4,
        _ => return Err("its color mode is not supported".into()),
    };
    if head.channels < colors {
        return Err("it is damaged".into());
    }
    let (w, h) = (head.width as usize, head.height as usize);
    if w == 0 || h == 0 {
        return Err("it is empty".into());
    }
    let row = match head.depth {
        1 => w.div_ceil(8),
        8 => w,
        16 => w * 2,
        32 => w * 4,
        _ => return Err("its color depth is not supported".into()),
    };
    let alpha = transparent && head.channels > colors;
    let used = colors + usize::from(alpha);
    let compression = r.u16()?;
    let mut lengths = Vec::new();
    if compression == 1 {
        for _ in 0..h * head.channels {
            lengths.push(if head.big {
                r.size(false)?
            } else {
                usize::from(r.u16()?)
            });
        }
    } else if compression != 0 {
        return Err("its compression is not supported".into());
    }
    let mut planes = vec![vec![0u8; w * h]; used];
    let mut unpacked = Vec::with_capacity(row);
    for (c, plane) in planes.iter_mut().enumerate() {
        for (y, out) in plane.chunks_exact_mut(w).enumerate() {
            let line = if compression == 1 {
                let packed = r.take(lengths[c * h + y])?;
                unpack_bits(packed, row, &mut unpacked);
                &unpacked
            } else {
                r.take(row)?
            };
            to_8_bit(line, head.depth, out);
        }
    }
    let mut img = RgbaImage::new(head.width, head.height);
    for (i, px) in img.pixels_mut().enumerate() {
        let v = |c: usize| planes[c][i];
        let mut rgb = match head.mode {
            2 => {
                let at = usize::from(v(0));
                [0, 256, 512].map(|plane| palette.get(plane + at).copied().unwrap_or(0))
            }
            3 => [v(0), v(1), v(2)],
            // Stored inverted: 255 is no ink.
            4 => [0, 1, 2].map(|c| (u16::from(v(c)) * u16::from(v(3)) / 255) as u8),
            _ => [v(0); 3],
        };
        let a = if alpha { v(colors) } else { 255 };
        if a > 0 && a < 255 {
            // Half-transparent pixels are saved over white: take it back out.
            let white = 255 - i32::from(a);
            rgb = rgb.map(|c| ((i32::from(c) - white) * 255 / i32::from(a)).clamp(0, 255) as u8);
        }
        px.0 = [rgb[0], rgb[1], rgb[2], a];
    }
    Ok(img)
}

pub fn to_8_bit(line: &[u8], depth: u16, out: &mut [u8]) {
    match depth {
        // A set bit is black.
        1 => {
            for (x, o) in out.iter_mut().enumerate() {
                *o = if line[x / 8] >> (7 - x % 8) & 1 == 1 {
                    0
                } else {
                    255
                };
            }
        }
        16 => {
            for (o, v) in out.iter_mut().zip(line.as_chunks::<2>().0.iter()) {
                *o = v[0];
            }
        }
        // Linear light.
        32 => {
            for (o, v) in out.iter_mut().zip(line.as_chunks::<4>().0.iter()) {
                *o = linear_to_8_bit(f32::from_be_bytes([v[0], v[1], v[2], v[3]]));
            }
        }
        _ => out.copy_from_slice(line),
    }
}

pub fn linear_to_8_bit(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// PackBits; the result is always `len` bytes.
pub fn unpack_bits(mut src: &[u8], len: usize, out: &mut Vec<u8>) {
    out.clear();
    while let [op, rest @ ..] = src {
        src = rest;
        match *op {
            128 => {}
            n if n < 128 => {
                let (raw, rest) = src.split_at((usize::from(n) + 1).min(src.len()));
                out.extend_from_slice(raw);
                src = rest;
            }
            n => {
                if let [value, rest @ ..] = src {
                    out.resize(out.len() + 257 - usize::from(n), *value);
                    src = rest;
                }
            }
        }
    }
    out.resize(len, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(mode: u16, channels: u16, layers: i16, planes: &[u8]) -> Vec<u8> {
        let mut f = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
        f.extend(channels.to_be_bytes());
        f.extend(1u32.to_be_bytes());
        f.extend(2u32.to_be_bytes());
        f.extend(8u16.to_be_bytes());
        f.extend(mode.to_be_bytes());
        f.extend([0; 8]); // No palette, no resources.
        f.extend(6u32.to_be_bytes());
        f.extend(2u32.to_be_bytes());
        f.extend(layers.to_be_bytes());
        f.extend([0, 0]); // Raw data.
        f.extend(planes);
        f
    }

    fn pixels(f: &[u8]) -> Vec<[u8; 4]> {
        let flat = flatten(f).unwrap();
        assert_eq!(flat.size, (2, 1));
        flat.image.to_rgba8().pixels().map(|p| p.0).collect()
    }

    #[test]
    fn color_modes_and_transparency() {
        let rgba = [255, 200, 127, 0, 127, 0, 128, 0];
        assert_eq!(
            pixels(&file(3, 4, -1, &rgba)),
            [[255, 0, 0, 128], [200, 0, 0, 0]]
        );
        // The same channel is a saved selection when the count is positive.
        assert_eq!(
            pixels(&file(3, 4, 1, &rgba)),
            [[255, 127, 127, 255], [200, 0, 0, 255]]
        );
        assert_eq!(
            pixels(&file(4, 4, 1, &[255, 0, 255, 255, 255, 255, 255, 0])),
            [[255, 255, 255, 255], [0, 0, 0, 255]]
        );
    }

    #[test]
    fn pack_bits() {
        let mut out = Vec::new();
        unpack_bits(&[2, 1, 2, 3, 254, 9, 128, 5, 7], 8, &mut out);
        assert_eq!(out, [1, 2, 3, 9, 9, 9, 7, 0]);
    }

    #[test]
    fn cut_files_are_errors() {
        let whole = file(3, 3, 1, &[1, 2, 3, 4, 5, 6]);
        for len in 8..whole.len() {
            assert!(flatten(&whole[..len]).is_err(), "{len}");
        }
    }
}
