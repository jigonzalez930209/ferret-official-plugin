//! The shape of a sound, read without other programs.
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatOptions, TrackType, probe::Hint};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Of the pictures.
pub const COLUMNS: usize = 1320;
/// Rows of the picture of the tones, from low to high.
pub const TONES: usize = 220;
/// The lowest tone drawn.
pub const LOWEST: f32 = 40.0;
/// What is read of a long one: the rest would make the user wait.
const LONGEST: f64 = 20.0 * 60.0;
const WINDOW: usize = 2048;
/// The quietest tone drawn, in decibels.
const QUIET: f32 = -90.0;

pub struct Shape {
    /// The lowest and the highest of each column, from -1 to 1.
    pub waves: Vec<(f32, f32)>,
    /// How loud each tone is in each column, from 0 to 1: `TONES` for each one.
    pub tones: Vec<f32>,
    /// Seconds that were read.
    pub seconds: f64,
    pub rate: u32,
    /// The rest was not read.
    pub cut: bool,
}

struct Draw {
    /// Samples of each column.
    each: usize,
    now: Vec<f32>,
    /// The last ones: a column of a short sound alone is too short to tell its tones.
    past: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Which parts of the spectrum are in each row.
    rows: Vec<(usize, usize)>,
    waves: Vec<(f32, f32)>,
    tones: Vec<f32>,
}

impl Draw {
    fn new(each: usize, rate: u32) -> Self {
        let top = rate as f32 / 2.0;
        let at = |row: usize| {
            let hertz = LOWEST * (top / LOWEST).powf(row as f32 / TONES as f32);
            (hertz / top * (WINDOW / 2) as f32) as usize
        };
        Self {
            each,
            now: Vec::with_capacity(each),
            past: vec![0.0; WINDOW],
            fft: FftPlanner::new().plan_fft_forward(WINDOW),
            window: (0..WINDOW)
                .map(|i| {
                    let turn = i as f32 / WINDOW as f32 * std::f32::consts::TAU;
                    0.5 - 0.5 * turn.cos()
                })
                .collect(),
            rows: (0..TONES)
                .map(|r| (at(r), at(r + 1).max(at(r) + 1).min(WINDOW / 2)))
                .collect(),
            waves: Vec::new(),
            tones: Vec::new(),
        }
    }

    fn add(&mut self, mut samples: &[f32]) {
        while !samples.is_empty() {
            let (first, rest) = samples.split_at(samples.len().min(self.each - self.now.len()));
            self.now.extend_from_slice(first);
            samples = rest;
            if self.now.len() == self.each {
                self.column();
            }
        }
    }

    fn column(&mut self) {
        let ends = self
            .now
            .iter()
            .fold((0.0_f32, 0.0_f32), |(a, b), v| (a.min(*v), b.max(*v)));
        self.waves.push(ends);
        let new = self.now.len().min(WINDOW);
        self.past.drain(..new);
        self.past.extend(&self.now[self.now.len() - new..]);
        let mut parts: Vec<Complex<f32>> = self
            .past
            .iter()
            .zip(&self.window)
            .map(|(v, w)| Complex::new(v * w, 0.0))
            .collect();
        self.fft.process(&mut parts);
        for &(from, to) in &self.rows {
            let loud = parts[from.min(to - 1)..to]
                .iter()
                .fold(0.0_f32, |a, c| a.max(c.norm()));
            // A whole tone gives a quarter of the window.
            let decibels = 20.0 * (loud / (WINDOW as f32 / 4.0)).max(1e-9).log10();
            self.tones.push((1.0 - decibels / QUIET).clamp(0.0, 1.0));
        }
        self.now.clear();
    }
}

/// `length` is what the file says of itself, in seconds.
pub fn shape(path: &Path, length: f64) -> Result<Shape, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(&ext.to_lowercase());
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("There is no sound")?;
    let id = track.id;
    let how = track
        .codec_params
        .as_ref()
        .and_then(|c| c.audio())
        .ok_or("There is no sound")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(how, &AudioDecoderOptions::default())
        .map_err(|e| e.to_string())?;
    let mut draw: Option<(Draw, u32)> = None;
    let (mut mixed, mut one) = (Vec::<f32>::new(), Vec::<f32>::new());
    let (mut read, mut cut) = (0_u64, false);
    // One that is damaged at its end still has what comes before.
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        let sound = match decoder.decode(&packet) {
            Ok(sound) => sound,
            Err(Error::DecodeError(_) | Error::IoError(_)) => continue,
            Err(_) => break,
        };
        let (rate, channels) = (sound.spec().rate(), sound.num_planes());
        if rate == 0 || channels == 0 {
            continue;
        }
        let (draw, first) = draw.get_or_insert_with(|| {
            let all = length.clamp(0.1, LONGEST) * f64::from(rate);
            (
                Draw::new((all / COLUMNS as f64).ceil() as usize, rate),
                rate,
            )
        });
        if *first != rate {
            break;
        }
        sound.copy_to_vec_interleaved(&mut mixed);
        one.clear();
        one.extend(mixed.chunks_exact(channels).map(|c| {
            let sum: f32 = c.iter().filter(|v| v.is_finite()).sum();
            sum / channels as f32
        }));
        read += one.len() as u64;
        draw.add(&one);
        if read as f64 > LONGEST * f64::from(rate) {
            cut = true;
            break;
        }
    }
    let (mut draw, rate) = draw.ok_or("It has no sound that can be read")?;
    if !draw.now.is_empty() {
        draw.column();
    }
    // One that is longer than it says.
    cut |= draw.waves.len() > COLUMNS + 2;
    draw.waves.truncate(COLUMNS);
    draw.tones.truncate(COLUMNS * TONES);
    let shown = (draw.each * draw.waves.len()) as f64;
    Ok(Shape {
        seconds: shown.min(read as f64) / f64::from(rate),
        waves: draw.waves,
        tones: draw.tones,
        rate,
        cut,
    })
}
