#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Music and sound: the cover, the tags, the words and the shape of a song. Nothing else has
//! to be installed.

mod draw;
mod lyrics;
mod sound;
mod tags;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{
    Params, PreviewBlock, Response, free_name, image_frame, read_limited, run_plugin, save_new, tr,
    trn,
};
use image::DynamicImage;
use lofty::file::TaggedFile;
use lofty::prelude::*;

/// Lines of the words of a song.
const LINES: usize = 1000;

fn main() {
    run_plugin(
        &["preview/render", "action/run"],
        |method, params| match method {
            "action/run" => run(params),
            _ => show(
                params.path.as_deref().ok_or("Missing params.path")?,
                &params.ferret.language,
            ),
        },
    );
}

fn is_lyrics(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("lrc"))
}

fn read_lyrics(path: &Path) -> Result<lyrics::Lyrics, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let bytes = read_limited(file, 4 * 1024 * 1024, "The file")?;
    // The old ones are of the first Windows.
    let text = String::from_utf8(bytes)
        .unwrap_or_else(|e| e.into_bytes().iter().map(|b| char::from(*b)).collect());
    Ok(lyrics::read(&text))
}

fn words(words: lyrics::Lyrics, lang: &str) -> Vec<PreviewBlock> {
    if words.lines.is_empty() {
        return Vec::new();
    }
    let title = tr(lang, "Lyrics", "Letra");
    let mut out = vec![PreviewBlock::heading(2, title)];
    if words.lines.iter().any(|(at, _)| at.is_some()) {
        out.push(PreviewBlock::Table {
            title: None,
            headers: vec![tr(lang, "Moment", "Momento").to_owned(), title.to_owned()],
            rows: words
                .lines
                .into_iter()
                .take(LINES)
                .map(|(at, text)| vec![at.map(draw::clock).unwrap_or_default(), text])
                .collect(),
        });
    } else {
        let all: Vec<_> = words.lines.into_iter().take(LINES).map(|l| l.1).collect();
        out.push(PreviewBlock::text(all.join("\n")));
    }
    out
}

fn show(path: &Path, lang: &str) -> Result<Response, String> {
    if is_lyrics(path) {
        let read = read_lyrics(path)?;
        let title = |key: &str| read.about.iter().find(|a| a.0 == key).map(|a| a.1.clone());
        let name = [title("ti"), title("ar")];
        let name: Vec<_> = name.into_iter().flatten().collect();
        let mut blocks = Vec::new();
        if !name.is_empty() {
            blocks.push(PreviewBlock::heading(1, name.join(" · ")));
        }
        blocks.extend(words(read, lang));
        return Ok(Response {
            blocks,
            ..Default::default()
        });
    }
    let song = tags::open(path)?;
    let about = song.properties();
    let mut out = Response::default();
    let shape = sound::shape(path, about.duration().as_secs_f64());
    let cover = song.tags().iter().flat_map(|t| t.pictures()).next();
    if let Some(cover) = cover.and_then(|c| image::load_from_memory(c.data()).ok()) {
        let label = tr(lang, "Cover", "Carátula").to_owned();
        let cover = cover.thumbnail(800, 800);
        out.frames
            .push(image_frame("audio", 0, cover, Some(label))?);
    }
    let mut unread = false;
    match &shape {
        Ok(shape) => {
            let label = if shape.cut {
                let first = tr(lang, "The first", "Los primeros");
                let of = tr(
                    lang,
                    "minutes: loudness and tones",
                    "minutos: volumen y tonos",
                );
                format!("{first} {:.0} {of}", shape.seconds / 60.0)
            } else {
                tr(lang, "Loudness and tones", "Volumen y tonos").to_owned()
            };
            let picture = DynamicImage::ImageRgba8(draw::picture(shape)?);
            out.frames
                .push(image_frame("audio", 1, picture, Some(label))?);
        }
        Err(_) => unread = true,
    }
    let says = |key| tags::says(&song, key);
    if let Some(title) = says(ItemKey::TrackTitle) {
        out.blocks.push(PreviewBlock::heading(1, title));
    }
    let mut rows = Vec::new();
    let mut row = |en: &str, es: &str, value: Option<String>| {
        rows.extend(value.map(|v| vec![tr(lang, en, es).to_owned(), v]));
    };
    row("Artist", "Artista", says(ItemKey::TrackArtist));
    row("Album", "Álbum", says(ItemKey::AlbumTitle));
    row("Track", "Pista", says(ItemKey::TrackNumber));
    let year = says(ItemKey::RecordingDate).or_else(|| says(ItemKey::Year));
    row("Year", "Año", year);
    row("Genre", "Género", says(ItemKey::Genre));
    row("Composer", "Compositor", says(ItemKey::Composer));
    let length = about.duration().as_secs_f64();
    row(
        "Length",
        "Duración",
        (length > 0.0).then(|| draw::clock(length)),
    );
    let quality = [
        about
            .audio_bitrate()
            .filter(|b| *b > 0)
            .map(|b| format!("{b} kbps")),
        about
            .sample_rate()
            .map(|r| format!("{} kHz", f64::from(r) / 1000.0)),
        about.bit_depth().map(|b| format!("{b} bits")),
        about.channels().map(|c| match c {
            1 => tr(lang, "mono", "mono").to_owned(),
            2 => tr(lang, "stereo", "estéreo").to_owned(),
            c => format!("{c} {}", tr(lang, "channels", "canales")),
        }),
    ];
    let quality: Vec<_> = quality.into_iter().flatten().collect();
    row(
        "Quality",
        "Calidad",
        (!quality.is_empty()).then(|| quality.join(" · ")),
    );
    if !rows.is_empty() {
        out.blocks.push(PreviewBlock::Table {
            title: None,
            headers: vec![
                tr(lang, "Detail", "Dato").to_owned(),
                tr(lang, "Value", "Valor").to_owned(),
            ],
            rows,
        });
    }
    if unread {
        out.blocks.push(PreviewBlock::note(tr(
            lang,
            "The shape of this kind of sound cannot be drawn.",
            "La forma de este tipo de sonido no se puede dibujar.",
        )));
    }
    // Those next to it have the moments, and are preferred.
    let beside = ["lrc", "LRC"].map(|e| path.with_extension(e));
    let beside = beside.iter().find(|p| p.is_file());
    let lines = match beside.and_then(|p| read_lyrics(p).ok()) {
        Some(lines) => lines,
        None => {
            let inside = says(ItemKey::Lyrics).or_else(|| says(ItemKey::UnsyncLyrics));
            lyrics::read(&inside.unwrap_or_default())
        }
    };
    out.blocks.extend(words(lines, lang));
    Ok(out)
}

