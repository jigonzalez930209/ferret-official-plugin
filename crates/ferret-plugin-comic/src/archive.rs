//! The pages of a comic, whatever kind of archive it is.
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ferret_plugin_sdk::read_limited;
use zip::ZipArchive;

const MAX_PAGE_BYTES: u64 = 64 * 1024 * 1024;
/// What is kept of an archive that has to be read from the start each time.
const KEPT_BYTES: usize = 96 * 1024 * 1024;
/// An archive up to this size is read whole the first time.
const SMALL: u64 = 64 * 1024 * 1024;
/// Pages read ahead in a larger one.
const AHEAD: usize = 8;
/// Where a picture says its size, with the notes that cameras and editors put before it.
const HEAD: u64 = 256 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zip,
    Rar,
    SevenZ,
}

/// An open comic. The file itself is not kept open: on Windows it could not be renamed.
pub struct Comic {
    path: PathBuf,
    stamp: (u64, Option<SystemTime>),
    kind: Kind,
    /// The page images in reading order, with their place in the archive.
    names: Vec<(String, usize)>,
    /// Width and height of each page, once they are known.
    pub sizes: Vec<Option<[u32; 2]>>,
    /// Pages of a RAR or a 7z, still compressed as pictures.
    kept: BTreeMap<usize, Vec<u8>>,
}

fn stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = path.metadata().ok()?;
    Some((meta.len(), meta.modified().ok()))
}

impl Comic {
    pub fn open(path: &Path) -> Result<Self, String> {
        let cannot = |e: std::io::Error| format!("Cannot read {}: {e}", path.display());
        let mut magic = Vec::new();
        File::open(path)
            .and_then(|f| f.take(8).read_to_end(&mut magic))
            .map_err(cannot)?;
        // The extension is often wrong: many .cbr files are ZIPs and the other way round.
        let kind = if magic.starts_with(b"Rar!") {
            Kind::Rar
        } else if magic.starts_with(b"PK") {
            Kind::Zip
        } else if magic.starts_with(b"7z\xbc\xaf\x27\x1c") {
            Kind::SevenZ
        } else {
            return Err("This comic is not a ZIP, a RAR or a 7z archive".into());
        };
        let mut names = match kind {
            Kind::Zip => zip_names(path)?,
            Kind::Rar => rar_names(path)?,
            Kind::SevenZ => seven_names(path)?,
        };
        names.retain(|(name, _)| is_page(name));
        if names.is_empty() {
            return Err("No page images found in the comic".into());
        }
        names.sort_by(|a, b| natural(&a.0, &b.0));
        let mut comic = Self {
            path: path.to_owned(),
            stamp: stamp(path).unwrap_or_default(),
            kind,
            sizes: vec![None; names.len()],
            names,
            kept: BTreeMap::new(),
        };
        comic.measure()?;
        Ok(comic)
    }

    /// Whether this is still that file, as it was read.
    pub fn is(&self, path: &Path) -> bool {
        self.path == path && stamp(path) == Some(self.stamp)
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// The size of the pages, which only a ZIP gives without reading all of it.
    fn measure(&mut self) -> Result<(), String> {
        if self.kind == Kind::Zip {
            let mut zip = open_zip(&self.path)?;
            for (size, (name, _)) in self.sizes.iter_mut().zip(&self.names) {
                let mut head = Vec::new();
                let read = zip
                    .by_name(name)
                    .is_ok_and(|e| e.take(HEAD).read_to_end(&mut head).is_ok());
                *size = read.then(|| size_of(&head)).flatten();
            }
        } else {
            let all: Vec<usize> = (0..self.len()).collect();
            let most = if self.stamp.0 <= SMALL {
                all.len()
            } else {
                AHEAD
            };
            self.keep(&all[..most.min(all.len())])?;
        }
        Ok(())
    }

    /// The files of some pages, in the order asked. One that cannot be read is empty.
    pub fn read(&mut self, wanted: &[usize]) -> Result<Vec<Vec<u8>>, String> {
        if self.kind == Kind::Zip {
            let mut zip = open_zip(&self.path)?;
            let one = |page: &usize| {
                let (name, _) = self.names.get(*page)?;
                let entry = zip.by_name(name).ok()?;
                read_limited(entry, MAX_PAGE_BYTES, name).ok()
            };
            return Ok(wanted
                .iter()
                .map(one)
                .map(Option::unwrap_or_default)
                .collect());
        }
        if wanted.iter().any(|p| !self.kept.contains_key(p)) {
            // To get to a page all those before it are read: take some more on the way.
            let last = wanted.iter().max().map_or(0, |p| p + AHEAD).min(self.len());
            let mut more = wanted.to_vec();
            more.extend(wanted.iter().min().map_or(0, |p| *p)..last);
            more.sort_unstable();
            more.dedup();
            more.retain(|p| *p < self.names.len() && !self.kept.contains_key(p));
            self.keep(&more)?;
        }
        let read = wanted
            .iter()
            .map(|p| self.kept.get(p).cloned().unwrap_or_default());
        let read = read.collect();
        self.forget_far_from(wanted.first().copied().unwrap_or(0));
        Ok(read)
    }

    /// Reads pages of a RAR or a 7z.
    fn keep(&mut self, pages: &[usize]) -> Result<(), String> {
        let by_place: BTreeMap<usize, usize> = pages
            .iter()
            .filter_map(|p| Some((self.names.get(*p)?.1, *p)))
            .collect();
        let read = match self.kind {
            Kind::Zip => return Ok(()),
            Kind::Rar => rar_read(&self.path, &by_place)?,
            Kind::SevenZ => seven_read(&self.path, &by_place)?,
        };
        for (page, bytes) in read {
            if let Some(size) = self.sizes.get_mut(page) {
                *size = size_of(&bytes);
            }
            self.kept.insert(page, bytes);
        }
        // Those that failed are not tried again at each look.
        for page in pages {
            self.kept.entry(*page).or_default();
        }
        Ok(())
    }

    fn forget_far_from(&mut self, page: usize) {
        while self.kept.values().map(Vec::len).sum::<usize>() > KEPT_BYTES && self.kept.len() > 2 {
            let farthest = self.kept.keys().copied().max_by_key(|p| p.abs_diff(page));
            let Some(farthest) = farthest else { break };
            self.kept.remove(&farthest);
        }
    }
}

fn size_of(bytes: &[u8]) -> Option<[u32; 2]> {
    let reader = image::ImageReader::new(Cursor::new(bytes));
    let (w, h) = reader.with_guessed_format().ok()?.into_dimensions().ok()?;
    (w > 0 && h > 0).then_some([w, h])
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    ZipArchive::new(file).map_err(|e| format!("Damaged comic archive: {e}"))
}

fn zip_names(path: &Path) -> Result<Vec<(String, usize)>, String> {
    let zip = open_zip(path)?;
    let names = zip.file_names().filter_map(Result::ok);
    Ok(names.map(|n| (n.into_owned(), 0)).collect())
}

fn cannot_rar(e: rars::Error) -> String {
    format!("Cannot read this RAR comic: {e}")
}

fn rar_names(path: &Path) -> Result<Vec<(String, usize)>, String> {
    let archive = rars::ArchiveReader::read_path(path).map_err(cannot_rar)?;
    let members = archive.members().enumerate();
    Ok(members.map(|(i, m)| (m.meta.name_lossy(), i)).collect())
}

/// `wanted` has the page of each place in the archive.
fn rar_read(path: &Path, wanted: &BTreeMap<usize, usize>) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let archive = rars::ArchiveReader::read_path(path).map_err(cannot_rar)?;
    // One pass, in archive order: solid archives cannot be read out of order.
    let options = rars::ArchiveReadOptions::new()
        .with_max_member_output_bytes(MAX_PAGE_BYTES)
        .with_max_total_output_bytes(1 << 30);
    let places: Vec<usize> = wanted.keys().copied().collect();
    let mut pages = Vec::new();
    let mut failure = None;
    for item in archive
        .read_members_iter(&places, options)
        .map_err(cannot_rar)?
    {
        match item {
            Ok((place, data)) => pages.extend(wanted.get(&place).map(|page| (*page, data))),
            Err(e) => failure = Some(e),
        }
    }
    match failure {
        Some(e) if pages.is_empty() => Err(cannot_rar(e)),
        _ => Ok(pages),
    }
}

