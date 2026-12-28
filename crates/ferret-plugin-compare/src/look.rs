//! What changes in what is seen: two pictures, or the pages of two PDFs.
use std::io::Cursor;
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options, RenderCache, render};
use craft_pdf::syntax::Pdf;
use ferret_plugin_sdk::{Host, PreviewBlock, Response, image_frame, tr};
use image::{ImageReader, Limits, Rgba, RgbaImage, imageops};

/// A smaller change of a color is not seen: it comes from saving the picture again.
const SEEN: u8 = 24;
/// The longest side of what is shown.
const SIDE: u32 = 1200;
/// Pages that are looked at, and those that are shown.
const MAX_PAGES: usize = 200;
const MAX_SHOWN: usize = 12;
const PAGE: f32 = 900.0;

/// The two of them, if both are pictures.
pub fn pictures(old: &[u8], new: &[u8]) -> Option<Result<[RgbaImage; 2], String>> {
    let kind = |bytes: &[u8]| image::guess_format(bytes).ok();
    kind(old).zip(kind(new))?;
    let read = |bytes: &[u8]| {
        let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
        let mut reader = reader.map_err(|e| e.to_string())?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(1 << 30);
        reader.limits(limits);
        // As it is seen: a photo may be saved lying down.
        let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        let turned = image::ImageDecoder::orientation(&mut decoder).ok();
        let mut picture = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        if let Some(turned) = turned {
            picture.apply_orientation(turned);
        }
        Ok::<_, String>(picture.into_rgba8())
    };
    Some(read(old).and_then(|a| Ok([a, read(new)?])))
}

/// How many of each thousand pixels change, and a picture where those are red.
fn change(old: &RgbaImage, new: &RgbaImage) -> (f64, RgbaImage) {
    let (w, h) = new.dimensions();
    let mut count = 0u64;
    let out = RgbaImage::from_fn(w, h, |x, y| {
        // Over white, as on paper: what cannot be seen has any color.
        let over = |p: Option<&Rgba<u8>>| {
            let [r, g, b, a] = p.map_or([255, 255, 255, 0], |p| p.0);
            [r, g, b].map(|c| {
                let a = u32::from(a);
                ((u32::from(c) * a + 255 * (255 - a)) / 255) as u8
            })
        };
        let there = old.get_pixel_checked(x, y);
        let (a, b) = (over(there), over(new.get_pixel_checked(x, y)));
        if a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= SEEN) {
            let gray = (b.iter().map(|c| u32::from(*c)).sum::<u32>() / 3) as u8;
            let pale = 255 - (255 - gray) / 4;
            return Rgba([pale, pale, pale, 255]);
        }
        count += 1;
        Rgba([229, 34, 34, 255])
    });
    let all = (f64::from(w) * f64::from(h)).max(1.0);
    (count as f64 / all, out)
}

fn percent(part: f64, lang: &str) -> String {
    let text = match part * 100.0 {
        p if p < 0.01 => "< 0.01".to_owned(),
        p if p < 10.0 => format!("{}", (p * 100.0).round() / 100.0),
        p => format!("{}", p.round()),
    };
    let text = if lang.starts_with("es") {
        text.replace('.', ",")
    } else {
        text
    };
    format!("{text} %")
}

/// Smaller, to be shown, with its name over it.
fn show(out: &mut Response, title: &str, picture: RgbaImage) -> Result<(), String> {
    let mut picture = image::DynamicImage::from(picture);
    if picture.width().max(picture.height()) > SIDE {
        picture = picture.thumbnail(SIDE, SIDE);
    }
    let place = out.frames.len();
    out.frames
        .push(image_frame("compare", place, picture, None)?);
    out.blocks.push(PreviewBlock::heading(2, title));
    out.blocks.push(PreviewBlock::Picture {
        frame: place as u32,
        text: title.to_owned(),
    });
    Ok(())
}

