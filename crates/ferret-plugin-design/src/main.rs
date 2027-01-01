//! Design files, by what they carry to be looked at, and color palettes. Nothing of the
//! programs that made them is needed, and the PostScript of an EPS is never run.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod inside;
mod palette;

use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options, RenderCache, render};
use ferret_plugin_sdk::{
    Params, PreviewBlock, Response, image_frame, read_limited, run_plugin, tr,
};
use image::{DynamicImage, RgbaImage};

const MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The most pages of a design drawn, and the width of each.
const MOST_PAGES: usize = 24;
const WIDTH: f32 = 1600.0;

fn main() {
    run_plugin(&["preview/render"], |_, params| preview(params));
}

fn preview(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let lang = params.ferret.language.as_str();
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let data = read_limited(file, MAX_BYTES, "This file")?;
    shown(path, data, lang)
}

fn shown(path: &Path, data: Vec<u8>, lang: &str) -> Result<Response, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "ase" | "aco" => colors(&ext, &data, lang),
        "ai" if data.starts_with(b"%PDF") => pages(data, lang),
        "ai" | "eps" => {
            let picture = inside::eps_tiff(&data)
                .or_else(|| inside::thumbnails(&data).into_iter().next())
                .or_else(|| inside::eps_epsi(&data));
            saved(
                picture.into_iter().collect(),
                if ext == "eps" {
                    "Encapsulated PostScript"
                } else {
                    "Illustrator"
                },
                lang,
            )
        }
        "sketch" => saved(
            inside::zipped(&data, &["previews/preview.png"])
                .into_iter()
                .collect(),
            "Sketch",
            lang,
        ),
        "fig" => saved(
            inside::zipped(&data, &["thumbnail.png"])
                .into_iter()
                .collect(),
            "Figma",
            lang,
        ),
        "indd" => saved(inside::thumbnails(&data), "InDesign", lang),
        _ => Err("Not a design file this plugin knows".into()),
    }
}