fn open_seven(path: &Path) -> Result<sevenz_rust2::ArchiveReader<File>, String> {
    sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
        .map_err(|e| format!("Cannot read this 7z comic: {e}"))
}

fn seven_names(path: &Path) -> Result<Vec<(String, usize)>, String> {
    let reader = open_seven(path)?;
    let files = reader.archive().files.iter().enumerate();
    let files = files.filter(|(_, f)| !f.is_directory());
    Ok(files.map(|(i, f)| (f.name().to_owned(), i)).collect())
}

fn seven_read(
    path: &Path,
    wanted: &BTreeMap<usize, usize>,
) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let mut reader = open_seven(path)?;
    let by_name: BTreeMap<String, usize> = wanted
        .iter()
        .filter_map(|(place, page)| {
            Some((reader.archive().files.get(*place)?.name().to_owned(), *page))
        })
        .collect();
    let mut pages = Vec::new();
    let done = reader.for_each_entries(|entry, body| {
        match by_name.get(entry.name()) {
            Some(page) if entry.size() <= MAX_PAGE_BYTES => {
                let mut bytes = Vec::new();
                body.take(MAX_PAGE_BYTES).read_to_end(&mut bytes)?;
                pages.push((*page, bytes));
            }
            // What comes after it can only be read after it.
            _ => {
                std::io::copy(body, &mut std::io::sink())?;
            }
        }
        Ok(pages.len() < by_name.len())
    });
    match done {
        Err(e) if pages.is_empty() => Err(format!("Cannot read this 7z comic: {e}")),
        _ => Ok(pages),
    }
}

fn is_page(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let file = lower.rsplit(['/', '\\']).next().unwrap_or("");
    // macOS adds `__MACOSX/._page.jpg` files that are not pictures.
    !file.starts_with('.')
        && !lower.starts_with("__macosx")
        && [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
            .iter()
            .any(|ext| file.ends_with(ext))
}

/// Page 2 comes before page 10.
fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.as_str(), b.as_str());
    loop {
        let (Some(cx), Some(cy)) = (x.chars().next(), y.chars().next()) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(&b));
        };
        if cx.is_ascii_digit() && cy.is_ascii_digit() {
            let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
            let (nx, rx) = x.split_at(digits(x));
            let (ny, ry) = y.split_at(digits(y));
            let (nx, ny) = (nx.trim_start_matches('0'), ny.trim_start_matches('0'));
            let order = nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny));
            if order != Ordering::Equal {
                return order;
            }
            (x, y) = (rx, ry);
        } else {
            if cx != cy {
                return cx.cmp(&cy);
            }
            (x, y) = (&x[cx.len_utf8()..], &y[cy.len_utf8()..]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut names = ["b1", "a10", "a2", "a02b", "A1", "ñ"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["A1", "a2", "a02b", "a10", "b1", "ñ"]);
    }
}
