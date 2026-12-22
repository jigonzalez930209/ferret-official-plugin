//! Reads the text of a picture with two small models of PaddleOCR (PP-OCRv5): one finds
//! the lines and the other reads them. They are inside the program, so nothing leaves the
//! computer.
use image::{RgbImage, imageops};
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};

use crate::find::{self, Line, Read};

static FIND: &[u8] = include_bytes!("../models/det.onnx");
static READ: &[u8] = include_bytes!("../models/rec.onnx");
static CHARS: &str = include_str!("../models/chars.txt");

/// Longest side the lines are looked for in: enough for a page of small print.
const FIND_SIDE: f32 = 1600.0;
/// Height of a line for the model that reads.
const LINE_HEIGHT: usize = 48;
const MAX_LINE_WIDTH: usize = 3200;
/// Less sure than this is noise.
const SURE: f32 = 0.6;

pub struct Reader {
    find: Model,
    read: Model,
    chars: Vec<char>,
}

impl Reader {
    pub fn new() -> Result<Self, String> {
        let load = |data| Model::load_static_slice(data).map_err(|e| format!("Text model: {e}"));
        Ok(Self {
            find: load(FIND)?,
            read: load(READ)?,
            chars: CHARS.lines().filter_map(|l| l.chars().next()).collect(),
        })
    }

    /// The text of a picture, in the order it is read. One that is on its side or upside
    /// down is turned first.
    pub fn text(&self, img: &RgbImage) -> Result<String, String> {
        let lines = self.lines(img)?;
        let upright = lines.iter().filter(|l| l.angle.abs() < 0.8).count();
        if upright * 2 < lines.len() {
            let a = self.read(&imageops::rotate90(img), None)?;
            let b = self.read(&imageops::rotate270(img), None)?;
            return Ok(find::in_order(if a.1 >= b.1 { a.0 } else { b.0 }));
        }
        let count = lines.len();
        let mut best = self.read(img, Some(lines))?;
        if count >= 2 && best.0.len() * 2 < count {
            let turned = self.read(&imageops::rotate180(img), None)?;
            if turned.1 > best.1 {
                best = turned;
            }
        }
        Ok(find::in_order(best.0))
    }

    /// The lines that say something, and how much was read with certainty.
    fn read(&self, img: &RgbImage, lines: Option<Vec<Line>>) -> Result<(Vec<Read>, f32), String> {
        let lines = match lines {
            Some(lines) => lines,
            None => self.lines(img)?,
        };
        let (mut found, mut score) = (Vec::new(), 0.0);
        for line in lines {
            if let Some((text, sure)) = self.line(img, &line)? {
                score += sure;
                found.push(Read { line, text });
            }
        }
        Ok((found, score))
    }

