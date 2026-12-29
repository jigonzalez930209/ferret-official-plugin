#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! The text inside pictures and scanned documents, read on this computer.

mod alphabet;
mod cells;
mod find;
mod read;
mod searchable;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render as render_page};
use ferret_plugin_sdk::{
    Host, Overlay, Params, Response, TextBox, data_dir, free_name, run_plugin, save_new, tr, trn,
};
use image::{DynamicImage, ImageDecoder, ImageReader, RgbImage};

use alphabet::Alphabet;
use ferret_plugin_table::{Table, beside, to_xlsx};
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
    let lang = host.language.as_str();
    // Without a folder of its own, as in an older Ferret, there is only the Latin alphabet.
    let folder = data_dir().ok().filter(|_| host.can("choices"));
    let folder = folder.as_deref();
    let alphabets = match (params.action.as_str(), folder) {
        ("alphabets", Some(folder)) => return Ok(alphabet::choose(folder, false, lang)),
        ("show-with", Some(folder)) => {
            let id = params.target.as_deref().unwrap_or_default();
            let chosen = Alphabet::of(id).ok_or("Unknown alphabet")?;
            chosen.ready(folder, host)?;
            alphabet::remember(folder, chosen, &params.paths);
            vec![chosen]
        }
        (_, Some(folder)) => alphabet::for_these(folder, &params.paths),
        _ => vec![Alphabet::latin()],
    };
    let mut files = Vec::new();
    for one in alphabets {
        let file = match folder {
            Some(folder) => one.ready(folder, host)?,
            None => None,
        };
        files.push((one, file));
    }
    let reader = Reader::new(&files)?;
    match params.action.as_str() {
        "show" | "show-with" => show(&reader, &params.paths, host, folder),
        "save" => save(&reader, &params.paths, host),
        "pdf" => searchable(&reader, &params.paths, host),
        "table" => tables(&reader, &params.paths, host),
        other => Err(format!("Unknown action: {other}")),
    }
}

