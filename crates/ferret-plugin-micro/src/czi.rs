//! The `.czi` files of Zeiss microscopes: a chain of segments, each with its name and size.
//! The pictures are in parts, each with its channel, height, moment and place.

use std::io::{Read, Seek, SeekFrom};

use crate::paint::Plane;

/// Parts listed of one file.
const MOST_PARTS: usize = 100_000;
/// Segments walked.
const MOST_SEGMENTS: usize = 400_000;
/// Of one part, as it is in the file and once opened.
const MOST_BYTES: u64 = 512 * 1024 * 1024;
const MOST_TEXT: u64 = 64 * 1024 * 1024;
/// Of a side of a whole picture, made of all its parts.
const MOST_SIDE: i64 = 200_000;

/// What one part of a picture is and where its bytes are.
#[derive(Clone, Copy, Debug, Default)]
pub struct Part {
    pub channel: i32,
    pub z: i32,
    pub t: i32,
    scene: i32,
    x: i64,
    y: i64,
    width: usize,
    height: usize,
    pixel: i32,
    compression: i32,
    data: u64,
    bytes: u64,
}

#[derive(Default)]
pub struct Czi {
    pub parts: Vec<Part>,
    /// Left and top of the whole picture, and its size.
    left: i64,
    top: i64,
    pub width: usize,
    pub height: usize,
    /// Scenes of the file: only the first is shown.
    pub scenes: usize,
    pub xml: String,
}

pub fn is_one(head: &[u8]) -> bool {
    head.starts_with(b"ZISRAWFILE")
}

fn int(bytes: &[u8], at: usize) -> i32 {
    let four = bytes.get(at..at + 4).and_then(|b| b.try_into().ok());
    four.map_or(0, i32::from_le_bytes)
}

fn long(bytes: &[u8], at: usize) -> u64 {
    let eight = bytes.get(at..at + 8).and_then(|b| b.try_into().ok());
    eight.map_or(0, u64::from_le_bytes)
}

