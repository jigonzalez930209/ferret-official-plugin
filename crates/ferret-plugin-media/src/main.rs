#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! Videos and sounds: make them smaller, cut them, take their sound, a GIF or a picture.
//! FFmpeg does the work. The originals are never touched: each tool writes a new file.
mod ffmpeg;
mod times;

use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{Params, PreviewBlock, Response, human_size, run_plugin, tr, trn};
use ffmpeg::{Info, Job};

/// A GIF longer than this is larger than the video.
const MAX_GIF_SECS: f64 = 20.0;

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let paths = params.paths.as_slice();
    let input = params.input.as_deref().unwrap_or("").trim();
    match params.action.as_str() {
        "tools" => tools(paths, lang),
        "smaller" => each(paths, lang, |p, job| smaller(p, job, lang)),
        "mp4" => each(paths, lang, |p, job| mp4(p, job, lang)),
        "sound" => each(paths, lang, |p, job| sound(p, job, lang)),
        "mute" => each(paths, lang, |p, job| mute(p, job, lang)),
        "cut" => {
            let (from, to) = times::range(input, lang)?;
            each(paths, lang, |p, job| cut(p, from, to, job, lang))
        }
        "gif" => {
            let (from, to) = times::range(input, lang)?;
            each(paths, lang, |p, job| gif(p, from, to, job, lang))
        }
        "picture" => {
            let at = times::moment(input, lang)?;
            each(paths, lang, |p, job| picture(p, at, job, lang))
        }
        other => Err(format!("Unknown action: {other}")),
    }
}

fn tools(paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    ffmpeg::present(lang)?;
    let mut rows = Vec::new();
    let (mut video, mut audio) = (false, false);
    for path in paths {
        let size = human_size(std::fs::metadata(path).map_or(0, |m| m.len()));
        let mut row = vec![name(path)];
        match ffmpeg::info(path, lang) {
            Ok(i) => {
                video |= i.video.is_some();
                audio |= i.audio.is_some();
                let picture = i.video.as_ref();
                row.push(times::show(i.seconds));
                row.push(
                    picture.map_or_else(|| "—".into(), |v| format!("{}×{}", v.width, v.height)),
                );
                let codecs = [picture.map(|v| &v.codec), i.audio.as_ref()];
                let codecs: Vec<_> = codecs.into_iter().flatten().map(String::as_str).collect();
                row.push(codecs.join(" + "));
            }
            Err(_) => row.extend([
                "—".into(),
                "—".into(),
                tr(lang, "cannot be read", "no se puede leer").into(),
            ]),
        }
        row.push(size);
        rows.push(row);
    }
    let headers = [
        ("File", "Archivo"),
        ("Length", "Duración"),
        ("Picture", "Imagen"),
        ("Format", "Formato"),
        ("Size", "Tamaño"),
    ];
    let actions: &[&str] = match (video, audio) {
        (true, true) => &["smaller", "mp4", "cut", "sound", "mute", "gif", "picture"],
        (true, false) => &["smaller", "mp4", "cut", "gif", "picture"],
        (false, true) => &["sound", "cut"],
        (false, false) => &[],
    };
    Ok(Response {
        blocks: vec![
            PreviewBlock::Table {
                title: None,
                headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
                rows,
            },
            PreviewBlock::note(tr(
                lang,
                "Each tool saves a new file next to the original, which is not changed. A long video can take minutes.",
                "Cada herramienta guarda un archivo nuevo junto al original, que no cambia. Un vídeo largo puede tardar minutos.",
            )),
        ],
        actions: actions.iter().map(|a| (*a).to_owned()).collect(),
        ..Default::default()
    })
}

/// What was done with a file: the new one, or why there is none.
enum Done {
    Saved(PathBuf),
    Nothing(String),
}

/// Does the same to every file. One that fails does not stop the others.
fn each(
    paths: &[PathBuf],
    lang: &str,
    work: impl Fn(&Path, &Job) -> Result<Done, String>,
) -> Result<Response, String> {
    ffmpeg::present(lang)?;
    let job = Job::new();
    let (mut saved, mut notes) = (Vec::new(), Vec::new());
    for path in paths {
        match work(path, &job) {
            Ok(Done::Saved(new)) => saved.push((path, new)),
            Ok(Done::Nothing(why)) | Err(why) => notes.push(format!("{}: {why}", name(path))),
        }
    }
    let message = match saved.as_slice() {
        [] => return Err(notes.join("\n")),
        [(old, new)] => {
            let size = |p: &Path| human_size(std::fs::metadata(p).map_or(0, |m| m.len()));
            format!(
                "{} {} ({} → {})",
                tr(lang, "Saved", "Guardado"),
                name(new),
                size(old),
                size(new)
            )
        }
        many => format!(
            "{} {}",
            tr(lang, "Saved", "Guardados"),
            trn(
                lang,
                many.len(),
                ("new file", "new files"),
                ("archivo nuevo", "archivos nuevos")
            )
        ),
    };
    let blocks = notes.into_iter().map(PreviewBlock::note).collect();
    Ok(Response {
        message: Some(message),
        refresh: true,
        blocks,
        ..Default::default()
    })
}

