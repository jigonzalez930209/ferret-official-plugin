//! The pictures of games and 3D: textures for graphics cards, images with more light than a
//! screen shows, and the drawings of Aseprite.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod aseprite;
mod gpu;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Params, PreviewBlock, Response, StyledSpan,
    free_name, image_frame, read_limited, run_plugin, save_new, tr, trn,
};
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbaImage};

const MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The most pixels of all the frames of an animation together.
const MAX_ANIMATED: u64 = 40_000_000;
const MOST_FRAMES: usize = 200;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "action/run" {
            save(params)
        } else {
            preview(params)
        }
    });
}

fn load(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    read_limited(file, MAX_BYTES, "This image")
}

enum Found<'a> {
    Texture(gpu::Texture),
    Sprite(aseprite::Sprite<'a>),
    /// TGA, Radiance and OpenEXR, with whether they hold more light than a screen.
    Image(RgbaImage, &'static str, bool),
}

const KTX2: &[u8] = b"\xabKTX 20\xbb\r\n\x1a\n";

fn open<'a>(path: &Path, data: &'a [u8]) -> Result<Found<'a>, String> {
    if data.starts_with(b"DDS ") {
        return gpu::dds(data).map(Found::Texture);
    }
    if data.starts_with(KTX2) {
        return gpu::ktx2(data).map(Found::Texture);
    }
    if aseprite::is_one(data) {
        return aseprite::read(data).map(Found::Sprite);
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let (format, name) = match data {
        _ if data.starts_with(b"\x76\x2f\x31\x01") => (ImageFormat::OpenExr, "OpenEXR"),
        _ if data.starts_with(b"#?") => (ImageFormat::Hdr, "Radiance HDR"),
        // A TGA has no mark of its own.
        _ if ext.eq_ignore_ascii_case("tga") => (ImageFormat::Tga, "TGA"),
        _ => return Err("This file is not a texture that can be shown, or it is damaged".into()),
    };
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    let mut limits = Limits::default();
    limits.max_alloc = Some(1024 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|e| format!("Cannot read this {name} image: {e}"))?;
    let bright = matches!(format, ImageFormat::OpenExr | ImageFormat::Hdr);
    let image = if bright {
        tone(&image)
    } else {
        image.into_rgba8()
    };
    Ok(Found::Image(image, name, bright))
}

/// Fits the light of the picture into that of a screen: what is beyond white is pressed
/// together instead of cut, and a picture with none of it stays as it is.
fn tone(image: &DynamicImage) -> RgbaImage {
    let real = image.to_rgba32f();
    let light = |p: &[f32]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let step = (real.pixels().len() / 200_000).max(1);
    let mut some: Vec<f32> = real
        .pixels()
        .step_by(step)
        .map(|p| light(&p.0))
        .filter(|v| v.is_finite())
        .collect();
    some.sort_by(f32::total_cmp);
    // All but the few brightest points: a sun does not darken the rest.
    let white = some
        .get(some.len().saturating_sub(1) * 995 / 1000)
        .copied()
        .unwrap_or(1.0)
        .max(1.0);
    RgbaImage::from_fn(real.width(), real.height(), |x, y| {
        let p = real.get_pixel(x, y).0;
        let l = light(&p).max(0.0);
        // Extended Reinhard: `white` becomes 1, and with `white` at 1 nothing changes.
        let scale = (1.0 + l / (white * white)) / (1.0 + l);
        let screen = |v: f32| {
            let v = (v * scale).clamp(0.0, 1.0);
            let v = if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        };
        image::Rgba([
            screen(p[0]),
            screen(p[1]),
            screen(p[2]),
            (p[3].clamp(0.0, 1.0) * 255.0).round() as u8,
        ])
    })
}

fn preview(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let lang = params.ferret.language.as_str();
    let data = load(path)?;
    match open(path, &data)? {
        Found::Texture(texture) => textured(texture, lang),
        Found::Sprite(sprite) => drawn(&sprite, params),
        Found::Image(image, format, bright) => {
            let mut blocks = vec![
                size(lang, image.width(), image.height()),
                PreviewBlock::field(tr(lang, "Format", "Formato"), format),
            ];
            if bright {
                blocks.push(PreviewBlock::note(tr(
                    lang,
                    "It has more light than a screen shows: the brightest parts are pressed together. The file does not change.",
                    "Tiene más luz de la que muestra una pantalla: las partes más claras se comprimen. El archivo no cambia.",
                )));
            }
            Ok(Response {
                blocks,
                frames: vec![image_frame("texture", 0, image.into(), None)?],
                ..Default::default()
            })
        }
    }
}

fn size(lang: &str, width: u32, height: u32) -> PreviewBlock {
    PreviewBlock::field(tr(lang, "Size", "Tamaño"), format!("{width} × {height} px"))
}