fn read_at(file: &mut (impl Read + Seek), at: u64, len: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut out = Vec::new();
    file.take(len).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The head of a picture part: what its segment says before its bytes.
fn part(file: &mut (impl Read + Seek), body: u64) -> Option<Part> {
    let head = read_at(file, body, 16 + 32 + 20 * 32)?;
    let meta = u64::from(u32::try_from(int(&head, 0)).ok()?);
    let entry = head.get(16..)?;
    if entry.get(..2)? != b"DV" {
        return None;
    }
    let count = usize::try_from(int(entry, 28)).ok()?.min(32);
    let mut part = Part {
        pixel: int(entry, 2),
        compression: int(entry, 18),
        bytes: long(&head, 8),
        // The fixed beginning takes 256 bytes at least.
        data: body
            .checked_add((16 + 32 + 20 * count as u64).max(256))?
            .checked_add(meta)?,
        ..Default::default()
    };
    for i in 0..count {
        let d = entry.get(32 + 20 * i..52 + 20 * i)?;
        let (start, size, stored) = (int(d, 4), int(d, 8), int(d, 16));
        match d.first()? {
            // A smaller copy of the whole, to look from far: not needed.
            b'X' | b'Y' if stored != 0 && stored != size => return None,
            b'X' => (part.x, part.width) = (start.into(), usize::try_from(size).ok()?),
            b'Y' => (part.y, part.height) = (start.into(), usize::try_from(size).ok()?),
            b'C' => part.channel = start,
            b'Z' => part.z = start,
            b'T' => part.t = start,
            b'S' => part.scene = start,
            _ => {}
        }
    }
    (part.width > 0 && part.height > 0).then_some(part)
}

impl Czi {
    pub fn read(file: &mut (impl Read + Seek)) -> Result<Self, String> {
        let end = file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
        let mut czi = Self::default();
        let mut at = 0u64;
        for _ in 0..MOST_SEGMENTS {
            let Some(head) = read_at(file, at, 32).filter(|h| h.len() == 32) else {
                break;
            };
            let (body, size) = (at + 32, long(&head, 16));
            if head.starts_with(b"ZISRAWSUBBLOCK") && czi.parts.len() < MOST_PARTS {
                czi.parts.extend(part(file, body));
            } else if head.starts_with(b"ZISRAWMETADATA") {
                let len = read_at(file, body, 4).map_or(0, |b| int(&b, 0));
                let len = u64::try_from(len).unwrap_or(0).min(MOST_TEXT);
                let text = read_at(file, body + 256, len).unwrap_or_default();
                czi.xml = String::from_utf8_lossy(&text).into_owned();
            }
            match body.checked_add(size) {
                Some(next) if size > 0 && next < end => at = next,
                _ => break,
            }
        }
        let mut scenes: Vec<i32> = czi.parts.iter().map(|p| p.scene).collect();
        scenes.sort_unstable();
        scenes.dedup();
        czi.scenes = scenes.len();
        if let Some(first) = scenes.first() {
            czi.parts.retain(|p| p.scene == *first);
        }
        let none = "This CZI file has no picture, or it is damaged";
        let left = czi.parts.iter().map(|p| p.x).min().ok_or(none)?;
        let top = czi.parts.iter().map(|p| p.y).min().ok_or(none)?;
        let right = czi.parts.iter().map(|p| p.x + p.width as i64).max();
        let bottom = czi.parts.iter().map(|p| p.y + p.height as i64).max();
        let width = right.ok_or(none)? - left;
        let height = bottom.ok_or(none)? - top;
        if width > MOST_SIDE || height > MOST_SIDE {
            return Err(none.into());
        }
        (czi.left, czi.top) = (left, top);
        (czi.width, czi.height) = (width as usize, height as usize);
        Ok(czi)
    }

    /// Colors of each place: one, or three of a color camera.
    pub fn samples(&self) -> usize {
        match self.parts.first().map(|p| p.pixel) {
            Some(3 | 4) => 3,
            _ => 1,
        }
    }

    pub fn bits(&self) -> u32 {
        match self.parts.first().map(|p| p.pixel) {
            Some(0 | 3) => 8,
            Some(12) => 32,
            _ => 16,
        }
    }

    /// One channel at one height and moment, one of each `step` places. One plane for each
    /// color of the camera, red first.
    pub fn planes(
        &self,
        file: &mut (impl Read + Seek),
        (channel, z, t): (i32, i32, i32),
        step: usize,
    ) -> Result<Vec<Plane>, String> {
        let (width, height) = (self.width.div_ceil(step), self.height.div_ceil(step));
        let empty = Plane {
            width,
            height,
            values: vec![f32::NAN; width * height],
        };
        let samples = self.samples();
        let mut planes = vec![empty; samples];
        let here = |p: &&Part| (p.channel, p.z, p.t) == (channel, z, t);
        for part in self.parts.iter().filter(here) {
            // Bytes of one value; the colors of a camera come blue first.
            let (size, colors) = match part.pixel {
                0 => (1, 1),
                1 => (2, 1),
                3 => (1, 3),
                4 => (2, 3),
                12 => (4, 1),
                other => return Err(format!("This kind of CZI pixel is not read yet ({other})")),
            };
            if colors != samples {
                continue;
            }
            let raw = opened(file, part, size * colors)?;
            let (x0, y0) = ((part.x - self.left) as usize, (part.y - self.top) as usize);
            for (row, line) in raw.chunks_exact(part.width * size * colors).enumerate() {
                let y = y0 + row;
                if !y.is_multiple_of(step) {
                    continue;
                }
                for x in (x0.next_multiple_of(step)..x0 + part.width).step_by(step) {
                    let at = y / step * width + x / step;
                    for (color, plane) in planes.iter_mut().enumerate() {
                        let from = ((x - x0) * colors + (colors - 1 - color)) * size;
                        let value = match line.get(from..from + size) {
                            Some([a]) => f32::from(*a),
                            Some([a, b]) => f32::from(u16::from_le_bytes([*a, *b])),
                            Some([a, b, c, d]) => f32::from_le_bytes([*a, *b, *c, *d]),
                            _ => f32::NAN,
                        };
                        if let Some(to) = plane.values.get_mut(at) {
                            *to = value;
                        }
                    }
                }
            }
        }
        Ok(planes)
    }
}

/// The values of a part, without compression.
fn opened(file: &mut (impl Read + Seek), part: &Part, each: usize) -> Result<Vec<u8>, String> {
    let wanted = (part.width as u64)
        .checked_mul(part.height as u64)
        .and_then(|n| n.checked_mul(each as u64))
        .filter(|n| *n <= MOST_BYTES)
        .ok_or("A picture of this file is too big")?;
    let cut = "This CZI file is cut or damaged";
    let stored = read_at(file, part.data, part.bytes.min(MOST_BYTES)).ok_or(cut)?;
    let raw = match part.compression {
        0 => stored,
        5 => unzstd(&stored, wanted)?,
        6 => {
            // A short head says whether the low and the high bytes were put apart.
            let head = usize::from(*stored.first().ok_or(cut)?);
            let apart = head == 3 && stored.get(1) == Some(&1) && stored.get(2) == Some(&1);
            let raw = unzstd(stored.get(head..).ok_or(cut)?, wanted)?;
            if apart {
                let (low, high) = raw.split_at(raw.len() / 2);
                low.iter().zip(high).flat_map(|(l, h)| [*l, *h]).collect()
            } else {
                raw
            }
        }
        other => {
            return Err(format!(
                "The pictures of this CZI file are compressed in a way that is not read yet ({other})"
            ));
        }
    };
    if (raw.len() as u64) < wanted {
        return Err(cut.into());
    }
    Ok(raw)
}

fn unzstd(bytes: &[u8], wanted: u64) -> Result<Vec<u8>, String> {
    let bad = |_| "This CZI file is cut or damaged".to_owned();
    let decoder = ruzstd::decoding::StreamingDecoder::new(bytes)
        .map_err(|_| "This CZI file is cut or damaged".to_owned())?;
    let mut out = Vec::new();
    decoder.take(wanted).read_to_end(&mut out).map_err(bad)?;
    Ok(out)
}
