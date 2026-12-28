#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod check;

use std::collections::BTreeMap;
use std::fs::File;
use std::ops::Range;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, human_size, read_limited, run_plugin, tr};
use sha1::{Digest, Sha1};
use sha2::Sha256;

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILES: usize = 80;
const MAX_TRACKERS: usize = 20;
/// Real torrents nest a handful of levels; a hostile one could nest millions.
const MAX_DEPTH: usize = 32;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        let lang = params.ferret.language.as_str();
        if method == "preview/render" {
            return render(params.path.as_deref().ok_or("Missing params.path")?, lang);
        }
        let [path] = params.paths.as_slice() else {
            return Err(tr(lang, "Select only one file", "Selecciona un solo archivo").into());
        };
        match params.action.as_str() {
            "magnet" => Ok(Response {
                message: Some(tr(lang, "Magnet link", "Enlace magnet").into()),
                text: Some(Torrent::open(path)?.magnet()),
                ..Default::default()
            }),
            "check" => check::run(path, &params.ferret),
            other => Err(format!("Unknown action: {other}")),
        }
    });
}

#[derive(Debug)]
enum Bencode {
    Int(i64),
    Bytes(Vec<u8>),
    List(Vec<Bencode>),
    Dict(Dict),
}

type Dict = BTreeMap<Vec<u8>, Bencode>;

/// A torrent, already read.
struct Torrent {
    all: Dict,
    /// What the hash is made of: its part `info`, as it was written.
    info: Vec<u8>,
}

struct Piece {
    path: Vec<String>,
    len: u64,
    /// Only there so that the next file starts with a piece.
    pad: bool,
}

impl Torrent {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let bytes = read_limited(file, MAX_BYTES, "This torrent")?;
        let (value, _) = parse(&bytes, 0, 0)?;
        let Bencode::Dict(all) = value else {
            return Err("Torrent root is not a dictionary".into());
        };
        let info = part(&bytes, b"info").ok_or("Torrent has no info section")?;
        let out = Self {
            info: bytes[info].to_vec(),
            all,
        };
        out.info()?;
        Ok(out)
    }

    fn info(&self) -> Result<&Dict, String> {
        let info = self.all.get(b"info".as_slice()).and_then(as_dict);
        info.ok_or_else(|| "Torrent has no info section".into())
    }

    fn name(&self) -> String {
        let name = self.info().ok().and_then(|i| text(i, b"name"));
        name.unwrap_or_else(|| "Torrent".into())
    }

    /// The first version has `pieces`, and the second one a tree of files. Some have both.
    fn versions(&self) -> (bool, bool) {
        let has = |key: &[u8]| self.info().is_ok_and(|i| i.contains_key(key));
        (has(b"pieces"), has(b"file tree"))
    }

    fn hashes(&self) -> (Option<String>, Option<String>) {
        let (one, two) = self.versions();
        (
            // One that says nothing of its pieces is of the first.
            (one || !two).then(|| hex(&Sha1::digest(&self.info))),
            two.then(|| hex(&Sha256::digest(&self.info))),
        )
    }

    fn files(&self) -> Vec<Piece> {
        let Ok(info) = self.info() else {
            return Vec::new();
        };
        if let Some(Bencode::List(files)) = info.get(b"files".as_slice()) {
            let one = |file: &Dict| Piece {
                path: match file.get(b"path".as_slice()) {
                    Some(Bencode::List(parts)) => parts.iter().filter_map(as_str).collect(),
                    _ => Vec::new(),
                },
                len: size(file),
                pad: text(file, b"attr").is_some_and(|a| a.contains('p')),
            };
            return files.iter().filter_map(as_dict).map(one).collect();
        }
        if info.contains_key(b"length".as_slice()) {
            return vec![Piece {
                path: Vec::new(),
                len: size(info),
                pad: false,
            }];
        }
        let mut out = Vec::new();
        if let Some(tree) = info.get(b"file tree".as_slice()).and_then(as_dict) {
            tree_files(tree, &mut Vec::new(), &mut out);
        }
        out
    }

    fn trackers(&self) -> Vec<String> {
        let mut out: Vec<String> = text(&self.all, b"announce").into_iter().collect();
        if let Some(Bencode::List(tiers)) = self.all.get(b"announce-list".as_slice()) {
            for tier in tiers {
                let Bencode::List(urls) = tier else { continue };
                for url in urls.iter().filter_map(as_str) {
                    if !url.is_empty() && !out.contains(&url) {
                        out.push(url);
                    }
                }
            }
        }
        out
    }

    fn magnet(&self) -> String {
        let (one, two) = self.hashes();
        let mut ids = Vec::new();
        ids.extend(one.map(|h| format!("xt=urn:btih:{h}")));
        // `1220`: SHA-256, of 32 bytes.
        ids.extend(two.map(|h| format!("xt=urn:btmh:1220{h}")));
        ids.push(format!("dn={}", escaped(&self.name())));
        ids.extend(self.trackers().iter().map(|t| format!("tr={}", escaped(t))));
        format!("magnet:?{}", ids.join("&"))
    }
}

