//! The TIFF files that microscopes and measuring programs write: 1 to 64 bits, whole or
//! real numbers, any number of channels and images, and also BigTIFF.
//!
//! An image is made smaller as it is read, so that one of many gigabytes needs no memory.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::paint::Plane;

const MAX_IMAGES: usize = 20_000;
/// The longest list or text of a tag.
const MAX_TAG: u64 = 64 * 1024 * 1024;
/// The largest strip or tile, once decompressed.
const MAX_CHUNK: usize = 512 * 1024 * 1024;
const MAX_CHANNELS: usize = 64;

pub struct Tiff {
    file: File,
    length: u64,
    big_endian: bool,
    big: bool,
    pub images: Vec<Image>,
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    kind: u16,
    count: u64,
    /// Where the value is in the file.
    at: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Image {
    entries: HashMap<u16, Entry>,
    pub width: usize,
    pub height: usize,
    pub bits: usize,
    /// The numbers of each pixel.
    pub samples: usize,
    /// 1 whole, 2 whole with sign, 3 real.
    pub format: u64,
    pub compression: u64,
    pub photometric: u64,
    pub orientation: u64,
    /// A small copy of another image.
    pub reduced: bool,
    planar: bool,
    predictor: u64,
}

pub mod tag {
    pub const DESCRIPTION: u16 = 270;
    pub const X_RESOLUTION: u16 = 282;
    pub const RESOLUTION_UNIT: u16 = 296;
    pub const COLOR_MAP: u16 = 320;
    pub const LSM: u16 = 34412;
}

/// The pixels of an image, one plane for each number they have.
#[derive(Debug, Default)]
pub struct Pixels {
    pub planes: Vec<Plane>,
}

impl Image {
    /// Whether [`Tiff::pixels`] can read it.
    pub fn known(&self) -> bool {
        let compression = matches!(self.compression, 1 | 5 | 8 | 32773 | 32946 | 50000);
        let bits = match self.format {
            3 => matches!(self.bits, 16 | 32 | 64),
            _ => matches!(self.bits, 1..=16 | 32 | 64),
        };
        compression && bits && self.width > 0 && self.height > 0
    }
}

impl Tiff {
    /// `None` when the file is not a TIFF.
    pub fn open(mut file: File) -> Result<Option<Self>, String> {
        let length = file.metadata().map_err(|e| e.to_string())?.len();
        let mut head = [0; 16];
        let got = file.read(&mut head).map_err(|e| e.to_string())?;
        let big_endian = match head {
            [b'I', b'I', ..] => false,
            [b'M', b'M', ..] => true,
            _ => return Ok(None),
        };
        let mut tiff = Self {
            file,
            length,
            big_endian,
            big: false,
            images: Vec::new(),
        };
        let first = match tiff.number(&head[2..4]) {
            42 if got >= 8 => tiff.number(&head[4..8]),
            43 if got >= 16 => {
                tiff.big = true;
                tiff.number(&head[8..16])
            }
            _ => return Ok(None),
        };
        tiff.read_images(first)?;
        Ok(Some(tiff))
    }

    /// A whole number of 1, 2, 4 or 8 bytes in the order of the file.
    fn number(&self, bytes: &[u8]) -> u64 {
        let add = |n: u64, b: &u8| (n << 8) | u64::from(*b);
        if self.big_endian {
            bytes.iter().fold(0, add)
        } else {
            bytes.iter().rev().fold(0, add)
        }
    }

    fn bytes(&mut self, at: u64, count: u64) -> Result<Vec<u8>, String> {
        if at > self.length {
            return Err("This picture is cut short".into());
        }
        let count = count.min(self.length - at);
        let mut out = vec![0; usize::try_from(count).map_err(|e| e.to_string())?];
        self.file
            .seek(SeekFrom::Start(at))
            .and_then(|_| self.file.read_exact(&mut out))
            .map_err(|e| format!("Cannot read this picture: {e}"))?;
        Ok(out)
    }

