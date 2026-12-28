#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod svg_anim;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, ImageFrame, OptionValue, Params, PreviewBlock, Response,
    StyledSpan, free_name, run_plugin, save_new, tr, write_rgba_png,
};
use flate2::read::GzDecoder;
use usvg::{FontdbResolver, Options, Resolvers, Transform, Tree};

const MAX_DIM: f32 = 900.0;
/// The longest side of a picture to save.
const MAX_SAVED: f32 = 16_384.0;
const MAX_ANIM_FRAMES: usize = 36;
const MAX_COLORS: usize = 24;
const TARGET_FPS: f32 = 15.0;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "action/run" {
            save(params)
        } else {
            preview(params)
        }
    });
}

fn load_svg_text(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let is_gz = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svgz"))
        || bytes.starts_with(&[0x1f, 0x8b]);
    if is_gz {
        let mut decoder = GzDecoder::new(bytes.as_slice());
        let mut out = String::new();
        decoder
            .read_to_string(&mut out)
            .map_err(|e| format!("Cannot decompress SVGZ: {e}"))?;
        Ok(out)
    } else {
        String::from_utf8(bytes).map_err(|e| format!("Invalid UTF-8 SVG: {e}"))
    }
}

/// It is drawn as large as `side`, or at its size by `zoom`.
#[derive(Clone, Copy)]
enum Size {
    Side(f32),
    Zoom(f32),
}

fn open(xml: &str, fonts: &FontdbResolver) -> Result<Tree, String> {
    let opts = Options::default();
    let resolvers = Resolvers {
        font: fonts,
        ..Resolvers::default()
    };
    Tree::from_str(xml, &opts, &resolvers).map_err(|e| format!("Invalid SVG: {e}"))
}

fn rasterize_svg(
    tree: &Tree,
    wanted: Size,
    under: Option<tiny_skia::Color>,
) -> Result<(u32, u32, Vec<u8>), String> {
    let size = tree.size();
    let w = size.width().max(1.0);
    let h = size.height().max(1.0);
    let (scale, most) = match wanted {
        Size::Side(side) => ((side / w.max(h)).min(2.0), side),
        Size::Zoom(zoom) => (zoom, MAX_SAVED),
    };
    if w.max(h) * scale > most + 1.0 {
        return Err("The picture would be too large".into());
    }
    let pw = (w * scale).round().clamp(1.0, most) as u32;
    let ph = (h * scale).round().clamp(1.0, most) as u32;

    let mut pixmap =
        tiny_skia::Pixmap::new(pw, ph).ok_or_else(|| "Cannot allocate SVG pixmap".to_owned())?;
    if let Some(color) = under {
        pixmap.fill(color);
    }
    let transform = Transform::from_scale(pw as f32 / w, ph as f32 / h);
    resvg::render(tree, transform, &mut pixmap.as_mut());

    // Convert premultiplied RGBA to unmultiplied RGBA for PNG encoding.
    let mut rgba = pixmap.take();
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = f32::from(a) / 255.0;
            px[0] = (f32::from(px[0]) / af).min(255.0) as u8;
            px[1] = (f32::from(px[1]) / af).min(255.0) as u8;
            px[2] = (f32::from(px[2]) / af).min(255.0) as u8;
        }
    }
    Ok((pw, ph, rgba))
}

fn preview(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let chosen = params.options.get("under").and_then(|v| v.as_str());
    let (id, under) = match chosen {
        Some("white") => ("white", Some(tiny_skia::Color::WHITE)),
        Some("black") => ("black", Some(tiny_skia::Color::BLACK)),
        _ => ("none", None),
    };
    let lang = params.ferret.language.as_str();
    let mut out = render(path, under, lang)?;
    if params.ferret.can("controls") {
        let options = [
            ("none", tr(lang, "None", "Ninguno")),
            ("white", tr(lang, "White", "Blanco")),
            ("black", tr(lang, "Black", "Negro")),
        ];
        out.controls.push(Control {
            id: "under".into(),
            kind: ControlKind::Choice,
            label: tr(lang, "Background", "Fondo").into(),
            labels: BTreeMap::new(),
            options: options
                .map(|(id, label)| ControlOption {
                    id: id.into(),
                    label: label.into(),
                    labels: BTreeMap::new(),
                })
                .into(),
            value: Some(OptionValue::Text(id.into())),
        });
    }
    Ok(out)
}

