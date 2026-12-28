//! The pictures inside a RAW file.

pub struct Jpeg {
    pub start: usize,
    pub end: usize,
    pub pixels: u64,
}

/// Every complete, ordinary JPEG in the file. The thumbnail inside a JPEG's own EXIF
/// block is not its end, and the sensor data of some cameras is a lossless JPEG that is
/// not a picture.
pub fn jpegs(bytes: &[u8]) -> Vec<Jpeg> {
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