    fn read_images(&mut self, first: u64) -> Result<(), String> {
        let (count, size, inside) = if self.big { (8, 20, 8) } else { (2, 12, 4) };
        let mut next = first;
        let mut seen = std::collections::HashSet::new();
        while next != 0 && self.images.len() < MAX_IMAGES && seen.insert(next) {
            let Ok(head) = self.bytes(next, count) else {
                break;
            };
            let entries = self.number(&head).min(4096);
            let table = self.bytes(next + count, entries * size + inside)?;
            let mut image = Image::default();
            for (i, e) in table.chunks_exact(size as usize).enumerate() {
                if i as u64 >= entries {
                    break;
                }
                let kind = self.number(&e[2..4]) as u16;
                let n = self.number(&e[4..4 + inside as usize]);
                let value = 4 + inside as usize;
                let length = n.saturating_mul(width_of(kind));
                let at = if length <= inside {
                    next + count + i as u64 * size + value as u64
                } else {
                    self.number(&e[value..])
                };
                let entry = Entry { kind, count: n, at };
                image.entries.insert(self.number(&e[..2]) as u16, entry);
            }
            let end = table.get((entries * size) as usize..);
            next = end.map_or(0, |e| self.number(e));
            self.describe(&mut image);
            self.images.push(image);
        }
        Ok(())
    }

    fn describe(&mut self, image: &mut Image) {
        let mut one = |tag: u16, or: u64| self.value(image, tag).unwrap_or(or);
        let sizes = (one(256, 0), one(257, 0));
        let (bits, samples) = (one(258, 1), one(277, 1));
        let format = one(339, 1);
        let (compression, photometric) = (one(259, 1), one(262, 1));
        let (orientation, planar) = (one(274, 1), one(284, 1) == 2);
        let (predictor, reduced) = (one(317, 1), one(254, 0) & 1 == 1);
        image.width = sizes.0.min(1 << 24) as usize;
        image.height = sizes.1.min(1 << 24) as usize;
        image.bits = bits.min(1024) as usize;
        image.samples = samples.clamp(1, 1024) as usize;
        image.format = if format == 4 { 1 } else { format };
        image.compression = compression;
        image.photometric = photometric;
        image.orientation = orientation;
        image.planar = planar && image.samples > 1;
        image.predictor = predictor;
        image.reduced = reduced;
    }

    fn raw(&mut self, image: &Image, tag: u16) -> Option<(u16, Vec<u8>)> {
        let entry = *image.entries.get(&tag)?;
        let length = entry.count.checked_mul(width_of(entry.kind))?;
        if length > MAX_TAG {
            return None;
        }
        Some((entry.kind, self.bytes(entry.at, length).ok()?))
    }

    /// The first whole number of a tag.
    pub fn value(&mut self, image: &Image, tag: u16) -> Option<u64> {
        let entry = *image.entries.get(&tag)?;
        let bytes = self.bytes(entry.at, width_of(entry.kind)).ok()?;
        Some(self.number(&bytes))
    }

    pub fn values(&mut self, image: &Image, tag: u16) -> Vec<u64> {
        let Some((kind, raw)) = self.raw(image, tag) else {
            return Vec::new();
        };
        let width = width_of(kind) as usize;
        raw.chunks_exact(width).map(|b| self.number(b)).collect()
    }

    /// A fraction, such as the pixels of an inch.
    pub fn fraction(&mut self, image: &Image, tag: u16) -> Option<f64> {
        let (_, raw) = self.raw(image, tag)?;
        let over = self.number(raw.get(..4)?) as f64;
        let under = self.number(raw.get(4..8)?) as f64;
        (under > 0.0).then_some(over / under)
    }

    pub fn text(&mut self, image: &Image, tag: u16) -> Option<String> {
        let (_, raw) = self.raw(image, tag)?;
        let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        Some(String::from_utf8_lossy(&raw[..end]).into_owned())
    }

