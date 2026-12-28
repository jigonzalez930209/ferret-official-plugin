//! The files in a part, whatever its file system is.
use std::io::{self, BufReader, Error, Read, Seek, SeekFrom, Write};

use ntfs::NtfsReadSeek;
use ntfs::structured_values::NtfsFileNamespace;

use crate::disc;
use crate::disk::Volume;

/// A folder inside a folder, and so on.
const MAX_DEPTH: usize = 100;

/// Who goes through the files.
pub trait Visitor {
    /// Whether to go into the folder.
    fn folder(&mut self, path: &[String]) -> io::Result<bool>;
    /// `copy` writes what is in it.
    fn file(&mut self, path: &[String], size: u64, copy: Copy<'_>) -> io::Result<()>;
    /// Links and other things that are not files.
    fn other(&mut self);
    /// A folder that cannot be read.
    fn failed(&mut self);
}

pub type Copy<'a> = &'a mut dyn FnMut(&mut dyn Write) -> io::Result<()>;

/// Those whose files can be read.
pub fn known(system: &str) -> bool {
    matches!(system, "ISO 9660" | "UDF" | "NTFS" | "ext") || system.starts_with("FAT")
}

pub fn walk(system: &str, volume: &Volume, visitor: &mut dyn Visitor) -> io::Result<()> {
    match system {
        "ISO 9660" => disc::iso(volume, visitor),
        "UDF" => disc::udf(volume, visitor),
        "NTFS" => windows(volume, visitor),
        "ext" => linux(volume, visitor),
        _ => fat(volume, visitor),
    }
}

/// The name of the disk itself.
pub fn label(system: &str, volume: &Volume) -> String {
    let found = match system {
        "ISO 9660" => volume
            .bytes(16 * 2048 + 40, 32)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned()),
        "UDF" => disc::udf_label(volume),
        "NTFS" => ntfs::Ntfs::new(&mut volume.clone()).ok().and_then(|n| {
            let name = n.volume_name(&mut volume.clone())?.ok()?;
            name.name().to_string().ok()
        }),
        "ext" => volume.bytes(1024 + 120, 16).ok().map(|b| {
            let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
            String::from_utf8_lossy(&b[..end]).into_owned()
        }),
        s if s.starts_with("FAT") => open_fat(volume).ok().and_then(|f| {
            let root = f.read_volume_label_from_root_dir().ok().flatten();
            root.or_else(|| Some(f.volume_label()))
        }),
        _ => None,
    };
    let text = found.unwrap_or_default();
    let text = text.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if text == "NO NAME" {
        String::new()
    } else {
        text.to_owned()
    }
}

fn wrong(e: impl std::fmt::Display) -> Error {
    Error::other(e.to_string())
}

fn open_fat(volume: &Volume) -> io::Result<fatfs::FileSystem<Volume>> {
    fatfs::FileSystem::new(volume.clone(), fatfs::FsOptions::new())
}

fn fat(volume: &Volume, visitor: &mut dyn Visitor) -> io::Result<()> {
    fn go(
        dir: &fatfs::Dir<'_, Volume>,
        path: &mut Vec<String>,
        v: &mut dyn Visitor,
    ) -> io::Result<()> {
        for entry in dir.iter() {
            let Ok(entry) = entry else {
                v.failed();
                break;
            };
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            path.push(name);
            if entry.is_dir() {
                if path.len() < MAX_DEPTH && v.folder(path)? {
                    go(&entry.to_dir(), path, v)?;
                }
            } else {
                v.file(path, entry.len(), &mut |to| {
                    io::copy(&mut BufReader::with_capacity(1 << 16, entry.to_file()), to)?;
                    Ok(())
                })?;
            }
            path.pop();
        }
        Ok(())
    }
    let system = open_fat(volume)?;
    go(&system.root_dir(), &mut Vec::new(), visitor)
}

