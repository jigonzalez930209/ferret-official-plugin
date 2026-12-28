//! SquashFS, the disk that is inside AppImages and snaps: only to list and to read.
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use ferret_plugin_sdk::read_limited;

const MAX_BLOCK: u64 = 1024 * 1024;
const META: u64 = 8192;
const MAX_DEPTH: usize = 40;
pub const MAX_FILES: usize = 50_000;

pub struct Disk {
    file: RefCell<File>,
    start: u64,
    compression: u16,
    block: u64,
    inodes: u64,
    folders: u64,
    fragments: u64,
    root: u64,
    /// Blocks already unpacked, and where the next one is.
    seen: RefCell<HashMap<u64, (Vec<u8>, u64)>>,
}

pub enum Node {
    Folder {
        block: u64,
        at: usize,
        size: u64,
    },
    File {
        start: u64,
        size: u64,
        fragment: u32,
        at: u64,
        blocks: Vec<u32>,
    },
    Link(String),
    Other,
}

fn le(bytes: &[u8], at: usize, len: usize) -> Option<u64> {
    let part = bytes.get(at..at.checked_add(len)?)?;
    Some(part.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
}

impl Disk {
    pub fn open(mut file: File, start: u64) -> Option<Self> {
        let mut head = [0; 96];
        file.seek(SeekFrom::Start(start)).ok()?;
        file.read_exact(&mut head).ok()?;
        let block = le(&head, 12, 4)?;
        if &head[..4] != b"hsqs" || le(&head, 28, 2)? != 4 || block == 0 || block > MAX_BLOCK {
            return None;
        }
        Some(Self {
            file: RefCell::new(file),
            start,
            compression: le(&head, 20, 2)? as u16,
            block,
            root: le(&head, 32, 8)?,
            inodes: le(&head, 64, 8)?,
            folders: le(&head, 72, 8)?,
            fragments: le(&head, 80, 8)?,
            seen: RefCell::default(),
        })
    }

    fn raw(&self, at: u64, len: u64) -> Option<Vec<u8>> {
        let mut file = self.file.borrow_mut();
        file.seek(SeekFrom::Start(self.start.checked_add(at)?))
            .ok()?;
        let mut out = vec![0; usize::try_from(len.min(2 * MAX_BLOCK)).ok()?];
        file.read_exact(&mut out).ok()?;
        Some(out)
    }

    fn unpack(&self, data: &[u8], most: u64) -> Option<Vec<u8>> {
        match self.compression {
            1 => read_limited(flate2::read::ZlibDecoder::new(data), most, "A block"),
            4 => read_limited(lzma_rust2::XzReader::new(data, false), most, "A block"),
            6 => read_limited(
                ruzstd::decoding::StreamingDecoder::new(data).ok()?,
                most,
                "A block",
            ),
            _ => return None,
        }
        .ok()
    }

    /// `len` bytes of what describes the files. They may go on in the next blocks.
    fn meta(&self, mut at: u64, offset: usize, len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut skip = offset;
        while out.len() < len {
            let mut seen = self.seen.borrow_mut();
            if let Entry::Vacant(new) = seen.entry(at) {
                let head = le(&self.raw(at, 2)?, 0, 2)?;
                let size = head & 0x7fff;
                let body = self.raw(at + 2, size)?;
                let body = if head & 0x8000 != 0 {
                    body
                } else {
                    self.unpack(&body, META)?
                };
                new.insert((body, at + 2 + size));
            }
            let (body, next) = seen.get(&at)?;
            let part = body.get(skip..)?;
            if part.is_empty() {
                return None;
            }
            out.extend(&part[..part.len().min(len - out.len())]);
            skip = 0;
            at = *next;
        }
        Some(out)
    }

    fn node(&self, place: u64) -> Option<Node> {
        let (at, offset) = (
            self.inodes.checked_add(place >> 16)?,
            (place & 0xffff) as usize,
        );
        let read = |len| self.meta(at, offset, len);
        Some(match le(&read(2)?, 0, 2)? {
            1 => {
                let b = read(32)?;
                Node::Folder {
                    block: le(&b, 16, 4)?,
                    size: le(&b, 24, 2)?,
                    at: le(&b, 26, 2)? as usize,
                }
            }
            8 => {
                let b = read(40)?;
                Node::Folder {
                    size: le(&b, 20, 4)?,
                    block: le(&b, 24, 4)?,
                    at: le(&b, 34, 2)? as usize,
                }
            }
            kind @ (2 | 9) => {
                let (head, wide) = if kind == 2 { (32, false) } else { (56, true) };
                let b = read(head)?;
                let (start, size) = if wide {
                    (le(&b, 16, 8)?, le(&b, 24, 8)?)
                } else {
                    (le(&b, 16, 4)?, le(&b, 28, 4)?)
                };
                let (fragment, at) = if wide {
                    (le(&b, 44, 4)?, le(&b, 48, 4)?)
                } else {
                    (le(&b, 20, 4)?, le(&b, 24, 4)?)
                };
                let fragment = fragment as u32;
                let count = if fragment == u32::MAX {
                    size.div_ceil(self.block)
                } else {
                    size / self.block
                };
                // Only those that are read: nobody asks for a large one.
                let count = count.min(4096) as usize;
                let all = read(head + count * 4)?;
                Node::File {
                    start,
                    size,
                    fragment,
                    at,
                    blocks: all[head..]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| u32::from_le_bytes(*c))
                        .collect(),
                }
            }
            3 | 10 => {
                let len = le(&read(24)?, 20, 4)?.min(4096) as usize;
                Node::Link(String::from_utf8_lossy(&read(24 + len)?[24..]).into_owned())
            }
            _ => Node::Other,
        })
    }

    pub fn root(&self) -> Option<Node> {
        self.node(self.root)
    }

    /// What a folder has, by its names.
    pub fn list(&self, folder: &Node) -> Option<Vec<(String, u64)>> {
        let Node::Folder { block, at, size } = folder else {
            return None;
        };
        // 3 more than what it takes.
        let len = size.checked_sub(3).filter(|n| *n < 64 * 1024 * 1024)? as usize;
        let all = self.meta(self.folders.checked_add(*block)?, *at, len)?;
        let (mut out, mut at) = (Vec::new(), 0);
        while at + 12 <= all.len() {
            let (count, start) = (le(&all, at, 4)?, le(&all, at + 4, 4)?);
            at += 12;
            for _ in 0..=count.min(255) {
                let len = le(&all, at + 6, 2)? as usize + 1;
                let name = String::from_utf8_lossy(all.get(at + 8..at + 8 + len)?).into_owned();
                out.push((name, start << 16 | le(&all, at, 2)?));
                at += 8 + len;
            }
        }
        Some(out)
    }

    /// Every file, with its size. Stops at `MAX_FILES`.
    pub fn files(&self) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        if let Some(root) = self.root() {
            self.go(&root, "", 0, &mut out);
        }
        out
    }

    fn go(&self, folder: &Node, path: &str, depth: usize, out: &mut Vec<(String, u64)>) {
        for (name, place) in self.list(folder).unwrap_or_default() {
            if out.len() >= MAX_FILES || depth > MAX_DEPTH {
                return;
            }
            let path = if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            };
            match self.node(place) {
                Some(node @ Node::Folder { .. }) => self.go(&node, &path, depth + 1, out),
                Some(Node::File { size, .. }) => out.push((path, size)),
                _ => {}
            }
        }
    }

    /// Follows links, if they stay inside.
    pub fn find(&self, path: &str) -> Option<Node> {
        let mut path = path.to_owned();
        'again: for _ in 0..8 {
            let mut now = self.root()?;
            let parts: Vec<&str> = path
                .split('/')
                .filter(|p| !p.is_empty() && *p != ".")
                .collect();
            for (i, part) in parts.iter().enumerate() {
                let (_, place) = self.list(&now)?.into_iter().find(|(n, _)| n == part)?;
                now = self.node(place)?;
                if let Node::Link(to) = &now {
                    if to.starts_with('/') || to.contains("..") {
                        return None;
                    }
                    path = [&parts[..i], &[to.as_str()], &parts[i + 1..]]
                        .concat()
                        .join("/");
                    continue 'again;
                }
            }
            return Some(now);
        }
        None
    }

    pub fn read(&self, path: &str, most: u64) -> Option<Vec<u8>> {
        let Node::File {
            start,
            size,
            fragment,
            at,
            blocks,
        } = self.find(path)?
        else {
            return None;
        };
        if size > most {
            return None;
        }
        let mut out = Vec::new();
        let mut place = start;
        for one in blocks {
            let len = u64::from(one & 0x00ff_ffff);
            let left = (size - out.len() as u64).min(self.block);
            if len == 0 {
                out.resize(out.len() + left as usize, 0);
                continue;
            }
            out.extend(self.block(place, one)?);
            place += len;
        }
        if fragment != u32::MAX {
            let index = u64::from(fragment);
            let table = le(
                &self.raw(self.fragments.checked_add(index / 512 * 8)?, 8)?,
                0,
                8,
            )?;
            let entry = self.meta(table, (index % 512) as usize * 16, 16)?;
            let body = self.block(le(&entry, 0, 8)?, le(&entry, 8, 4)? as u32)?;
            let left = size.checked_sub(out.len() as u64)?;
            out.extend(body.get(at as usize..at.checked_add(left)? as usize)?);
        }
        (out.len() as u64 == size).then_some(out)
    }

    fn block(&self, at: u64, size: u32) -> Option<Vec<u8>> {
        let body = self.raw(at, u64::from(size & 0x00ff_ffff))?;
        if size & 0x0100_0000 != 0 {
            Some(body)
        } else {
            self.unpack(&body, self.block)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn reads_what_each_compression_has() {
        for name in ["gzip", "xz"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/{name}.squashfs"));
            let disk = Disk::open(File::open(path).unwrap(), 0).unwrap();
            let files = disk.files();
            assert_eq!(files.len(), 304, "{name}");
            let big = disk.read("usr/share/big.txt", 1_000_000).unwrap();
            assert!(
                big.len() == 300_000 && big.iter().all(|b| *b == b'k'),
                "{name}"
            );
            assert_eq!(
                disk.read("usr/share/kiwi-299.txt", 100).unwrap(),
                b"kiwi 299\n"
            );
            assert!(
                disk.read(".DirIcon", 100_000)
                    .unwrap()
                    .starts_with(b"\x89PNG")
            );
            assert!(disk.read("usr/share/big.txt", 10).is_none());
        }
    }

    #[test]
    fn a_damaged_one_never_breaks_it() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gzip.squashfs");
        let bytes = std::fs::read(path).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a");
        for at in (0..bytes.len()).filter(|n| *n < 96 || n % 97 == 0) {
            let mut bad = bytes.clone();
            bad[at] ^= 0xff;
            std::fs::write(&path, &bad).unwrap();
            if let Some(disk) = Disk::open(File::open(&path).unwrap(), 0) {
                disk.files();
                disk.read(".DirIcon", 100_000);
            }
        }
    }
}
