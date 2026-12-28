#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! 3D models that turn, with their size and whether they can be printed.

mod cut;
mod draw;
mod files;
mod mesh;
mod scene;
mod simplify;
mod step;
mod threemf;
mod write;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use draw::View;
use ferret_plugin_sdk::{
    Host, ImageFrame, Options, Params, PreviewBlock, Response, frame_path, free_name, image_frame,
    run_plugin, save_new, tr,
};
use image::DynamicImage;
use mesh::Mesh;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 480;
const STEPS: usize = 48;
const DELAY: u32 = 100;
/// Over this many triangles it stands still, to be shown in time.
const TURNS: usize = 1_500_000;
/// Ferret draws it again with each move of the hand: with more triangles it is simplified.
const BY_HAND: usize = 600_000;

fn main() {
    run_plugin(
        &["preview/render", "action/run"],
        |method, params| match method {
            "action/run" => save(params),
            _ => {
                let path = params.path.as_deref().ok_or("Missing params.path")?;
                render(path, &params.options, &params.ferret)
            }
        },
    );
}

/// What a piece is made of: how it is called, and the grams of a cubic centimetre.
const STUFF: [(&str, f64); 8] = [
    ("pla", 1.24),
    ("petg", 1.27),
    ("abs", 1.04),
    ("resin", 1.12),
    ("aluminium", 2.70),
    ("steel", 7.85),
    ("brass", 8.50),
    ("oak", 0.75),
];

fn render(path: &Path, options: &Options, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let mut mesh = files::load(path)?;
    let chosen = |id: &str| options.get(id).and_then(|v| v.as_str()).unwrap_or("");
    let stuff = STUFF.iter().find(|s| s.0 == chosen("stuff"));
    let mut blocks = about(&mesh, stuff.unwrap_or(&STUFF[0]).1, lang);
    // The measures are of the whole one.
    let axis = ["x", "y", "z"].iter().position(|a| *a == chosen("cut"));
    if let Some(axis) = axis {
        let half = cut::half(&mesh, axis);
        if !half.faces.is_empty() {
            mesh = half;
        }
    }
    // Ferret draws it as the hand turns it; an older one gets the pictures of a turn.
    if host.can("scene")
        && let Some(normals) = by_hand(&mut mesh, BY_HAND, &mut blocks, lang)
    {
        return Ok(Response {
            scene: Some(solid(&mesh, &normals, host.can("scene-v2"))?),
            blocks,
            ..Default::default()
        });
    }
    Ok(Response {
        frames: turn(&mesh)?,
        blocks,
        ..Default::default()
    })
}

/// The directions of its surface, once it has few enough triangles; it says so when it has
/// been simplified, since the measures are of the whole one.
fn by_hand(
    mesh: &mut Mesh,
    most: usize,
    blocks: &mut Vec<PreviewBlock>,
    lang: &str,
) -> Option<Vec<[mesh::V3; 3]>> {
    if mesh.faces.len() <= most {
        return Some(mesh.normals());
    }
    let normals = simplify::simplify(mesh, most)?;
    let count = figure(mesh.faces.len() as f64, lang);
    let shown = match lang {
        "es" => format!("simplificado a {count} triángulos, para girarlo con fluidez"),
        _ => format!("simplified to {count} triangles, to turn it smoothly"),
    };
    blocks.push(PreviewBlock::field(tr(lang, "Shown", "Se muestra"), shown));
    Some(normals)
}

fn solid(mesh: &Mesh, normals: &[[mesh::V3; 3]], parts: bool) -> Result<PathBuf, String> {
    let path = frame_path("model", 0, "scene")?;
    let write = || {
        let mut out = BufWriter::new(File::create(&path)?);
        scene::write(mesh, normals, parts, &mut out)?;
        out.flush()
    };
    write().map_err(|e| {
        let _ = std::fs::remove_file(&path);
        format!("Cannot save the model: {e}")
    })?;
    Ok(path)
}