/// The colors it is painted with, the most used first.
fn colors(tree: &Tree) -> Vec<(String, usize)> {
    fn paint(paint: &usvg::Paint, seen: &mut BTreeMap<String, usize>) {
        let mut add = |c: usvg::Color| {
            let name = format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue);
            *seen.entry(name).or_default() += 1;
        };
        match paint {
            usvg::Paint::Color(c) => add(*c),
            usvg::Paint::LinearGradient(g) => g.stops().iter().for_each(|s| add(s.color())),
            usvg::Paint::RadialGradient(g) => g.stops().iter().for_each(|s| add(s.color())),
            usvg::Paint::Pattern(p) => walk(p.root(), seen),
        }
    }
    fn walk(group: &usvg::Group, seen: &mut BTreeMap<String, usize>) {
        for node in group.children() {
            match node {
                usvg::Node::Group(g) => walk(g, seen),
                usvg::Node::Path(p) => {
                    if let Some(fill) = p.fill() {
                        paint(fill.paint(), seen);
                    }
                    if let Some(stroke) = p.stroke() {
                        paint(stroke.paint(), seen);
                    }
                }
                usvg::Node::Text(t) => walk(t.flattened(), seen),
                usvg::Node::Image(_) => {}
            }
        }
    }
    let mut seen = BTreeMap::new();
    walk(tree.root(), &mut seen);
    let mut seen: Vec<_> = seen.into_iter().collect();
    seen.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    seen
}

fn about(xml: &str, tree: &Tree, lang: &str) -> Vec<PreviewBlock> {
    let size = tree.size();
    let round = |v: f32| (v * 100.0).round() / 100.0;
    let size = format!("{} × {}", round(size.width()), round(size.height()));
    let mut out = vec![PreviewBlock::field(tr(lang, "Size", "Tamaño"), size)];
    let view = xml.find("viewBox").map(|at| &xml[at + 7..]);
    let view = view.and_then(|v| v.trim_start().strip_prefix('='));
    let view = view.and_then(|v| v.trim_start().split(['"', '\'']).nth(1));
    if let Some(view) = view.filter(|v| v.len() < 100) {
        out.push(PreviewBlock::field("viewBox", view));
    }
    let colors = colors(tree);
    if !colors.is_empty() {
        let title = format!("{} ({}): ", tr(lang, "Colors", "Colores"), colors.len());
        let mut spans = vec![StyledSpan::plain(title)];
        for (name, _) in colors.iter().take(MAX_COLORS) {
            spans.push(StyledSpan {
                color: Some(name.clone()),
                ..StyledSpan::plain("■ ")
            });
            spans.push(StyledSpan::plain(format!("{name}   ")));
        }
        if colors.len() > MAX_COLORS {
            spans.push(StyledSpan::plain("…"));
        }
        out.push(PreviewBlock::Paragraph { spans });
    }
    out
}

fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    if params.paths.is_empty() {
        return Err(tr(lang, "Choose a drawing", "Elige un dibujo").into());
    }
    let fonts = FontdbResolver::system();
    let mut last = String::new();
    for (i, path) in params.paths.iter().enumerate() {
        params.ferret.progress(
            Some(i as f32 / params.paths.len() as f32),
            &path.file_name().unwrap_or_default().to_string_lossy(),
        );
        let xml = load_svg_text(path)?;
        let (extension, bytes) = match params.action.as_str() {
            "png" => {
                let tree = open(&xml, &fonts)?;
                let chosen = params.form.get("size").and_then(|v| v.as_str());
                let size = match chosen {
                    Some("x1") => Size::Zoom(1.0),
                    Some("x4") => Size::Zoom(4.0),
                    Some("x8") => Size::Zoom(8.0),
                    _ => Size::Zoom(2.0),
                };
                let under = (params.form.get("white").and_then(|v| v.as_bool()) == Some(true))
                    .then_some(tiny_skia::Color::WHITE);
                let (w, h, rgba) = rasterize_svg(&tree, size, under)?;
                let picture = image::RgbaImage::from_raw(w, h, rgba).ok_or("Cannot draw it")?;
                let mut out = std::io::Cursor::new(Vec::new());
                picture
                    .write_to(&mut out, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                ("png", out.into_inner())
            }
            "pdf" => ("pdf", pdf(&xml)?),
            other => return Err(format!("Unknown action: {other}")),
        };
        let to = free_name(&path.with_extension(extension));
        save_new(&to, &bytes)?;
        last = to
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
    }
    let saved = tr(lang, "Saved as", "Guardado como");
    Ok(Response {
        message: Some(match params.paths.len() {
            1 => format!("{saved} {last}"),
            n => format!("{}: {n}", tr(lang, "Drawings saved", "Dibujos guardados")),
        }),
        refresh: true,
        ..Default::default()
    })
}