fn linux(volume: &Volume, visitor: &mut dyn Visitor) -> io::Result<()> {
    fn go(
        system: &ext4_view::Ext4,
        dir: &ext4_view::PathBuf,
        path: &mut Vec<String>,
        v: &mut dyn Visitor,
    ) -> io::Result<()> {
        let Ok(entries) = system.read_dir(dir) else {
            v.failed();
            return Ok(());
        };
        for entry in entries {
            let Ok(entry) = entry else {
                v.failed();
                break;
            };
            let name = entry.file_name().display().to_string();
            if name == "." || name == ".." {
                continue;
            }
            path.push(name);
            match entry.file_type() {
                Ok(ext4_view::FileType::Directory) => {
                    if path.len() < MAX_DEPTH && v.folder(path)? {
                        go(system, &entry.path(), path, v)?;
                    }
                }
                Ok(ext4_view::FileType::Regular) => match entry.metadata() {
                    Ok(about) => v.file(path, about.len(), &mut |to| {
                        let mut file = system.open(&entry.path()).map_err(wrong)?;
                        io::copy(&mut file, to)?;
                        Ok(())
                    })?,
                    Err(_) => v.failed(),
                },
                Ok(_) => v.other(),
                Err(_) => v.failed(),
            }
            path.pop();
        }
        Ok(())
    }
    let system = ext4_view::Ext4::load(Box::new(volume.clone())).map_err(wrong)?;
    go(
        &system,
        &ext4_view::PathBuf::new("/"),
        &mut Vec::new(),
        visitor,
    )
}

fn windows(volume: &Volume, visitor: &mut dyn Visitor) -> io::Result<()> {
    fn go(
        system: &ntfs::Ntfs,
        fs: &mut Volume,
        number: u64,
        path: &mut Vec<String>,
        v: &mut dyn Visitor,
    ) -> io::Result<()> {
        let mut found = Vec::new();
        let list = |fs: &mut Volume, found: &mut Vec<_>| -> ntfs::Result<()> {
            let dir = system.file(fs, number)?;
            let index = dir.directory_index(fs)?;
            let mut entries = index.entries();
            while let Some(entry) = entries.next(fs) {
                let entry = entry?;
                let Some(name) = entry.key() else { continue };
                let name = name?;
                let own = entry.file_reference().file_record_number();
                // The short names of old programs, and the files of the system itself.
                if name.namespace() == NtfsFileNamespace::Dos || own < 24 {
                    continue;
                }
                // Links to other places.
                let flags = name.file_attributes();
                let link =
                    flags.contains(ntfs::structured_values::NtfsFileAttributeFlags::REPARSE_POINT);
                found.push((
                    name.name().to_string_lossy(),
                    own,
                    name.is_directory(),
                    link,
                    name.data_size(),
                ));
            }
            Ok(())
        };
        if list(fs, &mut found).is_err() {
            v.failed();
        }
        for (name, own, folder, link, size) in found {
            path.push(name);
            if link {
                v.other();
            } else if folder {
                if path.len() < MAX_DEPTH && v.folder(path)? {
                    go(system, fs, own, path, v)?;
                }
            } else {
                v.file(path, size, &mut |to| {
                    let file = system.file(fs, own).map_err(wrong)?;
                    let Some(item) = file.data(fs, "") else {
                        return Ok(());
                    };
                    let item = item.map_err(wrong)?;
                    let attribute = item.to_attribute().map_err(wrong)?;
                    let mut value = attribute.value(fs).map_err(wrong)?;
                    let mut piece = vec![0; 1 << 16];
                    loop {
                        match value.read(fs, &mut piece).map_err(wrong)? {
                            0 => return Ok(()),
                            n => to.write_all(&piece[..n])?,
                        }
                    }
                })?;
            }
            path.pop();
        }
        Ok(())
    }
    let mut fs = volume.clone();
    let system = ntfs::Ntfs::new(&mut fs).map_err(wrong)?;
    // The folder where all starts has always the same number.
    go(&system, &mut fs, 5, &mut Vec::new(), visitor)
}

/// Pieces of the disk one after another; those without a place are of zeros.
pub fn pieces(
    volume: &Volume,
    list: &[(Option<u64>, u64)],
    size: u64,
    to: &mut dyn Write,
) -> io::Result<()> {
    let mut left = size;
    let mut from = volume.clone();
    for (place, len) in list {
        let now = left.min(*len);
        let copied = match place {
            Some(place) => {
                from.seek(SeekFrom::Start(*place))?;
                io::copy(
                    &mut BufReader::with_capacity(1 << 16, &mut from).take(now),
                    to,
                )?
            }
            None => io::copy(&mut io::repeat(0).take(now), to)?,
        };
        if copied != now {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        left -= now;
    }
    if left > 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}