fn save_cover(path: &Path, song: &TaggedFile, lang: &str) -> Result<PathBuf, String> {
    let cover = song.tags().iter().flat_map(|t| t.pictures()).next();
    let data = cover.map(|c| c.data()).filter(|d| !d.is_empty());
    let data = data.ok_or_else(|| tr(lang, "It has no cover", "No tiene carátula"))?;
    let ext = match data {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xff, 0xd8, ..] => "jpg",
        [b'R', b'I', b'F', b'F', ..] => "webp",
        [b'G', b'I', b'F', ..] => "gif",
        [b'B', b'M', ..] => "bmp",
        _ => {
            let why = tr(
                lang,
                "The cover is of an unknown kind",
                "La carátula es de un tipo desconocido",
            );
            return Err(why.into());
        }
    };
    let to = free_name(&path.with_extension(ext));
    save_new(&to, data)?;
    Ok(to)
}

fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let paths = &params.paths;
    if paths.is_empty() {
        return Err(tr(lang, "Choose a song", "Elige una canción").into());
    }
    if params.action == "names" {
        let changes = tags::names(paths);
        let message = changes.is_empty().then(|| {
            let text = tr(
                lang,
                "There is nothing to rename: they have no title in their tags, or already have that name",
                "No hay nada que renombrar: no tienen título en sus etiquetas, o ya se llaman así",
            );
            text.to_owned()
        });
        return Ok(Response {
            message,
            changes,
            ..Default::default()
        });
    }
    let field = |id: &str| {
        let text = params.form.get(id).and_then(|v| v.as_str());
        text.unwrap_or("").trim().to_owned()
    };
    let new = tags::New {
        title: field("title"),
        artist: field("artist"),
        album: field("album"),
        track: field("track"),
        year: field("year"),
        genre: field("genre"),
    };
    let nothing = [
        &new.title,
        &new.artist,
        &new.album,
        &new.track,
        &new.year,
        &new.genre,
    ];
    if params.action == "tags" && nothing.iter().all(|t| t.is_empty()) {
        return Err(tr(lang, "Nothing was written", "No escribiste nada").into());
    }
    if params.action == "tags" && paths.len() > 1 && !(new.title.is_empty() && new.track.is_empty())
    {
        let why = tr(
            lang,
            "Several songs cannot have the same title or track number",
            "Varias canciones no pueden tener el mismo título o número de pista",
        );
        return Err(why.into());
    }
    let (mut done, mut problems) = (0, Vec::new());
    for (i, path) in paths.iter().enumerate() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        params
            .ferret
            .progress(Some(i as f32 / paths.len() as f32), &name);
        let result = match params.action.as_str() {
            "tags" => tags::change(path, &new, lang),
            "cover" => tags::open(path).and_then(|s| save_cover(path, &s, lang).map(|_| ())),
            "clean" => {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let ext = path.extension().unwrap_or_default().to_string_lossy();
                let word = tr(lang, "without tags", "sin etiquetas");
                let to = path.with_file_name(format!("{stem} ({word}).{ext}"));
                tags::without(path, &free_name(&to))
            }
            other => return Err(format!("Unknown action: {other}")),
        };
        match result {
            Ok(()) => done += 1,
            Err(why) => problems.push(format!("{name}: {why}")),
        }
    }
    if done == 0 {
        return Err(problems.join("\n"));
    }
    let ready = trn(
        lang,
        done,
        ("song is ready", "songs are ready"),
        ("canción lista", "canciones listas"),
    );
    Ok(Response {
        message: Some(ready),
        text: (!problems.is_empty()).then(|| problems.join("\n")),
        refresh: true,
        ..Default::default()
    })
}
