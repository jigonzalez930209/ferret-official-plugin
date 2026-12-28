//! Texts, tables and logs.
use crate::Report;
use crate::find::{Finder, Found};

enum Letters {
    Utf8,
    Wide {
        big: bool,
    },
    /// One byte for each letter: they are kept as they are.
    Single,
}

fn read(bytes: &[u8]) -> (String, Letters) {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_owned(), Letters::Utf8);
    }
    let big = bytes.starts_with(&[0xfe, 0xff]);
    if big || bytes.starts_with(&[0xff, 0xfe]) {
        let letters = bytes.as_chunks::<2>().0.iter().map(|c| {
            if big {
                u16::from_be_bytes(*c)
            } else {
                u16::from_le_bytes(*c)
            }
        });
        let letters: Vec<u16> = letters.collect();
        return (String::from_utf16_lossy(&letters), Letters::Wide { big });
    }
    (
        bytes.iter().map(|b| char::from(*b)).collect(),
        Letters::Single,
    )
}

fn write(text: &str, letters: &Letters) -> Vec<u8> {
    match letters {
        Letters::Utf8 => text.as_bytes().to_vec(),
        Letters::Wide { big } => text
            .encode_utf16()
            .flat_map(|c| {
                if *big {
                    c.to_be_bytes()
                } else {
                    c.to_le_bytes()
                }
            })
            .collect(),
        Letters::Single => text
            .chars()
            .map(|c| u8::try_from(c).unwrap_or(b'?'))
            .collect(),
    }
}

/// Another text in the place of what was found.
pub fn replace(text: &str, found: &[Found], json: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for one in found {
        out.push_str(&text[last..one.at.start]);
        let own = &text[one.at.clone()];
        // A number that is not between quotes has to be a number still.
        let before = text[..one.at.start].trim_end().chars().next_back();
        let number = json
            && own.bytes().all(|b| b.is_ascii_digit())
            && matches!(before, None | Some(':' | '[' | ','));
        out.push_str(if number { "0" } else { one.kind.mark() });
        last = one.at.end;
    }
    out.push_str(&text[last..]);
    out
}

pub fn clean(bytes: &[u8], json: bool, finder: &Finder, report: &mut Report) -> Vec<u8> {
    let (text, letters) = read(bytes);
    let found = finder.find(&text);
    report.found(&text, &found);
    if found.is_empty() {
        return bytes.to_vec();
    }
    write(&replace(&text, &found, json), &letters)
}
