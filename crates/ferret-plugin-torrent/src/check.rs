//! Whether what was downloaded is what the torrent says, piece by piece.
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use ferret_plugin_sdk::{Host, PreviewBlock, Response, human_size, tr};
use sha1::{Digest, Sha1};
use sha2::Sha256;

use crate::{Bencode, Dict, Torrent, as_dict, as_int, size};

const MAX_ROWS: usize = 200;
/// The pieces of the second version are made of these.
const LEAF: usize = 16 * 1024;
const MAX_PIECE: i64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Good,
    Bad,
    Missing,
}

pub struct Checked {
    pub name: String,
    pub len: u64,
    pub state: State,
}

pub fn run(path: &Path, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let torrent = Torrent::open(path)?;
    let folder = path.parent().unwrap_or(Path::new("."));
    let files = check(&torrent, folder, host)?;
    let count = |s: State| files.iter().filter(|f| f.state == s).count();
    let (good, bad, missing) = (count(State::Good), count(State::Bad), count(State::Missing));
    if good + bad == 0 {
        return Err(format!(
            "{} «{}»",
            tr(
                lang,
                "Put the torrent in the folder where this is:",
                "Pon el torrent en la carpeta donde esté esto:"
            ),
            torrent.name()
        ));
    }
    let state = if bad + missing == 0 {
        tr(lang, "Everything is right", "Todo está bien")
    } else {
        tr(lang, "It is not whole", "No está completo")
    };
    let mut rows: Vec<&Checked> = files.iter().collect();
    // What is wrong goes first.
    rows.sort_by_key(|f| f.state == State::Good);
    let word = |s: State| match s {
        State::Good => tr(lang, "Good", "Bien"),
        State::Bad => tr(lang, "Damaged or not whole", "Dañado o incompleto"),
        State::Missing => tr(lang, "Missing", "Falta"),
    };
    let mut blocks = vec![
        PreviewBlock::heading(1, state),
        PreviewBlock::field(tr(lang, "Good", "Bien"), good.to_string()),
        PreviewBlock::field(
            tr(lang, "Damaged or not whole", "Dañados o incompletos"),
            bad.to_string(),
        ),
        PreviewBlock::field(tr(lang, "Missing", "Faltan"), missing.to_string()),
        PreviewBlock::Table {
            title: None,
            headers: vec![
                tr(lang, "File", "Archivo").into(),
                tr(lang, "Size", "Tamaño").into(),
                tr(lang, "State", "Estado").into(),
            ],
            rows: rows
                .iter()
                .take(MAX_ROWS)
                .map(|f| vec![f.name.clone(), human_size(f.len), word(f.state).into()])
                .collect(),
        },
    ];
    if bad > 0 {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "One damaged part can be of two files that go together, and both are said.",
            "Una parte dañada puede ser de dos archivos seguidos, y se señalan los dos.",
        )));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// Where a file is. None when its name would go out of the folder.
fn place(folder: &Path, name: &str, path: &[String]) -> Option<PathBuf> {
    let mut out = folder.to_owned();
    for part in std::iter::once(name).chain(path.iter().map(String::as_str)) {
        let mut all = Path::new(part).components();
        let (Some(Component::Normal(one)), None) = (all.next(), all.next()) else {
            return None;
        };
        out.push(one);
    }
    Some(out)
}

/// Only a file with the same size: a link or a pipe is not read.
fn open(path: Option<&Path>, len: u64) -> (State, Option<File>) {
    let Some(path) = path else {
        return (State::Missing, None);
    };
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() && m.len() == len => match File::open(path) {
            Ok(file) => (State::Good, Some(file)),
            Err(_) => (State::Bad, None),
        },
        Ok(m) if m.is_file() => (State::Bad, None),
        _ => (State::Missing, None),
    }
}

pub fn check(torrent: &Torrent, folder: &Path, host: &Host) -> Result<Vec<Checked>, String> {
    let info = torrent.info()?;
    let piece = info.get(b"piece length".as_slice()).and_then(as_int);
    let piece = piece
        .filter(|n| (1..=MAX_PIECE).contains(n))
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Bad length of the pieces")?;
    if torrent.versions().1 {
        second(torrent, info, piece, folder, host)
    } else {
        first(torrent, info, piece, folder, host)
    }
}

