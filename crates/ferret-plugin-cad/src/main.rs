#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! CAD plans (DXF and DWG): the drawing and each of its sheets, as CADCraft draws them.
use std::path::Path;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, EntityKind, EntityStore, Space};
use cadcraft_geom::Bounds2;
use cadcraft_io::dwg_worker;
use cadcraft_render::raster::{RasterOptions, View, render};
use cadcraft_render::{Kind, Options, build, paper};
use ferret_plugin_sdk::{Response, draw_pages, paged_text, run_plugin, tr};
use image::{DynamicImage, RgbaImage};

const MAX_BYTES: u64 = 200 << 20;
const MAX_SHEETS: usize = 11;
/// The longest side of a page, and the shortest, in pixels.
const LONG: f64 = 1600.0;
const SHORT: f64 = 240.0;
const PAPER: Rgb = Rgb(255, 255, 255);

fn main() {
    // A DWG is read in another process, so that a damaged one cannot take this one down.
    if let Some(code) = dwg_worker::serve_if_asked() {
        std::process::exit(code);
    }
    dwg_worker::use_own_worker();
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        preview(path, params.dark, &params.ferret.language)
    });
}

fn preview(path: &Path, dark: bool, lang: &str) -> Result<Response, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    let size = std::fs::metadata(path).map_err(|e| fail(e.to_string()))?;
    if size.len() > MAX_BYTES {
        let why = tr(
            lang,
            "it is too large to show",
            "es demasiado grande para verlo",
        );
        return Err(fail(why.into()));
    }
    let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    let drawing = cadcraft_io::read(&bytes, path).map_err(|e| fail(e.to_string()))?;

    let mut pages = Vec::new();
    if !drawing.model.is_empty() {
        let name = tr(lang, "Drawing", "Dibujo").to_owned();
        pages.push((Space::Model, name, &drawing.model));
    }
    // A sheet nobody drew on has at most its own frame.
    let mut sheets: Vec<_> = drawing
        .layouts
        .iter()
        .filter(|l| used(&l.entities))
        .collect();
    sheets.sort_by_key(|l| l.tab_order);
    let total = pages.len() + sheets.len();
    for sheet in sheets.into_iter().take(MAX_SHEETS) {
        let name = format!("{} {}", tr(lang, "Sheet", "Lámina"), sheet.name);
        pages.push((Space::Paper(sheet.name.clone()), name, &sheet.entities));
    }
    if pages.is_empty() {
        let why = tr(lang, "it has nothing drawn", "no tiene nada dibujado");
        return Err(fail(why.into()));
    }

    let mut frames = draw_pages("cad", pages.len(), |i| {
        let (space, ..) = pages.get(i).ok_or("Cannot draw a page")?;
        draw(&drawing, space, dark)
    })?;
    for (i, (frame, page)) in frames.iter_mut().zip(&pages).enumerate() {
        frame.label = Some(format!("{} · {}/{total}", page.1, i + 1));
    }
    Ok(Response {
        text: Some(paged_text(pages.iter().map(|p| words(p.2))))
            .filter(|t| t.chars().any(char::is_alphanumeric)),
        frames,
        total_pages: u32::try_from(total).ok(),
        ..Default::default()
    })
}

/// Whether there is something besides the window through which the drawing is seen.
fn used(sheet: &EntityStore) -> bool {
    let windows = sheet
        .iter()
        .filter(|e| matches!(e.kind, EntityKind::Viewport(_)))
        .count();
    // The first one is the sheet itself.
    windows > 1 || sheet.len() > windows
}

