#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! CAD plans (DXF and DWG): the drawing and each of its sheets, as CADCraft draws them.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, EntityKind, EntityStore, Layer, Space};
use cadcraft_geom::Bounds2;
use cadcraft_io::dwg_worker;
use cadcraft_io::pdf::{PdfOptions, pdf_sheets};
use cadcraft_render::raster::{RasterOptions, View, render};
use cadcraft_render::{Kind, Options, build, paper};
use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Overlay, Params, Response, Scale, draw_pages,
    free_name, paged_text, run_plugin, save_new, tr,
};
use image::{DynamicImage, RgbaImage};

const MAX_BYTES: u64 = 200 << 20;
const MAX_SHEETS: usize = 11;
/// Layers to choose from.
const MAX_LAYERS: usize = 60;
/// The longest side of a page, and the shortest, in pixels.
const LONG: f64 = 1600.0;
const SHORT: f64 = 240.0;
const PAPER: Rgb = Rgb(255, 255, 255);

fn main() {
    // The reader of DWG would rather be in another process, as a damaged one can take it down.
    // This one is already only for a file, and the sandbox does not let it start others.
    dwg_worker::allow_in_process();
    run_plugin(
        &["preview/render", "action/run"],
        |method, params| match method {
            "action/run" => save(params),
            _ => preview(params),
        },
    );
}

/// The plan, and how to say what is wrong with it.
fn open(path: &Path, lang: &str) -> Result<Drawing, String> {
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
    cadcraft_io::read(&bytes, path).map_err(|e| fail(e.to_string()))
}

/// The layers something is drawn on, by name.
fn layers(drawing: &Drawing) -> Vec<Layer> {
    let sheets = drawing.layouts.iter().map(|l| &l.entities);
    let blocks = drawing.blocks.values().map(|b| &b.entities);
    let all = std::iter::once(&drawing.model).chain(sheets).chain(blocks);
    let used: BTreeSet<String> = all
        .flat_map(|e| e.iter())
        .map(|e| e.common.layer.to_lowercase())
        .collect();
    let mut out: Vec<Layer> = drawing
        .layers
        .iter()
        .filter(|l| used.contains(&l.name.to_lowercase()))
        .cloned()
        .collect();
    out.sort_by_key(|l| l.name.to_lowercase());
    out.truncate(MAX_LAYERS);
    out
}

fn seen(layer: &Layer) -> bool {
    layer.on && !layer.frozen
}

/// What the units of a plan are called. Many plans do not say theirs.
fn unit(drawing: &Drawing) -> &'static str {
    match drawing.header.i64("INSUNITS", 0) {
        1 => "in",
        2 => "ft",
        3 => "mi",
        4 => "mm",
        5 => "cm",
        6 => "m",
        7 => "km",
        10 => "yd",
        13 => "µm",
        14 => "dm",
        _ => "u",
    }
}

fn preview(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let (dark, lang) = (params.dark, params.ferret.language.as_str());
    let fail = |e: String| format!("{}: {e}", path.display());
    let mut drawing = open(path, lang)?;
    let layers = layers(&drawing);
    let mut controls = Vec::new();
    if layers.len() > 1 && params.ferret.can("controls") {
        if let Some(OptionValue::Many(on)) = params.options.get("layers") {
            for (i, layer) in layers.iter().enumerate() {
                if let Some(layer) = drawing.layer_mut(&layer.name) {
                    layer.on = on.contains(&format!("l{i}"));
                    layer.frozen &= !layer.on;
                }
            }
        }
        let on = layers
            .iter()
            .enumerate()
            .filter(|(_, l)| drawing.layer(&l.name).is_some_and(seen));
        controls.push(Control {
            id: "layers".into(),
            kind: ControlKind::Chips,
            label: tr(lang, "Layers", "Capas").into(),
            labels: BTreeMap::new(),
            value: Some(OptionValue::Many(
                on.map(|(i, _)| format!("l{i}")).collect(),
            )),
            options: layers
                .iter()
                .enumerate()
                .map(|(i, l)| ControlOption {
                    id: format!("l{i}"),
                    label: l.name.clone(),
                    labels: BTreeMap::new(),
                })
                .collect(),
        });
    }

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

    let width = OnceLock::new();
    let mut frames = draw_pages("cad", pages.len(), |i| {
        let (space, ..) = pages.get(i).ok_or("Cannot draw a page")?;
        let (picture, wide) = draw(&drawing, space, dark)?;
        if i == 0 {
            let _ = width.set(wide);
        }
        Ok(picture)
    })?;
    // The ruler is for one picture, and each sheet has its own scale.
    let alone = matches!(pages.as_slice(), [(Space::Model, ..)]);
    let overlay = width
        .into_inner()
        .filter(|_| alone && params.ferret.can("overlay"))
        .map(|width| Overlay {
            scale: Some(Scale {
                width,
                unit: unit(&drawing).to_owned(),
            }),
            boxes: Vec::new(),
        });
    for (i, (frame, page)) in frames.iter_mut().zip(&pages).enumerate() {
        frame.label = Some(format!("{} · {}/{total}", page.1, i + 1));
    }
    Ok(Response {
        text: Some(paged_text(pages.iter().map(|p| words(p.2))))
            .filter(|t| t.chars().any(char::is_alphanumeric)),
        frames,
        controls,
        overlay,
        total_pages: u32::try_from(total).ok(),
        ..Default::default()
    })
}

