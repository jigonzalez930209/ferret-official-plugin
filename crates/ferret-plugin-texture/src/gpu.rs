//! The textures made for graphics cards: DDS and KTX2, whose pixels come packed in blocks.

use std::io::Read;

use ddsfile::{D3DFormat, Dds};
use image::RgbaImage;
use texture2ddecoder as blocks;

/// The largest side and number of pixels of one picture.
const MAX_SIDE: u32 = 32_768;
const MAX_PIXELS: u64 = 64_000_000;
/// The most faces and layers shown.
const MOST: usize = 24;

type Decoder = fn(&[u8], usize, usize, &mut [u32]) -> Result<(), &'static str>;

/// How the pixels are written.
#[derive(Clone, Copy)]
enum Kind {
    /// Blocks of `w` × `h` pixels in `bytes` each.
    Blocks {
        w: usize,
        h: usize,
        bytes: usize,
        decode: Decoder,
    },
    Astc {
        w: usize,
        h: usize,
    },
    /// Where red, green, blue and alpha are in the bytes of a pixel.
    Plain {
        bytes: usize,
        at: [Option<usize>; 4],
    },
    /// Four real numbers of 16 or 32 bits.
    Real {
        bytes: usize,
    },
}

const fn four(bytes: usize, decode: Decoder) -> Kind {
    Kind::Blocks {
        w: 4,
        h: 4,
        bytes,
        decode,
    }
}

const fn plain(bytes: usize, at: [Option<usize>; 4]) -> Kind {
    Kind::Plain { bytes, at }
}

const GRAY: Kind = plain(1, [Some(0), Some(0), Some(0), None]);
const RG: Kind = plain(2, [Some(0), Some(1), None, None]);
const RGB: Kind = plain(3, [Some(0), Some(1), Some(2), None]);
const BGR: Kind = plain(3, [Some(2), Some(1), Some(0), None]);
const RGBA: Kind = plain(4, [Some(0), Some(1), Some(2), Some(3)]);
const BGRA: Kind = plain(4, [Some(2), Some(1), Some(0), Some(3)]);
const BGRX: Kind = plain(4, [Some(2), Some(1), Some(0), None]);

const BC1: Kind = four(8, blocks::decode_bc1a);
const BC2: Kind = four(16, blocks::decode_bc2);
const BC3: Kind = four(16, blocks::decode_bc3);
const BC4: Kind = four(8, blocks::decode_bc4);
const BC5: Kind = four(16, blocks::decode_bc5);
const BC6U: Kind = four(16, blocks::decode_bc6_unsigned);
const BC6S: Kind = four(16, blocks::decode_bc6_signed);
const BC7: Kind = four(16, blocks::decode_bc7);

/// The number that Vulkan gives to each format, as KTX2 writes it.
fn vulkan(format: u32) -> Option<(Kind, String)> {
    let named = |kind, name: &str| Some((kind, name.to_owned()));
    match format {
        9 | 15 => named(GRAY, "R8"),
        16 | 22 => named(RG, "RG8"),
        23 | 29 => named(RGB, "RGB8"),
        30 | 36 => named(BGR, "BGR8"),
        37 | 43 => named(RGBA, "RGBA8"),
        44 | 50 => named(BGRA, "BGRA8"),
        97 => named(Kind::Real { bytes: 2 }, "RGBA16F"),
        109 => named(Kind::Real { bytes: 4 }, "RGBA32F"),
        131..=134 => named(BC1, "BC1"),
        135 | 136 => named(BC2, "BC2"),
        137 | 138 => named(BC3, "BC3"),
        139 | 140 => named(BC4, "BC4"),
        141 | 142 => named(BC5, "BC5"),
        143 => named(BC6U, "BC6H"),
        144 => named(BC6S, "BC6H"),
        145 | 146 => named(BC7, "BC7"),
        147 | 148 => named(four(8, blocks::decode_etc2_rgb), "ETC2"),
        149 | 150 => named(four(8, blocks::decode_etc2_rgba1), "ETC2"),
        151 | 152 => named(four(16, blocks::decode_etc2_rgba8), "ETC2"),
        153 => named(four(8, blocks::decode_eacr), "EAC R11"),
        154 => named(four(8, blocks::decode_eacr_signed), "EAC R11"),
        155 => named(four(16, blocks::decode_eacrg), "EAC RG11"),
        156 => named(four(16, blocks::decode_eacrg_signed), "EAC RG11"),
        157..=184 => {
            const SIDES: [(usize, usize); 14] = [
                (4, 4),
                (5, 4),
                (5, 5),
                (6, 5),
                (6, 6),
                (8, 5),
                (8, 6),
                (8, 8),
                (10, 5),
                (10, 6),
                (10, 8),
                (10, 10),
                (12, 10),
                (12, 12),
            ];
            let (w, h) = *SIDES.get((format as usize - 157) / 2)?;
            Some((Kind::Astc { w, h }, format!("ASTC {w}×{h}")))
        }
        _ => None,
    }
}

