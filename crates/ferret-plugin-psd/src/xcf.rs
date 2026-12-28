//! GIMP files (XCF): the visible layers put together with their opacity, masks and
//! groups. Special blend modes are drawn as normal ones.
use std::io::Read;

use image::{DynamicImage, RgbaImage};

use crate::bytes::Reader;
use crate::psd::linear_to_8_bit;
use crate::{Flat, MAX_PIXELS};

const TILE: usize = 64;

const PROP_COLORMAP: u32 = 1;
const PROP_OPACITY: u32 = 6;
const PROP_MODE: u32 = 7;
const PROP_VISIBLE: u32 = 8;
const PROP_APPLY_MASK: u32 = 11;
const PROP_OFFSETS: u32 = 15;
const PROP_COMPRESSION: u32 = 17;
const PROP_GROUP_ITEM: u32 = 29;
const PROP_ITEM_PATH: u32 = 30;

#[derive(Clone, Copy)]
enum Number {
    Int,
    Float,
}

/// How one color component is stored.
#[derive(Clone, Copy)]
struct Sample {
    bytes: usize,
    number: Number,
    linear: bool,
}

pub struct Image<'a> {
    data: &'a [u8],
    /// File positions take 8 bytes (version 11 and later).
    wide: bool,
    compression: u8,
    sample: Sample,
    palette: Vec<[u8; 3]>,
}

pub struct Layer {
    pub name: String,
    kind: u32,
    pub width: usize,
    pub height: usize,
    pub x: i64,
    pub y: i64,
    opacity: u32,
    pub visible: bool,
    pub group: bool,
    pub path: Vec<u32>,
    normal: bool,
    pixels: usize,
    mask: usize,
}

type Props<'a> = Vec<(u32, &'a [u8])>;

fn props<'a>(r: &mut Reader<'a>) -> Result<Props<'a>, String> {
    let mut out = Vec::new();
    loop {
        let id = r.u32()?;
        let len = r.size(false)?;
        let body = r.take(len)?;
        if id == 0 {
            return Ok(out);
        }
        out.push((id, body));
    }
}

fn prop<'a>(props: &Props<'a>, id: u32) -> Option<&'a [u8]> {
    props.iter().find(|(i, _)| *i == id).map(|(_, b)| *b)
}

fn number(props: &Props<'_>, id: u32) -> Option<u32> {
    let body = prop(props, id)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*body))
}

pub struct Open<'a> {
    pub size: (u32, u32),
    pub image: Image<'a>,
    /// The first one is on top.
    pub layers: Vec<Layer>,
}

impl Open<'_> {
    /// One layer alone, as if it were visible.
    pub fn draw(&self, place: usize) -> Result<RgbaImage, String> {
        let layer = self.layers.get(place).ok_or("This layer is not there")?;
        if (layer.width as u64).saturating_mul(layer.height as u64) > MAX_PIXELS {
            return Err("A layer is too big to preview".into());
        }
        let mut out = RgbaImage::new(layer.width as u32, layer.height as u32);
        self.image.draw(layer, (0, 0), 255, &mut out)?;
        Ok(out)
    }
}

pub fn open(data: &[u8]) -> Result<Open<'_>, String> {
    let mut r = Reader::at(data, 9);
    let tag = r.take(5)?;
    let version: u32 = match tag {
        b"file\0" => 0,
        [b'v', digits @ .., 0] => std::str::from_utf8(digits)
            .ok()
            .and_then(|d| d.parse().ok())
            .ok_or("Unknown GIMP file version")?,
        _ => return Err("Unknown GIMP file version".into()),
    };
    let (width, height) = (r.u32()?, r.u32()?);
    r.u32()?; // Color mode: every layer says its own.
    let precision = if version >= 4 { r.u32()? } else { 150 };
    let head = props(&mut r)?;
    if u64::from(width) * u64::from(height) > MAX_PIXELS || width == 0 || height == 0 {
        return Err("The canvas is too big to preview".into());
    }
    let img = Image {
        data,
        wide: version >= 11,
        compression: prop(&head, PROP_COMPRESSION)
            .and_then(|b| b.first().copied())
            .unwrap_or(0),
        sample: sample(version, precision)?,
        palette: prop(&head, PROP_COLORMAP)
            .and_then(|b| b.get(4..))
            .unwrap_or_default()
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| [c[0], c[1], c[2]])
            .collect(),
    };
    let mut layers = Vec::new();
    let mut top = 0;
    loop {
        let at = r.size(img.wide)?;
        if at == 0 {
            break;
        }
        let mut layer = img.layer(at)?;
        if layer.path.is_empty() {
            layer.path = vec![top];
            top += 1;
        }
        layers.push(layer);
    }
    Ok(Open {
        size: (width, height),
        image: img,
        layers,
    })
}

