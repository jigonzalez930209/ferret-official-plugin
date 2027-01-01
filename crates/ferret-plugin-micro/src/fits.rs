//! The FITS files of astronomy: headers of 80 letters a line, then big-endian numbers whose
//! first row is the bottom of the picture.

use std::io::{Read, Seek, SeekFrom};

use crate::paint::Plane;

const BLOCK: u64 = 2880;
const CARD: usize = 80;
/// The most blocks of one header, and the most parts of one file.
const MOST_BLOCKS: usize = 2000;
const MOST_PARTS: usize = 200;
/// The longest row that is read.
const MOST_WIDE: u64 = 200_000;

pub fn is_one(head: &[u8]) -> bool {
    head.starts_with(b"SIMPLE  =")
}

/// One part of the file: its header and where its numbers are.
#[derive(Debug, Default)]
pub struct Hdu {
    cards: Vec<(String, String)>,
    start: u64,
}

impl Hdu {
    pub fn get(&self, key: &str) -> Option<&str> {
        let found = self.cards.iter().find(|(k, _)| k == key);
        found.map(|(_, v)| v.as_str())
    }

    fn whole(&self, key: &str) -> Option<i64> {
        self.get(key)?.parse().ok()
    }

    fn real(&self, key: &str) -> Option<f64> {
        // Old programs write the exponent with a D.
        self.get(key)?.replace(['D', 'd'], "E").parse().ok()
    }

    fn axis(&self, n: i64) -> u64 {
        let size = self.whole(&format!("NAXIS{n}"));
        size.and_then(|s| u64::try_from(s).ok()).unwrap_or(0)
    }

    fn axes(&self) -> i64 {
        self.whole("NAXIS").unwrap_or(0).clamp(0, 999)
    }

    pub fn bits(&self) -> i64 {
        self.whole("BITPIX").unwrap_or(0)
    }

    /// The bytes of its numbers, without the filling of the last block.
    fn length(&self) -> Option<u64> {
        if self.axes() == 0 {
            return Some(0);
        }
        // "Random groups" say that their first side is zero.
        let from = if self.axis(1) == 0 { 2 } else { 1 };
        let mut count = 1u64;
        for n in from..=self.axes() {
            count = count.checked_mul(self.axis(n))?;
        }
        let extra = u64::try_from(self.whole("PCOUNT").unwrap_or(0)).ok()?;
        let groups = u64::try_from(self.whole("GCOUNT").unwrap_or(1)).ok()?;
        count
            .checked_add(extra)?
            .checked_mul(groups)?
            .checked_mul(self.bits().unsigned_abs() / 8)
    }

    /// The width, height and number of pictures, when it is an image.
    pub fn image(&self) -> Option<(usize, usize, usize)> {
        let kind = self.get("XTENSION");
        if kind.is_some_and(|k| k != "IMAGE") || self.axes() < 2 {
            return None;
        }
        if ![8, 16, 32, 64, -32, -64].contains(&self.bits()) {
            return None;
        }
        let (w, h) = (self.axis(1), self.axis(2));
        let mut planes = 1u64;
        for n in 3..=self.axes() {
            planes = planes.checked_mul(self.axis(n))?;
        }
        // Sides whose bytes cannot even be counted are not a picture.
        self.length()?;
        if w == 0 || h == 0 || planes == 0 || w > MOST_WIDE {
            return None;
        }
        Some((
            usize::try_from(w).ok()?,
            usize::try_from(h).ok()?,
            usize::try_from(planes).ok()?,
        ))
    }

    /// The rows and the names of the columns, when it is a table.
    pub fn table(&self) -> Option<(u64, Vec<String>)> {
        if !matches!(self.get("XTENSION"), Some("BINTABLE" | "TABLE")) {
            return None;
        }
        let columns = self.whole("TFIELDS").unwrap_or(0).clamp(0, 999);
        let names = (1..=columns).map(|n| {
            let name = self.get(&format!("TTYPE{n}")).unwrap_or_default();
            if name.is_empty() {
                n.to_string()
            } else {
                name.to_owned()
            }
        });
        Some((self.axis(2), names.collect()))
    }