pub fn compare([old, new]: &[RgbaImage; 2], host: &Host, out: &mut Response) -> Result<(), String> {
    let lang = host.language.as_str();
    let size = |p: &RgbaImage| format!("{} × {} px", p.width(), p.height());
    let field = |en, es, value: String| PreviewBlock::field(tr(lang, en, es), value);
    let mut other = None;
    if old.dimensions() != new.dimensions() {
        let both = format!("{} → {}", size(old), size(new));
        out.blocks.push(field("Size", "Tamaño", both));
        let shape = |p: &RgbaImage| f64::from(p.width()) / f64::from(p.height().max(1));
        // The same one, larger or smaller.
        if (shape(old) / shape(new) - 1.0).abs() < 0.01 {
            let (w, h) = new.dimensions();
            other = Some(imageops::resize(old, w, h, imageops::FilterType::Triangle));
        }
    }
    let (part, picture) = change(other.as_ref().unwrap_or(old), new);
    if part == 0.0 {
        out.blocks.push(PreviewBlock::note(tr(
            lang,
            "The two pictures look the same. Only the file is different.",
            "Las dos imágenes se ven iguales. Solo cambia el archivo.",
        )));
        return Ok(());
    }
    let label = field("It changes in", "Cambia en", percent(part, lang));
    out.blocks.push(label);
    if !host.can("picture") {
        out.blocks.push(PreviewBlock::note(tr(
            lang,
            "To see where, Ferret 0.35 or newer is needed.",
            "Para ver dónde hace falta Ferret 0.35 o más nuevo.",
        )));
        return Ok(());
    }
    let title = tr(lang, "What changes, in red", "Lo que cambia, en rojo");
    show(out, title, picture)?;
    show(out, tr(lang, "The older", "La más antigua"), old.clone())?;
    show(out, tr(lang, "The newer", "La más nueva"), new.clone())
}

fn page(pdf: &Pdf, place: usize) -> Option<RgbaImage> {
    let page = pdf.pages().get(place)?;
    let (w, h) = page.render_dimensions();
    let by = PAGE / w.max(h).max(1.0);
    let options = Options {
        scale: [by, by],
        size: Some([(w * by).ceil() as u32, (h * by).ceil() as u32]),
        background: [255, 255, 255, 255],
        ..Options::default()
    };
    let settings = InterpreterSettings::default();
    let drawn = render(page, &RenderCache::new(), &settings, &options).ok()?;
    RgbaImage::from_raw(drawn.width, drawn.height, drawn.bytes().to_vec())
}

/// The pages of two PDFs that do not look the same, each one with the one of its number.
pub fn pages(old: &[u8], new: &[u8], host: &Host, out: &mut Response) -> Result<(), String> {
    if !old.starts_with(b"%PDF") || !new.starts_with(b"%PDF") {
        return Ok(());
    }
    let lang = host.language.as_str();
    let open = |bytes: &[u8]| craft_pdf::open(Arc::new(bytes.to_vec()), None).ok();
    let (Some(old), Some(new)) = (open(old), open(new)) else {
        return Ok(());
    };
    let (before, after) = (old.pages().len(), new.pages().len());
    let both = before.min(after).min(MAX_PAGES);
    let threads = std::thread::available_parallelism().map_or(2, usize::from);
    let threads = threads.clamp(1, 6).min(both.max(1));
    let one = |place: usize| {
        let (part, picture) = change(&page(&old, place)?, &page(&new, place)?);
        (part > 0.0).then_some((place, part, picture))
    };
    let mut found = Vec::new();
    // By groups, so that the pictures that are not shown are not kept.
    for first in (0..both).step_by(threads) {
        host.progress(Some(first as f32 / both as f32), "");
        let group = std::thread::scope(|scope| {
            let one = &one;
            let group = first..(first + threads).min(both);
            let works: Vec<_> = group.map(|i| scope.spawn(move || one(i))).collect();
            let done = works.into_iter().map(|w| w.join().ok().flatten());
            done.collect::<Vec<_>>()
        });
        for (place, part, picture) in group.into_iter().flatten() {
            let picture = (found.len() < MAX_SHOWN).then_some(picture);
            found.push((place, part, picture));
        }
    }
    let title = tr(lang, "How the pages look", "Cómo se ven las páginas");
    out.blocks.push(PreviewBlock::heading(1, title));
    if before != after {
        let label = tr(lang, "Pages", "Páginas");
        let count = format!("{before} → {after}");
        out.blocks.push(PreviewBlock::field(label, count));
    }
    if found.is_empty() {
        out.blocks.push(PreviewBlock::note(tr(
            lang,
            "The pages that both have look the same.",
            "Las páginas que tienen los dos se ven iguales.",
        )));
    }
    let word = tr(lang, "Page", "Página");
    let rows = found
        .iter()
        .map(|(place, part, _)| vec![(place + 1).to_string(), percent(*part, lang)]);
    let rows: Vec<_> = rows.collect();
    if !rows.is_empty() {
        out.blocks.push(PreviewBlock::Table {
            title: None,
            headers: vec![word.into(), tr(lang, "It changes in", "Cambia en").into()],
            rows,
        });
    }
    if host.can("picture") {
        for (place, _, picture) in found {
            if let Some(picture) = picture {
                show(out, &format!("{word} {}", place + 1), picture)?;
            }
        }
    }
    if before.min(after) > MAX_PAGES {
        let first = tr(
            lang,
            "Only the first pages were looked at:",
            "Solo se han mirado las primeras páginas:",
        );
        out.blocks
            .push(PreviewBlock::note(format!("{first} {MAX_PAGES}")));
    }
    Ok(())
}
