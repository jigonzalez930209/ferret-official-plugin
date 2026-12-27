//! The scans of the atomic force microscopes of Bruker, Veeco and Digital Instruments.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use crate::paint::Plane;

const MAX_HEADER: u64 = 4 * 1024 * 1024;
const MAX_SIDE: usize = 16_384;

/// Whether the file begins as one of them.
pub fn is_one(head: &[u8]) -> bool {
    let head = head.strip_prefix(b"\\*").unwrap_or_default();
    let title = head.split(|b| matches!(b, b'\r' | b'\n')).next();
    title.is_some_and(|t| t.to_ascii_lowercase().ends_with(b"file list"))
}

#[derive(Debug, Default)]
pub struct Scan {
    pub channels: Vec<Channel>,
    pub date: String,
    pub microscope: String,
    pub mode: String,
}

#[derive(Debug)]
pub struct Channel {
    pub name: String,
    pub unit: String,
    /// Trace or retrace.
    pub direction: String,
    pub plane: Plane,
    /// From the darkest to the brightest color, as it was set in the microscope.
    pub shown: Option<f64>,
    /// The lines without data of a scan that was stopped.
    pub missing: usize,
    /// The two sides of the scan and their unit.
    pub size: Option<(f64, f64, String)>,
}

impl Channel {
    /// Whether it is the relief of the sample.
    pub fn is_height(&self) -> bool {
        self.unit.ends_with('m') && !self.unit.contains('/')
    }
}

/// A part of the header: `\*Name` and its `\key: value` lines, with keys in lower case.
struct List {
    name: String,
    values: HashMap<String, String>,
}

impl List {
    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    fn number(&self, key: &str) -> Option<f64> {
        first_number(self.get(key)?)
    }

    fn count(&self, key: &str) -> Option<usize> {
        let n = self.number(key)?;
        (n >= 0.0).then_some(n as usize)
    }
}

fn first_number(text: &str) -> Option<f64> {
    text.split_whitespace().next()?.parse().ok()
}

fn lists(header: &str) -> Vec<List> {
    let mut out: Vec<List> = Vec::new();
    for line in header.lines() {
        let Some(line) = line.strip_prefix('\\') else {
            continue;
        };
        if let Some(name) = line.strip_prefix('*') {
            let name = name.trim().to_lowercase();
            if name == "file list end" {
                break;
            }
            out.push(List {
                name,
                values: HashMap::new(),
            });
        } else if let Some(list) = out.last_mut()
            && let Some((key, value)) = split(line)
        {
            list.values.insert(key.to_lowercase(), value.trim().into());
        }
    }
    out
}

/// `@2:Z scale: V [...]`: the group before the first colon is part of the key.
fn split(line: &str) -> Option<(&str, &str)> {
    let grouped = line
        .strip_prefix('@')
        .and_then(|rest| rest.split_once(':'))
        .filter(|(group, _)| !group.is_empty() && group.bytes().all(|b| b.is_ascii_digit()));
    match grouped {
        Some((group, rest)) => {
            let at = group.len() + 2 + rest.find(':')?;
            Some((&line[..at], &line[at + 1..]))
        }
        None => line.split_once(':'),
    }
}

/// A value such as `V [Sens. Zsens] (0.0067 V/LSB) 15.48 V`: the scale it names, the
/// number and the unit.
fn scaled(text: &str) -> Option<(Option<&str>, f64, &str)> {
    let named = text.find('[').zip(text.find(']'));
    let named = named.and_then(|(a, b)| text.get(a + 1..b)).map(str::trim);
    let rest = match text.rfind(')') {
        Some(at) => &text[at + 1..],
        None => match text.rfind(']') {
            Some(at) => &text[at + 1..],
            None => text.trim_start_matches(|c: char| c.is_ascii_uppercase() || c == ' '),
        },
    };
    let rest = rest.trim();
    let (number, unit) = rest.split_once(' ').unwrap_or((rest, ""));
    let named = named.filter(|n| !n.is_empty());
    Some((named, number.parse().ok()?, unit.trim()))
}

fn unit(text: &str) -> String {
    match text {
        "~m" | "um" => "µm".into(),
        "º" | "deg" => "°".into(),
        _ => text.replace('~', "µ").replace('º', "°"),
    }
}

