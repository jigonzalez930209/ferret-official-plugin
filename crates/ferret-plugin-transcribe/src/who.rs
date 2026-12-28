//! Who says each thing. Short pieces of the sound become numbers that are alike for the
//! same voice, and the pieces that are alike are of the same person.
use std::path::Path;
use std::sync::Arc;

use rten::{Model, ValueOrView};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

use crate::lines::Line;
use crate::sound::RATE;

/// A piece has to be this long to know a voice.
const PIECE: usize = RATE as usize * 3 / 2;
const STEP: usize = PIECE / 2;
/// Two groups of pieces less alike than this are of two people. Measured with 16
/// recordings of VoxConverse: right 98 % of the time in the 8 it was chosen with, and 92 %
/// in the other 8.
const ALIKE: f32 = 0.25;
/// Someone who speaks less than this is not told apart: it would be a cough.
const LEAST: usize = 5;
/// Comparing each one with all the others takes memory: enough for four hours.
const MOST: usize = 5000;

const FRAME: usize = 400;
const SHIFT: usize = 160;
const FFT: usize = 512;
const MELS: usize = 80;

pub struct Ears {
    model: Model,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    mels: Vec<(usize, Vec<f32>)>,
    pieces: Vec<Piece>,
}

struct Piece {
    /// The second in its middle.
    at: f64,
    voice: Vec<f32>,
}

impl Ears {
    pub fn open(model: &Path) -> Result<Self, String> {
        let model =
            Model::load_file(model).map_err(|e| format!("The model cannot be opened: {e}"))?;
        let angle = std::f32::consts::TAU / (FRAME - 1) as f32;
        Ok(Self {
            model,
            fft: FftPlanner::new().plan_fft_forward(FFT),
            window: (0..FRAME)
                .map(|i| 0.54 - 0.46 * (angle * i as f32).cos())
                .collect(),
            mels: mels(),
            pieces: Vec::new(),
        })
    }

    pub fn forget(&mut self) {
        self.pieces.clear();
    }

    /// Listens to where `lines` are said, in `samples`, which begin at `start` seconds.
    pub fn listen(
        &mut self,
        samples: &[f32],
        start: f64,
        lines: &[Line],
        tell: &dyn Fn(),
    ) -> Result<(), String> {
        let rate = f64::from(RATE);
        let mut next = 0;
        for line in lines {
            tell();
            let at = |s: f64| (((s - start) * rate).max(0.0) as usize).min(samples.len());
            let (from, to) = (at(line.from), at(line.to));
            let mut from = from.max(next);
            // A short answer takes a little of what is around it.
            while from + PIECE / 3 < to {
                let end = (from + PIECE).min(samples.len());
                if let Some(voice) = self.voice(&samples[from..end])? {
                    let middle = (from + end.min(to)) as f64 / 2.0;
                    self.pieces.push(Piece {
                        at: start + middle / rate,
                        voice,
                    });
                }
                from += STEP;
                next = from;
            }
        }
        Ok(())
    }

    /// The person of each line, from 0, in the order in which they speak.
    pub fn people(&self, lines: &[Line]) -> Vec<usize> {
        let groups = groups(&self.pieces, ALIKE, LEAST);
        let mut order: Vec<usize> = Vec::new();
        let mut out = Vec::new();
        for line in lines {
            let mut votes = std::collections::BTreeMap::new();
            for (piece, group) in self.pieces.iter().zip(&groups) {
                if (line.from..=line.to).contains(&piece.at) {
                    *votes.entry(*group).or_insert(0) += 1;
                }
            }
            let best = votes.into_iter().max_by_key(|v| v.1).map(|v| v.0);
            let Some(group) = best else {
                // Too short to know: it goes with what comes before.
                out.push(out.last().copied().unwrap_or(0));
                continue;
            };
            let known = order.iter().position(|o| *o == group);
            out.push(known.unwrap_or_else(|| {
                order.push(group);
                order.len() - 1
            }));
        }
        out
    }