    pub fn compressed(&self) -> bool {
        self.get("ZIMAGE") == Some("T")
    }

    /// One picture of the image, taking one of every `step` numbers. The rows are turned over,
    /// so that the first one is the top.
    pub fn plane(
        &self,
        file: &mut (impl Read + Seek),
        index: usize,
        step: usize,
    ) -> Result<Plane, String> {
        let (w, h, _) = self.image().ok_or("Not an image")?;
        let size = (self.bits().unsigned_abs() / 8) as usize;
        let row_length = w * size;
        let scale = self.real("BSCALE").unwrap_or(1.0);
        let zero = self.real("BZERO").unwrap_or(0.0);
        let blank = self.whole("BLANK");
        let step = step.max(1);
        let mut plane = Plane {
            width: w.div_ceil(step),
            height: h.div_ceil(step),
            values: Vec::new(),
        };
        let mut row = vec![0; row_length];
        let first = (index as u64)
            .checked_mul(h as u64)
            .and_then(|r| r.checked_mul(row_length as u64))
            .and_then(|r| r.checked_add(self.start))
            .ok_or("Too big")?;
        for y in (0..h).step_by(step).collect::<Vec<_>>().into_iter().rev() {
            let at = first + (y * row_length) as u64;
            file.seek(SeekFrom::Start(at))
                .and_then(|_| file.read_exact(&mut row))
                .map_err(|e| e.to_string())?;
            for bytes in row.chunks_exact(size).step_by(step) {
                let value = number(bytes, self.bits(), blank);
                plane.values.push((value * scale + zero) as f32);
            }
        }
        Ok(plane)
    }
}

fn number(bytes: &[u8], bits: i64, blank: Option<i64>) -> f64 {
    let mut eight = [0; 8];
    let from = 8usize.saturating_sub(bytes.len());
    eight[from..].copy_from_slice(&bytes[..8 - from]);
    let raw = u64::from_be_bytes(eight);
    let whole = match bits {
        8 => i64::from(raw as u8),
        16 => i64::from(raw as u16 as i16),
        32 => i64::from(raw as u32 as i32),
        64 => raw as i64,
        -32 => return f64::from(f32::from_bits(raw as u32)),
        _ => return f64::from_bits(raw),
    };
    if blank == Some(whole) {
        f64::NAN
    } else {
        whole as f64
    }
}

/// `KEY     = value / comment`, where a text goes between quotes and doubles its own.
fn card(line: &[u8]) -> Option<(String, String)> {
    let line = String::from_utf8_lossy(line);
    let (key, rest) = line.split_once('=')?;
    let key = key.trim_end();
    if key.is_empty() || key.len() > 8 || key.contains(' ') {
        return None;
    }
    let rest = rest.trim_start();
    let value = if let Some(text) = rest.strip_prefix('\'') {
        let mut out = String::new();
        let mut letters = text.chars().peekable();
        while let Some(c) = letters.next() {
            if c == '\'' && letters.next_if_eq(&'\'').is_none() {
                break;
            }
            out.push(c);
        }
        out.trim_end().to_owned()
    } else {
        rest.split('/').next().unwrap_or_default().trim().to_owned()
    };
    Some((key.to_owned(), value))
}

/// The next header, or none at the end of the file.
fn header(file: &mut impl Read) -> Option<Vec<(String, String)>> {
    let mut cards = Vec::new();
    let mut block = [0; BLOCK as usize];
    for _ in 0..MOST_BLOCKS {
        file.read_exact(&mut block).ok()?;
        for line in block.as_chunks::<CARD>().0 {
            if line.starts_with(b"END ") {
                return Some(cards);
            }
            cards.extend(card(line));
        }
    }
    None
}