pub fn flatten(data: &[u8]) -> Result<Flat, String> {
    let Open {
        size: (width, height),
        image: img,
        layers,
    } = open(data)?;
    let mut canvas = RgbaImage::new(width, height);
    let mut other_modes = false;
    // The first layer is the top one.
    for layer in layers.iter().rev().filter(|l| !l.group) {
        // Hiding or fading a group does it to everything inside.
        let mut visible = layer.visible;
        let mut opacity = layer.opacity;
        for g in layers.iter().filter(|g| g.group) {
            if layer.path.len() > g.path.len() && layer.path.starts_with(&g.path) {
                visible &= g.visible;
                opacity = opacity * g.opacity / 255;
            }
        }
        if visible && opacity > 0 {
            other_modes |= !layer.normal;
            img.draw(layer, (layer.x, layer.y), opacity, &mut canvas)?;
        }
    }
    Ok(Flat {
        image: DynamicImage::ImageRgba8(canvas),
        size: (width, height),
        layers: Some(layers.iter().filter(|l| !l.group).count()),
        note: other_modes
            .then(|| "Some layers use special blend modes: GIMP may show different colors.".into()),
    })
}

fn sample(version: u32, precision: u32) -> Result<Sample, String> {
    use Number::{Float, Int};
    // The codes changed twice before settling in version 7.
    let code = match (version, precision) {
        (0..=3, _) => 150,
        (4, 0) => 150,
        (4, 1) => 250,
        (4, 2) => 300,
        (4, 3) => 500,
        (4, 4) => 600,
        (5..=6, code) if code < 100 => return Err("Unsupported GIMP color precision".into()),
        (_, code) => code,
    };
    let (bytes, number, linear) = match code {
        100 => (1, Int, true),
        150 | 175 => (1, Int, false),
        200 => (2, Int, true),
        250 | 275 => (2, Int, false),
        300 => (4, Int, true),
        350 | 375 => (4, Int, false),
        500 => (2, Float, true),
        550 | 575 => (2, Float, false),
        600 => (4, Float, true),
        650 | 675 => (4, Float, false),
        700 => (8, Float, true),
        750 | 775 => (8, Float, false),
        _ => return Err("Unsupported GIMP color precision".into()),
    };
    Ok(Sample {
        bytes,
        number,
        linear,
    })
}

impl Sample {
    fn value(self, b: &[u8]) -> f32 {
        match (self.number, b) {
            (Number::Int, [a]) => f32::from(*a) / 255.0,
            (Number::Int, [a, b, ..]) => f32::from(u16::from_be_bytes([*a, *b])) / 65535.0,
            (Number::Float, [a, b]) => half(u16::from_be_bytes([*a, *b])),
            (Number::Float, [a, b, c, d]) => f32::from_be_bytes([*a, *b, *c, *d]),
            (Number::Float, [a, b, c, d, e, f, g, h]) => {
                f64::from_be_bytes([*a, *b, *c, *d, *e, *f, *g, *h]) as f32
            }
            _ => 0.0,
        }
    }