    /// Nothing when there is only silence.
    fn voice(&self, samples: &[f32]) -> Result<Option<Vec<f32>>, String> {
        let loud = samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32;
        if samples.len() < FRAME + SHIFT * 20 || loud < 1e-7 {
            return Ok(None);
        }
        let bad = |e: String| format!("voices: {e}");
        let sound = self.features(samples);
        let input = NdTensor::from_data([1, sound.len() / MELS, MELS], sound);
        let id = *self.model.input_ids().first().ok_or("voices: input")?;
        let out = *self.model.output_ids().first().ok_or("voices: output")?;
        let view = ValueOrView::from(input.view());
        let [said] = self
            .model
            .run_n(vec![(id, view)], [out], None)
            .map_err(|e| bad(e.to_string()))?;
        let said: Tensor<f32> = said.try_into().map_err(|_| bad("output".into()))?;
        let mut voice = said.to_vec();
        unit(&mut voice);
        Ok(Some(voice))
    }

    /// How strong each tone is every hundredth of a second, as the model was taught.
    fn features(&self, samples: &[f32]) -> Vec<f32> {
        let mut out = Vec::new();
        let mut frame = vec![Complex::default(); FFT];
        for part in samples.windows(FRAME).step_by(SHIFT) {
            let mean = part.iter().sum::<f32>() / FRAME as f32;
            frame.fill(Complex::default());
            for i in 0..FRAME {
                let now = part[i] - mean;
                let before = part[i.saturating_sub(1)] - mean;
                frame[i].re = (now - 0.97 * before) * 32768.0 * self.window[i];
            }
            self.fft.process(&mut frame);
            for (from, weights) in &self.mels {
                let bins = frame[*from..].iter().zip(weights);
                let sum: f32 = bins.map(|(c, w)| c.norm_sqr() * w).sum();
                out.push(sum.max(f32::EPSILON).ln());
            }
        }
        let count = (out.len() / MELS) as f32;
        for m in 0..MELS {
            let mean = out.iter().skip(m).step_by(MELS).sum::<f32>() / count;
            out.iter_mut()
                .skip(m)
                .step_by(MELS)
                .for_each(|v| *v -= mean);
        }
        out
    }
}

/// The first tone of each band and how much each one counts.
fn mels() -> Vec<(usize, Vec<f32>)> {
    let mel = |hz: f32| 1127.0 * (1.0 + hz / 700.0).ln();
    let (low, high) = (mel(20.0), mel(RATE as f32 / 2.0));
    let wide = (high - low) / (MELS + 1) as f32;
    let tone = |bin: usize| mel(bin as f32 * RATE as f32 / FFT as f32);
    let band = |m: usize| {
        let left = low + m as f32 * wide;
        let weight = |bin| {
            let far = (tone(bin) - left) / wide;
            far.min(2.0 - far).max(0.0)
        };
        let all: Vec<f32> = (0..FFT / 2).map(weight).collect();
        let from = all.iter().position(|w| *w > 0.0).unwrap_or(0);
        let own = all[from..].iter().copied().take_while(|w| *w > 0.0);
        (from, own.collect())
    };
    (0..MELS).map(band).collect()
}