/// Only what the file carries to be looked at: it is said, so that nobody takes it for the
/// design.
fn saved(pictures: Vec<DynamicImage>, kind: &str, lang: &str) -> Result<Response, String> {
    let mut blocks = vec![PreviewBlock::field(tr(lang, "File", "Archivo"), kind)];
    let mut frames = Vec::new();
    for (i, picture) in pictures.into_iter().enumerate() {
        if i == 0 {
            let size = format!("{} × {} px", picture.width(), picture.height());
            blocks.push(PreviewBlock::field(
                tr(lang, "Saved picture", "Imagen guardada"),
                size,
            ));
        }
        frames.push(image_frame("design", i, picture, None)?);
    }
    blocks.push(PreviewBlock::note(if frames.is_empty() {
        tr(
            lang,
            "This file carries no picture of itself, so there is nothing to show.",
            "Este archivo no lleva ninguna imagen de sí mismo, así que no hay nada que mostrar.",
        )
    } else {
        tr(
            lang,
            "This is the picture saved inside the file, not the design itself: it may be small or older.",
            "Esta es la imagen guardada dentro del archivo, no el diseño: puede ser pequeña o anterior.",
        )
    }));
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

/// An Illustrator file saved with PDF compatibility is also a PDF.
fn pages(data: Vec<u8>, lang: &str) -> Result<Response, String> {
    let pdf = craft_pdf::open(Arc::new(data), None).map_err(|e| format!("PDF open error: {e}"))?;
    let total = pdf.pages().len();
    let mut frames = Vec::new();
    for (i, page) in pdf.pages().iter().take(MOST_PAGES).enumerate() {
        let (w, h) = page.render_dimensions();
        // A very tall page is not given more pixels than a wide one.
        let scale = (WIDTH / w.max(1.0)).min(WIDTH * 2.0 / h.max(1.0));
        let options = Options {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..Options::default()
        };
        let raster = render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &options,
        )
        .map_err(|e| format!("PDF page {} render error: {e:?}", i + 1))?;
        let picture = RgbaImage::from_raw(raster.width, raster.height, raster.bytes().to_vec())
            .ok_or("Cannot draw a page")?;
        let label = (total > 1).then(|| format!("{}/{total}", i + 1));
        frames.push(image_frame("design", i, picture.into(), label)?);
    }
    let mut blocks = vec![PreviewBlock::field(
        tr(lang, "File", "Archivo"),
        "Illustrator",
    )];
    if total > 1 {
        let label = tr(lang, "Artboards", "Mesas de trabajo");
        blocks.push(PreviewBlock::field(label, total.to_string()));
    }
    if total > frames.len() {
        let shown = frames.len();
        let text = match lang {
            "es" => format!("Se muestran {shown} de {total}."),
            _ => format!("{shown} of {total} are shown."),
        };
        blocks.push(PreviewBlock::note(text));
    }
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn colors(ext: &str, data: &[u8], lang: &str) -> Result<Response, String> {
    // Aseprite also names its drawings `.ase`.
    if data.get(4..6) == Some(&[0xe0, 0xa5]) {
        return Err(tr(
            lang,
            "This is a drawing of Aseprite, not a palette. Named .aseprite, Textures and Sprites shows it",
            "Esto es un dibujo de Aseprite, no una paleta. Con el nombre .aseprite lo muestra Texturas y sprites",
        )
        .into());
    }
    let read = if ext == "ase" {
        palette::ase(data)
    } else {
        palette::aco(data)
    };
    let found =
        read.ok_or_else(|| tr(lang, "This palette is damaged", "Esta paleta está dañada"))?;
    let mut blocks = vec![PreviewBlock::field(
        tr(lang, "Colors", "Colores"),
        found.len().to_string(),
    )];
    for color in &found {
        let code = palette::hex(color.rgb);
        let line = if color.name.is_empty() {
            code
        } else {
            format!("{code}  {}", color.name)
        };
        blocks.push(PreviewBlock::text(line));
    }
    let frames = if found.is_empty() {
        Vec::new()
    } else {
        let picture = palette::picture(&found).into();
        vec![image_frame("design", 0, picture, None)?]
    };
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use base64::Engine;
    use image::{ImageFormat, RgbImage};

    use super::*;

    fn encoded(format: ImageFormat, width: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbImage::from_pixel(width, 2, image::Rgb([0, 160, 0]))
            .write_to(&mut out, format)
            .unwrap();
        out.into_inner()
    }

    fn of(name: &str, data: &[u8]) -> Response {
        shown(Path::new(name), data.to_vec(), "en").unwrap()
    }

    fn widths(response: &Response) -> Vec<u32> {
        response.frames.iter().map(|f| f.width).collect()
    }

    #[test]
    fn sketch_and_figma_show_the_picture_they_carry_and_say_so() {
        for (name, entry) in [
            ("a.sketch", "previews/preview.png"),
            ("a.fig", "thumbnail.png"),
        ] {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(entry, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&encoded(ImageFormat::Png, 5)).unwrap();
            let shown = of(name, &zip.finish().unwrap().into_inner());
            assert_eq!(widths(&shown), [5]);
            assert!(format!("{:?}", shown.blocks).contains("saved inside"));
        }
        let none = of("a.fig", b"fig-kiwi\0\0");
        assert!(none.frames.is_empty());
        assert!(format!("{:?}", none.blocks).contains("no picture"));
    }

    #[test]
    fn the_thumbnails_of_adobe_come_out_bigger_first() {
        let xmp = |width| {
            let text =
                base64::engine::general_purpose::STANDARD.encode(encoded(ImageFormat::Jpeg, width));
            let (a, b) = text.split_at(8);
            format!("junk<xmpGImg:image>{a}&#xA;{b}</xmpGImg:image>")
        };
        let data = [xmp(3), xmp(9), xmp(3)].concat();
        assert_eq!(widths(&of("a.indd", data.as_bytes())), [9, 3]);
        assert_eq!(widths(&of("a.eps", data.as_bytes())), [9]);
    }

    #[test]
    fn an_eps_shows_its_tiff_or_its_preview_in_text() {
        let tiff = encoded(ImageFormat::Tiff, 7);
        let mut dos = b"\xc5\xd0\xd3\xc6".to_vec();
        dos.extend(
            [0u32, 0, 0, 0, 32, tiff.len() as u32]
                .map(u32::to_le_bytes)
                .concat(),
        );
        dos.resize(32, 0);
        dos.extend(tiff);
        assert_eq!(widths(&of("a.eps", &dos)), [7]);
        let text = b"%!PS\n%%BeginPreview: 8 2 1 2\n%FF\n%00\n%%EndPreview\n";
        let picture = inside::eps_epsi(text).unwrap().to_luma8();
        assert_eq!(picture.get_pixel(0, 0).0, [0]);
        assert_eq!(picture.get_pixel(0, 1).0, [255]);
        assert!(of("a.eps", b"%!PS\nshowpage\n").frames.is_empty());
    }

    #[test]
    fn a_palette_shows_its_colors_and_aseprite_is_told_apart() {
        let shown = of("a.ase", &palette::tests::exchange());
        assert_eq!(shown.frames.len(), 1);
        assert!(format!("{:?}", shown.blocks).contains("#00FF00  Kiwi"));
        let sprite = [0, 0, 0, 0, 0xe0, 0xa5, 0, 0];
        assert!(super::shown(Path::new("a.ase"), sprite.to_vec(), "en").is_err());
    }
}
