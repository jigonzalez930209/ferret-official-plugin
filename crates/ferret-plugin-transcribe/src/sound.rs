//! The sound of any file, as whisper wants it, in parts that fit in the memory. FFmpeg
//! reads it.
use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use ferret_plugin_sdk::tr;

pub const RATE: u32 = 16_000;
/// The length of a part, in samples, and how much of its end is searched for a silence.
const PART: usize = RATE as usize * 600;
const SEARCH: usize = RATE as usize * 30;
/// The length of a silence.
const HUSH: usize = RATE as usize / 2;

fn tool(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(["-hide_banner", "-v", "error"])
        .stdin(Stdio::null());
    cmd
}

/// Only a file: a list of addresses with the name of a video must not take it elsewhere.
fn source(path: &Path) -> std::ffi::OsString {
    let mut url = std::ffi::OsString::from("file:");
    url.push(path);
    url
}

pub fn present(lang: &str) -> Result<(), String> {
    let found = tool("ffmpeg").arg("-version").output();
    if found.is_ok_and(|o| o.status.success()) {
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

pub struct Sound {
    child: Child,
    out: ChildStdout,
    /// Its length, when it says it.
    pub seconds: Option<f64>,
    /// Read after the last cut.
    rest: Vec<f32>,
    /// Samples given already.
    given: usize,
    ended: bool,
    lang: String,
}

impl Sound {
    pub fn open(path: &Path, lang: &str) -> Result<Self, String> {
        let length = tool("ffprobe")
            .args(["-protocol_whitelist", "file", "-of", "csv=p=0"])
            .args(["-show_entries", "format=duration", "-i"])
            .arg(source(path))
            .output();
        let seconds = length
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok());
        let mut child = tool("ffmpeg")
            .args(["-nostdin", "-protocol_whitelist", "file", "-i"])
            .arg(source(path))
            .args(["-map", "0:a:0", "-ac", "1", "-ar", "16000", "-f", "s16le"])
            .args(["-protocol_whitelist", "pipe", "pipe:1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let out = child.stdout.take().ok_or("FFmpeg has no output")?;
        Ok(Self {
            child,
            out,
            seconds,
            rest: Vec::new(),
            given: 0,
            ended: false,
            lang: lang.into(),
        })
    }

    /// The next part, with the second where it begins.
    pub fn next_part(&mut self) -> Result<Option<(f64, Vec<f32>)>, String> {
        let mut samples = std::mem::take(&mut self.rest);
        if !self.ended {
            let wanted = PART.saturating_sub(samples.len()) * 2;
            let mut bytes = Vec::with_capacity(wanted);
            let read = (&mut self.out).take(wanted as u64).read_to_end(&mut bytes);
            let read = read.map_err(|e| e.to_string())?;
            samples.extend(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0),
            );
            if read < wanted {
                self.ended = true;
                let status = self.child.wait().map_err(|e| e.to_string())?;
                // One that is damaged at its end still has what comes before.
                if samples.is_empty() && self.given == 0 && !status.success() {
                    let why = tr(
                        &self.lang,
                        "it has no sound that can be read",
                        "no tiene sonido que se pueda leer",
                    );
                    return Err(why.into());
                }
            }
        }
        if samples.is_empty() {
            return Ok(None);
        }
        if !self.ended {
            self.rest = samples.split_off(quiet(&samples));
        }
        let start = self.given as f64 / f64::from(RATE);
        self.given += samples.len();
        // Less than a second is not listened to.
        samples.resize(samples.len().max(RATE as usize * 11 / 10), 0.0);
        Ok(Some((start, samples)))
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The middle of the quietest moment near the end: a cut there breaks no word.
fn quiet(samples: &[f32]) -> usize {
    let from = samples.len().saturating_sub(SEARCH);
    let loud = |w: &[f32]| w.iter().map(|s| s * s).sum::<f32>();
    let windows = samples[from..].windows(HUSH).step_by(HUSH / 4).enumerate();
    let best = windows
        .map(|(i, w)| (i, loud(w)))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    best.map_or(samples.len(), |(i, _)| from + i * (HUSH / 4) + HUSH / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_cut_where_nobody_speaks() {
        let mut samples = vec![0.5; RATE as usize * 40];
        let hush = RATE as usize * 25;
        samples[hush..hush + RATE as usize].fill(0.0);
        let at = quiet(&samples);
        assert!((hush..hush + RATE as usize).contains(&at), "{at}");
    }

    #[test]
    fn a_long_one_comes_in_parts_without_losing_any() {
        if present("en").is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.flac");
        let made = tool("ffmpeg")
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=300:duration=1300:sample_rate=16000",
            ])
            .arg(&path)
            .status();
        assert!(made.unwrap().success());
        let mut sound = Sound::open(&path, "en").unwrap();
        assert!((sound.seconds.unwrap() - 1300.0).abs() < 0.1);
        let (mut end, mut parts) = (0.0, 0);
        while let Some((start, samples)) = sound.next_part().unwrap() {
            assert!((start - end).abs() < 1e-6);
            end = start + samples.len() as f64 / f64::from(RATE);
            parts += 1;
        }
        assert_eq!((parts, end.round() as u32), (3, 1300));

        std::fs::write(dir.path().join("no.mp3"), "nothing").unwrap();
        let mut bad = Sound::open(&dir.path().join("no.mp3"), "es").unwrap();
        assert!(bad.next_part().unwrap_err().contains("sonido"));
    }
}
