//! Reads the text of a picture with two small models of PaddleOCR (PP-OCRv5): one finds
//! the lines and the other reads them. They are inside the program, so nothing leaves the
//! computer.
use std::path::PathBuf;

use image::{RgbImage, imageops};
use rten::Model;
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, NdTensorView};

use crate::alphabet::{Alphabet, turned};
use crate::find::{self, Line, Read, Told};

static FIND: &[u8] = include_bytes!("../models/det.onnx");
static READ: &[u8] = include_bytes!("../models/rec.onnx");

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
    alphabets: Vec<Letters>,
}

/// One alphabet and the model that reads it.
struct Letters {
    read: Model,
    chars: Vec<&'static str>,
    /// Only for an alphabet that goes from the right: the Latin one, because the model of the
    /// Arabic one leaves out many numbers.
    numbers: Option<Box<Letters>>,
}

/// A letter that a model saw, where in the line and how sure it was.
type Seen = (usize, &'static str, f32);

impl Reader {
    /// For some alphabets, each with its file; the one inside the program has none.
    pub fn new(alphabets: &[(&Alphabet, Option<PathBuf>)]) -> Result<Self, String> {
        let bad = |e: &dyn std::fmt::Display| format!("Text model: {e}");
        let letters = |a: &Alphabet, file: &Option<PathBuf>| {
            let read = match file {
                None => Model::load_static_slice(READ),
                Some(file) => Model::load(std::fs::read(file).map_err(|e| bad(&e))?),
            };
            Ok::<_, String>(Letters {
                read: read.map_err(|e| bad(&e))?,
                chars: a.chars.lines().collect(),
                numbers: None,
            })
        };
        let alphabets = alphabets.iter().map(|(a, file)| {
            let mut own = letters(a, file)?;
            if a.from_the_right {
                own.numbers = Some(Box::new(letters(Alphabet::latin(), &None)?));
            }
            Ok(own)
        });
        Ok(Self {
            find: Model::load_static_slice(FIND).map_err(|e| bad(&e))?,
            alphabets: alphabets.collect::<Result<_, String>>()?,
        })
    }

    /// The text of a picture, in the order it is read, with the alphabet that is surer of it.
    /// One that is on its side or upside down is turned first.
    pub fn text(&self, img: &RgbImage) -> Result<Told, String> {
        let lines = self.lines(img)?;
        let mut best = (Told::default(), 0.0);
        for letters in &self.alphabets {
            let told = self.text_in(img, &lines, letters)?;
            if told.1 > best.1 {
                best = told;
            }
        }
        Ok(best.0)
    }

    fn text_in(
        &self,
        img: &RgbImage,
        lines: &[Line],
        letters: &Letters,
    ) -> Result<(Told, f32), String> {
        let upright = lines.iter().filter(|l| l.angle.abs() < 0.8).count();
        if upright * 2 < lines.len() {
            let a = self.read(&imageops::rotate90(img), None, letters)?;
            let b = self.read(&imageops::rotate270(img), None, letters)?;
            // Its places are those of the picture as it came.
            return Ok(if a.1 >= b.1 {
                let told = turned_back(a.0, letters, |[x, y, w, h]| [y, 1.0 - x - w, h, w]);
                (told, a.1)
            } else {
                let told = turned_back(b.0, letters, |[x, y, w, h]| [1.0 - y - h, x, h, w]);
                (told, b.1)
            });
        }
        let best = self.read(img, Some(lines.to_vec()), letters)?;
        if lines.len() >= 2 && best.0.len() * 2 < lines.len() {
            let turned = self.read(&imageops::rotate180(img), None, letters)?;
            if turned.1 > best.1 {
                let back = |[x, y, w, h]: [f32; 4]| [1.0 - x - w, 1.0 - y - h, w, h];
                return Ok((turned_back(turned.0, letters, back), turned.1));
            }
        }
        Ok((letters.in_order(best.0), best.1))
    }

    /// The lines that say something, and how much was read with certainty.
    fn read(
        &self,
        img: &RgbImage,
        lines: Option<Vec<Line>>,
        letters: &Letters,
    ) -> Result<(Vec<Read>, f32), String> {
        let lines = match lines {
            Some(lines) => lines,
            None => self.lines(img)?,
        };
        let (mut found, mut score) = (Vec::new(), 0.0);
        for mut line in lines {
            let mut said = letters.line(img, &line)?;
            // One letter alone, such as `1` or `}`, is as tall as a word on its side.
            if line.angle.abs() > 0.8 && line.width < line.height * 4.0 {
                let upright = Line {
                    width: line.height,
                    height: line.width,
                    angle: line.angle - std::f32::consts::FRAC_PI_2,
                    ..line
                };
                let other = letters.line(img, &upright)?;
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
}

impl Letters {
    /// The order of a page that is read from the right is that of the page in a mirror.
    fn in_order(&self, mut lines: Vec<Read>) -> Told {
        if self.numbers.is_some() {
            for read in &mut lines {
                read.line.cx = -read.line.cx;
                read.line.angle = -read.line.angle;
            }
        }
        find::in_order(lines)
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
        let mut seen = self.seen(&input)?;
        if let Some(latin) = &self.numbers {
            seen = with_numbers(seen, latin, &input, width)?;
        }
        let sure: f32 = seen.iter().map(|s| s.2).sum();
        let mut text: String = seen.iter().map(|s| s.1).collect();
        let good = sure / seen.len().max(1) as f32 >= SURE && !text.trim().is_empty();
        if self.numbers.is_some() {
            text = turned(&text);
        }
        Ok(good.then_some((text, sure)))
    }

    fn seen(&self, line: &NdTensor<f32, 4>) -> Result<Vec<Seen>, String> {
        let out: NdTensor<f32, 3> = run(&self.read, line.view())?
            .try_into()
            .map_err(|_| "Text model: unexpected answer".to_owned())?;
        let [_, steps, classes] = out.shape();
        let (mut seen, mut last) = (Vec::new(), 0);
        for t in 0..steps {
            let (mut best, mut p) = (0, f32::MIN);
            for c in 0..classes {
                if out[[0, t, c]] > p {
                    (best, p) = (c, out[[0, t, c]]);
                }
            }
            // The first one is "nothing here", and the one after the last is the space.
            if best != 0 && best != last {
                seen.push((t, self.chars.get(best - 1).copied().unwrap_or(" "), p));
            }
            last = best;
        }
        Ok(seen)
    }
}

/// Pixels of a line in each step of what was seen.
const STEP: usize = 8;

/// A line with its numbers read again by the Latin model, alone: each stretch with something
/// written in it where the first one saw no letter.
fn with_numbers(
    own: Vec<Seen>,
    latin: &Letters,
    line: &NdTensor<f32, 4>,
    width: usize,
) -> Result<Vec<Seen>, String> {
    let number = |s: &str| s.starts_with(|c: char| c.is_ascii_digit() || " ·,./:-%+".contains(c));
    let (letters, rest): (Vec<Seen>, Vec<Seen>) = own.into_iter().partition(|s| !number(s.1));
    // How much there is in each column, against the paper.
    let tones = |x: usize| {
        let column = (0..LINE_HEIGHT).map(move |y| line[[0, 1, y, x]]);
        column.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)))
    };
    let ink: Vec<f32> = (0..width).map(tones).map(|(a, b)| b - a).collect();
    let most = ink.iter().copied().fold(0.0, f32::max);
    let empty = |x: &usize| ink.get(*x).is_none_or(|i| *i < most * 0.25);

    let at = |s: &Seen| (s.0 * STEP + STEP / 2).min(width);
    let mut starts = vec![0];
    starts.extend(letters.iter().map(at));
    let mut ends: Vec<usize> = letters.iter().map(at).collect();
    ends.push(width);
    let mut out = Vec::new();
    for (i, (start, end)) in starts.into_iter().zip(ends).enumerate() {
        let steps = start / STEP..=end / STEP;
        let mut found: Vec<Seen> = Vec::new();
        found.extend(rest.iter().filter(|s| steps.contains(&s.0)));
        // Without the end of a letter and the beginning of the next one.
        let first = if i == 0 {
            Some(0)
        } else {
            (start..end).find(empty)
        };
        let last = if end == width {
            Some(width)
        } else {
            (start..end).rev().find(empty)
        };
        if let (Some(first), Some(last)) = (first, last)
            && first + STEP < last
            && !(first..last).all(|x| empty(&x))
        {
            let mut part = NdTensor::<f32, 4>::zeros([1, 3, LINE_HEIGHT, (last - first).max(320)]);
            for c in 0..3 {
                for y in 0..LINE_HEIGHT {
                    for x in first..last {
                        part[[0, c, y, x - first]] = line[[0, c, y, x]];
                    }
                }
            }
            let mut said = latin.seen(&part)?;
            // The comma of some Arabic letters is not known there. That something parts the
            // number has to be seen.
            for i in 1..said.len().saturating_sub(1) {
                let digits = [i - 1, i + 1].iter().all(|n| {
                    let near = said.get(*n).map_or("", |s| s.1);
                    near.starts_with(|c: char| c.is_ascii_digit())
                });
                if let Some(it) = said
                    .get_mut(i)
                    .filter(|it| digits && !number(it.1) && it.2 < SURE)
                {
                    it.1 = "·";
                }
            }
            let sure = said.iter().map(|s| s.2).sum::<f32>() / said.len().max(1) as f32;
            let digit = said
                .iter()
                .any(|s| s.1.starts_with(|c: char| c.is_ascii_digit()));
            if digit && sure >= SURE && said.iter().all(|s| number(s.1)) {
                // They are never together with a letter.
                found = said;
                found.insert(0, (0, " ", sure));
                found.push((0, " ", sure));
            }
        }
        out.extend(found);
        out.extend(letters.get(i));
    }
    let empty = |s: &Seen| s.1 == " ";
    out.dedup_by(|a, b| empty(a) && empty(b));
    let begin = usize::from(out.first().is_some_and(empty));
    let end = out.len() - usize::from(out.len() > begin && out.last().is_some_and(empty));
    Ok(out.get(begin..end).unwrap_or_default().to_vec())
}

fn turned_back(
    mut lines: Vec<Read>,
    letters: &Letters,
    back: impl Fn([f32; 4]) -> [f32; 4],
) -> Told {
    for line in &mut lines {
        line.place = back(line.place).map(|n| n.clamp(0.0, 1.0));
    }
    letters.in_order(lines)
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

    fn latin() -> Reader {
        Reader::new(&[(Alphabet::latin(), None)]).unwrap()
    }

    #[test]
    fn a_receipt_whichever_way_it_is_turned() {
        let img = image::load_from_memory(include_bytes!("../tests/ticket.png")).unwrap();
        let img = img.into_rgb8();
        let reader = latin();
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
        let reader = latin();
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
        let text = latin().text(&img.into_rgb8()).unwrap().text;
        assert!(text.ends_with("bytes\", total);\n}\n}"), "{text}");
    }

    /// With the models of the other alphabets in the folder `FERRET_OCR_MODELS`: they are not in
    /// the repository, and the tests of the finished program download them.
    #[test]
    fn other_alphabets() {
        let Some(folder) = std::env::var_os("FERRET_OCR_MODELS").map(PathBuf::from) else {
            eprintln!("skipped: there is no FERRET_OCR_MODELS");
            return;
        };
        let samples = [
            (
                "chinese",
                include_bytes!("../tests/chinese.png").as_slice(),
                vec!["猕猴桃面包", "12,50元", "日本語のテキスト"],
            ),
            (
                "korean",
                include_bytes!("../tests/korean.png"),
                vec!["가격 12,50원", "오늘은 날씨가 아주 좋습니다."],
            ),
            (
                "cyrillic",
                include_bytes!("../tests/cyrillic.png"),
                vec!["Булочная Киви", "Цена 12,50 рублей", "Їжак і ґанок"],
            ),
            (
                "arabic",
                include_bytes!("../tests/arabic.png"),
                vec!["مخبز الكيوي", "السعر 12,50 ريا"],
            ),
            (
                "latin",
                include_bytes!("../tests/ticket.png"),
                vec!["PANADERÍA NÚÑEZ", "Jamón ibérico"],
            ),
        ];
        let of = |id: &str| {
            let file = folder.join(format!("{id}.onnx"));
            (Alphabet::of(id).unwrap(), (id != "latin").then_some(file))
        };
        for (id, picture, lines) in samples {
            let img = image::load_from_memory(picture).unwrap().into_rgb8();
            // The best of two, whichever comes first, is its own.
            let other = if id == "latin" { "cyrillic" } else { "latin" };
            for pair in [[of(id), of(other)], [of(other), of(id)]] {
                let text = Reader::new(&pair).unwrap().text(&img).unwrap().text;
                println!("{id}: {text}");
                for line in &lines {
                    assert!(text.contains(line), "{id}, {line}: {text}");
                }
            }
        }
    }
}
