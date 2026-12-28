//! Pictures as the models want them: not large, standing up and as a JPEG.
use std::io::Cursor;
use std::path::Path;

use ferret_plugin_sdk::tr;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageDecoder, ImageReader, Rgb, RgbImage};

const KINDS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
/// Small print can still be read, and a model does not take minutes.
const LONGEST: u32 = 1280;
const MAX_SIDE: u32 = 20_000;

pub fn is_one(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    KINDS.iter().any(|k| k.eq_ignore_ascii_case(ext))
}

pub fn read(path: &Path, lang: &str) -> Result<Vec<u8>, String> {
    let bad = || tr(lang, "it cannot be read", "no se puede leer").to_owned();
    let mut reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| bad())?;
    let turned = decoder.orientation().map_err(|_| bad())?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| bad())?;
    image.apply_orientation(turned);
    if image.width().max(image.height()) > LONGEST {
        image = image.thumbnail(LONGEST, LONGEST);
    }
    // What is seen through is white, as on paper.
    let rgba = image.into_rgba8();
    let flat = RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0.map(u32::from);
        Rgb([r, g, b].map(|c| ((c * a + 255 * (255 - a)) / 255) as u8))
    });
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&flat)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}