    /// The bytes of a tag, for those with a form of their own.
    pub fn blob(&mut self, image: &Image, tag: u16) -> Option<Vec<u8>> {
        Some(self.raw(image, tag)?.1)
    }

    /// Bytes from anywhere in the file: some tags say where their parts are.
    pub fn piece(&mut self, at: u64, count: u64) -> Option<Vec<u8>> {
        let bytes = self.bytes(at, count.min(MAX_TAG)).ok()?;
        (bytes.len() as u64 == count).then_some(bytes)
    }

    /// How far after the first image of the file another one is, when a program wrote them
    /// one after the other and described only the first.
    pub fn loose(&mut self, image: &Image, wanted: usize) -> Option<u64> {
        if image.compression != 1 || image.entries.contains_key(&324) {
            return None;
        }
        let offsets = self.values(image, 273);
        let first = *offsets.first()?;
        let row = (image.width * image.samples * image.bits).div_ceil(8) as u64;
        let size = row * image.height as u64;
        let end = first.checked_add(size.checked_mul(wanted as u64)?)?;
        (size > 0 && end <= self.length).then_some(size)
    }

    /// Reads an image, `step` times smaller. `shift` is how far its data is from where the
    /// image says.
    pub fn pixels(&mut self, image: &Image, step: usize, shift: u64) -> Result<Pixels, String> {
        if !image.known() {
            return Err("This kind of TIFF cannot be shown".into());
        }
        let step = step.max(1);
        let tiled = image.entries.contains_key(&324);
        let one = |tiff: &mut Self, tag, or: usize| {
            let value = tiff.value(image, tag).map_or(or, |v| v as usize);
            if value == 0 { or } else { value }
        };
        let (across, down) = if tiled {
            (one(self, 322, image.width), one(self, 323, image.height))
        } else {
            let rows = one(self, 278, image.height).min(image.height);
            (image.width, rows)
        };
        let (starts, lengths) = if tiled { (324, 325) } else { (273, 279) };
        let starts = self.values(image, starts);
        let lengths = self.values(image, lengths);
        // The numbers of a pixel that are together in a strip.
        let together = if image.planar { 1 } else { image.samples };
        let row_bytes = across
            .checked_mul(together * image.bits)
            .map(|b| b.div_ceil(8));
        let size = row_bytes.and_then(|r| r.checked_mul(down));
        let (Some(row_bytes), Some(size)) = (row_bytes, size.filter(|s| *s <= MAX_CHUNK)) else {
            return Err("This picture is too big to be shown".into());
        };
        let columns = image.width.div_ceil(across);
        let lines = image.height.div_ceil(down);
        let kept = image.samples.min(MAX_CHANNELS);
        let mut sums: Vec<Shrink> = (0..kept)
            .map(|_| Shrink {
                pick: image.photometric == 3,
                ..Shrink::new(image.width, image.height, step)
            })
            .collect();
        let mut row = Vec::with_capacity(across * together);
        let groups = if image.planar { kept } else { 1 };
        for (i, start) in starts.iter().enumerate().take(columns * lines * groups) {
            let group = i / (columns * lines);
            let (line, column) = (i % (columns * lines) / columns, i % columns);
            let (top, left) = (line * down, column * across);
            let here = down.min(image.height.saturating_sub(top));
            // The last strip has only the lines that are left.
            let expected = if tiled { size } else { row_bytes * here };
            let packed = lengths.get(i).copied().unwrap_or(expected as u64);
            let packed = if image.compression == 1 {
                expected as u64
            } else {
                packed
            };
            if *start == 0 && packed == 0 {
                continue;
            }
            // A part that is cut or damaged stays empty; the others are shown.
            let Ok(raw) = self.bytes(start.saturating_add(shift), packed) else {
                continue;
            };
            let mut data = unpack(raw, image.compression, expected);
            // Only the lines that are there: a wrong size may ask for millions of them.
            data.resize(data.len().next_multiple_of(row_bytes).min(expected), 0);
            for (y, bytes) in data.chunks_exact_mut(row_bytes).take(here).enumerate() {
                self.predict(image, bytes, together);
                row.clear();
                self.decode(image, bytes, across * together, &mut row);
                let width = across.min(image.width - left);
                for (channel, sum) in sums.iter_mut().skip(group).enumerate().take(together) {
                    let values = row.iter().skip(channel).step_by(together).take(width);
                    sum.add(left, top + y, values);
                }
            }
        }
        Ok(Pixels {
            planes: sums.into_iter().map(Shrink::finish).collect(),
        })
    }

