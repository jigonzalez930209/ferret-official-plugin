//! The photo from what the sensor saw, for the files where the camera keeps no picture or
//! only a small one.
use craft_develop::raster::{Rgb32f, par_rows};
use craft_develop::sensor::demosaic::Method;
use craft_develop::sensor::{RawDevelopExt, color, highlight};
use craft_develop::tone::ToneMap;
use craft_raw::{Limits, RawImage};
use image::metadata::Orientation;
use image::{DynamicImage, RgbImage};

/// The sides of a preview are not made smaller than this.
const PREVIEW: usize = 1600;
/// As much as the largest sensors of today, so that its colors fit in the memory of a plugin.
const MOST: usize = 110_000_000;
/// Larger than this, the way of joining the colors that needs less memory.
const LARGE: usize = 50_000_000;

/// How much the colors part from grey: as cameras do in their own pictures.
const VIVID: f32 = 1.5;

const TO_SRGB: [[f32; 3]; 3] = [
    [1.660_491, -0.587_641, -0.072_85],
    [-0.124_55, 1.132_9, -0.008_349],
    [-0.018_151, -0.100_579, 1.118_73],
];

/// The longest side of the photo that the sensor took.
pub fn longest(bytes: &[u8]) -> Option<usize> {
    let info = craft_raw::probe_info(bytes).ok()?;
    Some(info.crop.width.max(info.crop.height))
}

/// The photo as the camera held it, and how to stand it up. A preview is made smaller.
pub fn develop(bytes: &[u8], preview: bool) -> Result<(DynamicImage, Orientation), String> {
    let mut limits = Limits::default();
    limits.max_samples = MOST;
    let raw = craft_raw::decode_with(bytes, &limits).map_err(|e| e.to_string())?;
    let turned = u8::try_from(raw.orientation.to_exif()).ok();
    let turned = turned.and_then(Orientation::from_exif);
    let shot = color::camera_transform(&raw, color::as_shot_white_xy(&raw));
    let mut seen = colors(&raw, preview, shot.wb).map_err(|e| e.to_string())?;
    // What is too bright for one color is white, and not magenta.
    highlight::clip_neutral(&mut seen, shot.wb, 1.0);

    let light = 2f32.powf(shot.baseline_exposure as f32);
    // Alone the curve is that of a photo to be worked on: this is one to look at.
    let tone = ToneMap::new(25.0, 10.0, -15.0);
    let matrix = shot.matrix.to_f32();
    let (width, height) = (seen.width, seen.height);
    let mut out = vec![[0u8; 3]; width * height];
    par_rows(&mut out, width, |y, row| {
        for (to, from) in row.iter_mut().zip(seen.row(y)) {
            let balanced = std::array::from_fn(|c| from[c] * shot.wb[c] * light);
            let toned = times(&matrix, balanced).map(|v| tone.apply(v));
            let [r, g, b] = toned;
            let grey = 0.2627 * r + 0.678 * g + 0.0593 * b;
            let vivid = toned.map(|v| grey + (v - grey) * VIVID);
            *to = times(&TO_SRGB, vivid).map(encode);
        }
    });
    let size = u32::try_from(width).ok().zip(u32::try_from(height).ok());
    let image = size
        .and_then(|(w, h)| RgbImage::from_raw(w, h, out.into_flattened()))
        .ok_or("Wrong size")?;
    let turned = turned.unwrap_or(Orientation::NoTransforms);
    Ok((DynamicImage::ImageRgb8(image), turned))
}

/// The three colors of each point. Each point of a sensor only sees one of them.
fn colors(raw: &RawImage, preview: bool, balance: [f32; 3]) -> craft_raw::Result<Rgb32f> {
    if preview {
        let step = raw.crop.width.max(raw.crop.height) / PREVIEW;
        for k in (2..=step).rev() {
            if raw.can_bin(k)
                && let Some(small) = raw.develop_binned(k, 1.0)?
            {
                return Ok(small);
            }
        }
    }
    let large = raw.width.saturating_mul(raw.height) > LARGE;
    let method = if large { Method::Ppg } else { Method::Ahd };
    raw.develop_balanced(method, balance)
}

fn times(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

fn encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0).round() as u8
}