/// The same with the numbers of DirectX, as newer DDS files write them.
fn dxgi(format: u32) -> Option<(Kind, String)> {
    let vulkan_one = match format {
        2 => 109,
        10 => 97,
        27..=29 => 37,
        48..=52 => 16,
        60..=64 => 9,
        70..=72 => 133,
        73..=75 => 135,
        76..=78 => 137,
        79..=81 => 139,
        82..=84 => 141,
        87 | 90 | 91 => 44,
        88 | 92 | 93 => return Some((BGRX, "BGRX8".to_owned())),
        94 | 95 => 143,
        96 => 144,
        97..=99 => 145,
        _ => return None,
    };
    vulkan(vulkan_one)
}

fn d3d(format: D3DFormat) -> Option<(Kind, String)> {
    let (kind, name) = match format {
        D3DFormat::DXT1 => (BC1, "DXT1"),
        D3DFormat::DXT2 | D3DFormat::DXT3 => (BC2, "DXT3"),
        D3DFormat::DXT4 | D3DFormat::DXT5 => (BC3, "DXT5"),
        D3DFormat::A8R8G8B8 => (BGRA, "BGRA8"),
        D3DFormat::X8R8G8B8 => (BGRX, "BGRX8"),
        D3DFormat::R8G8B8 => (BGR, "BGR8"),
        D3DFormat::A8B8G8R8 => (RGBA, "RGBA8"),
        D3DFormat::L8 => (GRAY, "L8"),
        D3DFormat::A8L8 => (plain(2, [Some(0), Some(0), Some(0), Some(1)]), "LA8"),
        _ => return None,
    };
    Some((kind, name.to_owned()))
}

/// The bytes that a picture of `width` × `height` takes.
fn length(kind: Kind, width: usize, height: usize) -> Option<usize> {
    let grid = |w: usize, h: usize| width.div_ceil(w).checked_mul(height.div_ceil(h));
    match kind {
        Kind::Blocks { w, h, bytes, .. } => grid(w, h)?.checked_mul(bytes),
        Kind::Astc { w, h } => grid(w, h)?.checked_mul(16),
        Kind::Plain { bytes, .. } => grid(1, 1)?.checked_mul(bytes),
        Kind::Real { bytes } => grid(1, 1)?.checked_mul(bytes * 4),
    }
}

/// A 16-bit real number.
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let power = i32::from((bits >> 10) & 0x1f);
    let part = f32::from(bits & 0x3ff) / 1024.0;
    sign * match power {
        0 => part * 2.0f32.powi(-14),
        31 => f32::MAX,
        _ => (1.0 + part) * 2.0f32.powi(power - 15),
    }
}