    /// Undoes the differences between neighbors that some files keep instead of the values.
    fn predict(&self, image: &Image, row: &mut [u8], together: usize) {
        let width = image.bits / 8;
        if image.predictor == 2 && image.bits.is_multiple_of(8) && width <= 8 {
            let back = together * width;
            for at in (back..row.len().saturating_sub(width - 1)).step_by(width) {
                let before = self.number(&row[at - back..at - back + width]);
                let now = self.number(&row[at..at + width]).wrapping_add(before);
                let bytes = now.to_le_bytes();
                for (i, b) in bytes.iter().enumerate().take(width) {
                    let place = if self.big_endian { width - 1 - i } else { i };
                    row[at + place] = *b;
                }
            }
        } else if image.predictor == 3 && image.format == 3 && width > 0 {
            for at in together..row.len() {
                row[at] = row[at].wrapping_add(row[at - together]);
            }
            // The first bytes of all the numbers, then the second ones…
            let count = row.len() / width;
            let apart = row.to_vec();
            for i in 0..count {
                for part in 0..width {
                    let place = if self.big_endian {
                        part
                    } else {
                        width - 1 - part
                    };
                    row[i * width + place] = apart[part * count + i];
                }
            }
        }
    }

    fn decode(&self, image: &Image, row: &[u8], count: usize, out: &mut Vec<f32>) {
        let bits = image.bits;
        if !bits.is_multiple_of(8) || bits == 0 {
            let most = 1u32 << bits.min(16);
            out.extend((0..count).map(|i| {
                let mut value = 0u32;
                for bit in i * bits..(i + 1) * bits {
                    let byte = row.get(bit / 8).copied().unwrap_or(0);
                    value = (value << 1) | u32::from((byte >> (7 - bit % 8)) & 1);
                }
                let negative = image.format == 2 && value >= most / 2;
                value as f32 - if negative { most as f32 } else { 0.0 }
            }));
            return;
        }
        let width = bits / 8;
        out.extend(row.chunks_exact(width).take(count).map(|b| {
            let n = self.number(b);
            match (image.format, bits) {
                (3, 16) => half(n as u16),
                (3, 32) => f32::from_bits(n as u32),
                (3, _) => f64::from_bits(n) as f32,
                (2, _) => ((n << (64 - bits)) as i64 >> (64 - bits)) as f32,
                _ => n as f32,
            }
        }));
    }
}

/// The bytes of one value of a tag.
fn width_of(kind: u16) -> u64 {
    match kind {
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 | 16 | 17 | 18 => 8,
        _ => 1,
    }
}

fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let (exponent, rest) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023));
    sign * match exponent {
        0 => rest * 2f32.powi(-24),
        31 if rest == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + rest / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// Never more than `size` bytes, and fewer when some are missing.
fn unpack(raw: Vec<u8>, compression: u64, size: usize) -> Vec<u8> {
    let most = size as u64;
    let mut out = match compression {
        5 => {
            let mut out = Vec::new();
            let mut lzw = weezl::decode::Decoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8);
            let mut raw = raw.as_slice();
            let mut part = vec![0; 64 * 1024];
            while out.len() < size {
                let done = lzw.decode_bytes(raw, &mut part);
                out.extend_from_slice(&part[..done.consumed_out]);
                raw = &raw[done.consumed_in..];
                let stuck = done.consumed_in == 0 && done.consumed_out == 0;
                if stuck || !matches!(done.status, Ok(weezl::LzwStatus::Ok)) {
                    break;
                }
            }
            out
        }
        8 | 32946 => {
            let mut out = Vec::new();
            // What came out before an error is kept.
            let _ = flate2::read::ZlibDecoder::new(raw.as_slice())
                .take(most)
                .read_to_end(&mut out);
            out
        }
        50000 => {
            let mut out = Vec::new();
            if let Ok(zstd) = ruzstd::decoding::StreamingDecoder::new(raw.as_slice()) {
                let _ = zstd.take(most).read_to_end(&mut out);
            }
            out
        }
        32773 => pack_bits(&raw, size),
        _ => raw,
    };
    out.truncate(size);
    out
}

