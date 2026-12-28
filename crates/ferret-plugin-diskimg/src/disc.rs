//! Discs: ISO 9660, with the long names of Windows (Joliet) and of Linux (Rock Ridge), and UDF.
use std::io::{self, Error};

use crate::disk::{Volume, be, le};
use crate::files::{Visitor, pieces};

const SECTOR: u64 = 2048;
/// A folder with more is not one.
const MAX_FOLDER: u64 = 64 * 1024 * 1024;
const MAX_DEPTH: usize = 100;

fn damaged() -> Error {
    Error::other("it is damaged")
}

fn wide(bytes: &[u8]) -> String {
    let letters = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_be_bytes(*c));
    String::from_utf16_lossy(&letters.collect::<Vec<_>>())
}

pub fn iso(volume: &Volume, visitor: &mut dyn Visitor) -> io::Result<()> {
    let (mut plain, mut joliet) = (None, None);
    for sector in 16..32 {
        let head = volume.bytes(sector * SECTOR, 190)?;
        if &head[1..6] != b"CD001" {
            break;
        }
        let root = (le(&head, 158, 4), le(&head, 166, 4));
        match head[0] {
            1 => plain = plain.or(Some(root)),
            2 if matches!(&head[88..91], b"%/@" | b"%/C" | b"%/E") => joliet = Some(root),
            255 => break,
            _ => {}
        }
    }
    let root = plain.ok_or_else(damaged)?;
    // The names of Linux are whole, and those of Windows have 64 letters at most.
    let first = volume.bytes(root.0 * SECTOR, 256)?;
    let own = &first[34.min(first.len())..usize::from(first[0]).clamp(34, 256)];
    let rock = own.windows(2).any(|w| w == b"SP");
    let (root, names) = match joliet {
        Some(j) if !rock => (j, Names::Joliet),
        _ => (root, if rock { Names::Rock } else { Names::Plain }),
    };
    iso_folder(
        volume,
        root,
        names,
        &mut Vec::new(),
        &mut vec![root.0],
        visitor,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Names {
    Plain,
    Joliet,
    Rock,
}

/// `above` are the folders it is in, so that a disc with a circle ends.
fn iso_folder(
    volume: &Volume,
    (at, len): (u64, u64),
    names: Names,
    path: &mut Vec<String>,
    above: &mut Vec<u64>,
    v: &mut dyn Visitor,
) -> io::Result<()> {
    if len > MAX_FOLDER {
        return Err(damaged());
    }
    let Ok(all) = volume.bytes(at * SECTOR, len as usize) else {
        v.failed();
        return Ok(());
    };
    // The largest files are in many pieces, one after another.
    let mut list: Vec<(Option<u64>, u64)> = Vec::new();
    for sector in all.chunks(SECTOR as usize) {
        let mut rest = sector;
        while let Some(size) = rest.first().map(|s| usize::from(*s)).filter(|s| *s >= 34) {
            let Some((one, after)) = rest.split_at_checked(size) else {
                break;
            };
            rest = after;
            let name_len = usize::from(one[32]);
            let Some(raw) = one.get(33..33 + name_len) else {
                break;
            };
            if matches!(raw, [0] | [1]) {
                continue;
            }
            let (place, size, flags) = (le(one, 2, 4), le(one, 10, 4), one[25]);
            let extra = one
                .get(33 + name_len + (name_len + 1) % 2..)
                .unwrap_or_default();
            let mut link = false;
            let name = match names {
                Names::Joliet => wide(raw),
                Names::Plain => String::from_utf8_lossy(raw).into_owned(),
                Names::Rock => match rock(volume, extra, &mut link) {
                    Some(name) => name,
                    None => String::from_utf8_lossy(raw).into_owned(),
                },
            };
            let name = match name.split_once(';') {
                Some((name, _)) if names != Names::Rock => name.trim_end_matches('.').to_owned(),
                _ => name,
            };
            path.push(name);
            if link {
                v.other();
            } else if flags & 2 != 0 {
                if path.len() < MAX_DEPTH && !above.contains(&place) && v.folder(path)? {
                    above.push(place);
                    iso_folder(volume, (place, size), names, path, above, v)?;
                    above.pop();
                }
            } else {
                list.push((Some(place * SECTOR), size));
                if flags & 0x80 == 0 {
                    let whole = list.iter().map(|p| p.1).sum();
                    v.file(path, whole, &mut |to| pieces(volume, &list, whole, to))?;
                    list.clear();
                }
            }
            path.pop();
        }
    }
    Ok(())
}

/// The name that Linux gave it, which may go on in another place.
fn rock(volume: &Volume, extra: &[u8], link: &mut bool) -> Option<String> {
    let mut name = Vec::new();
    let mut now = extra.to_vec();
    for _ in 0..8 {
        let mut next = None;
        let mut rest = &now[..];
        while let Some(size) = rest.get(2).map(|s| usize::from(*s)).filter(|s| *s >= 4) {
            let Some((one, after)) = rest.split_at_checked(size) else {
                break;
            };
            rest = after;
            match &one[..2] {
                b"NM" => name.extend_from_slice(one.get(5..).unwrap_or_default()),
                b"SL" => *link = true,
                b"CE" => next = Some((le(one, 4, 4) * SECTOR + le(one, 12, 4), le(one, 20, 4))),
                b"ST" => break,
                _ => {}
            }
        }
        match next {
            Some((at, len)) if len <= SECTOR => now = volume.bytes(at, len as usize).ok()?,
            _ => break,
        }
    }
    (!name.is_empty()).then(|| String::from_utf8_lossy(&name).into_owned())
}

/// The names of UDF: the first byte says how wide its letters are.
fn compressed(bytes: &[u8]) -> String {
    match bytes.split_first() {
        Some((16, rest)) => wide(rest),
        Some((_, rest)) => rest.iter().map(|b| char::from(*b)).collect(),
        None => String::new(),
    }
}

struct Udf {
    volume: Volume,
    /// Where its only part starts.
    base: u64,
    root: u64,
    label: String,
}

struct Node {
    kind: u8,
    size: u64,
    pieces: Vec<(Option<u64>, u64)>,
    inline: Option<Vec<u8>>,
}

fn open_udf(volume: &Volume) -> io::Result<Udf> {
    let anchor = volume.bytes(256 * SECTOR, 32)?;
    if le(&anchor, 0, 2) != 2 {
        return Err(damaged());
    }
    let (len, at) = (le(&anchor, 16, 4), le(&anchor, 20, 4));
    let (mut base, mut files, mut label) = (None, None, String::new());
    for i in 0..(len / SECTOR).min(64) {
        let one = volume.bytes((at + i) * SECTOR, SECTOR as usize)?;
        match le(&one, 0, 2) {
            5 => base = base.or(Some(le(&one, 188, 4))),
            6 => {
                // One with tables of its own, or on discs that are written many times.
                if le(&one, 268, 4) != 1 || one[440] != 1 || le(&one, 212, 4) != SECTOR {
                    return Err(Error::other("this kind of UDF disc is not known"));
                }
                files = Some(le(&one, 252, 4));
                let used = usize::from(one[84 + 127]).min(127);
                label = compressed(&one[84..84 + used]);
            }
            8 => break,
            _ => {}
        }
    }
    let (Some(base), Some(files)) = (base, files) else {
        return Err(damaged());
    };
    let set = volume.bytes((base + files) * SECTOR, 512)?;
    if le(&set, 0, 2) != 256 {
        return Err(damaged());
    }
    Ok(Udf {
        volume: volume.clone(),
        base,
        root: le(&set, 404, 4),
        label,
    })
}

pub fn udf_label(volume: &Volume) -> Option<String> {
    open_udf(volume).ok().map(|u| u.label)
}

impl Udf {
    fn node(&self, at: u64) -> io::Result<Node> {
        let one = self
            .volume
            .bytes((self.base + at) * SECTOR, SECTOR as usize)?;
        let start = match le(&one, 0, 2) {
            261 => 176,
            266 => 216,
            _ => return Err(damaged()),
        };
        let (extra, len) = (
            le(&one, start - 8, 4) as usize,
            le(&one, start - 4, 4) as usize,
        );
        let mut list = start
            .checked_add(extra)
            .and_then(|s| one.get(s..s.checked_add(len)?))
            .ok_or_else(damaged)?
            .to_vec();
        let mut node = Node {
            kind: one[27],
            size: le(&one, 56, 8),
            pieces: Vec::new(),
            inline: None,
        };
        let step = match le(&one, 34, 2) & 7 {
            0 => 8,
            1 => 16,
            3 => {
                node.inline = Some(list);
                return Ok(node);
            }
            _ => return Err(damaged()),
        };
        // The list may go on in another place, and that one in another.
        for _ in 0..10_000 {
            let mut next = None;
            for piece in list.chunks_exact(step) {
                let (raw, place) = (le(piece, 0, 4), le(piece, 4, 4));
                let (kind, len) = (raw >> 30, raw & 0x3fff_ffff);
                if len == 0 {
                    break;
                }
                if kind == 3 {
                    next = Some(place);
                    break;
                }
                let at = (kind == 0).then_some((self.base + place) * SECTOR);
                node.pieces.push((at, len));
            }
            let Some(at) = next else { return Ok(node) };
            let more = self
                .volume
                .bytes((self.base + at) * SECTOR, SECTOR as usize)?;
            let len = le(&more, 20, 4) as usize;
            if le(&more, 0, 2) != 258 {
                return Err(damaged());
            }
            list = more.get(24..24 + len).ok_or_else(damaged)?.to_vec();
        }
        Err(damaged())
    }

    fn copy(&self, node: &Node, to: &mut dyn io::Write) -> io::Result<()> {
        match &node.inline {
            Some(bytes) => to.write_all(bytes),
            None => pieces(&self.volume, &node.pieces, node.size, to),
        }
    }

    fn folder(
        &self,
        node: &Node,
        path: &mut Vec<String>,
        above: &mut Vec<u64>,
        v: &mut dyn Visitor,
    ) -> io::Result<()> {
        let mut all = Vec::new();
        if node.size > MAX_FOLDER || self.copy(node, &mut all).is_err() {
            v.failed();
            return Ok(());
        }
        let mut rest = &all[..];
        while rest.len() >= 38 && le(rest, 0, 2) == 257 {
            let (flags, name_len) = (rest[18], usize::from(rest[19]));
            let from = 38 + le(rest, 36, 2) as usize;
            let Some(name) = rest.get(from..from + name_len) else {
                break;
            };
            let at = le(rest, 24, 4);
            // Deleted, or the folder above.
            if flags & 0b1100 == 0 {
                path.push(compressed(name));
                match self.node(at) {
                    Ok(one) if flags & 2 != 0 => {
                        if path.len() < MAX_DEPTH && !above.contains(&at) && v.folder(path)? {
                            above.push(at);
                            self.folder(&one, path, above, v)?;
                            above.pop();
                        }
                    }
                    Ok(one) if one.kind == 5 => {
                        v.file(path, one.size, &mut |to| self.copy(&one, to))?;
                    }
                    Ok(_) => v.other(),
                    Err(_) => v.failed(),
                }
                path.pop();
            }
            rest = rest
                .get((from + name_len).next_multiple_of(4)..)
                .unwrap_or_default();
        }
        Ok(())
    }
}

pub fn udf(volume: &Volume, visitor: &mut dyn Visitor) -> io::Result<()> {
    let disc = match open_udf(volume) {
        // Most discs have the files in both.
        Err(_) if be(&volume.bytes(16 * SECTOR + 1, 5)?, 0, 5) == be(b"CD001", 0, 5) => {
            return iso(volume, visitor);
        }
        other => other?,
    };
    let root = disc.node(disc.root)?;
    disc.folder(&root, &mut Vec::new(), &mut vec![disc.root], visitor)
}