/// How many `to` are in one `from`: `mV` and `V`.
fn times(from: &str, to: &str) -> f64 {
    let power = |u: &str| -> f64 {
        match u.strip_suffix(to.trim_start_matches(['m', 'u', 'µ', 'n', 'p', 'k'])) {
            Some("m") => 1e-3,
            Some("u" | "µ" | "~") => 1e-6,
            Some("n") => 1e-9,
            Some("p") => 1e-12,
            Some("k") => 1e3,
            _ => 1.0,
        }
    };
    power(from) / power(to)
}

/// What one unit of the full range of the data is worth, and its unit.
fn scale(image: &List, all: &[List]) -> (f64, String) {
    let Some(text) = image.get("@2:z scale").or_else(|| image.get("z scale")) else {
        return (1.0, String::new());
    };
    let Some((named, hard, hard_unit)) = scaled(text) else {
        return (1.0, String::new());
    };
    let soft = named.and_then(|name| {
        let key = format!("@{}", name.to_lowercase());
        all.iter()
            .filter(|l| !l.name.ends_with("image list"))
            .find_map(|l| l.get(&key))
            .and_then(scaled)
    });
    match soft {
        Some((_, factor, soft_unit)) => match soft_unit.split_once('/') {
            Some((over, under)) => (hard * factor * times(hard_unit, under), unit(over)),
            None => (hard * factor, unit(hard_unit)),
        },
        None => (hard, unit(hard_unit)),
    }
}

fn quoted(text: &str) -> String {
    match text.split('"').nth(1) {
        Some(name) if !name.is_empty() => name.into(),
        _ => text.trim_matches(['"', ' ']).into(),
    }
}

/// Reads the header and every image of a scan.
pub fn read(file: &mut File) -> Result<Scan, String> {
    let fail = |e: std::io::Error| format!("Cannot read this scan: {e}");
    let total = file.metadata().map_err(fail)?.len();
    file.seek(SeekFrom::Start(0)).map_err(fail)?;
    let mut head = Vec::new();
    file.by_ref()
        .take(MAX_HEADER)
        .read_to_end(&mut head)
        .map_err(fail)?;
    // The header ends with Ctrl+Z.
    head.truncate(head.iter().position(|b| *b == 0x1A).unwrap_or(head.len()));
    let header: String = head.iter().map(|b| char::from(*b)).collect();
    let lists = lists(&header);
    let find = |key: &str| lists.iter().find_map(|l| l.get(key)).unwrap_or_default();
    let version = find("version").trim_start_matches("0x");
    let version = u32::from_str_radix(version, 16).unwrap_or(0);
    // Since 9.2 the data has 32 bits, whatever the header says.
    let bytes = if version >= 0x0920_0000 { 4 } else { 2 };
    let scan_list = lists.iter().find(|l| l.name == "ciao scan list");
    let whole_lines = scan_list.and_then(|l| l.count("number of lines").or(l.count("lines")));
    let mut out = Scan {
        date: find("date").into(),
        microscope: find("microscope").into(),
        mode: quoted(find("@microscopelist")),
        channels: Vec::new(),
    };
    let images = lists.iter().filter(|l| l.name.ends_with("image list"));
    for image in images {
        let sizes = image
            .count("samps/line")
            .zip(image.count("number of lines"));
        let Some((width, mut height)) = sizes else {
            continue;
        };
        let start = image.count("data offset").unwrap_or(0) as u64;
        let most = (1..=MAX_SIDE).contains(&width) && (1..=MAX_SIDE).contains(&height);
        if !most || start == 0 || start >= total {
            continue;
        }
        // A scan that was stopped, or a copy that was cut, has fewer lines.
        let fit = (total - start) / (width * bytes) as u64;
        let cut = fit < height as u64;
        height = height.min(fit as usize);
        if height == 0 {
            continue;
        }
        let mut raw = vec![0; width * height * bytes];
        file.seek(SeekFrom::Start(start)).map_err(fail)?;
        file.read_exact(&mut raw).map_err(fail)?;
        let (scale, unit) = scale(image, &lists);
        let magnify = image.get("@z magnify").and_then(scaled);
        let shown = magnify.map(|(_, times, _)| times * scale.abs());
        // This says the range of the numbers, not how they are written.
        let bits = image.count("bytes/pixel").unwrap_or(2).clamp(1, 4) * 8;
        let scale = scale / 2f64.powi(bits as i32);
        let value = |at: usize| {
            let raw = match (bytes, raw.get(at..at + bytes)) {
                (4, Some([a, b, c, d])) => i32::from_le_bytes([*a, *b, *c, *d]),
                (2, Some([a, b])) => i32::from(i16::from_le_bytes([*a, *b])),
                _ => 0,
            };
            (f64::from(raw) * scale) as f32
        };
        // The first line of the file is the lowest one of the picture.
        let rows = (0..height).rev();
        let values = rows.flat_map(|y| (0..width).map(move |x| (y * width + x) * bytes));
        let mut values: Vec<f32> = values.map(value).collect();
        let missing = empty_lines(&mut values, width);
        let name = image.get("@2:image data").or(image.get("image data"));
        out.channels.push(Channel {
            name: quoted(name.unwrap_or_default()),
            unit,
            direction: image.get("line direction").unwrap_or_default().into(),
            plane: Plane {
                width,
                height,
                values,
            },
            shown: shown.filter(|s| *s > 0.0),
            missing,
            size: size(image, height, whole_lines).filter(|_| !cut),
        });
    }
    Ok(out)
}

