#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! The text inside pictures and scanned documents, read on this computer.

mod find;
mod read;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render as render_page};
use ferret_plugin_sdk::{
    Host, Overlay, Params, Response, TextBox, free_name, run_plugin, save_new, tr, trn,
};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};

use find::Told;
use read::Reader;

const MAX_PAGES: usize = 50;
/// Width of a page of a PDF to read it: about 200 dots per inch.
const PAGE_WIDTH: f32 = 1650.0;
/// A photo is not larger; a small file that says it is could take all the memory.
const MAX_PIXELS: u64 = 120_000_000;

fn main() {
    run_plugin(&["action/run"], |_, params| run(params));
}

fn run(params: &Params) -> Result<Response, String> {
    let host = &params.ferret;
    let reader = Reader::new()?;
    match params.action.as_str() {
        "show" => show(&reader, &params.paths, host),
        "save" => save(&reader, &params.paths, host),
        other => Err(format!("Unknown action: {other}")),
    }
}

fn show(reader: &Reader, paths: &[PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let mut out = String::new();
    for (i, path) in paths.iter().enumerate() {
        let text = text_of(reader, path, host, (i, paths.len()));
        // One that cannot be read does not lose the others.
        if paths.len() == 1 {
            let told = text.and_then(|t| {
                if t.text.is_empty() {
                    Err(nothing(lang).into())
                } else {
                    Ok(t)
                }
            });
            let told = told?;
            // A Ferret that can marks the lines on the picture, to select them there.
            let marks = host.can("overlay") && !told.places.is_empty();
            return Ok(Response {
                overlay: marks.then(|| over(told.places)),
                text: Some(told.text),
                actions: vec!["save".into()],
                ..Default::default()
            });
        }
        let text = text.map_or_else(|e| format!("({e})"), |t| t.text);
        out.push_str(&format!("── {} ──\n\n", name(path)));
        if text.is_empty() {
            out.push_str(&format!("({})", nothing(lang)));
        }
        out.push_str(&text);
        out.push_str("\n\n");
    }
    Ok(Response {
        text: Some(out.trim_end().to_owned()),
        actions: vec!["save".into()],
        ..Default::default()
    })
}

fn over(places: Vec<([f32; 4], String)>) -> Overlay {
    Overlay {
        scale: None,
        boxes: places
            .into_iter()
            .map(|(area, text)| TextBox { area, text })
            .collect(),
    }
}

fn nothing(lang: &str) -> &'static str {
    tr(lang, "No text was found", "No se ha encontrado texto")
}

fn save(reader: &Reader, paths: &[PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let mut saved = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        let text = text_of(reader, path, host, (i, paths.len()))?.text;
        if text.is_empty() {
            return Err(format!("{}: {}", name(path), nothing(lang)));
        }
        let file = free_name(&path.with_extension("txt"));
        save_new(&file, format!("{text}\n").as_bytes())?;
        saved.push(name(&file));
    }
    Ok(Response {
        message: Some(match saved.as_slice() {
            [one] => format!("{} {one}", tr(lang, "Saved as", "Guardado como")),
            _ => trn(
                lang,
                saved.len(),
                ("file saved", "files saved"),
                ("archivo guardado", "archivos guardados"),
            ),
        }),
        refresh: true,
        ..Default::default()
    })
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The text of a file, the first number of `turn` of as many as the second. Only that of a
/// picture has its places.
fn text_of(
    reader: &Reader,
    path: &Path,
    host: &Host,
    turn: (usize, usize),
) -> Result<Told, String> {
    let lang = host.language.as_str();
    let done = |part: f32| Some((turn.0 as f32 + part) / turn.1 as f32);
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if ext != "pdf" {
        // How long one picture takes is not known.
        host.progress(done(0.0).filter(|_| turn.1 > 1), &name(path));
        return reader.text(&picture(path)?);
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let pdf = craft_pdf::open(Arc::new(bytes), None).map_err(|e| format!("{}: {e}", name(path)))?;
    let pages = pdf.pages();
    let total = pages.len();
    let cache = RenderCache::new();
    let mut out = String::new();
    let count = total.min(MAX_PAGES);
    for (i, page) in pages.iter().take(MAX_PAGES).enumerate() {
        host.progress(
            done(i as f32 / count as f32),
            &format!(
                "{} · {} {}/{count}",
                name(path),
                tr(lang, "Page", "Página"),
                i + 1
            ),
        );
        let scale = (PAGE_WIDTH / page.render_dimensions().0.max(1.0)).clamp(0.5, 4.0);
        let opts = RasterOptions {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        let raster = render_page(page, &cache, &InterpreterSettings::default(), &opts)
            .map_err(|e| format!("{} {}: {e:?}", tr(lang, "Page", "Página"), i + 1))?;
        let rgb = raster
            .bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]]);
        let img = RgbImage::from_raw(raster.width, raster.height, rgb.collect());
        let text = reader.text(&img.ok_or("Damaged page")?)?.text;
        if total > 1 {
            out.push_str(&format!("— {} {} —\n\n", tr(lang, "Page", "Página"), i + 1));
        }
        out.push_str(&text);
        out.push_str("\n\n");
    }
    if total > MAX_PAGES {
        out.push_str(&match lang {
            "es" => format!("(Solo las primeras {MAX_PAGES} de {total} páginas)"),
            _ => format!("(Only the first {MAX_PAGES} of {total} pages)"),
        });
    }
    Ok(Told {
        text: out.trim().to_owned(),
        places: Vec::new(),
    })
}

/// A picture as it is seen: turned as the camera says, and over white.
fn picture(path: &Path) -> Result<RgbImage, String> {
    let fail = |e: String| format!("{}: {e}", name(path));
    let reader = ImageReader::open(path)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| fail(e.to_string()))?;
    let mut decoder = reader.into_decoder().map_err(|e| fail(e.to_string()))?;
    let (w, h) = decoder.dimensions();
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err(fail("the picture is too large".into()));
    }
    let turned = decoder.orientation().map_err(|e| fail(e.to_string()))?;
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| fail(e.to_string()))?;
    img.apply_orientation(turned);
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    let rgba = img.into_rgba8();
    Ok(RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let over = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
        image::Rgb([over(r), over(g), over(b)])
    }))
}
