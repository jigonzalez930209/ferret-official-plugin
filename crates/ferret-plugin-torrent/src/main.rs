#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, human_size, read_limited, run_preview_plugin};

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILES: usize = 80;
const MAX_TRACKERS: usize = 20;
/// Real torrents nest a handful of levels; a hostile one could nest millions.
const MAX_DEPTH: usize = 32;

fn main() {
    run_preview_plugin(render);
}

#[derive(Debug)]
enum Bencode {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Bencode>),
    Dict(Dict),
}

type Dict = BTreeMap<Vec<u8>, Bencode>;

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = read_limited(file, MAX_BYTES, "This torrent")?;
    let (value, _) = parse(&bytes, 0, 0)?;
    let Bencode::Dict(dict) = value else {
        return Err("Torrent root is not a dictionary".into());
    };
    let info = dict
        .get(b"info".as_slice())
        .and_then(as_dict)
        .ok_or("Torrent has no info section")?;
    let text = |d: &Dict, key: &[u8]| d.get(key).and_then(as_str).filter(|s| !s.is_empty());
    let mut blocks = vec![PreviewBlock::heading(
        1,
        text(info, b"name").unwrap_or_else(|| "Torrent".into()),
    )];

    let mut rows = Vec::new();
    let mut total = 0u64;
    let mut count = 0usize;
    if let Some(Bencode::List(files)) = info.get(b"files".as_slice()) {
        count = files.len();
        for file in files.iter().filter_map(as_dict) {
            let len = size(file);
            total = total.saturating_add(len);
            if rows.len() < MAX_FILES {
                let path = match file.get(b"path".as_slice()) {
                    Some(Bencode::List(parts)) => {
                        let parts: Vec<String> = parts.iter().filter_map(as_str).collect();
                        parts.join("/")
                    }
                    _ => String::new(),
                };
                rows.push(vec![path, human_size(len)]);
            }
        }
    } else {
        total = size(info);
    }
    blocks.push(PreviewBlock::field("Size", human_size(total)));
    if count > 0 {
        blocks.push(PreviewBlock::field("Files", count.to_string()));
    }

    let mut trackers: Vec<String> = text(&dict, b"announce").into_iter().collect();
    if let Some(Bencode::List(tiers)) = dict.get(b"announce-list".as_slice()) {
        for tier in tiers {
            let Bencode::List(urls) = tier else { continue };
            for url in urls.iter().filter_map(as_str) {
                if !trackers.contains(&url) {
                    trackers.push(url);
                }
            }
        }
    }
    match trackers.as_slice() {
        [] => {}
        [one] => blocks.push(PreviewBlock::field("Tracker", one)),
        many => {
            blocks.push(PreviewBlock::field("Trackers", many.len().to_string()));
            blocks.push(PreviewBlock::code(
                None,
                many.iter().take(MAX_TRACKERS).map(String::as_str),
            ));
        }
    }
    if let Some(comment) = text(&dict, b"comment") {
        blocks.push(PreviewBlock::field("Comment", comment));
    }
    if let Some(by) = text(&dict, b"created by") {
        blocks.push(PreviewBlock::field("Created by", by));
    }
    if info.get(b"private".as_slice()).and_then(as_int) == Some(1) {
        blocks.push(PreviewBlock::text("Private torrent"));
    }
    if !rows.is_empty() {
        blocks.push(PreviewBlock::Table {
            title: Some(if count > rows.len() {
                format!("First {} files", rows.len())
            } else {
                "Files".into()
            }),
            headers: vec!["Path".into(), "Size".into()],
            rows,
        });
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

fn size(dict: &Dict) -> u64 {
    dict.get(b"length".as_slice())
        .and_then(as_int)
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(0)
}

fn as_dict(v: &Bencode) -> Option<&Dict> {
    match v {
        Bencode::Dict(d) => Some(d),
        _ => None,
    }
}

fn as_str(v: &Bencode) -> Option<String> {
    match v {
        Bencode::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    }
}

fn as_int(v: &Bencode) -> Option<i64> {
    match v {
        Bencode::Int(i) => Some(*i),
        _ => None,
    }
}

fn parse(data: &[u8], mut i: usize, depth: usize) -> Result<(Bencode, usize), String> {
    if depth > MAX_DEPTH {
        return Err("Torrent is nested too deeply".into());
    }
    if i >= data.len() {
        return Err("Unexpected end of torrent".into());
    }
    match data[i] {
        b'i' => {
            i += 1;
            let start = i;
            while i < data.len() && data[i] != b'e' {
                i += 1;
            }
            let n: i64 = std::str::from_utf8(&data[start..i])
                .map_err(|_| "Bad integer")?
                .parse()
                .map_err(|_| "Bad integer")?;
            Ok((Bencode::Int(n), i + 1))
        }
        b'l' => {
            i += 1;
            let mut list = Vec::new();
            while i < data.len() && data[i] != b'e' {
                let (v, next) = parse(data, i, depth + 1)?;
                list.push(v);
                i = next;
            }
            Ok((Bencode::List(list), i + 1))
        }
        b'd' => {
            i += 1;
            let mut dict = BTreeMap::new();
            while i < data.len() && data[i] != b'e' {
                let (k, next) = parse(data, i, depth + 1)?;
                let Bencode::Bytes(key) = k else {
                    return Err("Dictionary key must be bytes".into());
                };
                let (v, next) = parse(data, next, depth + 1)?;
                dict.insert(key, v);
                i = next;
            }
            Ok((Bencode::Dict(dict), i + 1))
        }
        b'0'..=b'9' => {
            let start = i;
            while i < data.len() && data[i] != b':' {
                i += 1;
            }
            let len: usize = std::str::from_utf8(&data[start..i])
                .map_err(|_| "Bad string length")?
                .parse()
                .map_err(|_| "Bad string length")?;
            i += 1;
            let end = i.checked_add(len).ok_or("Bad string length")?;
            let bytes = data.get(i..end).ok_or("Truncated torrent string")?;
            Ok((Bencode::Bytes(bytes.to_vec()), end))
        }
        _ => Err("Invalid bencode".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_single_file_torrent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.torrent");
        fs::write(
            &path,
            b"d8:announce16:http://t.example4:infod6:lengthi42e4:name8:file.txtee",
        )
        .unwrap();
        let resp = render(&path, false).unwrap();
        assert!(
            matches!(&resp.blocks[0], PreviewBlock::Heading { text, .. } if text == "file.txt")
        );
        assert!(resp.blocks.iter().any(|b| format!("{b:?}").contains("42")));
    }

    #[test]
    fn many_files_and_trackers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.torrent");
        fs::write(
            &path,
            b"d8:announce3:u:113:announce-listll3:u:1el3:u:2ee4:infod5:filesl\
              d6:lengthi1024e4:pathl1:a1:beed6:lengthi-5e4:pathl1:ceee4:name1:nee",
        )
        .unwrap();
        let out = format!("{:?}", render(&path, false).unwrap().blocks);
        assert!(out.contains("a/b") && out.contains("1.0 KB"), "{out}");
        assert!(out.contains("u:1") && out.contains("u:2"), "{out}");
    }

    #[test]
    fn hostile_input_is_an_error() {
        assert!(parse(&b"l".repeat(1_000_000), 0, 0).is_err());
        assert!(parse(b"18446744073709551615:a", 0, 0).is_err());
        assert!(parse(b"d3:abc", 0, 0).is_err());
    }
}