fn turn(mesh: &Mesh) -> Result<Vec<ImageFrame>, String> {
    let steps = if mesh.faces.len() > TURNS { 1 } else { STEPS };
    let view = View::new(mesh, WIDTH, HEIGHT);
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .min(8)
        .min(steps);
    let one = |step: usize| {
        // It begins seen from a corner.
        let angle = 0.6 + step as f32 / steps as f32 * std::f32::consts::TAU;
        let img = DynamicImage::ImageRgba8(view.draw(angle));
        let mut frame = image_frame("model", step, img, None)?;
        frame.delay_ms = if steps > 1 { DELAY } else { 0 };
        Ok::<_, String>((step, frame))
    };
    let mut frames = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    (t..steps)
                        .step_by(threads)
                        .map(one)
                        .collect::<Result<Vec<_>, _>>()
                })
            })
            .collect();
        let mut all = Vec::new();
        for w in workers {
            all.extend(
                w.join()
                    .map_err(|_| "Cannot draw this model".to_owned())??,
            );
        }
        Ok::<_, String>(all)
    })?;
    frames.sort_by_key(|f| f.0);
    Ok(frames.into_iter().map(|f| f.1).collect())
}

/// The model as another kind of file, next to it.
fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let [path] = params.paths.as_slice() else {
        return Err(tr(lang, "Choose one model", "Elige un modelo").into());
    };
    let mesh = files::load(path)?;
    let bytes = match params.action.as_str() {
        "stl" => write::stl(&mesh),
        "glb" => write::glb(&mesh)?,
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

fn about(mesh: &Mesh, density: f64, lang: &str) -> Vec<PreviewBlock> {
    let m = mesh.measures();
    let field = |en, es, value: String| PreviewBlock::field(tr(lang, en, es), value);
    let mut out = Vec::new();
    // In millimetres, or in metres when it is as large as a house.
    let (scale, unit) = match mesh.unit_mm {
        Some(mm) if m.size.iter().any(|s| s * mm >= 5000.0) => (mm / 1000.0, " m"),
        Some(mm) => (mm, " mm"),
        None => (1.0, ""),
    };
    let [w, d, h] = m.size.map(|s| figure(s * scale, lang));
    out.push(field("Size", "Tamaño", format!("{w} × {d} × {h}{unit}")));
    if let (Some(volume), Some(mm)) = (m.volume, mesh.unit_mm) {
        let cm3 = volume * mm.powi(3) / 1000.0;
        out.push(field(
            "Volume",
            "Volumen",
            format!("{} cm³", figure(cm3, lang)),
        ));
        let grams = cm3 * density;
        let weight = if grams >= 1000.0 {
            format!("{} kg", figure(grams / 1000.0, lang))
        } else {
            format!("{} g", figure(grams, lang))
        };
        out.push(field("Weight, if solid", "Peso, si es maciza", weight));
    }
    out.push(field(
        "Triangles",
        "Triángulos",
        figure(mesh.faces.len() as f64, lang),
    ));
    let closed = match m.open_edges {
        0 => tr(
            lang,
            "yes, as a 3D printer needs",
            "sí, como necesita una impresora 3D",
        )
        .to_owned(),
        n => {
            let n = figure(n as f64, lang);
            match lang {
                "es" => format!("no, tiene {n} bordes abiertos"),
                _ => format!("no, it has {n} open edges"),
            }
        }
    };
    out.push(field("Closed surface", "Superficie cerrada", closed));
    out.extend(
        mesh.notes
            .iter()
            .map(|(en, es, value)| field(en, es, value.clone())),
    );
    out
}

/// `1,234.5`, or `1.234,5` in Spanish, with as many decimals as matter.
fn figure(n: f64, lang: &str) -> String {
    let decimals = if n >= 1000.0 || n.fract() == 0.0 {
        0
    } else if n >= 1.0 {
        1
    } else {
        3
    };
    let text = format!("{n:.decimals$}");
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let (group, point) = if lang == "es" { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(group);
        }
        out.push(c);
    }
    let part = part.trim_end_matches('0');
    if !part.is_empty() {
        out.push(point);
        out.push_str(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_turn_with_its_measures() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.3mf");
        std::fs::write(&file, threemf::tests::sample()).unwrap();
        let mut host = Host {
            language: "es".into(),
            ..Default::default()
        };
        let r = render(&file, &Options::new(), &host).unwrap();
        host.capabilities.push("scene".into());
        let solid = render(&file, &Options::new(), &host).unwrap();
        assert!(solid.frames.is_empty() && solid.blocks == r.blocks);
        let path = solid.scene.unwrap();
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(bytes.starts_with(b"FERRET3D") && r.scene.is_none());
        assert_eq!(r.frames.len(), STEPS);
        assert!(
            r.frames
                .iter()
                .all(|f| f.width == WIDTH && f.delay_ms == DELAY)
        );
        assert!(
            r.frames
                .iter()
                .enumerate()
                .all(|(i, f)| f.path.to_string_lossy().contains(&format!("-{i}-")))
        );
        for f in &r.frames {
            std::fs::remove_file(&f.path).unwrap();
        }
        let text = format!("{:?}", r.blocks);
        for part in [
            "1.300 × 200 × 350 mm",
            "12.000 cm³",
            "sí, como necesita",
            "Filamento",
            "12.3 g",
        ] {
            assert!(text.contains(part), "{part} {text}");
        }
    }

    #[test]
    fn a_large_one_is_simplified_and_says_so() {
        let mut mesh = simplify::tests::ball(100);
        let mut blocks = Vec::new();
        assert!(by_hand(&mut mesh, 40_000, &mut blocks, "en").is_some() && blocks.is_empty());
        let normals = by_hand(&mut mesh, 10_000, &mut blocks, "en").unwrap();
        assert!(normals.len() == mesh.faces.len() && normals.len() <= 10_000);
        assert!(format!("{blocks:?}").contains("simplified to"));
    }

    #[test]
    fn half_of_it_and_as_other_kinds() {
        use ferret_plugin_sdk::OptionValue;
        let cube = mesh::tests::cube();
        for axis in 0..3 {
            let half = cut::half(&cube, axis);
            let (low, high) = half.bounds();
            let size = [10.0, 20.0, 30.0][axis] / 2.0;
            assert_eq!((low[axis], high[axis]), (0.0, size));
            // Open only where it was cut.
            assert!(half.measures().open_edges > 0);
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.3mf");
        std::fs::write(&file, threemf::tests::sample()).unwrap();
        let whole = files::load(&file).unwrap();
        for kind in ["stl", "glb"] {
            let params = Params {
                action: kind.into(),
                paths: vec![file.clone()],
                ..Default::default()
            };
            save(&params).unwrap();
            let same = files::load(&file.with_extension(kind)).unwrap();
            let mm = |m: &Mesh| m.measures().size.map(|s| s * m.unit_mm.unwrap());
            for (a, b) in mm(&same).into_iter().zip(mm(&whole)) {
                assert!((a - b).abs() < 0.01, "{kind} {a} {b}");
            }
            assert_eq!(same.faces.len(), whole.faces.len());
        }
        let steel = OptionValue::Text("steel".into());
        let options = Options::from([("stuff".to_owned(), steel)]);
        let host = Host {
            language: "en".into(),
            ..Default::default()
        };
        let shown = render(&file, &options, &host).unwrap();
        assert!(format!("{:?}", shown.blocks).contains("94.2 kg"));
        for f in &shown.frames {
            std::fs::remove_file(&f.path).unwrap();
        }
    }

    #[test]
    fn figures() {
        assert_eq!(figure(1234567.0, "es"), "1.234.567");
        assert_eq!(figure(12.34, "en"), "12.3");
        assert_eq!(figure(0.0125, "es"), "0,013");
        assert_eq!(figure(20.0, "en"), "20");
    }
}