    fn lines(&self, img: &RgbImage) -> Result<Vec<Line>, String> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        if w < 8.0 || h < 8.0 {
            return Ok(Vec::new());
        }
        let scale = (FIND_SIDE / w.max(h)).min(2.0);
        // The model works in steps of 32.
        let side = |s: f32| (((s * scale / 32.0).round() as u32).max(1)) * 32;
        let (nw, nh) = (side(w), side(h));
        let small = imageops::resize(img, nw, nh, imageops::FilterType::Triangle);
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const STD: [f32; 3] = [0.229, 0.224, 0.225];
        let input =
            NdTensor::<f32, 4>::from_fn([1, 3, nh as usize, nw as usize], |[_, c, y, x]| {
                // Blue first.
                let v = small.get_pixel(x as u32, y as u32).0[2 - c];
                (f32::from(v) / 255.0 - MEAN[c]) / STD[c]
            });
        let map = run(&self.find, input.view())?;
        let map: NdTensor<f32, 4> = map
            .try_into()
            .map_err(|_| "Text model: unexpected answer".to_owned())?;
        let [_, _, mh, mw] = map.shape();
        let (sx, sy) = (w / mw as f32, h / mh as f32);
        let mut lines = find::lines(&map.to_vec(), mw, mh);
        for l in &mut lines {
            // Both scales are the same but for the steps of 32.
            let s = (sx + sy) / 2.0;
            (l.cx, l.cy, l.width, l.height) = (l.cx * sx, l.cy * sy, l.width * s, l.height * s);
        }
        Ok(lines)
    }

    /// What a line says, if it says something, and the sum of how sure each letter is.
    fn line(&self, img: &RgbImage, line: &Line) -> Result<Option<(String, f32)>, String> {
        let scale = line.height / LINE_HEIGHT as f32;
        let width = ((line.width / scale).ceil() as usize).clamp(16, MAX_LINE_WIDTH);
        let step = line.width / width as f32;
        let (sin, cos) = line.angle.sin_cos();
        // A tiny line at the start or the end confuses it less with some room after it.
        let room = width.max(320);
        let mut input = NdTensor::<f32, 4>::zeros([1, 3, LINE_HEIGHT, room]);
        for y in 0..LINE_HEIGHT {
            for x in 0..width {
                let u = (x as f32 + 0.5) * step - line.width / 2.0;
                let v = (y as f32 + 0.5) * scale - line.height / 2.0;
                let p = sample(
                    img,
                    line.cx + u * cos - v * sin,
                    line.cy + u * sin + v * cos,
                    step,
                );
                for c in 0..3 {
                    input[[0, c, y, x]] = p[2 - c] / 127.5 - 1.0;
                }
            }
        }
        let out: NdTensor<f32, 3> = run(&self.read, input.view())?
            .try_into()
            .map_err(|_| "Text model: unexpected answer".to_owned())?;
        let [_, steps, classes] = out.shape();
        let (mut text, mut sure, mut count, mut last) = (String::new(), 0.0, 0, 0);
        for t in 0..steps {
            let (mut best, mut p) = (0, f32::MIN);
            for c in 0..classes {
                if out[[0, t, c]] > p {
                    (best, p) = (c, out[[0, t, c]]);
                }
            }
            // The first one is "nothing here", and the one after the last is the space.
            if best != 0 && best != last {
                text.push(self.chars.get(best - 1).copied().unwrap_or(' '));
                sure += p;
                count += 1;
            }
            last = best;
        }
        let good = count > 0 && sure / count as f32 >= SURE && !text.trim().is_empty();
        Ok(good.then_some((text, sure)))
    }
}

fn run(model: &Model, input: NdTensorView<f32, 4>) -> Result<rten::Value, String> {
    model
        .run_one(input.into(), None)
        .map_err(|e| format!("Text model: {e}"))
}

/// The color at a point: the mean of the pixels one step covers.
fn sample(img: &RgbImage, x: f32, y: f32, step: f32) -> [f32; 3] {
    let n = (step.round() as i32).clamp(1, 6);
    let mut sum = [0.0; 3];
    for j in 0..n {
        for i in 0..n {
            let at = |c: f32, k: i32| c - 0.5 + (k as f32 + 0.5) / n as f32 * step - step / 2.0;
            let p = between(img, at(x, i), at(y, j));
            for c in 0..3 {
                sum[c] += p[c];
            }
        }
    }
    sum.map(|s| s / (n * n) as f32)
}

fn between(img: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let px = |dx: f32, dy: f32| {
        let x = (x0 + dx).clamp(0.0, img.width() as f32 - 1.0) as u32;
        let y = (y0 + dy).clamp(0.0, img.height() as f32 - 1.0) as u32;
        img.get_pixel(x, y).0.map(f32::from)
    };
    let (a, b, c, d) = (px(0.0, 0.0), px(1.0, 0.0), px(0.0, 1.0), px(1.0, 1.0));
    std::array::from_fn(|i| {
        (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_receipt_whichever_way_it_is_turned() {
        let img = image::load_from_memory(include_bytes!("../tests/ticket.png")).unwrap();
        let img = img.into_rgb8();
        let reader = Reader::new().unwrap();
        let text = reader.text(&img).unwrap();
        assert!(
            text.starts_with("PANADERÍA NÚÑEZ\nCIF B12345678\n\nPan de molde    1,20\n"),
            "{text}"
        );
        assert!(
            text.contains("Jamón ibérico    12,50\n\nTOTAL €    14,65"),
            "{text}"
        );
        for turned in [
            imageops::rotate90(&img),
            imageops::rotate180(&img),
            imageops::rotate270(&img),
        ] {
            assert_eq!(
                reader.text(&turned).unwrap().replace('\n', ""),
                text.replace('\n', "")
            );
        }
        assert_eq!(reader.text(&RgbImage::new(200, 200)).unwrap(), "");
    }
}