fn pack_bits(raw: &[u8], size: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(code) = raw.get(at).filter(|_| out.len() < size) {
        at += 1;
        match *code as i8 {
            -128 => {}
            n @ 0..=127 => {
                let end = (at + n as usize + 1).min(raw.len());
                out.extend_from_slice(&raw[at..end]);
                at = end;
            }
            n => {
                let Some(byte) = raw.get(at) else { break };
                out.resize(out.len() + 1 + usize::from(n.unsigned_abs()), *byte);
                at += 1;
            }
        }
    }
    out
}

/// The mean of each square of `step` pixels.
struct Shrink {
    step: usize,
    /// Only the first pixel of each square: the mean of two places of a palette is another color.
    pick: bool,
    width: usize,
    height: usize,
    sums: Vec<f32>,
    counts: Vec<u32>,
}

impl Shrink {
    fn new(width: usize, height: usize, step: usize) -> Self {
        let (width, height) = (width.div_ceil(step), height.div_ceil(step));
        Self {
            step,
            pick: false,
            width,
            height,
            sums: vec![0.0; width * height],
            counts: vec![0; width * height],
        }
    }

    fn add<'a>(&mut self, left: usize, y: usize, values: impl Iterator<Item = &'a f32>) {
        let start = y / self.step * self.width;
        for (i, value) in values.enumerate() {
            let at = start + (left + i) / self.step;
            if self.pick && self.counts.get(at) != Some(&0) {
                continue;
            }
            if let (true, Some(sum), Some(count)) = (
                value.is_finite(),
                self.sums.get_mut(at),
                self.counts.get_mut(at),
            ) {
                *sum += value;
                *count += 1;
            }
        }
    }

    fn finish(mut self) -> Plane {
        for (sum, count) in self.sums.iter_mut().zip(&self.counts) {
            *sum = if *count == 0 {
                f32::NAN
            } else {
                *sum / *count as f32
            };
        }
        Plane {
            width: self.width,
            height: self.height,
            values: self.sums,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_numbers() {
        assert_eq!(half(0x3C00), 1.0);
        assert_eq!(half(0xC000), -2.0);
        assert!(half(0x7E00).is_nan());
        assert_eq!(pack_bits(&[1, 7, 8, 0xFE, 9], 5), [7, 8, 9, 9, 9]);
        assert_eq!(pack_bits(&[5, 1], 9), [1]);
    }

    #[test]
    fn a_big_picture_is_the_mean_of_its_squares() {
        let mut shrink = Shrink::new(3, 2, 2);
        shrink.add(0, 0, [1.0, 3.0, 8.0].iter());
        shrink.add(0, 1, [5.0, 7.0, f32::NAN].iter());
        let plane = shrink.finish();
        assert_eq!((plane.width, plane.height), (2, 1));
        assert_eq!(plane.values, [4.0, 8.0]);
    }
}
