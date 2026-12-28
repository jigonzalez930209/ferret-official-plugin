//! The subtitles that are next to a video, with its name.
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{frame_path, read_limited, tr};

use crate::ffmpeg::{self, Job, Source};
use crate::{Done, extension, need_picture};

const KINDS: [&str; 4] = ["srt", "ass", "ssa", "vtt"];
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// `film.srt`, or `film.es.srt`, for `film.mp4`.
pub fn beside(video: &Path) -> Option<PathBuf> {
    let stem = video.file_stem()?.to_str()?;
    let mut found: Vec<(usize, String, PathBuf)> = Vec::new();
    for entry in video.parent()?.read_dir().ok()?.flatten() {
        let path = entry.path();
        let kind = KINDS.iter().position(|k| *k == extension(&path));
        let (Some(kind), Some(name)) = (kind, path.file_stem().and_then(|n| n.to_str())) else {
            continue;
        };
        let language = name.strip_prefix(stem);
        // `film 2.srt` is of another one.
        let own = language.is_some_and(|l| l.is_empty() || (l.starts_with('.') && l.len() < 12));
        if own && path.is_file() {
            found.push((name.len() * KINDS.len() + kind, name.to_owned(), path));
        }
    }
    found.sort();
    found.into_iter().next().map(|(_, _, path)| path)
}

/// A copy in a folder of its own, with a plain name and in UTF-8: FFmpeg reads the name as
/// part of its orders, and old subtitles have other letters.
struct Copy(PathBuf, &'static str);

impl Copy {
    fn of(video: &Path, lang: &str) -> Result<Self, String> {
        let path = beside(video).ok_or_else(|| {
            tr(
                lang,
                "there are no subtitles with its name next to it",
                "no hay subtítulos con su nombre al lado",
            )
        })?;
        let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let bytes = read_limited(file, MAX_BYTES, "The subtitles")?;
        let text = match std::str::from_utf8(&bytes) {
            Ok(text) => text.to_owned(),
            Err(_) => encoding_rs::WINDOWS_1252.decode(&bytes).0.into_owned(),
        };
        let kind = extension(&path);
        let name = match kind.as_str() {
            "ass" | "ssa" => "text.ass",
            "vtt" => "text.vtt",
            _ => "text.srt",
        };
        let folder = frame_path("subtitles", 0, "d")?;
        std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
        let copy = Self(folder, name);
        std::fs::write(copy.path(), text.trim_start_matches('\u{feff}'))
            .map_err(|e| e.to_string())?;
        Ok(copy)
    }

    fn path(&self) -> PathBuf {
        self.0.join(self.1)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // Made by this same call.
        let _ = std::fs::remove_file(self.path());
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// As another track: each one turns them on or off while watching.
pub fn add(path: &Path, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    need_picture(&info, lang)?;
    let text = Copy::of(path, lang)?;
    let ext = extension(path);
    let (ext, codec) = match ext.as_str() {
        "mp4" | "m4v" | "mov" => (ext.as_str(), "mov_text"),
        "webm" => ("webm", "webvtt"),
        // The others have no place for them.
        _ => ("mkv", if text.1 == "text.ass" { "ass" } else { "srt" }),
    };
    let args = [
        "-map",
        "0:v:0",
        "-map",
        "0:a?",
        "-map",
        "1:s:0",
        "-c",
        "copy",
        "-c:s",
        codec,
        "-disposition:s:0",
        "default",
    ];
    let sources = [Source::from(path), Source::from(text.path().as_path())];
    let what = tr(lang, "subtitles", "subtítulos");
    job.make(
        &sources,
        (what, ext),
        &args.map(Into::into),
        info.seconds,
        None,
    )
    .map(Done::Saved)
}

/// Painted on the picture, for where they cannot be turned on.
pub fn burn(path: &Path, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    need_picture(&info, lang)?;
    let text = Copy::of(path, lang)?;
    let mut args = vec!["-sn".into(), "-dn".into()];
    args.extend(ffmpeg::h264(&info, 20));
    let filter = format!(
        "subtitles=filename={},scale=trunc(iw/2)*2:trunc(ih/2)*2",
        text.1
    );
    args.extend(["-vf", &filter, "-c:a", "aac", "-b:a", "192k"].map(Into::into));
    let what = tr(lang, "with subtitles", "con subtítulos");
    let made = job.make(
        &[Source::from(path)],
        (what, "mp4"),
        &args,
        info.seconds,
        // Its name has nothing that has to be written in another way.
        Some(&text.0),
    );
    made.map(Done::Saved).map_err(|e| {
        if e.contains("No such filter") {
            return tr(
                lang,
                "this FFmpeg cannot write subtitles: it was made without libass",
                "este FFmpeg no sabe grabar subtítulos: está hecho sin libass",
            )
            .into();
        }
        e
    })
}