/// The lines that were never measured have one value from side to side, at the end of the
/// scan. They are left as missing; says how many there are.
fn empty_lines(values: &mut [f32], width: usize) -> usize {
    let empty = |row: &[f32]| width > 1 && row.iter().all(|v| *v == row[0]);
    let above = values.chunks_exact(width).take_while(|r| empty(r)).count();
    let below = values
        .chunks_exact(width)
        .rev()
        .take_while(|r| empty(r))
        .count();
    // One line alone may be a flat place of the sample.
    let [above, below] = [above, below].map(|n| if n < 2 { 0 } else { n });
    if above + below >= values.len() / width {
        return 0;
    }
    let end = values.len();
    values[..above * width].fill(f32::NAN);
    values[end - below * width..].fill(f32::NAN);
    above + below
}

/// `7.5 7.5 ~m`, or `7500 nm` in older files.
fn size(image: &List, height: usize, whole_lines: Option<usize>) -> Option<(f64, f64, String)> {
    let mut words = image.get("scan size")?.split_whitespace();
    let x: f64 = words.next()?.parse().ok()?;
    let second = words.next()?;
    let (mut y, name) = match second.parse::<f64>() {
        Ok(y) => (y, words.next()?),
        Err(_) => (x, second),
    };
    // The size is that of the whole square; a scan of fewer lines covers a part of it.
    if image.get("aspect ratio").is_some_and(|a| a != "1:1") {
        let whole = whole_lines.or(image.count("samps/line"))?;
        y *= height as f64 / whole.max(1) as f64;
    }
    (x > 0.0 && y > 0.0).then(|| (x, y, unit(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_of_the_header() {
        let z = "V [Sens. Zsens] (0.006713867 V/LSB) 15.48218 V";
        assert_eq!(scaled(z), Some((Some("Sens. Zsens"), 15.48218, "V")));
        assert_eq!(scaled("V 13.37838 nm/V"), Some((None, 13.37838, "nm/V")));
        assert_eq!(scaled("V 1.000000 "), Some((None, 1.0, "")));
        assert_eq!(split("@2:Z scale: V 1"), Some(("@2:Z scale", " V 1")));
        assert_eq!(split("Date: 01:16:11 PM"), Some(("Date", " 01:16:11 PM")));
        assert_eq!(split("@Sens. Zsens: V"), Some(("@Sens. Zsens", " V")));
        assert!((times("mV", "V") - 1e-3).abs() < 1e-12);
        assert!((times("V", "V") - 1.0).abs() < 1e-12);
    }

    #[test]
    fn only_their_files() {
        assert!(is_one(b"\\*File list\r\n\\Version"));
        assert!(is_one(b"\\*Force file list\r\n"));
        assert!(!is_one(b"7z\xBC\xAF"));
        assert!(!is_one(b""));
    }
}