fn tree_files(tree: &Dict, path: &mut Vec<String>, out: &mut Vec<Piece>) {
    for (name, inside) in tree {
        let Some(inside) = as_dict(inside) else {
            continue;
        };
        if name.is_empty() {
            out.push(Piece {
                path: path.clone(),
                len: size(inside),
                pad: false,
            });
            continue;
        }
        path.push(String::from_utf8_lossy(name).into_owned());
        tree_files(inside, path, out);
        path.pop();
    }
}

fn text(d: &Dict, key: &[u8]) -> Option<String> {
    d.get(key).and_then(as_str).filter(|s| !s.is_empty())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn escaped(text: &str) -> String {
    let one = |b: u8| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
            char::from(b).to_string()
        }
        _ => format!("%{b:02X}"),
    };
    text.bytes().map(one).collect()
}

/// Where the value of a key of the root is.
fn part(data: &[u8], wanted: &[u8]) -> Option<Range<usize>> {
    let mut at = 1;
    while data.get(at).is_some_and(|b| *b != b'e') {
        let (key, start) = parse(data, at, 1).ok()?;
        let (_, end) = parse(data, start, 1).ok()?;
        if matches!(key, Bencode::Bytes(k) if k == wanted) {
            return data.get(start..end).map(|_| start..end);
        }
        at = end;
    }
    None
}

fn render(path: &Path, lang: &str) -> Result<Response, String> {
    let torrent = Torrent::open(path)?;
    let info = torrent.info()?;
    let files = torrent.files();
    let files: Vec<&Piece> = files.iter().filter(|f| !f.pad).collect();
    let total = files.iter().fold(0u64, |n, f| n.saturating_add(f.len));
    let mut blocks = vec![
        PreviewBlock::heading(1, torrent.name()),
        PreviewBlock::field(tr(lang, "Size", "Tamaño"), human_size(total)),
    ];
    let several = files.iter().any(|f| !f.path.is_empty());
    if several {
        blocks.push(PreviewBlock::field(
            tr(lang, "Files", "Archivos"),
            files.len().to_string(),
        ));
    }
    let trackers = torrent.trackers();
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
    for (key, name) in [
        (&b"comment"[..], tr(lang, "Comment", "Comentario")),
        (b"created by", tr(lang, "Created by", "Creado con")),
    ] {
        if let Some(said) = text(&torrent.all, key) {
            blocks.push(PreviewBlock::field(name, said));
        }
    }
    if info.get(b"private".as_slice()).and_then(as_int) == Some(1) {
        blocks.push(PreviewBlock::field(
            tr(lang, "Private", "Privado"),
            tr(
                lang,
                "Only with the people of its tracker",
                "Solo con la gente de su tracker",
            ),
        ));
    }
    let (one, two) = torrent.hashes();
    for (name, hash) in [("Hash", one), ("Hash v2", two)] {
        if let Some(hash) = hash {
            blocks.push(PreviewBlock::field(name, hash));
        }
    }
    if several {
        let rows: Vec<_> = files
            .iter()
            .take(MAX_FILES)
            .map(|f| vec![f.path.join("/"), human_size(f.len)])
            .collect();
        blocks.push(PreviewBlock::Table {
            title: Some(if files.len() > rows.len() {
                format!(
                    "{} {} {}",
                    tr(lang, "First", "Primeros"),
                    rows.len(),
                    tr(lang, "files", "archivos")
                )
            } else {
                tr(lang, "Files", "Archivos").into()
            }),
            headers: vec![
                tr(lang, "Path", "Ruta").into(),
                tr(lang, "Size", "Tamaño").into(),
            ],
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
        let resp = render(&path, "en").unwrap();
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
        let out = format!("{:?}", render(&path, "en").unwrap().blocks);
        assert!(out.contains("a/b") && out.contains("1.0 KB"), "{out}");
        assert!(out.contains("u:1") && out.contains("u:2"), "{out}");
    }

    #[test]
    fn the_magnet_has_the_hash_that_others_say() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.torrent");
        let info = b"d6:lengthi42e4:name11:kiwi \xc3\xb1.txt12:piece lengthi16384e6:pieces0:e";
        fs::write(
            &path,
            [&b"d8:announce9:udp://x:14:info"[..], info, b"e"].concat(),
        )
        .unwrap();
        let hash = hex(&Sha1::digest(info));
        assert_eq!(
            Torrent::open(&path).unwrap().magnet(),
            format!("magnet:?xt=urn:btih:{hash}&dn=kiwi%20%C3%B1.txt&tr=udp%3A%2F%2Fx%3A1")
        );
    }

    #[test]
    fn hostile_input_is_an_error() {
        assert!(parse(&b"l".repeat(1_000_000), 0, 0).is_err());
        assert!(parse(b"18446744073709551615:a", 0, 0).is_err());
        assert!(parse(b"d3:abc", 0, 0).is_err());
    }
}
