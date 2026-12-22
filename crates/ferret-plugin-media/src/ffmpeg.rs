//! FFmpeg, as another program.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ferret_plugin_sdk::{free_name, tr};
use serde::Deserialize;

/// Ferret stops an action after ten minutes. Stopping a little before leaves time to
/// take away the half-made file and to say why.
const MOST: Duration = Duration::from_secs(585);

pub struct Video {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pixels: String,
}

impl Video {
    /// H.264 with the usual colours is what every phone, television and browser plays.
    pub fn plays_everywhere(&self) -> bool {
        self.codec == "h264" && matches!(self.pixels.as_str(), "yuv420p" | "yuvj420p")
    }
}

pub struct Info {
    pub seconds: Option<f64>,
    pub video: Option<Video>,
    pub audio: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Probe {
    streams: Vec<Stream>,
    format: Format,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Format {
    duration: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Stream {
    codec_type: String,
    codec_name: String,
    width: u32,
    height: u32,
    pix_fmt: String,
    disposition: Disposition,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Disposition {
    attached_pic: u8,
}

/// A program of FFmpeg that only opens files: a list of addresses with the name of a
/// video must not take it anywhere else.
fn tool(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(["-hide_banner", "-v", "error"])
        .stdin(Stdio::null());
    cmd
}

fn source(path: &Path) -> std::ffi::OsString {
    let mut url = std::ffi::OsString::from("file:");
    url.push(path);
    url
}

pub fn present(lang: &str) -> Result<(), String> {
    let found = |p| {
        tool(p)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if found("ffmpeg") && found("ffprobe") {
        return Ok(());
    }
    let how = if cfg!(windows) {
        "winget install Gyan.FFmpeg"
    } else {
        "sudo apt install ffmpeg"
    };
    Err(format!(
        "{} {how}",
        tr(
            lang,
            "FFmpeg is needed, a free program, and it is not installed. To install it, for example:",
            "Hace falta FFmpeg, un programa gratuito, y no está instalado. Para instalarlo, por ejemplo:",
        )
    ))
}

pub fn info(path: &Path, lang: &str) -> Result<Info, String> {
    let bad = || tr(lang, "it cannot be read", "no se puede leer").to_owned();
    let out = tool("ffprobe")
        .args([
            "-protocol_whitelist",
            "file",
            "-of",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(source(path))
        .output()
        .map_err(|e| e.to_string())?;
    let probe: Probe = serde_json::from_slice(&out.stdout).map_err(|_| bad())?;
    let mut info = Info {
        seconds: probe.format.duration.and_then(|d| d.parse().ok()),
        video: None,
        audio: None,
    };
    for s in probe.streams {
        // The cover of a song is not a video.
        if s.codec_type == "video" && info.video.is_none() && s.disposition.attached_pic == 0 {
            info.video = Some(Video {
                codec: s.codec_name,
                width: s.width,
                height: s.height,
                pixels: s.pix_fmt,
            });
        } else if s.codec_type == "audio" && info.audio.is_none() {
            info.audio = Some(s.codec_name);
        }
    }
    if info.video.is_none() && info.audio.is_none() {
        return Err(bad());
    }
    Ok(info)
}

/// The arguments for a video in H.264: some systems have FFmpeg without its best encoder.
/// A lower `quality` number is better.
pub fn h264(info: &Info, quality: u8) -> Vec<String> {
    let list = tool("ffmpeg").arg("-encoders").output();
    let list = list.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let has = |name: &str| {
        list.as_ref()
            .is_ok_and(|l| l.split_whitespace().any(|w| w == name))
    };
    let mut args: Vec<String> = ["-pix_fmt", "yuv420p", "-c:v"].map(Into::into).to_vec();
    if has("libx264") || !(has("libopenh264") || has("h264_mf")) {
        args.extend(["libx264", "-preset", "veryfast", "-crf"].map(Into::into));
        args.push(quality.to_string());
    } else {
        // These go by size, not by quality.
        let area = info
            .video
            .as_ref()
            .map_or(0.0, |v| f64::from(v.width) * f64::from(v.height));
        let bits = area.max(100_000.0) * if quality > 24 { 1.5 } else { 4.0 };
        let encoder = if has("libopenh264") {
            "libopenh264"
        } else {
            "h264_mf"
        };
        args.extend([encoder.into(), "-b:v".into(), format!("{bits:.0}")]);
    }
    args
}

/// The time shared by all the files of one call.
pub struct Job {
    end: Instant,
}

impl Job {
    pub fn new() -> Self {
        Self {
            end: Instant::now() + MOST,
        }
    }

    /// Writes `name (what).ext` next to the original.
    pub fn write(
        &self,
        path: &Path,
        what: &str,
        ext: &str,
        before: &[String],
        args: &[String],
        lang: &str,
    ) -> Result<PathBuf, String> {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let what = if what.is_empty() {
            String::new()
        } else {
            format!(" ({what})")
        };
        let folder = path.parent().unwrap_or(Path::new("."));
        let last = free_name(&folder.join(format!("{stem}{what}.{ext}")));
        // With another name until it is whole.
        let part = free_name(&folder.join(format!("{stem}{what}.part.{ext}")));
        let mut cmd = tool("ffmpeg");
        cmd.args(["-nostdin", "-n", "-protocol_whitelist", "file"])
            .args(before)
            .arg("-i")
            .arg(source(path))
            .args(["-threads", "8", "-sn", "-dn"])
            .args(args);
        if ext == "mp4" {
            // It begins to play before it is all there.
            cmd.args(["-movflags", "+faststart"]);
        }
        let done = self.wait(cmd.arg(source(&part)), lang);
        let done = done.and_then(|()| {
            let empty = std::fs::metadata(&part).map_or(true, |m| m.len() == 0);
            if empty {
                return Err(tr(lang, "there is nothing there", "ahí no hay nada").into());
            }
            std::fs::rename(&part, &last).map_err(|e| e.to_string())
        });
        if let Err(e) = done {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        Ok(last)
    }

    fn wait(&self, cmd: &mut Command, lang: &str) -> Result<(), String> {
        let mut child = cmd
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        // Read apart: a full pipe would stop it.
        let errors = child.stderr.take().map(|mut e| {
            std::thread::spawn(move || {
                let mut all = Vec::new();
                let _ = std::io::Read::read_to_end(&mut e, &mut all);
                String::from_utf8_lossy(&all).into_owned()
            })
        });
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if Instant::now() > self.end {
                let _ = child.kill();
                let _ = child.wait();
                return Err(tr(
                    lang,
                    "it takes more than ten minutes. Cut it in parts first",
                    "tarda más de diez minutos. Córtalo antes en partes",
                )
                .into());
            }
            std::thread::sleep(Duration::from_millis(40));
        };
        if status.success() {
            return Ok(());
        }
        let said = errors.and_then(|t| t.join().ok()).unwrap_or_default();
        // The last line is the reason; those before, its way there.
        let why = said
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("FFmpeg");
        Err(why.trim().chars().take(300).collect())
    }
}