fn textured(texture: gpu::Texture, lang: &str) -> Result<Response, String> {
    let mut blocks = vec![
        size(lang, texture.width, texture.height),
        PreviewBlock::field(tr(lang, "Format", "Formato"), texture.format.as_str()),
        PreviewBlock::field("Mipmaps", texture.mipmaps.to_string()),
    ];
    let (count, shown) = (texture.count, texture.pictures.len());
    if count > 1 {
        let label = tr(lang, "Faces and layers", "Caras y capas");
        blocks.push(PreviewBlock::field(label, count.to_string()));
    }
    if shown < count {
        let text = match lang {
            "es" => format!("Se muestran {shown} de {count}."),
            _ => format!("{shown} of {count} are shown."),
        };
        blocks.push(PreviewBlock::note(text));
    }
    let frames = texture
        .pictures
        .into_iter()
        .enumerate()
        .map(|(i, picture)| {
            let label = (count > 1).then(|| format!("{}/{count}", i + 1));
            image_frame("texture", i, picture.into(), label)
        })
        .collect::<Result<_, _>>()?;
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn title(layer: &aseprite::Layer, place: usize, lang: &str) -> String {
    let name = layer.name.trim();
    if name.is_empty() {
        format!("{} {}", tr(lang, "Layer", "Capa"), place + 1)
    } else {
        name.chars().take(80).collect()
    }
}

/// The most layers listed, and those that Ferret takes as options.
const MAX_LISTED: usize = 400;
const MAX_CHOICES: usize = 200;

fn drawn(sprite: &aseprite::Sprite, params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let depth = match sprite.depth {
        8 => tr(lang, "indexed colors", "colores indexados"),
        16 => tr(lang, "grays", "grises"),
        _ => "RGBA",
    };
    let mut blocks = vec![
        size(lang, sprite.width, sprite.height),
        PreviewBlock::field(tr(lang, "Colors", "Colores"), depth),
    ];
    let total = sprite.frames.len();
    if total > 1 {
        let length: u64 = sprite.frames.iter().map(|f| u64::from(f.duration)).sum();
        let seconds = format!("{:.1} s", length as f64 / 1000.0);
        blocks.push(PreviewBlock::field(
            tr(lang, "Frames", "Fotogramas"),
            format!("{total} · {seconds}"),
        ));
    }
    if sprite.tiles {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "The layers made of tiles are not drawn yet.",
            "Las capas hechas de teselas todavía no se dibujan.",
        )));
    }
    let wanted = params.options.get("layer").and_then(|v| v.as_str());
    let only = wanted
        .and_then(|w| w.strip_prefix('l')?.parse::<usize>().ok())
        .filter(|&i| sprite.layers.get(i).is_some_and(|l| !l.group));
    let mut controls = Vec::new();
    if params.ferret.can("controls") && sprite.layers.len() > 1 {
        let option = |id: String, label: String| ControlOption {
            id,
            label,
            labels: BTreeMap::new(),
        };
        let each = sprite.layers.iter().enumerate().filter(|(_, l)| !l.group);
        let all = option("all".into(), tr(lang, "All", "Todas").into());
        controls.push(Control {
            id: "layer".into(),
            kind: ControlKind::Choice,
            label: tr(lang, "Layer", "Capa").into(),
            labels: BTreeMap::new(),
            options: std::iter::once(all)
                .chain(each.map(|(i, l)| option(format!("l{i}"), title(l, i, lang))))
                .take(MAX_CHOICES)
                .collect(),
            value: Some(OptionValue::Text(
                only.map_or_else(|| "all".into(), |i| format!("l{i}")),
            )),
        });
    }
    for (i, layer) in sprite.layers.iter().take(MAX_LISTED).enumerate() {
        let hidden = match layer.visible {
            true => "",
            false => tr(lang, "  (hidden)", "  (oculta)"),
        };
        let folder = if layer.group { "🗀 " } else { "" };
        blocks.push(PreviewBlock::Item {
            ordered: false,
            index: None,
            checked: None,
            spans: vec![
                StyledSpan {
                    bold: layer.group,
                    ..StyledSpan::plain(format!("{folder}{}", title(layer, i, lang)))
                },
                StyledSpan {
                    italic: true,
                    ..StyledSpan::plain(hidden)
                },
            ],
            depth: layer.depth.min(8) as u8,
        });
    }
    let pixels = u64::from(sprite.width) * u64::from(sprite.height);
    let room = usize::try_from(MAX_ANIMATED / pixels.max(1)).unwrap_or(1);
    let shown = total.min(room.clamp(1, MOST_FRAMES));
    if shown < total {
        let text = match lang {
            "es" => format!("La animación muestra los primeros {shown} fotogramas."),
            _ => format!("The animation shows the first {shown} frames."),
        };
        blocks.push(PreviewBlock::note(text));
    }
    let mut frames = Vec::new();
    for (i, found) in sprite.frames.iter().enumerate().take(shown) {
        let picture = sprite.draw(i, only)?;
        let mut frame = image_frame("texture", i, picture.into(), None)?;
        if shown > 1 {
            frame.delay_ms = found.duration.max(20);
        }
        frames.push(frame);
    }
    Ok(Response {
        blocks,
        frames,
        controls,
        ..Default::default()
    })
}