/// The plan as another kind of file, next to it. The layers that are off are left out.
fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let [path] = params.paths.as_slice() else {
        return Err(tr(lang, "Choose one plan", "Elige un plano").into());
    };
    let drawing = open(path, lang)?;
    let mut sheets: Vec<_> = drawing.layouts.iter().collect();
    sheets.retain(|l| used(&l.entities));
    sheets.sort_by_key(|l| l.tab_order);
    let mut spaces: Vec<Space> = sheets
        .iter()
        .map(|l| Space::Paper(l.name.clone()))
        .collect();
    if !drawing.model.is_empty() {
        spaces.insert(0, Space::Model);
    }
    let first = spaces
        .first()
        .ok_or_else(|| tr(lang, "it has nothing drawn", "no tiene nada dibujado"))?;
    let bytes = match params.action.as_str() {
        "pdf" => {
            let title = path.file_stem().unwrap_or_default().to_string_lossy();
            let options = PdfOptions {
                title: title.into_owned(),
                // As it is shown: a wide plan on a wide page.
                landscape: None,
                ..PdfOptions::default()
            };
            pdf_sheets(&drawing, &spaces, &options).map_err(|e| e.to_string())?
        }
        "svg" => cadcraft_io::svg::export(&drawing, first).into_bytes(),
        "dxf" => cadcraft_io::write_dxf(&drawing).into_bytes(),
        other => return Err(format!("Unknown action: {other}")),
    };
    let to = free_name(&path.with_extension(&params.action));
    save_new(&to, &bytes)?;
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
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

/// The picture of a page, and how wide it is in the units of the plan.
fn draw(drawing: &Drawing, space: &Space, dark: bool) -> Result<(DynamicImage, f64), String> {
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
        .map(|p| {
            (
                DynamicImage::ImageRgba8(p),
                f64::from(view.width) / view.scale,
            )
        })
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

    fn preview(path: &Path, dark: bool, lang: &str) -> Result<Response, String> {
        super::preview(&asked(path, dark, lang))
    }

    fn asked(path: &Path, dark: bool, lang: &str) -> Params {
        let mut params = Params {
            path: Some(path.to_owned()),
            paths: vec![path.to_owned()],
            dark,
            ..Default::default()
        };
        params.ferret.language = lang.into();
        params.ferret.capabilities = vec!["controls".into(), "overlay".into()];
        params
    }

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

    /// Two layers, in metres: the walls, and furniture that goes further.
    const HOUSE: &str = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n\
        0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n\
        0\nLAYER\n2\nWalls\n70\n0\n62\n7\n6\nCONTINUOUS\n\
        0\nLAYER\n2\nTables\n70\n0\n62\n1\n6\nCONTINUOUS\n\
        0\nLAYER\n2\nEmpty\n70\n0\n62\n1\n6\nCONTINUOUS\n0\nENDTAB\n0\nENDSEC\n\
        0\nSECTION\n2\nENTITIES\n\
        0\nLINE\n8\nWalls\n10\n0\n20\n0\n11\n9.6\n21\n4\n\
        0\nLINE\n8\nTables\n10\n0\n20\n0\n11\n19.2\n21\n8\n\
        0\nENDSEC\n0\nEOF\n";

    #[test]
    fn layers_are_turned_off_and_it_is_measured_in_its_units() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("house.dxf");
        std::fs::write(&file, HOUSE).unwrap();
        let mut params = asked(&file, false, "es");
        let wide = |shown: &Response| {
            let scale = shown.overlay.as_ref().unwrap().scale.clone().unwrap();
            assert_eq!(scale.unit, "m");
            scale.width
        };
        let shown = super::preview(&params).unwrap();
        let names: Vec<_> = shown.controls[0].options.iter().map(|o| &o.label).collect();
        assert_eq!(names, ["Tables", "Walls"]);
        assert!((wide(&shown) - 20.0).abs() < 0.1, "{}", wide(&shown));
        let walls = OptionValue::Many(vec!["l1".into()]);
        params.options.insert("layers".into(), walls.clone());
        let shown = super::preview(&params).unwrap();
        assert_eq!(shown.controls[0].value, Some(walls));
        assert!((wide(&shown) - 10.0).abs() < 0.1, "{}", wide(&shown));
        // None at all is an empty page, not a failure.
        params
            .options
            .insert("layers".into(), OptionValue::Many(Vec::new()));
        assert!(super::preview(&params).is_ok());
    }

    #[test]
    fn it_is_saved_as_other_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("house.dxf");
        std::fs::write(&file, HOUSE).unwrap();
        for (kind, start) in [("pdf", "%PDF"), ("svg", "<")] {
            let mut params = asked(&file, false, "en");
            params.action = kind.into();
            save(&params).unwrap();
            let bytes = std::fs::read(file.with_extension(kind)).unwrap();
            assert!(bytes.starts_with(start.as_bytes()) && bytes.len() > 300);
        }
    }
}