fn picture(kind: Kind, data: &[u8], width: u32, height: u32) -> Result<RgbaImage, String> {
    let (w, h) = (width as usize, height as usize);
    let length = length(kind, w, h).ok_or("This texture is too big")?;
    let data = data.get(..length).ok_or("This texture is cut short")?;
    let pixels: Vec<u8> = match kind {
        Kind::Blocks { decode, .. } => {
            let mut out = vec![0; w * h];
            decode(data, w, h, &mut out)?;
            unpacked(&out)
        }
        Kind::Astc { w: bw, h: bh } => {
            let mut out = vec![0; w * h];
            blocks::decode_astc(data, w, h, bw, bh, &mut out)?;
            unpacked(&out)
        }
        Kind::Plain { bytes, at } => data
            .chunks_exact(bytes)
            .flat_map(|p| {
                let take = |i: Option<usize>, or| i.and_then(|i| p.get(i).copied()).unwrap_or(or);
                [
                    take(at[0], 0),
                    take(at[1], 0),
                    take(at[2], 0),
                    take(at[3], 255),
                ]
            })
            .collect(),
        Kind::Real { bytes } => data
            .chunks_exact(bytes)
            .enumerate()
            .map(|(i, v)| {
                let value = match *v {
                    [a, b] => half(u16::from_le_bytes([a, b])),
                    [a, b, c, d] => f32::from_le_bytes([a, b, c, d]),
                    _ => 0.0,
                };
                // Alpha is not a light: it keeps its straight scale.
                let value = if i % 4 == 3 {
                    value
                } else {
                    value.max(0.0).powf(1.0 / 2.2)
                };
                (value.clamp(0.0, 1.0) * 255.0).round() as u8
            })
            .collect(),
    };
    RgbaImage::from_raw(width, height, pixels).ok_or_else(|| "This texture is damaged".into())
}

/// The decoders give blue, green, red and alpha.
fn unpacked(pixels: &[u32]) -> Vec<u8> {
    pixels
        .iter()
        .flat_map(|p| {
            let [b, g, r, a] = p.to_le_bytes();
            [r, g, b, a]
        })
        .collect()
}

pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub mipmaps: u32,
    /// Faces of a cube and layers of an array, one picture each.
    pub count: usize,
    pub pictures: Vec<RgbaImage>,
}

fn fits(width: u32, height: u32) -> Result<(), String> {
    let side = |s| s > 0 && s <= MAX_SIDE;
    if side(width) && side(height) && u64::from(width) * u64::from(height) <= MAX_PIXELS {
        Ok(())
    } else {
        Err("This texture is too big".into())
    }
}

/// How many pictures are worth keeping in memory.
fn room(count: usize, width: u32, height: u32) -> usize {
    let pixels = (u64::from(width) * u64::from(height)).max(1);
    let most = usize::try_from(MAX_PIXELS / pixels).unwrap_or(1);
    count.min(most.clamp(1, MOST))
}

pub fn dds(data: &[u8]) -> Result<Texture, String> {
    let dds = Dds::read(data).map_err(|e| format!("Damaged DDS file: {e}"))?;
    let (width, height) = (dds.get_width(), dds.get_height());
    fits(width, height)?;
    // The old header first: its DXT files are also read as DirectX, without their name.
    let old = dds.header10.is_none().then(|| dds.get_d3d_format());
    let (kind, format) = old
        .flatten()
        .and_then(d3d)
        .or_else(|| dds.get_dxgi_format().and_then(|f| dxgi(f as u32)))
        .ok_or("The pixels of this DDS are written in a way that cannot be shown yet")?;
    let count = (dds.get_num_array_layers() as usize).clamp(1, 4096);
    // Each face or layer is followed by its smaller copies.
    let stride = dds.data.len() / count;
    let pictures = (0..room(count, width, height))
        .map(|i| {
            let from = dds.data.get(i * stride..).unwrap_or_default();
            picture(kind, from, width, height)
        })
        .collect::<Result<_, _>>()?;
    Ok(Texture {
        width,
        height,
        format,
        mipmaps: dds.get_num_mipmap_levels(),
        count,
        pictures,
    })
}