fn unit(v: &mut [f32]) {
    let long = v
        .iter()
        .map(|x| x * x)
        .sum::<f32>()
        .sqrt()
        .max(f32::EPSILON);
    v.iter_mut().for_each(|x| *x /= long);
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The group of each piece. The two most alike are joined again and again, by the mean of
/// how alike all of theirs are.
fn groups(pieces: &[Piece], enough: f32, least: usize) -> Vec<usize> {
    // Of a very long recording, some; the others go with the closest.
    let every = pieces.len().div_ceil(MOST).max(1);
    let some: Vec<&Piece> = pieces.iter().step_by(every).collect();
    let n = some.len();
    let mut alike: Vec<Vec<f32>> = some
        .iter()
        .map(|a| some.iter().map(|b| dot(&a.voice, &b.voice)).collect())
        .collect();
    let mut own: Vec<Vec<usize>> = (0..n).map(|i| vec![i]).collect();
    // The best partner of each, so as not to look at all of them each time.
    let look = |alike: &[Vec<f32>], own: &[Vec<usize>], i: usize| {
        let others = (0..n).filter(|j| *j != i && !own[*j].is_empty());
        others
            .map(|j| (j, alike[i][j]))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or((i, f32::MIN))
    };
    let mut best: Vec<(usize, f32)> = (0..n).map(|i| look(&alike, &own, i)).collect();
    loop {
        let left = (0..n).filter(|i| !own[*i].is_empty());
        let Some(a) = left.max_by(|a, b| best[*a].1.total_cmp(&best[*b].1)) else {
            break;
        };
        let (b, how) = best[a];
        if how < enough {
            break;
        }
        let (na, nb) = (own[a].len() as f32, own[b].len() as f32);
        let of_b = std::mem::take(&mut alike[b]);
        for (x, y) in alike[a].iter_mut().zip(&of_b) {
            *x = (*x * na + y * nb) / (na + nb);
        }
        let of_a = alike[a].clone();
        for (row, x) in alike
            .iter_mut()
            .zip(of_a)
            .filter(|(row, _)| !row.is_empty())
        {
            row[a] = x;
        }
        let gone = std::mem::take(&mut own[b]);
        own[a].extend(gone);
        for i in 0..n {
            if own[i].is_empty() {
                continue;
            }
            if i == a || best[i].0 == a || best[i].0 == b {
                best[i] = look(&alike, &own, i);
            } else if alike[i][a] > best[i].1 {
                best[i] = (a, alike[i][a]);
            }
        }
    }
    let centre = |own: &Vec<usize>| {
        let mut sum = vec![0.0; some[own[0]].voice.len()];
        for i in own {
            sum.iter_mut()
                .zip(&some[*i].voice)
                .for_each(|(s, v)| *s += v);
        }
        unit(&mut sum);
        sum
    };
    let most = own.iter().map(Vec::len).max().unwrap_or(0);
    let least = least.min(most);
    let centres: Vec<Vec<f32>> = own
        .iter()
        .filter(|o| !o.is_empty() && o.len() >= least)
        .map(centre)
        .collect();
    let closest = |p: &Piece| {
        let all = centres.iter().map(|c| dot(c, &p.voice)).enumerate();
        all.max_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |c| c.0)
    };
    pieces.iter().map(closest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(at: f64, voice: [f32; 3]) -> Piece {
        let mut voice = voice.to_vec();
        unit(&mut voice);
        Piece { at, voice }
    }

    #[test]
    fn pieces_that_are_alike_are_of_one_person() {
        let mut pieces = Vec::new();
        for i in 0..20 {
            let little = i as f32 / 100.0;
            pieces.push(piece(0.0, [1.0, little, 0.1]));
            pieces.push(piece(0.0, [0.1, 1.0, little]));
        }
        // A cough, closest to the second.
        pieces.push(piece(0.0, [0.0, 0.5, 1.0]));
        let found = groups(&pieces, 0.6, LEAST);
        assert!(found.chunks(2).take(20).all(|g| g == [found[0], found[1]]));
        assert_ne!(found[0], found[1]);
        assert_eq!(found[40], found[1]);
        assert!(groups(&[], ALIKE, LEAST).is_empty());
        // With very few, there is somebody all the same.
        assert_eq!(groups(&pieces[..1], ALIKE, LEAST), [0]);
    }

    #[test]
    fn tones_are_heard_where_they_are() {
        let all = mels();
        assert_eq!(all.len(), MELS);
        // 1000 Hz is the tone 32 of 256, and about band 28 of 80.
        let of = |bin: usize| {
            let weight = |(from, w): &(usize, Vec<f32>)| {
                let at = bin.checked_sub(*from);
                at.and_then(|i| w.get(i)).copied().unwrap_or(0.0)
            };
            let best = all.iter().map(weight).enumerate();
            best.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0
        };
        assert!((26..=29).contains(&of(32)), "{}", of(32));
        assert!(of(32) < of(64) && of(64) < of(200));
    }
}