/// All the files, one after another, cut in pieces.
fn first(
    torrent: &Torrent,
    info: &Dict,
    piece: usize,
    folder: &Path,
    host: &Host,
) -> Result<Vec<Checked>, String> {
    let Some(Bencode::Bytes(hashes)) = info.get(b"pieces".as_slice()) else {
        return Err("Torrent has no pieces".into());
    };
    let (name, files) = (torrent.name(), torrent.files());
    let total = files.iter().fold(0u64, |n, f| n.saturating_add(f.len));
    if hashes.len() as u64 != total.div_ceil(piece as u64).saturating_mul(20) {
        return Err("The pieces of the torrent do not fit its files".into());
    }
    let mut out = Vec::new();
    let mut hashes = hashes.chunks(20);
    let mut buffer = Vec::with_capacity(piece);
    // The files of the piece that is being filled, and whether all of it could be read.
    let (mut inside, mut whole, mut done) = (Vec::new(), true, 0u64);
    for (i, one) in files.iter().enumerate() {
        let path = place(folder, &name, &one.path);
        let (state, mut file) = if one.pad {
            (State::Good, None)
        } else {
            open(path.as_deref(), one.len)
        };
        out.push(Checked {
            name: if one.path.is_empty() {
                name.clone()
            } else {
                one.path.join("/")
            },
            len: one.len,
            state,
        });
        let mut left = one.len;
        while left > 0 {
            if inside.last() != Some(&i) {
                inside.push(i);
            }
            let now = left.min((piece - buffer.len()) as u64);
            let before = buffer.len();
            if let Some(file) = &mut file {
                whole &= file
                    .take(now)
                    .read_to_end(&mut buffer)
                    .is_ok_and(|n| n as u64 == now);
            } else {
                whole &= one.pad;
            }
            buffer.resize(before + now as usize, 0);
            left -= now;
            done += now;
            if buffer.len() == piece || done == total {
                let good = hashes
                    .next()
                    .is_some_and(|h| whole && Sha1::digest(&buffer)[..] == *h);
                if !good {
                    // Of a file that is missing nothing is known, nor of its neighbor.
                    let known = whole;
                    for i in &inside {
                        if out[*i].state == State::Good && (known || inside.len() == 1) {
                            out[*i].state = State::Bad;
                        }
                    }
                }
                buffer.clear();
                inside.clear();
                whole = true;
                host.progress(Some(done as f32 / total as f32), &name);
            }
        }
    }
    let pads: Vec<bool> = files.iter().map(|f| f.pad).collect();
    Ok(out
        .into_iter()
        .zip(pads)
        .filter(|(_, pad)| !pad)
        .map(|(f, _)| f)
        .collect())
}

/// Each file has its own hash: that of a tree, whose leaves are its blocks.
fn second(
    torrent: &Torrent,
    info: &Dict,
    piece: usize,
    folder: &Path,
    host: &Host,
) -> Result<Vec<Checked>, String> {
    if !piece.is_power_of_two() || piece < LEAF {
        return Err("Bad length of the pieces".into());
    }
    let tree = info
        .get(b"file tree".as_slice())
        .and_then(as_dict)
        .ok_or("Torrent has no files")?;
    let mut all = Vec::new();
    roots(tree, &mut Vec::new(), &mut all);
    let name = torrent.name();
    // Only one, with the name of the torrent, goes without a folder.
    let alone = matches!(all.as_slice(), [(path, ..)] if *path == [name.clone()]);
    let total = all.iter().fold(0u64, |n, f| n.saturating_add(f.1)).max(1);
    let (mut out, mut done) = (Vec::new(), 0);
    for (path, len, root) in all {
        let at = if alone {
            place(folder, &name, &[])
        } else {
            place(folder, &name, &path)
        };
        let (mut state, file) = open(at.as_deref(), len);
        if let Some(mut file) = file
            && len > 0
        {
            let told = |n: u64| host.progress(Some((done + n) as f32 / total as f32), &name);
            if !tree_root(&mut file, told).is_ok_and(|r| r[..] == *root) {
                state = State::Bad;
            }
        }
        done += len;
        out.push(Checked {
            name: path.join("/"),
            len,
            state,
        });
    }
    Ok(out)
}

fn roots<'a>(tree: &'a Dict, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, u64, &'a [u8])>) {
    for (name, inside) in tree {
        let Some(inside) = as_dict(inside) else {
            continue;
        };
        if name.is_empty() {
            let root = match inside.get(b"pieces root".as_slice()) {
                Some(Bencode::Bytes(root)) => root.as_slice(),
                _ => &[],
            };
            out.push((path.clone(), size(inside), root));
            continue;
        }
        path.push(String::from_utf8_lossy(name).into_owned());
        roots(inside, path, out);
        path.pop();
    }
}

