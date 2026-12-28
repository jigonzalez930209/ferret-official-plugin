#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod jpegs;
mod taken;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use ferret_plugin_sdk::{
    Host, PreviewBlock, Response, free_name, image_frame, read_limited, run_plugin, save_new, tr,
    trn,
};
use image::codecs::jpeg::JpegDecoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, Rgb, RgbImage};

use crate::taken::Taken;

const MAX_BYTES: u64 = 512 * 1024 * 1024;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "preview/render" {
            let path = params.path.as_deref().ok_or("Missing params.path")?;
            return render(path, &params.ferret);
        }
        match params.action.as_str() {
            "jpeg" => save(&params.paths, &params.ferret),
            other => Err(format!("Unknown action: {other}")),
        }
    });
}

/// The largest picture of the file, and how the photo was taken.
struct Photo {
    jpeg: Vec<u8>,
    image: DynamicImage,
    /// The one of the picture itself. Many have none, and then the file says it.
    own_orientation: Option<Orientation>,
    file_orientation: Option<Orientation>,
    taken: Taken,
}

impl Photo {
    fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let bytes = read_limited(file, MAX_BYTES, "This photo")?;
        let mut candidates = jpegs::jpegs(&bytes);
        candidates.sort_by_key(|j| std::cmp::Reverse(j.pixels));
        let (jpeg, (image, own_orientation, own_data)) = candidates
            .iter()
            .find_map(|j| {
                let jpeg = &bytes[j.start..j.end];
                Some((jpeg.to_vec(), decode(jpeg)?))
            })
            .ok_or("No embedded JPEG preview found in this RAW file")?;
        Ok(Self {
            jpeg,
            image,
            own_orientation,
            file_orientation: file_orientation(&bytes),
            taken: Taken::read(bytes, own_data),
        })
    }
}

fn render(path: &Path, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let photo = Photo::open(path)?;
    let mut image = photo.image;
    if let Some(orientation) = photo.own_orientation.or(photo.file_orientation) {
        image.apply_orientation(orientation);
    }
    let size = format!("{} × {} px", image.width(), image.height());
    let mut blocks = photo.taken.blocks(lang);
    blocks.push(PreviewBlock::field(
        tr(lang, "Picture of the camera", "Imagen de la cámara"),
        size,
    ));
    let colors = histogram(&image);
    let mut frames = vec![image_frame("raw", 0, image, None)?];
    // An older Ferret would show it as one more photo.
    if host.can("picture") {
        frames.push(image_frame("raw", 1, colors, None)?);
        blocks.push(PreviewBlock::Picture {
            frame: 1,
            text: tr(lang, "Histogram", "Histograma").into(),
        });
    }
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn decode(jpeg: &[u8]) -> Option<(DynamicImage, Option<Orientation>, Option<Vec<u8>>)> {
    let mut decoder = JpegDecoder::new(Cursor::new(jpeg)).ok()?;
    let data = decoder.exif_metadata().ok().flatten();
    let orientation = data.as_deref().and_then(Orientation::from_exif_chunk);
    Some((DynamicImage::from_decoder(decoder).ok()?, orientation, data))
}

/// The orientation the camera wrote for the photo itself: most RAW formats are TIFF
/// files, and CR3 keeps a small TIFF in its `CMT1` box.
fn file_orientation(bytes: &[u8]) -> Option<Orientation> {
    let head = &bytes[..bytes.len().min(1 << 20)];
    if bytes.get(4..8) == Some(b"ftyp") {
        return Orientation::from_exif_chunk(taken::canon_box(head, b"CMT1")?);
    }
    let mut head = head.to_vec();
    taken::as_tiff(&mut head);
    Orientation::from_exif_chunk(&head)
}

/// How much there is of each light, from black to white, in the three colors.
fn histogram(image: &DynamicImage) -> DynamicImage {
    const WIDTH: u32 = 512;
    const HEIGHT: u32 = 140;
    const BACK: u8 = 24;
    let mut counts = [[0u32; 256]; 3];
    for pixel in image.to_rgb8().pixels() {
        for (count, value) in counts.iter_mut().zip(pixel.0) {
            count[usize::from(value)] += 1;
        }
    }
    // The ends are left out of the measure: a white sky would flatten all the rest.
    let most = counts.iter().flat_map(|c| &c[1..255]).max();
    let most = most.copied().unwrap_or(0).max(1);
    let out = RgbImage::from_fn(WIDTH, HEIGHT, |x, y| {
        let height = f64::from(HEIGHT - y) / f64::from(HEIGHT);
        let light = (x / 2) as usize;
        Rgb(std::array::from_fn(|c| {
            let part = f64::from(counts[c][light]) / f64::from(most);
            if part >= height { 225 } else { BACK }
        }))
    });
    DynamicImage::ImageRgb8(out)
}

/// The picture of the camera as it is, byte by byte, with the data of the photo when it had
/// none of its own.
fn save(paths: &[std::path::PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    for (i, path) in paths.iter().enumerate() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        host.progress(Some(i as f32 / paths.len() as f32), &name);
        let saved = Photo::open(path).and_then(|photo| {
            let to = free_name(&path.with_extension("jpg"));
            save_new(&to, &with_data(photo))?;
            Ok(to)
        });
        match saved {
            Ok(to) => done.push(to),
            Err(why) => failed.push(format!("{name}: {why}")),
        }
    }
    let message = match done.as_slice() {
        [] => return Err(failed.join("\n")),
        [one] => format!(
            "{} {}",
            tr(lang, "Saved as", "Guardado como"),
            one.file_name().unwrap_or_default().to_string_lossy()
        ),
        all => {
            let count = trn(lang, all.len(), ("photo", "photos"), ("foto", "fotos"));
            format!(
                "{count} {}",
                tr(lang, "saved as JPEG", "guardadas como JPEG")
            )
        }
    };
    Ok(Response {
        message: Some(message),
        text: (!failed.is_empty()).then(|| failed.join("\n")),
        refresh: true,
        ..Default::default()
    })
}

fn with_data(photo: Photo) -> Vec<u8> {
    if photo.own_orientation.is_some() {
        return photo.jpeg;
    }
    let data = photo.taken.exif(photo.file_orientation);
    let Some(len) = data.and_then(|d| Some((u16::try_from(d.len() + 8).ok()?, d))) else {
        return photo.jpeg;
    };
    let (len, data) = len;
    let mut out = Vec::with_capacity(photo.jpeg.len() + data.len() + 10);
    out.extend_from_slice(&photo.jpeg[..2]);
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&data);
    out.extend_from_slice(&photo.jpeg[2..]);
    out
}
