#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod bytes;
mod psd;
mod xcf;

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, image_frame, read_limited, run_preview_plugin};
use image::DynamicImage;
use zip::ZipArchive;

const MAX_BYTES: u64 = 1024 * 1024 * 1024;
/// Largest canvas put together in memory (4 bytes per pixel).
const MAX_PIXELS: u64 = 100_000_000;

/// The flattened picture and what to say about it.
struct Flat {
    image: DynamicImage,
    /// Real canvas size, when `image` is only a thumbnail of it.
    size: (u32, u32),
    layers: Option<usize>,
    note: Option<String>,
}

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let mut file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut magic = [0u8; 8];
    std::io::Read::read_exact(&mut file, &mut magic).map_err(|_| "This file is too short")?;
    std::io::Seek::rewind(&mut file).map_err(|e| e.to_string())?;
    let flat = if magic.starts_with(b"PK") {
        merged_in_zip(file)?
    } else {
        let data = read_limited(file, MAX_BYTES, "This image")?;
        if magic.starts_with(b"8BPS") {
            psd::flatten(&data)?
        } else if magic == *b"gimp xcf" {
            xcf::flatten(&data)?
        } else {
            return Err("Not a layered image this plugin knows".into());
        }
    };
    let mut blocks = vec![PreviewBlock::field(
        "Size",
        format!("{} × {} px", flat.size.0, flat.size.1),
    )];
    if let Some(layers) = flat.layers {
        blocks.push(PreviewBlock::field("Layers", layers.to_string()));
    }
    blocks.extend(flat.note.map(PreviewBlock::note));
    Ok(Response {
        blocks,
        frames: vec![image_frame("psd", 0, flat.image, None)?],
        ..Default::default()
    })
}

/// Krita and OpenRaster files are ZIPs holding the merged picture.
fn merged_in_zip(file: File) -> Result<Flat, String> {
    let mut zip = ZipArchive::new(file).map_err(|e| format!("Damaged image archive: {e}"))?;
    for name in ["mergedimage.png", "preview.png", "Thumbnails/thumbnail.png"] {
        let Ok(entry) = zip.by_name(name) else {
            continue;
        };
        let png = read_limited(entry, 256 * 1024 * 1024, name)?;
        if let Ok(image) = image::load_from_memory(&png) {
            return Ok(Flat {
                size: (image.width(), image.height()),
                image,
                layers: None,
                note: (name != "mergedimage.png")
                    .then(|| "Small preview: the file has no merged picture.".into()),
            });
        }
    }
    Err("This file has no merged picture to show".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn krita_merged_image() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.kra");
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(9, 5)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("mergedimage.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(png.get_ref()).unwrap();
        zip.finish().unwrap();
        let resp = render(&path, false).unwrap();
        assert_eq!((resp.frames[0].width, resp.frames[0].height), (9, 5));
        std::fs::write(&path, b"something else").unwrap();
        assert!(render(&path, false).is_err());
    }
}