/// The hash of the whole tree. What is missing up to a power of two are zeros.
pub fn tree_root(from: &mut impl Read, told: impl Fn(u64)) -> io::Result<[u8; 32]> {
    let two = |a: &[u8; 32], b: &[u8; 32]| {
        <[u8; 32]>::from(Sha256::new().chain_update(a).chain_update(b).finalize())
    };
    // The branches that wait for the one at their right, from the largest to the smallest.
    let mut waiting: Vec<(u32, [u8; 32])> = Vec::new();
    let mut leaf = Vec::with_capacity(LEAF);
    let mut read = 0;
    loop {
        leaf.clear();
        from.take(LEAF as u64).read_to_end(&mut leaf)?;
        if leaf.is_empty() {
            break;
        }
        read += leaf.len() as u64;
        let mut now = (0, <[u8; 32]>::from(Sha256::digest(&leaf)));
        while let Some((level, left)) = waiting.pop_if(|w| w.0 == now.0) {
            now = (level + 1, two(&left, &now.1));
        }
        waiting.push(now);
        if read.is_multiple_of(64 * 1024 * 1024) {
            told(read);
        }
    }
    let Some(mut now) = waiting.pop() else {
        return Ok([0; 32]);
    };
    let mut zeros = [0; 32];
    for _ in 0..now.0 {
        zeros = two(&zeros, &zeros);
    }
    while let Some((level, left)) = waiting.pop() {
        while now.0 < level {
            now = (now.0 + 1, two(&now.1, &zeros));
            zeros = two(&zeros, &zeros);
        }
        now = (level + 1, two(&left, &now.1));
        zeros = two(&zeros, &zeros);
    }
    Ok(now.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn states(dir: &Path) -> Vec<State> {
        let torrent = Torrent::open(&dir.join("a.torrent")).unwrap();
        check(&torrent, dir, &Host::default())
            .unwrap()
            .iter()
            .map(|f| f.state)
            .collect()
    }

    #[test]
    fn says_which_file_is_damaged_or_missing() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        std::fs::create_dir(dir.join("n")).unwrap();
        let bodies = [vec![1u8; 10], vec![2; 20], vec![3; 7]];
        let all = bodies.concat();
        let mut torrent = b"d4:infod5:filesl".to_vec();
        for (name, body) in ["a", "b", "c"].iter().zip(&bodies) {
            std::fs::write(dir.join("n").join(name), body).unwrap();
            torrent.extend(format!("d6:lengthi{}e4:pathl1:{name}ee", body.len()).bytes());
        }
        torrent.extend(b"e4:name1:n12:piece lengthi8e6:pieces100:");
        all.chunks(8).for_each(|p| torrent.extend(Sha1::digest(p)));
        torrent.extend(b"ee");
        std::fs::write(dir.join("a.torrent"), torrent).unwrap();
        use State::{Bad, Good, Missing};
        assert_eq!(states(dir), [Good, Good, Good]);
        std::fs::write(dir.join("n/c"), [3, 3, 3, 3, 3, 3, 9]).unwrap();
        assert_eq!(states(dir), [Good, Good, Bad]);
        std::fs::write(dir.join("n/c"), [3, 3]).unwrap();
        assert_eq!(states(dir), [Good, Good, Bad]);
        std::fs::remove_file(dir.join("n/a")).unwrap();
        std::fs::remove_file(dir.join("n/c")).unwrap();
        assert_eq!(states(dir), [Missing, Good, Missing]);
    }

    #[test]
    fn never_goes_out_of_its_folder() {
        let own = |p: &str| vec![p.to_owned()];
        for bad in ["..", "/etc", "a/b", "", "."] {
            assert_eq!(place(Path::new("/x"), "n", &own(bad)), None, "{bad}");
            assert_eq!(place(Path::new("/x"), bad, &own("a")), None, "{bad}");
        }
        assert_eq!(
            place(Path::new("/x"), "n", &own("a")),
            Some("/x/n/a".into())
        );
    }

    #[test]
    fn the_tree_is_the_same_as_doing_it_by_levels() {
        for blocks in 1..20usize {
            let body: Vec<u8> = (0..blocks * LEAF - 5).map(|i| (i / 7) as u8).collect();
            let mut level: Vec<[u8; 32]> = body
                .chunks(LEAF)
                .map(|c| Sha256::digest(c).into())
                .collect();
            level.resize(blocks.next_power_of_two(), [0; 32]);
            while level.len() > 1 {
                level = level
                    .chunks(2)
                    .map(|c| Sha256::digest(c.concat()).into())
                    .collect();
            }
            assert_eq!(
                tree_root(&mut body.as_slice(), |_| {}).unwrap(),
                level[0],
                "{blocks}"
            );
        }
    }
}