/// With a `folder` for them, the other alphabets are offered.
fn show(
    reader: &Reader,
    paths: &[PathBuf],
    host: &Host,
    folder: Option<&Path>,
) -> Result<Response, String> {
    let lang = host.language.as_str();
    let mut out = String::new();
    for (i, path) in paths.iter().enumerate() {
        let text = text_of(reader, path, host, (i, paths.len()));
        // One that cannot be read does not lose the others.
        if paths.len() == 1 {
            let told = text?;
            if told.text.is_empty() {
                return match folder {
                    Some(folder) => Ok(alphabet::choose(folder, true, lang)),
                    None => Err(nothing(lang).into()),
                };
            }
            let table = cells::of(&told).is_some();
            // A Ferret that can marks the lines on the picture, to select them there.
            let marks = host.can("overlay") && !told.places.is_empty();
            return Ok(Response {
                overlay: marks.then(|| over(told.places)),
                text: Some(told.text),
                actions: offered(table, folder.is_some()),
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
        actions: offered(false, folder.is_some()),
        ..Default::default()
    })
}

fn offered(table: bool, others: bool) -> Vec<String> {
    let table = table.then_some("table");
    let others = others.then_some("alphabets");
    let all = ["save", "pdf"].into_iter().chain(table).chain(others);
    all.map(Into::into).collect()
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Each PDF with its text under it, and all the pictures together as the pages of another.
fn searchable(reader: &Reader, paths: &[PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let (pdfs, pictures): (Vec<_>, Vec<_>) = paths.iter().partition(|p| is_pdf(p));
    let (mut saved, mut notes) = (Vec::new(), Vec::new());
    for (i, path) in pdfs.iter().enumerate() {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", name(path)))?;
        let mut doc = searchable::open(&bytes, lang).map_err(|e| format!("{}: {e}", name(path)))?;
        let mut told = BTreeMap::new();
        let total = pages(
            path,
            bytes,
            host,
            (i, paths.len()),
            // One with its letters does not need them twice.
            |page| !searchable::has_text(&doc, page as u32 + 1),
            |page, img| {
                told.insert(page as u32 + 1, reader.text(img)?);
                Ok(())
            },
        )?;
        told.retain(|_, t| !t.places.is_empty());
        if told.is_empty() {
            let why = tr(
                lang,
                "Its text can be selected already, or there is none",
                "Su texto ya se puede seleccionar, o no tiene",
            );
            notes.push(format!("{}: {why}", name(path)));
            continue;
        }
        if total > MAX_PAGES {
            notes.push(format!("{}: {}", name(path), only_first(total, lang)));
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let what = tr(lang, "with text", "con texto");
        let to = free_name(&path.with_file_name(format!("{stem} ({what}).pdf")));
        save_new(&to, &searchable::write_in(&mut doc, &told)?)?;
        saved.push(name(&to));
    }
    if let Some(first) = pictures.first() {
        let (mut sheets, mut told) = (searchable::Sheets::default(), BTreeMap::new());
        for (i, path) in pictures.iter().enumerate() {
            let done = (pdfs.len() + i) as f32 / paths.len() as f32;
            host.progress((paths.len() > 1).then_some(done), &name(path));
            let img = picture(path)?;
            told.insert(i as u32 + 1, reader.text(&img)?);
            sheets
                .push(path, &img)
                .map_err(|e| format!("{}: {e}", name(path)))?;
        }
        if told.values().all(|t| t.places.is_empty()) {
            notes.push(nothing(lang).into());
        } else {
            let to = free_name(&first.with_extension("pdf"));
            save_new(&to, &searchable::write_in(&mut sheets.document(), &told)?)?;
            saved.push(name(&to));
        }
    }
    if saved.is_empty() {
        return Err(notes.join("\n"));
    }
    Ok(Response {
        message: Some(saved_as(&saved, lang)),
        text: (!notes.is_empty()).then(|| notes.join("\n")),
        refresh: true,
        ..Default::default()
    })
}

/// The tables of a picture or of the pages of a PDF, each in a sheet of a workbook.
fn tables(reader: &Reader, paths: &[PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let [path] = paths else {
        return Err(tr(lang, "Select only one file", "Selecciona un solo archivo").into());
    };
    let told = read_all(reader, path, host, (0, 1))?.0;
    let found: Vec<(String, Table)> = told
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let page = format!("{} {}", tr(lang, "Page", "Página"), i + 1);
            Some((page, cells::of(t)?))
        })
        .collect();
    if found.is_empty() {
        return Err(tr(lang, "There is no table in it", "No hay ninguna tabla").into());
    }
    let found: Vec<(String, &Table)> = found.iter().map(|(n, t)| (n.clone(), t)).collect();
    let folder = path.parent().unwrap_or(Path::new("."));
    beside(path, "xlsx", &to_xlsx(&found, folder)?, lang)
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
        message: Some(saved_as(&saved, lang)),
        refresh: true,
        ..Default::default()
    })
}

fn saved_as(saved: &[String], lang: &str) -> String {
    match saved {
        [one] => format!("{} {one}", tr(lang, "Saved as", "Guardado como")),
        _ => trn(
            lang,
            saved.len(),
            ("file saved", "files saved"),
            ("archivo guardado", "archivos guardados"),
        ),
    }
}

fn only_first(total: usize, lang: &str) -> String {
    match lang {
        "es" => format!("(Solo las primeras {MAX_PAGES} de {total} páginas)"),
        _ => format!("(Only the first {MAX_PAGES} of {total} pages)"),
    }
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
    let (mut told, total) = read_all(reader, path, host, turn)?;
    if !is_pdf(path) {
        return Ok(told.pop().unwrap_or_default());
    }
    let mut out = String::new();
    for (i, page) in told.iter().enumerate() {
        if total > 1 {
            out.push_str(&format!("— {} {} —\n\n", tr(lang, "Page", "Página"), i + 1));
        }
        out.push_str(&page.text);
        out.push_str("\n\n");
    }
    if total > MAX_PAGES {
        out.push_str(&only_first(total, lang));
    }
    Ok(Told {
        text: out.trim().to_owned(),
        places: Vec::new(),
    })
}

/// What each page says, and how many there are in all.
fn read_all(
    reader: &Reader,
    path: &Path,
    host: &Host,
    turn: (usize, usize),
) -> Result<(Vec<Told>, usize), String> {
    if !is_pdf(path) {
        // How long one picture takes is not known.
        let done = turn.0 as f32 / turn.1 as f32;
        host.progress((turn.1 > 1).then_some(done), &name(path));
        return Ok((vec![reader.text(&picture(path)?)?], 1));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut told = Vec::new();
    let every = |_| true;
    let total = pages(path, bytes, host, turn, every, |_, img| {
        told.push(reader.text(img)?);
        Ok(())
    })?;
    Ok((told, total))
}

/// Draws the first pages of a PDF, those that are wanted. Gives how many it has.
fn pages(
    path: &Path,
    bytes: Vec<u8>,
    host: &Host,
    turn: (usize, usize),
    wanted: impl Fn(usize) -> bool,
    mut each: impl FnMut(usize, &RgbImage) -> Result<(), String>,
) -> Result<usize, String> {
    let lang = host.language.as_str();
    let pdf = craft_pdf::open(Arc::new(bytes), None).map_err(|e| format!("{}: {e}", name(path)))?;
    let pages = pdf.pages();
    let total = pages.len();
    let cache = RenderCache::new();
    let count = total.min(MAX_PAGES);
    for (i, page) in pages.iter().take(MAX_PAGES).enumerate() {
        if !wanted(i) {
            continue;
        }
        let word = tr(lang, "Page", "Página");
        host.progress(
            Some((turn.0 as f32 + i as f32 / count as f32) / turn.1 as f32),
            &format!("{} · {word} {}/{count}", name(path), i + 1),
        );
        let scale = (PAGE_WIDTH / page.render_dimensions().0.max(1.0)).clamp(0.5, 4.0);
        let opts = RasterOptions {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        let raster = render_page(page, &cache, &InterpreterSettings::default(), &opts)
            .map_err(|e| format!("{word} {}: {e:?}", i + 1))?;
        let rgb = raster
            .bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]]);
        let img = RgbImage::from_raw(raster.width, raster.height, rgb.collect());
        each(i, &img.ok_or("Damaged page")?)?;
    }
    Ok(total)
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