/// Its lines and letters go on being so.
fn pdf(xml: &str) -> Result<Vec<u8>, String> {
    let mut opts = svg2pdf::usvg::Options::default();
    opts.fontdb_mut().load_system_fonts();
    let tree =
        svg2pdf::usvg::Tree::from_str(xml, &opts).map_err(|e| format!("Invalid SVG: {e}"))?;
    svg2pdf::to_pdf(&tree, Default::default(), Default::default()).map_err(|e| e.to_string())
}

fn render(path: &Path, under: Option<tiny_skia::Color>, lang: &str) -> Result<Response, String> {
    let xml = load_svg_text(path)?;
    let fonts = FontdbResolver::system();

    let anim = svg_anim::parse(&xml).unwrap_or(None);
    if let Some(anim) = anim.filter(|a| !a.is_empty() && a.duration > 0.0) {
        let count = ((anim.duration * TARGET_FPS).round() as usize).clamp(4, MAX_ANIM_FRAMES);
        let delay_ms = ((anim.duration * 1000.0) / count as f32)
            .round()
            .clamp(30.0, 250.0) as u32;
        let mut frames = Vec::with_capacity(count);
        for i in 0..count {
            let t = (i as f32 / count as f32) * anim.duration;
            let frame_xml = svg_anim::frame_svg(&xml, &anim, t);
            let (w, h, rgba) =
                rasterize_svg(&open(&frame_xml, &fonts)?, Size::Side(MAX_DIM), under)?;
            let out_path = write_rgba_png("svg", i, w, h, &rgba)?;
            frames.push(ImageFrame {
                path: out_path,
                delay_ms,
                width: w,
                height: h,
                label: None,
            });
        }
        return Ok(Response {
            frames,
            ..Default::default()
        });
    }

    let tree = open(&xml, &fonts)?;
    let (w, h, rgba) = rasterize_svg(&tree, Size::Side(MAX_DIM), under)?;
    let out_path = write_rgba_png("svg", 0, w, h, &rgba)?;
    Ok(Response {
        frames: vec![ImageFrame {
            path: out_path,
            delay_ms: 0,
            width: w,
            height: h,
            label: None,
        }],
        blocks: about(&xml, &tree, lang),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_static_and_animated_svg() {
        let dir = tempfile::tempdir().unwrap();
        let static_svg = dir.path().join("icon.svg");
        fs::write(
            &static_svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="24" fill="#ff0000"/></svg>"##,
        )
        .unwrap();
        let resp = render(&static_svg, None, "en").unwrap();
        assert_eq!(resp.frames.len(), 1);
        assert!(format!("{:?}", resp.blocks).contains("#ff0000"));
        assert!(resp.frames[0].path.is_file());

        let anim_svg = dir.path().join("spin.svg");
        fs::write(
            &anim_svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect x="10" y="10" width="20" height="20" fill="#00ff00"><animate attributeName="x" from="10" to="40" dur="1s" repeatCount="indefinite"/></rect></svg>"##,
        )
        .unwrap();
        let anim_resp = render(&anim_svg, None, "en").unwrap();
        assert!(anim_resp.frames.len() > 1);
        assert!(anim_resp.frames[0].delay_ms > 0);
    }

    #[test]
    fn saved_as_png_and_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.svg");
        fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 20"><path d="M0 0h9v9z"/></svg>"##).unwrap();
        let mut params = Params {
            action: "png".into(),
            paths: vec![path.clone()],
            ..Default::default()
        };
        save(&params).unwrap();
        let size = image::image_dimensions(path.with_extension("png")).unwrap();
        assert_eq!(size, (60, 40));
        params.form.insert("size".into(), "x8".into());
        params.form.insert("white".into(), true.into());
        save(&params).unwrap();
        let large = image::open(dir.path().join("a (2).png"))
            .or_else(|_| image::open(dir.path().join("a (1).png")))
            .unwrap()
            .to_rgba8();
        assert_eq!(
            (large.width(), large.get_pixel(239, 159).0),
            (240, [255; 4])
        );
        params.action = "pdf".into();
        save(&params).unwrap();
        assert!(
            fs::read(path.with_extension("pdf"))
                .unwrap()
                .starts_with(b"%PDF")
        );
    }
}
