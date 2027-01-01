//! The color palettes of Adobe: swatch exchange (`.ase`) and color swatches (`.aco`).

use image::{Rgb, RgbImage};

/// More would be a picture where nothing is found.
pub const MOST: usize = 1024;

#[derive(Debug, PartialEq)]
pub struct Color {
    pub name: String,
    pub rgb: [u8; 3],
}

/// Reads big-endian numbers, one after another.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn word(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    fn long(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn real(&mut self) -> Option<f32> {
        self.long().map(f32::from_bits)
    }

    /// `n` letters of UTF-16, without the zero that ends them.
    fn name(&mut self, n: usize) -> Option<String> {
        let bytes = self.take(n.checked_mul(2)?)?;
        let letters: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .take_while(|&c| c != 0)
            .collect();
        Some(String::from_utf16_lossy(&letters))
    }
}

fn byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Inks, from 0 (none) to 1.
fn cmyk(c: f32, m: f32, y: f32, k: f32) -> [u8; 3] {
    [c, m, y].map(|ink| byte((1.0 - ink) * (1.0 - k)))
}

/// Lab with the white of printing (D50), as Adobe writes it.
fn lab(l: f32, a: f32, b: f32) -> [u8; 3] {
    let fy = (l + 16.0) / 116.0;
    let back = |t: f32| {
        if t > 6.0 / 29.0 {
            t * t * t
        } else {
            (t - 4.0 / 29.0) * 3.0 * (6.0f32 / 29.0).powi(2)
        }
    };
    let x = 0.9642 * back(fy + a / 500.0);
    let y = back(fy);
    let z = 0.8249 * back(fy - b / 200.0);
    [
        3.1339 * x - 1.6169 * y - 0.4906 * z,
        -0.9788 * x + 1.9161 * y + 0.0335 * z,
        0.0719 * x - 0.2290 * y + 1.4052 * z,
    ]
    .map(|v| {
        byte(if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        })
    })
}

/// Hue, saturation and brightness, all from 0 to 1.
fn hsb(h: f32, s: f32, v: f32) -> [u8; 3] {
    [5.0, 3.0, 1.0].map(|n| {
        let k = (n + h * 6.0) % 6.0;
        byte(v - v * s * k.min(4.0 - k).clamp(0.0, 1.0))
    })
}

pub fn ase(data: &[u8]) -> Option<Vec<Color>> {
    let mut all = Bytes(data.strip_prefix(b"ASEF")?);
    all.take(4)?;
    let blocks = all.long()?;
    let mut colors = Vec::new();
    for _ in 0..blocks {
        if colors.len() >= MOST {
            break;
        }
        let (Some(kind), Some(length)) = (all.word(), all.long()) else {
            break;
        };
        let mut block = Bytes(all.take(length as usize)?);
        // Groups only order them.
        if kind != 1 {
            continue;
        }
        let letters = usize::from(block.word()?);
        let name = block.name(letters)?;
        let rgb = match block.take(4)? {
            b"RGB " => [block.real()?, block.real()?, block.real()?].map(byte),
            b"CMYK" => cmyk(block.real()?, block.real()?, block.real()?, block.real()?),
            b"LAB " => lab(block.real()? * 100.0, block.real()?, block.real()?),
            b"Gray" => [byte(block.real()?); 3],
            _ => continue,
        };
        colors.push(Color { name, rgb });
    }
    Some(colors)
}

/// One list of a `.aco`: the first version has no names, the second one does.
fn swatches(all: &mut Bytes) -> Option<Vec<Color>> {
    let version = all.word()?;
    if !(1..=2).contains(&version) {
        return None;
    }
    let count = usize::from(all.word()?);
    let mut colors = Vec::new();
    for _ in 0..count {
        let space = all.word()?;
        let v = [all.word()?, all.word()?, all.word()?, all.word()?];
        let name = if version == 2 {
            let letters = all.long()?;
            all.name(usize::try_from(letters).ok()?)?
        } else {
            String::new()
        };
        let full = |i: usize| f32::from(v[i]) / 65535.0;
        let rgb = match space {
            0 => [full(0), full(1), full(2)].map(byte),
            1 => hsb(full(0), full(1), full(2)),
            // Here 0 is all the ink.
            2 => cmyk(1.0 - full(0), 1.0 - full(1), 1.0 - full(2), 1.0 - full(3)),
            7 => {
                let side = |i: usize| f32::from(v[i] as i16) / 100.0;
                lab(f32::from(v[0]) / 100.0, side(1), side(2))
            }
            8 => [byte(1.0 - f32::from(v[0]) / 10000.0); 3],
            _ => continue,
        };
        if colors.len() < MOST {
            colors.push(Color { name, rgb });
        }
    }
    Some(colors)
}