pub fn read(file: &mut (impl Read + Seek)) -> Vec<Hdu> {
    let mut parts = Vec::new();
    let mut at = 0u64;
    while parts.len() < MOST_PARTS {
        if file.seek(SeekFrom::Start(at)).is_err() {
            break;
        }
        let Some(cards) = header(file) else { break };
        let Ok(start) = file.stream_position() else {
            break;
        };
        let part = Hdu { cards, start };
        let next = part
            .length()
            .and_then(|n| n.checked_next_multiple_of(BLOCK))
            .and_then(|n| n.checked_add(start));
        parts.push(part);
        match next {
            Some(next) => at = next,
            None => break,
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn file(cards: &[&str], data: &[u8]) -> Vec<u8> {
        let mut out: Vec<u8> = cards
            .iter()
            .chain(&["END"])
            .flat_map(|c| format!("{c:<80}").into_bytes())
            .collect();
        out.resize(out.len().next_multiple_of(2880), b' ');
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(2880), 0);
        out
    }

    #[test]
    fn an_image_of_whole_numbers_is_scaled_and_turned_over() {
        // 2 x 2: the bottom row first. Unsigned 16 bits are written with a zero of 32768.
        let data: Vec<u8> = [-32768i16, -32767, -32766, 0]
            .iter()
            .flat_map(|v| v.to_be_bytes())
            .collect();
        let bytes = file(
            &[
                "SIMPLE  =                    T",
                "BITPIX  =                   16",
                "NAXIS   =                    2",
                "NAXIS1  =                    2",
                "NAXIS2  =                    2",
                "BZERO   =              3.2768D4 / unsigned",
                "BLANK   =                    0",
                "OBJECT  = 'Barnard''s star / b' / the name",
            ],
            &data,
        );
        assert!(is_one(&bytes));
        let mut file = Cursor::new(bytes);
        let parts = read(&mut file);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].get("OBJECT"), Some("Barnard's star / b"));
        assert_eq!(parts[0].image(), Some((2, 2, 1)));
        let plane = parts[0].plane(&mut file, 0, 1).unwrap();
        assert_eq!(plane.values[0], 2.0);
        assert!(plane.values[1].is_nan());
        assert_eq!(plane.values[2..], [0.0, 1.0]);
    }

    #[test]
    fn a_table_after_an_empty_start_is_found_with_its_columns() {
        let mut bytes = file(
            &[
                "SIMPLE  =                    T",
                "BITPIX  =                    8",
                "NAXIS   =                    0",
            ],
            &[],
        );
        bytes.extend(file(
            &[
                "XTENSION= 'BINTABLE'",
                "BITPIX  =                    8",
                "NAXIS   =                    2",
                "NAXIS1  =                    8",
                "NAXIS2  =                    3",
                "TFIELDS =                    2",
                "TTYPE1  = 'RA      '",
                "TTYPE2  = 'DEC     '",
            ],
            &[0; 24],
        ));
        let parts = read(&mut Cursor::new(bytes));
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].image(), None);
        let (rows, names) = parts[1].table().unwrap();
        assert_eq!((rows, names), (3, vec!["RA".to_owned(), "DEC".to_owned()]));
    }

    #[test]
    fn a_cube_of_real_numbers_gives_each_of_its_pictures() {
        let data: Vec<u8> = [1.5f32, 2.5].iter().flat_map(|v| v.to_be_bytes()).collect();
        let bytes = file(
            &[
                "SIMPLE  =                    T",
                "BITPIX  =                  -32",
                "NAXIS   =                    3",
                "NAXIS1  =                    1",
                "NAXIS2  =                    1",
                "NAXIS3  =                    2",
            ],
            &data,
        );
        let mut file = Cursor::new(bytes);
        let parts = read(&mut file);
        assert_eq!(parts[0].image(), Some((1, 1, 2)));
        assert_eq!(parts[0].plane(&mut file, 1, 1).unwrap().values, [2.5]);
    }

    #[test]
    fn sizes_that_do_not_fit_are_refused_without_reading_them() {
        let bytes = file(
            &[
                "SIMPLE  =                    T",
                "BITPIX  =                   64",
                "NAXIS   =                    3",
                "NAXIS1  =               100000",
                "NAXIS2  =  9000000000000000000",
                "NAXIS3  =  9000000000000000000",
            ],
            &[],
        );
        let mut file = Cursor::new(bytes);
        let parts = read(&mut file);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].image(), None);
    }
}
