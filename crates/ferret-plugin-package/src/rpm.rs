//! The header of an RPM package: name, version, description and file list.
use std::io::Read;

use ferret_plugin_sdk::{PreviewBlock, human_size, read_limited};

use crate::{MAX_LIST, file_table, summary};

const MAX_HEADER: u64 = 64 * 1024 * 1024;

const NAME: u32 = 1000;
const VERSION: u32 = 1001;
const RELEASE: u32 = 1002;
const SUMMARY: u32 = 1004;
const DESCRIPTION: u32 = 1005;
const SIZE: u32 = 1009;
const VENDOR: u32 = 1011;
const LICENSE: u32 = 1014;
const URL: u32 = 1020;
const ARCH: u32 = 1022;
const FILE_SIZES: u32 = 1028;
const DIR_INDEXES: u32 = 1116;
const BASE_NAMES: u32 = 1117;
const DIR_NAMES: u32 = 1118;

struct Header {
    index: Vec<u8>,
    store: Vec<u8>,
}

impl Header {
    fn read(file: &mut impl Read) -> Result<Self, String> {
        let bad = |_| "Damaged RPM package".to_owned();
        let mut intro = [0u8; 16];
        file.read_exact(&mut intro).map_err(bad)?;
        if intro[..3] != [0x8E, 0xAD, 0xE8] {
            return Err("Damaged RPM package".into());
        }
        let entries = u64::from(be(&intro, 8).unwrap_or(0));
        let size = u64::from(be(&intro, 12).unwrap_or(0));
        let mut read = |len: u64| {
            if len > MAX_HEADER {
                return Err("The RPM header is too large to preview".to_owned());
            }
            let part = read_limited(file.take(len), len, "the RPM header")?;
            if part.len() as u64 == len {
                Ok(part)
            } else {
                Err("Damaged RPM package".to_owned())
            }
        };
        Ok(Self {
            index: read(entries * 16)?,
            store: read(size)?,
        })
    }

    /// (type, position in the store, number of values) of a tag.
    fn find(&self, tag: u32) -> Option<(u32, usize, usize)> {
        let entry = self
            .index
            .as_chunks::<16>()
            .0
            .iter()
            .find(|e| be(*e, 0) == Some(tag))?;
        Some((
            be(entry, 4)?,
            be(entry, 8)? as usize,
            be(entry, 12)? as usize,
        ))
    }

    fn strings(&self, tag: u32) -> Vec<String> {
        let Some((6 | 8 | 9, at, count)) = self.find(tag) else {
            return Vec::new();
        };
        self.store
            .get(at..)
            .unwrap_or_default()
            .split(|b| *b == 0)
            .take(count)
            .map(|s| String::from_utf8_lossy(s).into_owned())
            .collect()
    }

    fn text(&self, tag: u32) -> String {
        self.strings(tag).into_iter().next().unwrap_or_default()
    }

    fn numbers(&self, tag: u32) -> Vec<u32> {
        let Some((4, at, count)) = self.find(tag) else {
            return Vec::new();
        };
        self.store
            .get(at..)
            .unwrap_or_default()
            .as_chunks::<4>()
            .0
            .iter()
            .take(count)
            .filter_map(|b| be(b, 0))
            .collect()
    }
}

fn be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

pub fn blocks(mut file: impl Read, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let mut lead = [0u8; 96];
    file.read_exact(&mut lead)
        .map_err(|_| "Not an RPM package")?;
    if lead[..4] != [0xED, 0xAB, 0xEE, 0xDB] {
        return Err("Not an RPM package".into());
    }
    // The signature comes first, padded to 8 bytes.
    let signature = Header::read(&mut file)?;
    let mut pad = vec![0; (8 - signature.store.len() % 8) % 8];
    file.read_exact(&mut pad)
        .map_err(|_| "Damaged RPM package")?;
    let head = Header::read(&mut file)?;

    let mut version = head.text(VERSION);
    let release = head.text(RELEASE);
    if !release.is_empty() {
        version = format!("{version}-{release}");
    }
    let size = head.numbers(SIZE).first().copied();
    let mut blocks = summary(
        lang,
        "RPM package",
        &head.text(NAME),
        &version,
        &[
            ("Summary", head.text(SUMMARY)),
            ("Architecture", head.text(ARCH)),
            (
                "Installed size",
                size.map(|s| human_size(u64::from(s))).unwrap_or_default(),
            ),
            ("License", head.text(LICENSE)),
            ("Vendor", head.text(VENDOR)),
            ("Home page", head.text(URL)),
        ],
    );
    for paragraph in head.text(DESCRIPTION).split("\n\n") {
        if !paragraph.trim().is_empty() {
            blocks.push(PreviewBlock::text(paragraph.replace('\n', " ")));
        }
    }
    let dirs = head.strings(DIR_NAMES);
    let dir_of = head.numbers(DIR_INDEXES);
    let sizes = head.numbers(FILE_SIZES);
    let names = head.strings(BASE_NAMES);
    let rows = names
        .iter()
        .take(MAX_LIST)
        .enumerate()
        .map(|(i, name)| {
            let dir = dir_of
                .get(i)
                .and_then(|d| dirs.get(*d as usize))
                .map_or("", String::as_str);
            let size = sizes.get(i).map(|s| human_size(u64::from(*s)));
            vec![format!("{dir}{name}"), size.unwrap_or_default()]
        })
        .collect();
    if !names.is_empty() {
        blocks.push(file_table(lang, rows, names.len()));
    }
    Ok(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(tags: &[(u32, u32, u32, &[u8])]) -> Vec<u8> {
        let (mut index, mut store) = (Vec::new(), Vec::new());
        for (tag, kind, count, body) in tags {
            while *kind == 4 && store.len() % 4 != 0 {
                store.push(0);
            }
            for v in [*tag, *kind, store.len() as u32, *count] {
                index.extend(v.to_be_bytes());
            }
            store.extend(*body);
        }
        let mut out = vec![0x8E, 0xAD, 0xE8, 1, 0, 0, 0, 0];
        out.extend((tags.len() as u32).to_be_bytes());
        out.extend((store.len() as u32).to_be_bytes());
        out.extend(index);
        out.extend(store);
        out
    }

    #[test]
    fn name_version_and_files() {
        let mut rpm = vec![0xED, 0xAB, 0xEE, 0xDB];
        rpm.resize(96, 0);
        rpm.extend(header(&[(1000, 6, 1, b"sig\0")]));
        rpm.extend([0; 4]);
        rpm.extend(header(&[
            (NAME, 6, 1, b"demo\0"),
            (VERSION, 6, 1, b"1.0\0"),
            (RELEASE, 6, 1, b"3\0"),
            (SUMMARY, 9, 1, b"Short\0"),
            (DIR_INDEXES, 4, 2, &[0, 0, 0, 1, 0, 0, 0, 0]),
            (BASE_NAMES, 8, 2, b"a\0b\0"),
            (DIR_NAMES, 8, 2, b"/x/\0/y/\0"),
        ]));
        let out = format!("{:?}", blocks(rpm.as_slice(), "en").unwrap());
        assert!(out.contains("demo 1.0-3") && out.contains("Short"), "{out}");
        assert!(out.contains("/y/a") && out.contains("/x/b"), "{out}");
        for len in [10, 100, 120, rpm.len() - 1] {
            assert!(blocks(&rpm[..len], "en").is_err());
        }
    }
}