pub fn aco(data: &[u8]) -> Option<Vec<Color>> {
    let mut all = Bytes(data);
    let first = swatches(&mut all)?;
    // The list with names follows the one without.
    Some(swatches(&mut all).unwrap_or(first))
}

pub fn hex(rgb: [u8; 3]) -> String {
    let [r, g, b] = rgb;
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// A square of each color.
pub fn picture(colors: &[Color]) -> RgbImage {
    const SIDE: u32 = 64;
    const GAP: u32 = 4;
    let count = u32::try_from(colors.len().clamp(1, MOST)).unwrap_or(1);
    let across = count.isqrt() + u32::from(count.isqrt().pow(2) < count);
    let down = count.div_ceil(across);
    let step = SIDE + GAP;
    let mut out =
        RgbImage::from_pixel(across * step + GAP, down * step + GAP, Rgb([128, 128, 128]));
    for (i, color) in (0..).zip(colors.iter().take(MOST)) {
        let (left, top) = (GAP + i % across * step, GAP + i / across * step);
        for y in top..top + SIDE {
            for x in left..left + SIDE {
                out.put_pixel(x, y, Rgb(color.rgb));
            }
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u8> {
        text.encode_utf16()
            .chain([0])
            .flat_map(u16::to_be_bytes)
            .collect()
    }

    pub fn exchange() -> Vec<u8> {
        let color = |name: &str, model: &[u8], values: &[f32]| {
            let mut body = ((name.len() + 1) as u16).to_be_bytes().to_vec();
            body.extend(wide(name));
            body.extend(model);
            body.extend(values.iter().flat_map(|v| v.to_be_bytes()));
            body.extend([0, 2]);
            let mut out = 1u16.to_be_bytes().to_vec();
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(body);
            out
        };
        let mut out = b"ASEF\0\x01\0\0\0\0\0\x03".to_vec();
        out.extend([0xc0, 0x01, 0, 0, 0, 4, 0, 1, 0, 0]);
        out.extend(color("Kiwi", b"RGB ", &[0.0, 1.0, 0.0]));
        out.extend(color("Ink", b"CMYK", &[0.0, 0.0, 0.0, 1.0]));
        out
    }

    #[test]
    fn the_colors_of_a_swatch_exchange_with_their_names() {
        let colors = ase(&exchange()).unwrap();
        let seen: Vec<_> = colors
            .iter()
            .map(|c| (c.name.as_str(), hex(c.rgb)))
            .collect();
        assert_eq!(
            seen,
            [("Kiwi", "#00FF00".into()), ("Ink", "#000000".into())]
        );
        assert_eq!(picture(&colors).dimensions(), (140, 72));
    }

    #[test]
    fn the_list_with_names_of_a_swatch_file_is_the_one_taken() {
        let one = |version: u16, space: u16, v: [u16; 4], name: Option<&str>| {
            let mut out = [version, 1, space].map(u16::to_be_bytes).concat();
            out.extend(v.map(u16::to_be_bytes).concat());
            if let Some(name) = name {
                out.extend((name.len() as u32 + 1).to_be_bytes());
                out.extend(wide(name));
            }
            out
        };
        let mut data = one(1, 0, [65535, 0, 0, 0], None);
        data.extend(one(2, 0, [65535, 0, 0, 0], Some("Red")));
        assert_eq!(aco(&data).unwrap()[0].name, "Red");
        let gray = aco(&one(1, 8, [0; 4], None)).unwrap();
        assert_eq!(gray[0].rgb, [255; 3]);
        let white = aco(&one(1, 7, [10000, 0, 0, 0], None)).unwrap();
        assert!(white[0].rgb.iter().all(|&c| c >= 254));
        assert_eq!(hsb(1.0 / 3.0, 1.0, 1.0), [0, 255, 0]);
    }

    #[test]
    fn a_palette_cut_anywhere_does_not_fail() {
        let data = exchange();
        for length in 0..data.len() {
            let _ = ase(&data[..length]);
            let _ = aco(&data[..length]);
        }
    }
}