fn draw(drawing: &Drawing, space: &Space, dark: bool) -> Result<DynamicImage, String> {
    let options = Options {
        transparency: true,
        ..Options::default()
    };
    let mut list = build(drawing, space, &options);
    let mut area = list.bounds;
    let mut background = if dark {
        RasterOptions::DARK_BACKGROUND
    } else {
        PAPER
    };
    if let Space::Paper(name) = space {
        background = PAPER;
        if let Some(sheet) = paper::sheet(drawing, name) {
            area = area.union(&sheet.bounds());
        }
    }
    if background == PAPER {
        // Yellow and cyan are meant for a black screen: over white they are not seen.
        for line in list
            .prims
            .iter_mut()
            .filter(|p| p.kind == Kind::Polyline && !p.aci7)
        {
            line.color = inked(line.color);
        }
    }
    let view = frame(&area);
    let options = RasterOptions {
        background,
        ..RasterOptions::default()
    };
    let map = render(&list, &view, &options).ok_or("Cannot draw a page")?;
    // Over a solid background nothing is left to see through.
    RgbaImage::from_raw(map.width(), map.height(), map.take())
        .map(DynamicImage::ImageRgba8)
        .ok_or_else(|| "Cannot draw a page".into())
}

/// The same colour, dark enough to be read over white.
fn inked(color: Rgb) -> Rgb {
    const MOST: f64 = 0.55;
    let light = color.luma();
    if light <= MOST {
        return color;
    }
    let less = |c: u8| (f64::from(c) * MOST / light).round() as u8;
    Rgb(less(color.0), less(color.1), less(color.2))
}

/// A picture with the shape of the drawing, and a little air around.
fn frame(area: &Bounds2) -> View {
    let (w, h) = (area.width(), area.height());
    let (w, h) = if area.is_empty() || !w.is_finite() || !h.is_finite() {
        (1.0, 1.0)
    } else {
        (w.max(1e-9), h.max(1e-9))
    };
    let scale = LONG / w.max(h);
    let side = |v: f64| (v * scale).clamp(SHORT, LONG).round() as u32;
    View::fit(area, side(w), side(h), 0.04)
}

/// The texts of a page, to find words in it.
fn words(entities: &EntityStore) -> String {
    let mut out = String::new();
    for e in entities.iter() {
        let line = match &e.kind {
            EntityKind::Text(t) => t.value.clone(),
            EntityKind::MText(t) => cadcraft_fonts::plain_mtext(&t.contents),
            EntityKind::Insert(i) => {
                let seen = i.attribs.iter().filter(|a| !a.invisible);
                seen.map(|a| a.text.value.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            _ => continue,
        };
        if !line.trim().is_empty() {
            out.push_str(line.trim());
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "0\nSECTION\n2\nENTITIES\n\
        0\nLINE\n8\n0\n10\n0\n20\n0\n11\n200\n21\n0\n\
        0\nCIRCLE\n8\n0\n10\n100\n20\n50\n40\n40\n\
        0\nTEXT\n8\n0\n10\n10\n20\n80\n40\n8\n1\nKitchen\n\
        0\nENDSEC\n0\nEOF\n";

    #[test]
    fn a_plan_is_drawn_with_its_shape_and_its_words() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("plan.dxf");
        std::fs::write(&file, PLAN).unwrap();
        let shown = preview(&file, false, "es").unwrap();
        assert_eq!(shown.frames.len(), 1);
        let frame = &shown.frames[0];
        assert!(
            frame.width > frame.height && frame.width == 1600,
            "{frame:?}"
        );
        assert!(frame.label.as_deref().unwrap().starts_with("Dibujo"));
        assert!(shown.text.unwrap().contains("Kitchen"));
        // White paper with dark lines, and the other way round.
        let ink = |path: &Path| {
            let img = image::open(path).unwrap().into_luma8();
            let dark = img.pixels().filter(|p| p.0[0] < 128).count();
            dark as f64 / f64::from(img.width() * img.height())
        };
        assert!((0.0001..0.2).contains(&ink(&frame.path)));
        let night = preview(&file, true, "es").unwrap();
        assert!(ink(&night.frames[0].path) > 0.8);
    }

    #[test]
    fn what_is_not_a_plan_says_so() {
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in [
            ("a.dxf", "hello"),
            ("b.dwg", "AC1032 nothing"),
            ("c.dxf", ""),
        ] {
            let file = dir.path().join(name);
            std::fs::write(&file, body).unwrap();
            assert!(preview(&file, false, "en").is_err(), "{name}");
        }
    }
}
