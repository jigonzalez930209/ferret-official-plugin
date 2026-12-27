//! From measured values to a picture: brightness, colors and the leveling of a surface.

use image::{DynamicImage, RgbImage};

/// One image of numbers, row by row. A value that is missing is NaN.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
}

/// The values shown as black and as the brightest color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub low: f32,
    pub high: f32,
}

impl Range {
    /// From 0 to 1; what is missing is black.
    fn place(self, value: f32) -> f32 {
        let span = self.high - self.low;
        if !value.is_finite() || span <= 0.0 {
            return 0.0;
        }
        ((value - self.low) / span).clamp(0.0, 1.0)
    }
}

/// The range of nearly all the values: a few hot pixels do not darken the rest.
pub fn fit<'a>(planes: impl IntoIterator<Item = &'a Plane>, cut: f64) -> Range {
    const MOST: usize = 400_000;
    let planes: Vec<&Plane> = planes.into_iter().collect();
    let total: usize = planes.iter().map(|p| p.values.len()).sum();
    // An odd step does not always fall on the same column.
    let step = (total / MOST + 1) | 1;
    let all = planes.iter().flat_map(|p| p.values.iter().step_by(step));
    let mut some: Vec<f32> = all.copied().filter(|v| v.is_finite()).collect();
    if some.is_empty() {
        return Range {
            low: 0.0,
            high: 1.0,
        };
    }
    some.sort_by(f32::total_cmp);
    let last = some.len() - 1;
    let at = |part: f64| some[((last as f64 * part).round() as usize).min(last)];
    let (mut low, mut high) = (at(cut), at(1.0 - cut));
    if high <= low {
        (low, high) = (some[0], some[last]);
    }
    if high <= low {
        // All the same: a middle tone.
        (low, high) = (low - 1.0, low + 1.0);
    }
    Range { low, high }
}

/// A plane with its range and its color; the planes of a merge add up.
pub struct Layer<'a> {
    pub plane: &'a Plane,
    pub range: Range,
    pub color: [u8; 3],
}

pub fn merge(layers: &[Layer]) -> DynamicImage {
    let Some(first) = layers.first() else {
        return DynamicImage::new_rgb8(1, 1);
    };
    let width = first.plane.width.max(1);
    let img = RgbImage::from_fn(width as u32, first.plane.height as u32, |x, y| {
        let at = y as usize * width + x as usize;
        let mut sum = [0.0f32; 3];
        for layer in layers {
            let value = layer.plane.values.get(at).copied().unwrap_or(f32::NAN);
            let light = layer.range.place(value);
            for (s, c) in sum.iter_mut().zip(layer.color) {
                *s += light * f32::from(c);
            }
        }
        image::Rgb(sum.map(|s| s.round().min(255.0) as u8))
    });
    img.into()
}

/// The brown and gold of the programs of atomic force microscopes.
pub fn surface(plane: &Plane, range: Range) -> DynamicImage {
    const STOPS: [[f32; 3]; 5] = [
        [0.0, 0.0, 0.0],
        [92.0, 34.0, 8.0],
        [186.0, 104.0, 24.0],
        [244.0, 196.0, 96.0],
        [255.0, 255.0, 240.0],
    ];
    let width = plane.width.max(1);
    RgbImage::from_fn(width as u32, plane.height as u32, |x, y| {
        let at = y as usize * width + x as usize;
        let place = range.place(plane.values.get(at).copied().unwrap_or(f32::NAN));
        let place = place * (STOPS.len() - 1) as f32;
        let stop = (place as usize).min(STOPS.len() - 2);
        let part = place - stop as f32;
        image::Rgb(std::array::from_fn(|i| {
            (STOPS[stop][i] + (STOPS[stop + 1][i] - STOPS[stop][i]) * part).round() as u8
        }))
    })
    .into()
}