fn png(image: RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The picture as PNG, or a folder with each frame of an animation.
fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    if params.paths.is_empty() {
        return Err(tr(lang, "Choose an image", "Elige una imagen").into());
    }
    let mut said = String::new();
    for path in &params.paths {
        params.ferret.progress(None, &name_of(path));
        let data = load(path)?;
        let found = open(path, &data)?;
        said = match params.action.as_str() {
            "png" => {
                let picture = match found {
                    Found::Texture(t) => t
                        .pictures
                        .into_iter()
                        .next()
                        .ok_or("This file has no picture")?,
                    Found::Sprite(s) => s.draw(0, None)?,
                    Found::Image(image, ..) => image,
                };
                let to = free_name(&path.with_extension("png"));
                save_new(&to, &png(picture)?)?;
                format!("{} {}", tr(lang, "Saved as", "Guardado como"), name_of(&to))
            }
            "frames" => {
                let Found::Sprite(sprite) = found else {
                    let why = tr(lang, "it has no frames", "no tiene fotogramas");
                    return Err(format!("{}: {why}", name_of(path)));
                };
                let folder = free_name(&path.with_extension(""));
                std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
                let total = sprite.frames.len();
                for i in 0..total {
                    let done = i as f32 / total as f32;
                    params.ferret.progress(Some(done), &name_of(path));
                    let to = folder.join(format!("{:04}.png", i + 1));
                    save_new(&to, &png(sprite.draw(i, None)?)?)?;
                }
                let count = trn(
                    lang,
                    total,
                    ("frame", "frames"),
                    ("fotograma", "fotogramas"),
                );
                format!(
                    "{count} {} {}",
                    tr(lang, "saved in", "en"),
                    name_of(&folder)
                )
            }
            other => return Err(format!("Unknown action: {other}")),
        };
    }
    Ok(Response {
        message: Some(said),
        refresh: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(path: &Path) -> Params {
        let mut params = Params {
            path: Some(path.to_owned()),
            paths: vec![path.to_owned()],
            ..Default::default()
        };
        params.ferret.capabilities.push("controls".into());
        params
    }

    #[test]
    fn an_animation_plays_and_its_frames_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kiwi.aseprite");
        std::fs::write(&path, aseprite::tests::drawing()).unwrap();
        let mut params = of(&path);
        let shown = preview(&params).unwrap();
        let delays: Vec<_> = shown.frames.iter().map(|f| f.delay_ms).collect();
        assert_eq!(delays, [120, 80]);
        assert_eq!(shown.controls[0].options.len(), 3);
        params.action = "frames".into();
        save(&params).unwrap();
        assert!(dir.path().join("kiwi/0002.png").is_file());
    }

    #[test]
    fn a_texture_and_a_tga_are_saved_as_png() {
        let dir = tempfile::tempdir().unwrap();
        let dds = dir.path().join("a.dds");
        std::fs::write(&dds, gpu::tests::dxt1([0, 0xf8, 0, 0xf8, 0, 0, 0, 0])).unwrap();
        let tga = dir.path().join("b.TGA");
        image::RgbImage::from_pixel(3, 2, image::Rgb([0, 255, 0]))
            .save_with_format(&tga, ImageFormat::Tga)
            .unwrap();
        for path in [&dds, &tga] {
            assert_eq!(preview(&of(path)).unwrap().frames.len(), 1);
            let mut params = of(path);
            params.action = "png".into();
            save(&params).unwrap();
        }
        let copy = image::open(dir.path().join("b.png")).unwrap().to_rgba8();
        assert_eq!(copy.get_pixel(2, 1).0, [0, 255, 0, 255]);
        assert!(dir.path().join("a.png").is_file());
    }

    #[test]
    fn a_light_beyond_white_is_pressed_and_not_cut() {
        let mut image = image::Rgb32FImage::from_pixel(100, 1, image::Rgb([0.25; 3]));
        image.put_pixel(0, 0, image::Rgb([8.0; 3]));
        image.put_pixel(1, 0, image::Rgb([2.0; 3]));
        image.put_pixel(2, 0, image::Rgb([1.0; 3]));
        let toned = tone(&image.into());
        let at = |x| toned.get_pixel(x, 0).0[0];
        assert!(at(0) >= at(1) && at(1) >= at(2) && at(2) > at(3));
        // Without any of that light, nothing changes: half gray stays.
        let low = image::Rgb32FImage::from_pixel(2, 1, image::Rgb([0.214; 3]));
        assert_eq!(tone(&low.into()).get_pixel(0, 0).0[0], 127);
    }

    #[test]
    fn something_else_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.dds");
        std::fs::write(&path, b"not a texture at all").unwrap();
        assert!(preview(&of(&path)).is_err());
    }
}