pub fn ktx2(data: &[u8]) -> Result<Texture, String> {
    let file = ktx2::Reader::new(data).map_err(|e| format!("Damaged KTX2 file: {e:?}"))?;
    let header = file.header();
    let (width, height) = (header.pixel_width, header.pixel_height.max(1));
    fits(width, height)?;
    let (kind, format) = header
        .format
        .and_then(|f| vulkan(f.value()))
        .ok_or("The pixels of this KTX2 are written in a way that cannot be shown yet")?;
    let count = u64::from(header.layer_count.max(1)) * u64::from(header.face_count.max(1));
    let count = usize::try_from(count.min(4096)).unwrap_or(1).max(1);
    let shown = room(count, width, height);
    // The slices of a volume go one after another inside each face.
    let one = length(kind, width as usize, height as usize).ok_or("This texture is too big")?;
    let stride = one
        .checked_mul(header.pixel_depth.max(1) as usize)
        .ok_or("This texture is too big")?;
    let needed = stride.checked_mul(shown).ok_or("This texture is too big")?;
    let level = file.levels().next().ok_or("This file has no picture")?;
    let mut unpacked = Vec::new();
    let level: &[u8] = match header.supercompression_scheme {
        None => level.data,
        Some(ktx2::SupercompressionScheme::Zstandard) => {
            let reader = ruzstd::decoding::StreamingDecoder::new(level.data)
                .map_err(|e| format!("Damaged KTX2 file: {e}"))?;
            read(reader, needed, &mut unpacked)?
        }
        Some(ktx2::SupercompressionScheme::ZLIB) => read(
            flate2::read::ZlibDecoder::new(level.data),
            needed,
            &mut unpacked,
        )?,
        Some(_) => return Err("This KTX2 is packed in a way that cannot be shown yet".into()),
    };
    let pictures = (0..shown)
        .map(|i| {
            let from = level.get(i * stride..).unwrap_or_default();
            picture(kind, from, width, height)
        })
        .collect::<Result<_, _>>()?;
    Ok(Texture {
        width,
        height,
        format,
        mipmaps: header.level_count.max(1),
        count,
        pictures,
    })
}

/// No more than what is going to be shown is unpacked.
fn read(from: impl Read, most: usize, into: &mut Vec<u8>) -> Result<&[u8], String> {
    from.take(most as u64)
        .read_to_end(into)
        .map_err(|e| format!("Damaged KTX2 file: {e}"))?;
    Ok(into)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A DDS of 4 × 4 with the old header.
    pub fn dxt1(block: [u8; 8]) -> Vec<u8> {
        let mut out = b"DDS ".to_vec();
        let mut header = [0u32; 31];
        header[0] = 124;
        header[1] = 0x1007;
        header[2] = 4;
        header[3] = 4;
        header[18] = 32;
        header[19] = 4;
        header[20] = u32::from_le_bytes(*b"DXT1");
        header[26] = 0x1000;
        out.extend(header.iter().flat_map(|v| v.to_le_bytes()));
        out.extend(block);
        out
    }

    #[test]
    fn a_dxt1_block_gives_its_color() {
        // Pure red, twice, and every pixel the first one.
        let texture = dds(&dxt1([0, 0xf8, 0, 0xf8, 0, 0, 0, 0])).unwrap();
        assert_eq!((texture.width, texture.height, texture.count), (4, 4, 1));
        assert_eq!(texture.format, "DXT1");
        assert_eq!(texture.pictures[0].get_pixel(3, 3).0, [255, 0, 0, 255]);
    }

    #[test]
    fn a_file_cut_short_or_too_big_is_refused() {
        let mut bytes = dxt1([0; 8]);
        bytes.truncate(bytes.len() - 4);
        assert!(dds(&bytes).is_err());
        let mut bytes = dxt1([0; 8]);
        bytes[12..16].copy_from_slice(&4_000_000_000u32.to_le_bytes());
        assert!(dds(&bytes).is_err());
    }

    #[test]
    fn the_formats_of_both_worlds_agree() {
        assert_eq!(vulkan(145).unwrap().1, "BC7");
        assert_eq!(dxgi(98).unwrap().1, "BC7");
        assert_eq!(vulkan(184).unwrap().1, "ASTC 12×12");
        assert!(vulkan(0).is_none());
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
    }
}