    fn color(self, b: &[u8]) -> u8 {
        match b {
            [v] if !self.linear => *v,
            _ if self.linear => linear_to_8_bit(self.value(b)),
            _ => (self.value(b).clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    /// Transparency has no gamma.
    fn alpha(self, b: &[u8]) -> u8 {
        (self.value(b).clamp(0.0, 1.0) * 255.0).round() as u8
    }
}

fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exp = i32::from(bits >> 10 & 31);
    let frac = f32::from(bits & 1023) / 1024.0;
    sign * match exp {
        0 => frac * 2f32.powi(-14),
        31 => 1.0,
        _ => (1.0 + frac) * 2f32.powi(exp - 15),
    }
}

impl Image<'_> {
    fn layer(&self, at: usize) -> Result<Layer, String> {
        let mut r = Reader::at(self.data, at);
        let (width, height, kind) = (r.size(false)?, r.size(false)?, r.u32()?);
        let name = r.size(false)?;
        let name = String::from_utf8_lossy(r.take(name)?);
        let name = name.trim_end_matches('\0').to_owned();
        let p = props(&mut r)?;
        let offset = |i: usize| {
            let b = prop(&p, PROP_OFFSETS)?.get(i..)?.first_chunk::<4>()?;
            Some(i64::from(i32::from_be_bytes(*b)))
        };
        let pixels = r.size(self.wide)?;
        let mask = r.size(self.wide)?;
        Ok(Layer {
            name,
            kind,
            width,
            height,
            x: offset(0).unwrap_or(0),
            y: offset(4).unwrap_or(0),
            opacity: number(&p, PROP_OPACITY).unwrap_or(255).min(255),
            visible: number(&p, PROP_VISIBLE) != Some(0),
            group: prop(&p, PROP_GROUP_ITEM).is_some(),
            path: prop(&p, PROP_ITEM_PATH)
                .unwrap_or_default()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
            // Normal, in its legacy and current numbers.
            normal: matches!(number(&p, PROP_MODE), None | Some(0 | 28)),
            pixels,
            mask: if number(&p, PROP_APPLY_MASK) == Some(0) {
                0
            } else {
                mask
            },
        })
    }

    fn draw(
        &self,
        layer: &Layer,
        (left, top): (i64, i64),
        opacity: u32,
        canvas: &mut RgbaImage,
    ) -> Result<(), String> {
        let n = self.sample.bytes;
        let channels = match layer.kind {
            0 => 3,
            1 => 4,
            2 | 4 => 1,
            3 | 5 => 2,
            _ => return Err("Unknown GIMP layer type".into()),
        };
        let has_alpha = layer.kind % 2 == 1;
        let mask = if layer.mask == 0 {
            None
        } else {
            let mut r = Reader::at(self.data, layer.mask);
            r.take(8)?;
            let name = r.size(false)?;
            r.take(name)?;
            props(&mut r)?;
            let at = r.size(self.wide)?;
            Some(self.plane(at, layer, n)?)
        };
        let pixels = self.plane(layer.pixels, layer, channels * n)?;
        let (cw, ch) = (i64::from(canvas.width()), i64::from(canvas.height()));
        for (i, px) in pixels.chunks_exact(channels * n).enumerate() {
            let x = left + (i % layer.width) as i64;
            let y = top + (i / layer.width) as i64;
            if x < 0 || y < 0 || x >= cw || y >= ch {
                continue;
            }
            let comp = |c: usize| &px[c * n..(c + 1) * n];
            let rgb = match layer.kind {
                0 | 1 => [0, 1, 2].map(|c| self.sample.color(comp(c))),
                2 | 3 => [self.sample.color(comp(0)); 3],
                _ => {
                    let index = usize::from(px[0]);
                    self.palette.get(index).copied().unwrap_or_default()
                }
            };
            let mut a = if has_alpha {
                u32::from(self.sample.alpha(comp(channels - 1)))
            } else {
                255
            };
            a = a * opacity / 255;
            if let Some(mask) = &mask {
                a = a * u32::from(self.sample.alpha(&mask[i * n..(i + 1) * n])) / 255;
            }
            over(&mut canvas.get_pixel_mut(x as u32, y as u32).0, rgb, a);
        }
        Ok(())
    }

    /// The pixels of a layer or mask, row by row, `bpp` bytes each.
    fn plane(&self, at: usize, layer: &Layer, bpp: usize) -> Result<Vec<u8>, String> {
        let (w, h) = (layer.width, layer.height);
        if (w as u64).saturating_mul(h as u64) > MAX_PIXELS || w == 0 || h == 0 {
            return Err("A layer is too big to preview".into());
        }
        let mut r = Reader::at(self.data, at);
        if (r.size(false)?, r.size(false)?, r.size(false)?) != (w, h, bpp) {
            return Err("Unexpected GIMP layer data".into());
        }
        let level = r.size(self.wide)?;
        let mut tiles = Reader::at(self.data, level);
        tiles.take(8)?;
        let mut out = vec![0u8; w * h * bpp];
        for ty in (0..h).step_by(TILE) {
            for tx in (0..w).step_by(TILE) {
                let at = tiles.size(self.wide)?;
                let (tw, th) = (TILE.min(w - tx), TILE.min(h - ty));
                let tile = self.tile(at, tw * th, bpp)?;
                for (row, line) in tile.chunks_exact(tw * bpp).enumerate() {
                    let to = ((ty + row) * w + tx) * bpp;
                    out[to..to + line.len()].copy_from_slice(line);
                }
            }
        }
        Ok(out)
    }

    fn tile(&self, at: usize, count: usize, bpp: usize) -> Result<Vec<u8>, String> {
        let mut r = Reader::at(self.data, at);
        let size = count * bpp;
        match self.compression {
            0 => Ok(r.take(size)?.to_vec()),
            // One run-length stream per byte of the pixel.
            1 => {
                let mut out = vec![0u8; size];
                for b in 0..bpp {
                    let mut i = 0;
                    while i < count {
                        let op = usize::from(r.u8()?);
                        let raw = op >= 128;
                        let mut len = if raw { 256 - op } else { op + 1 };
                        if len == 128 {
                            len = usize::from(r.u16()?);
                        }
                        if len == 0 || i + len > count {
                            return Err("Damaged GIMP layer data".into());
                        }
                        if raw {
                            for (k, v) in r.take(len)?.iter().enumerate() {
                                out[(i + k) * bpp + b] = *v;
                            }
                        } else {
                            let v = r.u8()?;
                            for k in 0..len {
                                out[(i + k) * bpp + b] = v;
                            }
                        }
                        i += len;
                    }
                }
                Ok(out)
            }
            2 => {
                let mut out = Vec::with_capacity(size);
                flate2::read::ZlibDecoder::new(self.data.get(at..).unwrap_or_default())
                    .take(size as u64)
                    .read_to_end(&mut out)
                    .map_err(|e| format!("Damaged GIMP layer data: {e}"))?;
                out.resize(size, 0);
                Ok(out)
            }
            _ => Err("Unsupported GIMP compression".into()),
        }
    }
}

/// Puts `rgb` with opacity `a` over `under`.
fn over(under: &mut [u8; 4], rgb: [u8; 3], a: u32) {
    if a == 255 {
        *under = [rgb[0], rgb[1], rgb[2], 255];
    } else if a > 0 {
        let below = u32::from(under[3]) * (255 - a) / 255;
        let total = a + below;
        for (u, c) in under.iter_mut().zip(rgb) {
            *u = ((u32::from(c) * a + u32::from(*u) * below) / total) as u8;
        }
        under[3] = total as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two gray pixels, the layer type and its properties.
    type TestLayer<'a> = (&'a [u8; 2], u32, &'a [(u32, Vec<u8>)]);

    /// A version 11 file with gray layers of 2 × 1 pixels, uncompressed.
    fn file(layers: &[TestLayer<'_>]) -> Vec<u8> {
        let word = |v: u32| v.to_be_bytes();
        let mut f = b"gimp xcf v011\0".to_vec();
        for v in [2, 1, 1, 150, 0, 0] {
            f.extend(word(v));
        }
        let table = f.len();
        f.resize(table + (layers.len() + 2) * 8, 0);
        for (i, (px, kind, props)) in layers.iter().enumerate() {
            let at = f.len() as u64;
            f[table + i * 8..table + i * 8 + 8].copy_from_slice(&at.to_be_bytes());
            for v in [2, 1, *kind, 0] {
                f.extend(word(v));
            }
            for (id, body) in *props {
                f.extend(word(*id));
                f.extend(word(body.len() as u32));
                f.extend(body);
            }
            f.extend([0; 8]);
            let data = f.len() as u64 + 16;
            f.extend(data.to_be_bytes());
            f.extend([0; 8]);
            for v in [2, 1, 1] {
                f.extend(word(v));
            }
            f.extend((data + 20).to_be_bytes());
            f.extend(word(2));
            f.extend(word(1));
            f.extend((data + 36).to_be_bytes());
            f.extend(*px);
        }
        f
    }

    fn shown(layers: &[TestLayer<'_>]) -> Vec<[u8; 4]> {
        let flat = flatten(&file(layers)).unwrap();
        flat.image.to_rgba8().pixels().map(|p| p.0).collect()
    }

    #[test]
    fn order_offset_opacity_and_hidden_groups() {
        let be = |v: u32| v.to_be_bytes().to_vec();
        let base: TestLayer<'_> = (&[10, 20], 2, &[]);
        let gray = |v: u8| [v, v, v, 255];
        let right = [(PROP_OFFSETS, [be(1), be(0)].concat())];
        assert_eq!(shown(&[(&[90, 91], 2, &right), base]), [gray(10), gray(90)]);
        let faded = [(PROP_OPACITY, be(51))];
        assert_eq!(
            shown(&[(&[110, 20], 2, &faded), base]),
            [gray(30), gray(20)]
        );
        // A visible layer in a hidden group stays hidden.
        let group = [(PROP_GROUP_ITEM, Vec::new()), (PROP_VISIBLE, be(0))];
        let child = [(PROP_ITEM_PATH, [be(0), be(0)].concat())];
        assert_eq!(
            shown(&[(&[1, 1], 2, &group), (&[99, 99], 2, &child), base]),
            [gray(10), gray(20)]
        );
    }

    #[test]
    fn cut_files_are_errors() {
        let whole = file(&[(&[1, 2], 2, &[])]);
        for len in 14..whole.len() {
            assert!(flatten(&whole[..len]).is_err(), "{len}");
        }
    }
}