fn smaller(path: &Path, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    need_picture(&info, lang)?;
    // The longest side, whichever it is: phones record standing up.
    let fit = "scale=w='if(gt(iw,ih),trunc(min(1280,iw)/2)*2,-2)':h='if(gt(iw,ih),-2,trunc(min(1280,ih)/2)*2)'";
    let mut args = ffmpeg::h264(&info, 28);
    args.extend(["-vf", fit, "-c:a", "aac", "-b:a", "128k"].map(Into::into));
    let new = job.write(path, tr(lang, "small", "reducido"), "mp4", &[], &args, lang)?;
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    if size(&new) as f64 > size(path) as f64 * 0.95 {
        // Made a moment ago by this same call.
        let _ = std::fs::remove_file(&new);
        let why = tr(
            lang,
            "it is already small, there is nothing to gain",
            "ya es pequeño, no hay nada que ganar",
        );
        return Ok(Done::Nothing(why.into()));
    }
    Ok(Done::Saved(new))
}

fn mp4(path: &Path, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    let video = need_picture(&info, lang)?;
    let mut args = if video.plays_everywhere() {
        vec!["-c:v".into(), "copy".into()]
    } else {
        let mut a = ffmpeg::h264(&info, 20);
        a.extend(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"].map(Into::into));
        a
    };
    let sound = match info.audio.as_deref() {
        Some("aac") => ["-c:a", "copy"].as_slice(),
        _ => &["-c:a", "aac", "-b:a", "192k"],
    };
    args.extend(sound.iter().map(|a| (*a).to_owned()));
    job.write(path, "", "mp4", &[], &args, lang)
        .map(Done::Saved)
}

fn cut(path: &Path, from: f64, to: f64, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    let before = window(&info, from, to, lang)?;
    let what = tr(lang, "cut", "corte");
    let new = if info.video.is_some() {
        // Made again, to begin exactly where it is asked.
        let mut args = ffmpeg::h264(&info, 18);
        args.extend(
            [
                "-vf",
                "scale=trunc(iw/2)*2:trunc(ih/2)*2",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
            ]
            .map(Into::into),
        );
        job.write(path, what, "mp4", &before, &args, lang)?
    } else {
        let ext = extension(path);
        job.write(
            path,
            what,
            &ext,
            &before,
            &["-vn".into(), "-c".into(), "copy".into()],
            lang,
        )?
    };
    Ok(Done::Saved(new))
}

fn sound(path: &Path, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    if info.audio.is_none() {
        return Err(tr(lang, "it has no sound", "no tiene sonido").into());
    }
    if info.audio.as_deref() == Some("mp3") && info.video.is_none() {
        return Ok(Done::Nothing(
            tr(lang, "it is an MP3 already", "ya es un MP3").into(),
        ));
    }
    let args = ["-vn", "-c:a", "libmp3lame", "-q:a", "2"].map(Into::into);
    job.write(path, "", "mp3", &[], &args, lang)
        .map(Done::Saved)
}

fn mute(path: &Path, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    need_picture(&info, lang)?;
    if info.audio.is_none() {
        return Ok(Done::Nothing(
            tr(lang, "it has no sound", "no tiene sonido").into(),
        ));
    }
    let args = ["-an", "-c", "copy"].map(Into::into);
    let what = tr(lang, "no sound", "sin sonido");
    job.write(path, what, &extension(path), &[], &args, lang)
        .map(Done::Saved)
}

fn gif(path: &Path, from: f64, to: f64, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    need_picture(&info, lang)?;
    let before = window(&info, from, to, lang)?;
    if to.min(info.seconds.unwrap_or(to)) - from > MAX_GIF_SECS {
        return Err(tr(
            lang,
            "a GIF can last 20 seconds at most: longer ones are larger than the video",
            "un GIF puede durar 20 segundos como mucho: más largo ocupa más que el vídeo",
        )
        .into());
    }
    let filter = "fps=12,scale='min(480,iw)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4";
    let args = ["-an", "-vf", filter, "-loop", "0"].map(Into::into);
    job.write(path, "", "gif", &before, &args, lang)
        .map(Done::Saved)
}

fn picture(path: &Path, at: f64, job: &Job, lang: &str) -> Result<Done, String> {
    let info = ffmpeg::info(path, lang)?;
    need_picture(&info, lang)?;
    let before = window(&info, at, f64::INFINITY, lang)?;
    let args = ["-an", "-frames:v", "1", "-update", "1"].map(Into::into);
    let what = times::show(Some(at)).replace(':', ".");
    job.write(path, &what, "png", &before, &args, lang)
        .map(Done::Saved)
}

/// The part of the video to read, once checked that there is one.
fn window(info: &Info, from: f64, to: f64, lang: &str) -> Result<Vec<String>, String> {
    if let Some(all) = info.seconds.filter(|all| from >= *all) {
        return Err(format!(
            "{} {}",
            tr(lang, "it only lasts", "solo dura"),
            times::show(Some(all))
        ));
    }
    let mut args = vec!["-ss".into(), format!("{from:.3}")];
    if to.is_finite() {
        args.extend(["-t".into(), format!("{:.3}", to - from)]);
    }
    Ok(args)
}

fn need_picture<'a>(info: &'a Info, lang: &str) -> Result<&'a ffmpeg::Video, String> {
    info.video.as_ref().ok_or_else(|| {
        tr(
            lang,
            "it is a sound, not a video",
            "es un sonido, no un vídeo",
        )
        .into()
    })
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

#[cfg(test)]
mod tests;
