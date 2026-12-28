//! The tags of a song: they are read, changed and taken away.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{Change, tr};
use lofty::config::WriteOptions;
use lofty::file::TaggedFile;
use lofty::prelude::*;
use lofty::tag::{Tag, items::Timestamp};

pub fn open(path: &Path) -> Result<TaggedFile, String> {
    // By what is inside: many have the name of another kind.
    lofty::probe::Probe::open(path)
        .map_err(|e| e.to_string())?
        .guess_file_type()
        .map_err(|e| e.to_string())?
        .read()
        .map_err(|e| e.to_string())
}

/// The first tag that says it: some files have several.
pub fn says(file: &TaggedFile, key: ItemKey) -> Option<String> {
    let main = file.primary_tag().into_iter().chain(file.tags());
    let text = main
        .filter_map(|t| t.get_string(key))
        .map(str::trim)
        .find(|t| !t.is_empty())?;
    Some(text.to_owned())
}

/// Writes on a copy next to it, and changes one for the other only if it can be read.
fn write(path: &Path, to: &Path, file: &TaggedFile) -> Result<(), String> {
    let folder = path.parent().ok_or("There is no folder")?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let part = folder.join(format!(".{name}.{}.part", std::process::id()));
    let work = || {
        std::fs::copy(path, &part).map_err(|e| e.to_string())?;
        file.save_to_path(&part, WriteOptions::default())
            .map_err(|e| e.to_string())?;
        let (was, is) = (file.properties().duration(), open(&part)?);
        let is = is.properties().duration();
        if was.abs_diff(is).as_secs() > 1 {
            return Err("The new file is not right, and yours did not change".to_owned());
        }
        std::fs::rename(&part, to).map_err(|e| e.to_string())
    };
    work().inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })
}

/// What the user wrote. What is empty does not change.
#[derive(Default)]
pub struct New {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track: String,
    pub year: String,
    pub genre: String,
}

pub fn change(path: &Path, new: &New, lang: &str) -> Result<(), String> {
    let number = |text: &str| -> Result<Option<u32>, String> {
        if text.is_empty() {
            return Ok(None);
        }
        text.parse().map(Some).map_err(|_| {
            let why = tr(lang, "is not a number", "no es un número");
            format!("“{text}” {why}")
        })
    };
    let (track, year) = (number(&new.track)?, number(&new.year)?);
    if year.is_some_and(|y| !(1000..=9999).contains(&y)) {
        return Err(tr(
            lang,
            "The year has four digits",
            "El año tiene cuatro cifras",
        )
        .into());
    }
    let mut file = open(path)?;
    if file.primary_tag().is_none() {
        file.insert_tag(Tag::new(file.primary_tag_type()));
    }
    let kinds: Vec<_> = file.tags().iter().map(Tag::tag_type).collect();
    // All of them, or another program would show the old one.
    for kind in kinds {
        let Some(tag) = file.tag_mut(kind) else {
            continue;
        };
        if !new.title.is_empty() {
            tag.set_title(new.title.clone());
        }
        if !new.artist.is_empty() {
            tag.set_artist(new.artist.clone());
        }
        if !new.album.is_empty() {
            tag.set_album(new.album.clone());
        }
        if !new.genre.is_empty() {
            tag.set_genre(new.genre.clone());
        }
        if let Some(n) = track {
            tag.set_track(n);
        }
        if let Some(y) = year {
            tag.set_date(Timestamp {
                year: y as u16,
                ..Default::default()
            });
        }
    }
    write(path, path, &file)
}

pub fn without(path: &Path, to: &Path) -> Result<(), String> {
    let mut file = open(path)?;
    for tag in file.tags().iter().map(Tag::tag_type).collect::<Vec<_>>() {
        // An empty one takes the place of what was there.
        file.insert_tag(Tag::new(tag));
    }
    write(path, to, &file)
}

/// `03 - Artist - Title.mp3`, with what is known.
pub fn name(path: &Path, file: &TaggedFile) -> Option<PathBuf> {
    let title = says(file, ItemKey::TrackTitle)?;
    let track = says(file, ItemKey::TrackNumber)
        .and_then(|t| t.split('/').next()?.trim().parse::<u32>().ok())
        .filter(|n| *n > 0)
        .map(|n| format!("{n:02}"));
    let parts = [track, says(file, ItemKey::TrackArtist), Some(title)];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    let clean: String = parts
        .join(" - ")
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean: String = clean.chars().take(120).collect();
    let clean = clean.trim_matches(['.', ' ']);
    if clean.is_empty() {
        return None;
    }
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    Some(path.with_file_name(format!("{clean}.{ext}")))
}

/// Those that would have another name. Two never have the same one.
pub fn names(paths: &[PathBuf]) -> Vec<Change> {
    let mut taken = BTreeSet::new();
    let mut out = Vec::new();
    for path in paths {
        let Some(to) = open(path).ok().and_then(|f| name(path, &f)) else {
            continue;
        };
        if to == *path || to.exists() || !taken.insert(to.to_string_lossy().to_lowercase()) {
            continue;
        }
        out.push(Change {
            from: path.clone(),
            to,
        });
    }
    out
}
