//! FFmpeg, as another program.
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ferret_plugin_sdk::{Host, free_name, tr};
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
    side_data_list: Vec<Side>,
}

/// Phones record lying down, and write how to turn it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Side {
    rotation: f64,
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
            let turned = s
                .side_data_list
                .iter()
                .any(|d| (d.rotation / 90.0).round() as i64 % 2 != 0);
            let (width, height) = if turned {
                (s.height, s.width)
            } else {
                (s.width, s.height)
            };
            info.video = Some(Video {
                codec: s.codec_name,
                width,
                height,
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

/// How loud it is, as FFmpeg tells it, to take all of it to the same place at once.
#[derive(Deserialize)]
struct Loud {
    input_i: String,
    input_tp: String,
    input_lra: String,
    input_thresh: String,
    target_offset: String,
}

/// The volume of the platforms of video and podcasts, by the norm EBU R128.
const LOUD: &str = "loudnorm=I=-16:TP=-1.5:LRA=11";

/// One file to read, with what goes before its name.
pub struct Source {
    pub before: Vec<String>,
    pub path: PathBuf,
}

impl From<&Path> for Source {
    fn from(path: &Path) -> Self {
        Self {
            before: Vec::new(),
            path: path.to_owned(),
        }
    }
}

/// The time shared by all the files of one call.
pub struct Job<'a> {
    end: Instant,
    host: &'a Host,
    /// The file it is at, and how many there are.
    pub at: (usize, usize),
}

impl<'a> Job<'a> {
    pub fn new(host: &'a Host) -> Self {
        Self {
            end: Instant::now() + MOST,
            host,
            at: (0, 1),
        }
    }

    /// Writes `name (what).ext` next to the original, without its subtitles.
    pub fn write(
        &self,
        path: &Path,
        what: &str,
        ext: &str,
        before: &[String],
        args: &[String],
        seconds: Option<f64>,
    ) -> Result<PathBuf, String> {
        let source = Source {
            before: before.to_vec(),
            path: path.to_owned(),
        };
        let mut all = vec!["-sn".into(), "-dn".into()];
        all.extend_from_slice(args);
        self.make(&[source], (what, ext), &all, seconds, None)
    }

    /// The same, of several files, the first of which gives its name. It works in `folder`.
    pub fn make(
        &self,
        sources: &[Source],
        (what, ext): (&str, &str),
        args: &[String],
        seconds: Option<f64>,
        folder: Option<&Path>,
    ) -> Result<PathBuf, String> {
        let lang = self.host.language.as_str();
        let path = &sources.first().ok_or("There is no file")?.path;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let what = if what.is_empty() {
            String::new()
        } else {
            format!(" ({what})")
        };
        let beside = path.parent().unwrap_or(Path::new("."));
        let last = free_name(&beside.join(format!("{stem}{what}.{ext}")));
        // With another name until it is whole.
        let part = free_name(&beside.join(format!("{stem}{what}.part.{ext}")));
        let mut cmd = tool("ffmpeg");
        cmd.args(["-nostdin", "-n", "-nostats", "-progress", "pipe:1"]);
        for s in sources {
            cmd.args(["-protocol_whitelist", "file"])
                .args(&s.before)
                .arg("-i")
                .arg(source(&s.path));
        }
        cmd.args(["-threads", "8"]).args(args);
        if matches!(ext, "mp4" | "m4v" | "mov") {
            // It begins to play before it is all there.
            cmd.args(["-movflags", "+faststart"]);
        }
        if let Some(folder) = folder {
            cmd.current_dir(folder);
        }
        let done = self.wait(cmd.arg(source(&part)), &stem, seconds);
        let done = done.and_then(|_| {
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

    /// The filter that leaves the sound of a file as loud as those of the platforms.
    pub fn loudness(&self, path: &Path, seconds: Option<f64>) -> Result<String, String> {
        let lang = self.host.language.as_str();
        let mut cmd = tool("ffmpeg");
        // It is said among the messages, which are the errors only otherwise.
        cmd.args(["-v", "info", "-nostdin", "-nostats", "-progress", "pipe:1"])
            .args(["-protocol_whitelist", "file", "-i"])
            .arg(source(path))
            .args(["-map", "0:a:0", "-af"])
            .arg(format!("{LOUD}:print_format=json"))
            .args(["-f", "null", "-"]);
        let said = self.wait(&mut cmd, &file_name(path), seconds)?;
        let silent = || tr(lang, "it has no sound that is heard", "no se oye nada").to_owned();
        let start = said.rfind('{').ok_or_else(silent)?;
        let end = said[start..].find('}').ok_or_else(silent)?;
        let loud: Loud = serde_json::from_str(&said[start..=start + end]).map_err(|_| silent())?;
        let known = [
            &loud.input_i,
            &loud.input_tp,
            &loud.input_lra,
            &loud.input_thresh,
            &loud.target_offset,
        ];
        if !known
            .iter()
            .all(|n| n.parse().is_ok_and(|n: f64| n.is_finite()))
        {
            return Err(silent());
        }
        Ok(format!(
            "{LOUD}:measured_I={}:measured_TP={}:measured_LRA={}:measured_thresh={}:offset={}:linear=true",
            loud.input_i, loud.input_tp, loud.input_lra, loud.input_thresh, loud.target_offset
        ))
    }

    /// Runs it to its end, telling how far it is. Gives what it said.
    fn wait(&self, cmd: &mut Command, name: &str, seconds: Option<f64>) -> Result<String, String> {
        let lang = self.host.language.as_str();
        let mut child = cmd
            .stdout(Stdio::piped())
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
        let done = Arc::new(AtomicU64::new(0));
        if let Some(out) = child.stdout.take() {
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let time = line.strip_prefix("out_time_us=");
                    if let Some(time) = time.and_then(|t| t.parse().ok()) {
                        done.store(time, Ordering::Relaxed);
                    }
                }
            });
        }
        let mut told = Instant::now();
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
            if told.elapsed() > Duration::from_millis(500) {
                told = Instant::now();
                let done = done.load(Ordering::Relaxed) as f64 / 1e6;
                let part = seconds.filter(|s| *s > 0.0).map(|s| (done / s).min(1.0));
                let (at, all) = self.at;
                let whole = part.map(|p| ((at as f64 + p) / all as f64) as f32);
                self.host.progress(whole, name);
            }
            std::thread::sleep(Duration::from_millis(40));
        };
        let said = errors.and_then(|t| t.join().ok()).unwrap_or_default();
        if status.success() {
            return Ok(said);
        }
        // The last line is the reason; those before, its way there.
        let why = said
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("FFmpeg");
        Err(why.trim().chars().take(300).collect())
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