/// Takes away the tilt of the sample and the jumps from one scan line to the next. The
/// lines without data are at the ends.
pub fn level(plane: &mut Plane) {
    let w = plane.width;
    let measured = |row: &[f32]| row.iter().all(|v| v.is_finite());
    if w < 2 {
        return;
    }
    let before = plane.values.chunks_exact(w).take_while(|r| !measured(r));
    let start = before.count() * w;
    let h = plane.values[start..]
        .chunks_exact(w)
        .take_while(|r| measured(r))
        .count();
    if h < 2 {
        return;
    }
    let values = &mut plane.values[start..start + w * h];
    // The plane that fits best; over a whole grid its two slopes are independent.
    let (cx, cy) = ((w - 1) as f64 / 2.0, (h - 1) as f64 / 2.0);
    let (mut sum, mut sx, mut sy) = (0.0f64, 0.0f64, 0.0f64);
    for (i, v) in values.iter().enumerate() {
        let (x, y) = ((i % w) as f64 - cx, (i / w) as f64 - cy);
        let v = f64::from(*v);
        sum += v;
        sx += v * x;
        sy += v * y;
    }
    let spread = |n: usize| (n * (n * n - 1)) as f64 / 12.0;
    let mean = sum / (w * h) as f64;
    let slope_x = sx / (spread(w) * h as f64);
    let slope_y = sy / (spread(h) * w as f64);
    for (i, v) in values.iter_mut().enumerate() {
        let (x, y) = ((i % w) as f64 - cx, (i / w) as f64 - cy);
        *v = (f64::from(*v) - mean - slope_x * x - slope_y * y) as f32;
    }
    // The middle of the steps between two lines is the jump of the scanner, not the sample.
    let mut shift = 0.0f32;
    let mut steps = vec![0.0f32; w];
    let mut above: Vec<f32> = values[..w].to_vec();
    for row in values.chunks_exact_mut(w).skip(1) {
        for ((step, now), before) in steps.iter_mut().zip(row.iter()).zip(&above) {
            *step = now - before;
        }
        above.copy_from_slice(row);
        let (_, middle, _) = steps.select_nth_unstable_by(w / 2, f32::total_cmp);
        shift += *middle;
        row.iter_mut().for_each(|v| *v -= shift);
    }
}

/// A range of `size` around the middle value, when most of the surface fits in it.
pub fn around(plane: &Plane, size: f64) -> Option<Range> {
    let mut values: Vec<f32> = plane
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if values.is_empty() {
        return None;
    }
    let half = values.len() / 2;
    let (_, middle, _) = values.select_nth_unstable_by(half, f32::total_cmp);
    let (middle, side) = (*middle, size as f32 / 2.0);
    let range = Range {
        low: middle - side,
        high: middle + side,
    };
    let inside = values
        .iter()
        .filter(|v| (range.low..=range.high).contains(v));
    (inside.count() * 10 >= values.len() * 8).then_some(range)
}

/// The typical distance to the mean height: the roughness Rq.
pub fn roughness(plane: &Plane) -> f64 {
    let values = || {
        plane
            .values
            .iter()
            .filter(|v| v.is_finite())
            .map(|v| f64::from(*v))
    };
    let n = values().count().max(1) as f64;
    let mean = values().sum::<f64>() / n;
    (values().map(|v| (v - mean).powi(2)).sum::<f64>() / n).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hot_pixel_does_not_darken_the_rest() {
        let mut values: Vec<f32> = (0..10_000).map(|i| (i % 100) as f32).collect();
        values[5] = 1e9;
        let plane = Plane {
            width: 100,
            height: 100,
            values,
        };
        let range = fit([&plane], 0.001);
        assert!(range.high < 100.0, "{range:?}");
        let flat = Plane {
            width: 2,
            height: 1,
            values: vec![7.0, f32::NAN],
        };
        assert!(fit([&flat], 0.001).high > 7.0);
    }

    #[test]
    fn a_tilted_sample_is_leveled_and_keeps_its_steps() {
        let (w, h) = (64, 48);
        let values = (0..w * h).map(|i| {
            let (x, y) = (i % w, i / w);
            // A tilt, a jump in half of the lines and a bump of 5.
            let bump = f32::from((20..30).contains(&x) && (10..20).contains(&y)) * 5.0;
            let jump = f32::from(y >= 24) * 40.0;
            x as f32 * 3.0 + y as f32 * 2.0 + jump + bump
        });
        let mut plane = Plane {
            width: w,
            height: h,
            values: values.collect(),
        };
        level(&mut plane);
        let at = |x: usize, y: usize| plane.values[y * w + x];
        assert!((at(25, 15) - at(24, 40) - 5.0).abs() < 0.6);
        assert!((at(2, 2) - at(60, 45)).abs() < 1.5);
    }
}
