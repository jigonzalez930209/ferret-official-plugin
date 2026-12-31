//! The `.czi` files of Zeiss microscopes: a chain of segments, each with its name and size.
//! The pictures are in parts, each with its channel, height, moment and place.

use std::io::{Read, Seek, SeekFrom};

use crate::paint::Plane;

/// A rectangle of the slide with its own pictures.
#[derive(Clone, Copy)]
struct Scene {
    id: i32,
    left: i64,
    top: i64,
    width: usize,
    height: usize,
}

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
    /// Scenes of the file.
    pub scenes: usize,
    /// Every part of the file, and where each scene is. The fields above are of one of them.
    all: Vec<Part>,
    places: Vec<Scene>,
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
        let none = "This CZI file has no picture, or it is damaged";
        czi.all = std::mem::take(&mut czi.parts);
        let mut ids: Vec<i32> = czi.all.iter().map(|p| p.scene).collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let parts = || czi.all.iter().filter(|p| p.scene == id);
            let left = parts().map(|p| p.x).min().ok_or(none)?;
            let top = parts().map(|p| p.y).min().ok_or(none)?;
            let right = parts().map(|p| p.x + p.width as i64).max();
            let bottom = parts().map(|p| p.y + p.height as i64).max();
            let width = right.ok_or(none)? - left;
            let height = bottom.ok_or(none)? - top;
            if width > MOST_SIDE || height > MOST_SIDE {
                return Err(none.into());
            }
            czi.places.push(Scene {
                id,
                left,
                top,
                width: width as usize,
                height: height as usize,
            });
        }
        czi.scenes = czi.places.len();
        if !czi.show(0) {
            return Err(none.into());
        }
        Ok(czi)
    }

    /// Takes the parts and the size of the scene at `at`, the first one being 0.
    pub fn show(&mut self, at: usize) -> bool {
        let Some(scene) = self.places.get(at).copied() else {
            return false;
        };
        self.parts = self
            .all
            .iter()
            .filter(|p| p.scene == scene.id)
            .copied()
            .collect();
        (self.left, self.top) = (scene.left, scene.top);
        (self.width, self.height) = (scene.width, scene.height);
        true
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
            let (colors, size) = shape(part)?;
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
        4 => unjxr(&stored, part)?,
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

/// A JPEG XR picture, with its values as those of the other parts: blue first.
fn unjxr(bytes: &[u8], part: &Part) -> Result<Vec<u8>, String> {
    let bad = "This CZI file is cut or damaged";
    let image = openreadout_jpegxr::decode(bytes, MOST_BYTES as usize).map_err(|_| bad)?;
    let (colors, size) = (image.channels as usize, image.sample.bytes());
    if (image.width as usize, image.height as usize) != (part.width, part.height)
        || (colors, size) != shape(part)?
    {
        return Err(bad.into());
    }
    let mut data = image.data;
    if colors >= 3 && !image.bgr {
        for place in data.chunks_exact_mut(colors * size) {
            for byte in 0..size {
                place.swap(byte, 2 * size + byte);
            }
        }
    }
    Ok(data)
}

/// The colors of each place of a part and the bytes of each.
fn shape(part: &Part) -> Result<(usize, usize), String> {
    match part.pixel {
        0 => Ok((1, 1)),
        1 => Ok((1, 2)),
        3 => Ok((3, 1)),
        4 => Ok((3, 2)),
        12 => Ok((1, 4)),
        other => Err(format!("This kind of CZI pixel is not read yet ({other})")),
    }
}

fn unzstd(bytes: &[u8], wanted: u64) -> Result<Vec<u8>, String> {
    let bad = |_| "This CZI file is cut or damaged".to_owned();
    let decoder = ruzstd::decoding::StreamingDecoder::new(bytes)
        .map_err(|_| "This CZI file is cut or damaged".to_owned())?;
    let mut out = Vec::new();
    decoder.take(wanted).read_to_end(&mut out).map_err(bad)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::*;

    /// 32 × 32 in JPEG XR without losses, red first: the left half orange, the right one blue.
    const COLORS: &[&str] = &[
        "SUm8ASAAAAAkw91vA07+S7GFPXd2jckNAAAAAAAAAAAIAAG8AQAQAAAACAAAAAK8BAABAAAAAAAAAIC8BAABAAAAIAAA",
        "AIG8BAABAAAAIAAAAIK8CwABAAAAAADAQoO8CwABAAAAAADAQsC8BAABAAAAhgAAAMG8BAABAAAADgMAAAAAAABXTVBI",
        "T1RPABEBwHEAHwAfYADAAAAMAAAAwAAAAAAEb/8AAQAAAQB0xxzO94AAAAAAAAAAADAYDAAAYwBRFE0fnim55Ab5dHOO",
        "SUSy2c798KyD444Hx2puJoOxtB2O1NxWpuJoP1jpamg+MNcQa4g1xBriDXF0aKsN3xtUS7aahcwX/zZt9pJWcKxL/G0K",
        "hd8bQvRPKzhXonlZwqN++bNWM+X8KjftNTV0+957T/lz3P8+a5/lwrn+XCuCRIwkCIJvxJhEEYQ4YTXEEtoghe4OeYSN",
        "3RBEBkLe3Bb24LIAAI7/QAAAAAAAAAgAAAAAAAMiKJEi8kFL3cBvmYko5JVvvNN95IfPiHz4m+9UCnefEePsy7lFcorl",
        "Fd1XYnsmXdieyZYx5457GPPHPaxO38arE/7gqMeU8d6UV8+njixP+4+7M3JNHHal95+qX3n6pf8+ql/z9qX/P3t+zI9D",
        "WP8HvZ7uaOHgkDAkTGBN+YIdECIRAlsQJrsGCGBDn7gM+DBI3IyGCIGfuNz3G1PtuCT3Gw91TmA5zAc5jc5jc5jYeanM",
        "bDyUAAEAIAAAAAAAAAAAAAABEb8y3PADfwo5B+TVtjeaD0eKN5oPKIPR4g9HiDyiucRt5q5ajAXbJC3ctV3K7ZNFfbJo",
        "rSerOFrH7z9pPVnC1j/B7WP3n7WL/l1rF8HWsXwe0nrXiNYvg9wniRd6NyrWiOHjtYvgrWL4K1a0Rw8dq1ojh47khAlh",
        "dECWHhBMZJ3Lk7l4I/oSIrAhsCICBI+NghRhxgiEIIXAACAOLCTBRDKQYCGIYwGExuzqhNkK/hSTF+jdyg6uUHVy1XLV",
        "coOj5o8dy1HzMdyiuUX2TRX9k0V3KI+br+yaK1s2zhRZff9rL7/tZfP2svn7WX368TSXj8hrL514mlkfoay+day+data",
        "I4fQ1a0Rw+hrL514mlkfoataI4fQz4LJTSfk+aQJYekCWUAJjD5iZ8xM+YmfMTuSPmJ3JHzEz5ifBIGgkXcBDqCICBI3",
        "4g4iECFgBEA8CPmJ3JDwKTuPUA==",
    ];

    #[test]
    fn a_color_camera_in_jpeg_xr_keeps_its_colors() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(COLORS.concat())
            .unwrap();
        let part = Part {
            width: 32,
            height: 32,
            pixel: 3,
            compression: 4,
            ..Part::default()
        };
        let raw = unjxr(&bytes, &part).unwrap();
        // Blue first, as the other parts of a camera.
        assert_eq!(&raw[..3], &[10, 30, 200]);
        assert_eq!(&raw[31 * 3..32 * 3], &[200, 30, 10]);
        // Cut, or of another size than the part says: said, never a fall.
        assert!(unjxr(&bytes[..bytes.len() / 2], &part).is_err());
        assert!(unjxr(&bytes, &Part { width: 16, ..part }).is_err());
        assert!(unjxr(&bytes, &Part { pixel: 1, ..part }).is_err());
    }
}
