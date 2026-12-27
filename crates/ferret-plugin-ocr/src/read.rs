//! Reads the text of a picture with two small models of PaddleOCR (PP-OCRv5): one finds
//! the lines and the other reads them. They are inside the program, so nothing leaves the
//! computer.
use image::{RgbImage, imageops};
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};

use crate::find::{self, Line, Read, Told};

static FIND: &[u8] = include_bytes!("../models/det.onnx");
static READ: &[u8] = include_bytes!("../models/rec.onnx");
static CHARS: &str = include_str!("../models/chars.txt");

/// Longest side the lines are looked for in first: enough for a page of small print.
const FIND_SIDE: f32 = 1600.0;
/// What is looked at in one go. A larger picture goes in tiles, so that it takes no more
/// memory.
const TILE: u32 = 1600;
/// Around a tile, what it needs to see to know what is at its edge.
const TILE_EDGE: u32 = 96;
/// Pixels of the largest size the lines are looked for in.
const FIND_PIXELS: f32 = 24_000_000.0;
/// A line lower than this, in the size it was found in, is looked for again in a larger one.
const CLEAR: f32 = 26.0;
/// Room at both ends of a line, in heights: without it the first letter may be cut.
const ENDS: f32 = 0.15;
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
    pub fn text(&self, img: &RgbImage) -> Result<Told, String> {
        let lines = self.lines(img)?;
        let upright = lines.iter().filter(|l| l.angle.abs() < 0.8).count();
        if upright * 2 < lines.len() {
            let a = self.read(&imageops::rotate90(img), None)?;
            let b = self.read(&imageops::rotate270(img), None)?;
            // Its places are those of the picture as it came.
            return Ok(if a.1 >= b.1 {
                turned_back(a.0, |[x, y, w, h]| [y, 1.0 - x - w, h, w])
            } else {
                turned_back(b.0, |[x, y, w, h]| [1.0 - y - h, x, h, w])
            });
        }
        let count = lines.len();
        let best = self.read(img, Some(lines))?;
        if count >= 2 && best.0.len() * 2 < count {
            let turned = self.read(&imageops::rotate180(img), None)?;
            if turned.1 > best.1 {
                return Ok(turned_back(turned.0, |[x, y, w, h]| {
                    [1.0 - x - w, 1.0 - y - h, w, h]
                }));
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
        for mut line in lines {
            let mut said = self.line(img, &line)?;
            // One letter alone, such as `1` or `}`, is as tall as a word on its side.
            if line.angle.abs() > 0.8 && line.width < line.height * 4.0 {
                let upright = Line {
                    width: line.height,
                    height: line.width,
                    angle: line.angle - std::f32::consts::FRAC_PI_2,
                    ..line
                };
                let other = self.line(img, &upright)?;
                let mean = |s: &Option<(String, f32)>| {
                    s.as_ref()
                        .map_or(0.0, |(t, p)| p / t.chars().count() as f32)
                };
                if mean(&other) > mean(&said) {
                    said = other;
                    line = upright;
                }
            }
            if let Some((text, sure)) = said {
                score += sure;
                found.push(Read::new(line, text, img.dimensions()));
            }
        }
        Ok((found, score))
    }

    fn lines(&self, img: &RgbImage) -> Result<Vec<Line>, String> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        if w < 8.0 || h < 8.0 {
            return Ok(Vec::new());
        }
        // The lines of a long screenshot, or of a large screen, are too small when all of it
        // is seen at once; and those of a poster are too large when it is not.
        let top = (FIND_PIXELS / (w * h)).sqrt().min(1.0);
        let mut scale = (FIND_SIDE / w.max(h)).min(2.0);
        let mut found = self.lines_at(img, scale)?;
        while scale < top * 0.95 {
            let clear = CLEAR / scale;
            scale *= 2.0;
            if scale > top * 0.6 {
                scale = top;
            }
            let before = found.len();
            found = find::merge(found, self.lines_at(img, scale)?, clear);
            // Nothing small was there: nearer there is nothing else, and a photo takes long.
            if found.len() == before && found.iter().all(|l| l.height * scale >= CLEAR) {
                break;
            }
        }
        Ok(find::joined(found))
    }

    /// The lines seen when the picture is this many times its size.
    fn lines_at(&self, img: &RgbImage, scale: f32) -> Result<Vec<Line>, String> {
        let (w, h) = (img.width() as f32, img.height() as f32);
        // The model works in steps of 32.
        let side = |s: f32| (((s * scale / 32.0).round() as u32).max(1)) * 32;
        let (nw, nh) = (side(w), side(h));
        let small = imageops::resize(img, nw, nh, imageops::FilterType::Triangle);
        // One map of the whole: a line that goes from a tile to the next is still one.
        let mut map = vec![0.0; nw as usize * nh as usize];
        for ty in (0..nh).step_by(TILE as usize) {
            for tx in (0..nw).step_by(TILE as usize) {
                let (x0, y0) = (tx.saturating_sub(TILE_EDGE), ty.saturating_sub(TILE_EDGE));
                let (ex, ey) = ((tx + TILE).min(nw), (ty + TILE).min(nh));
                let (x1, y1) = ((ex + TILE_EDGE).min(nw), (ey + TILE_EDGE).min(nh));
                let part = self.map(&small, (x0, y0), (x1 - x0, y1 - y0))?;
                for y in ty..ey {
                    let from = ((y - y0) * (x1 - x0) + tx - x0) as usize;
                    let to = (y * nw + tx) as usize;
                    let n = (ex - tx) as usize;
                    map[to..to + n].copy_from_slice(&part[from..from + n]);
                }
            }
        }
        let (sx, sy) = (w / nw as f32, h / nh as f32);
        let mut lines = find::lines(&map, nw as usize, nh as usize);
        for l in &mut lines {
            // Both scales are the same but for the steps of 32.
            let s = (sx + sy) / 2.0;
            (l.cx, l.cy, l.width, l.height) = (l.cx * sx, l.cy * sy, l.width * s, l.height * s);
        }
        Ok(lines)
    }

    /// How likely each point of a part of the picture is to be text.
    fn map(&self, img: &RgbImage, at: (u32, u32), size: (u32, u32)) -> Result<Vec<f32>, String> {
        const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
        const STD: [f32; 3] = [0.229, 0.224, 0.225];
        let shape = [1, 3, size.1 as usize, size.0 as usize];
        let input = NdTensor::<f32, 4>::from_fn(shape, |[_, c, y, x]| {
            // Blue first.
            let v = img.get_pixel(at.0 + x as u32, at.1 + y as u32).0[2 - c];
            (f32::from(v) / 255.0 - MEAN[c]) / STD[c]
        });
        let map: NdTensor<f32, 4> = run(&self.find, input.view())?
            .try_into()
            .map_err(|_| "Text model: unexpected answer".to_owned())?;
        if map.shape() != [1, 1, shape[2], shape[3]] {
            return Err("Text model: unexpected answer".into());
        }
        Ok(map.to_vec())
    }

    /// What a line says, if it says something, and the sum of how sure each letter is.
    fn line(&self, img: &RgbImage, line: &Line) -> Result<Option<(String, f32)>, String> {
        let line = &Line {
            width: line.width + 2.0 * ENDS * line.height,
            ..*line
        };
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

fn turned_back(mut lines: Vec<Read>, back: impl Fn([f32; 4]) -> [f32; 4]) -> Told {
    for line in &mut lines {
        line.place = back(line.place).map(|n| n.clamp(0.0, 1.0));
    }
    find::in_order(lines)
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
        let told = reader.text(&img).unwrap();
        let place = |t: &Told, what: &str| t.places.iter().find(|p| p.1.contains(what)).unwrap().0;
        let title = place(&told, "PANADER");
        let total = place(&told, "TOTAL");
        assert!(title[1] < 0.1 && total[1] > 0.4, "{title:?} {total:?}");
        let text = told.text;
        assert!(
            text.starts_with("PANADERÍA NÚÑEZ\nCIF B12345678\n\nPan de molde    1,20\n"),
            "{text}"
        );
        assert!(
            text.contains("Jamón ibérico    12,50\n\nTOTAL €    14,65"),
            "{text}"
        );
        let [x, y, w, h] = title;
        for (turned, there) in [
            (imageops::rotate90(&img), [1.0 - y - h, x, h, w]),
            (imageops::rotate180(&img), [1.0 - x - w, 1.0 - y - h, w, h]),
            (imageops::rotate270(&img), [y, 1.0 - x - w, h, w]),
        ] {
            let told = reader.text(&turned).unwrap();
            assert_eq!(told.text.replace('\n', ""), text.replace('\n', ""));
            // Marked where it is in the picture as it came.
            let here = place(&told, "PANADER");
            let near = here.iter().zip(there).all(|(a, b)| (a - b).abs() < 0.04);
            assert!(near, "{here:?} {there:?}");
        }
        assert_eq!(reader.text(&RgbImage::new(200, 200)).unwrap().text, "");
    }

    /// The receipt is read as well inside a large screen or a long screenshot, which are
    /// not seen whole at once.
    #[test]
    fn small_print_in_large_pictures() {
        let img = image::load_from_memory(include_bytes!("../tests/ticket.png")).unwrap();
        let img = img.into_rgb8();
        let reader = Reader::new().unwrap();
        let alone = reader.text(&img).unwrap().text;
        let white = |w, h| RgbImage::from_pixel(w, h, image::Rgb([255; 3]));
        let mut screen = white(3840, 2160);
        // Over the edge between two tiles.
        imageops::replace(&mut screen, &img, 1400, 1400);
        assert_eq!(reader.text(&screen).unwrap().text, alone);
        let mut long = white(600, 6000);
        for i in 0..12 {
            imageops::replace(&mut long, &img, 50, 20 + i * 490);
        }
        let text = reader.text(&long).unwrap().text;
        assert_eq!(text.matches("Pan de molde    1,20").count(), 12, "{text}");
        assert_eq!(text.matches("TOTAL €    14,65").count(), 12, "{text}");
    }

    #[test]
    fn a_letter_alone_is_not_on_its_side() {
        let img = image::load_from_memory(include_bytes!("../tests/code.png")).unwrap();
        let text = Reader::new().unwrap().text(&img.into_rgb8()).unwrap().text;
        assert!(text.ends_with("bytes\", total);\n}\n}"), "{text}");
    }
}
