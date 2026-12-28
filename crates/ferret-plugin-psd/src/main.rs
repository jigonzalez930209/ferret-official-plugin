#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod bytes;
mod layers;
mod psd;
mod xcf;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Params, PreviewBlock, Response, StyledSpan,
    free_name, image_frame, read_limited, run_plugin, save_new, tr, trn,
};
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
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "action/run" {
            save(params)
        } else {
            preview(params)
        }
    });
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let data = read_limited(file, MAX_BYTES, "This image")?;
    if data.len() < 8 {
        return Err("This file is too short".into());
    }
    Ok(data)
}

fn flatten(data: &[u8]) -> Result<Flat, String> {
    if data.starts_with(b"PK") {
        merged_in_zip(data)
    } else if data.starts_with(b"8BPS") {
        psd::flatten(data)
    } else if data.starts_with(b"gimp xcf") {
        xcf::flatten(data)
    } else {
        Err("Not a layered image this plugin knows".into())
    }
}

/// More would be a list where nothing is found.
const MAX_LISTED: usize = 400;
/// The options that Ferret takes.
const MAX_CHOICES: usize = 200;

fn preview(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let lang = params.ferret.language.as_str();
    let data = read(path)?;
    let flat = flatten(&data)?;
    let mut blocks = vec![PreviewBlock::field(
        tr(lang, "Size", "Tamaño"),
        format!("{} × {} px", flat.size.0, flat.size.1),
    )];
    // What is wrong with its layers does not take the picture away.
    let found = layers::read(&data, flat.size).ok();
    let list = found.as_ref().map_or(&[][..], |l| l.list.as_slice());
    let count = match list.iter().filter(|l| !l.group).count() {
        0 => flat.layers,
        n => Some(n),
    };
    if let Some(count) = count {
        blocks.push(PreviewBlock::field(
            tr(lang, "Layers", "Capas"),
            count.to_string(),
        ));
    }
    let mut image = flat.image;
    blocks.extend(flat.note.map(PreviewBlock::note));
    let mut controls = Vec::new();
    if let Some(found) = &found
        && params.ferret.can("controls")
        && (0..list.len()).any(|i| found.can_draw(i))
    {
        let mut chosen = "all".to_owned();
        let wanted = params.options.get("layer").and_then(|v| v.as_str());
        if let Some(place) = wanted.and_then(|w| w.strip_prefix('l')?.parse::<usize>().ok())
            && found.can_draw(place)
        {
            match found.placed(&data, place) {
                Ok(one) => image = one.into(),
                Err(why) => blocks.push(PreviewBlock::note(why)),
            }
            chosen = format!("l{place}");
        }
        let option = |id: String, label: String| ControlOption {
            id,
            label,
            labels: BTreeMap::new(),
        };
        let each = list.iter().enumerate();
        let each = each.filter(|(i, _)| found.can_draw(*i));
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
            value: Some(OptionValue::Text(chosen)),
        });
    }
    for (i, layer) in list.iter().take(MAX_LISTED).enumerate() {
        let hidden = match layer.visible {
            true => "",
            false => tr(lang, "  (hidden)", "  (oculta)"),
        };
        let folder = if layer.group { "🗀 " } else { "" };
        let size = match layer.size {
            (0, _) | (_, 0) => String::new(),
            (w, h) => format!("  {w} × {h}"),
        };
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
                    ..StyledSpan::plain(format!("{size}{hidden}"))
                },
            ],
            depth: layer.depth.min(8) as u8,
        });
    }
    Ok(Response {
        blocks,
        frames: vec![image_frame("psd", 0, image, None)?],
        controls,
        ..Default::default()
    })
}

fn title(layer: &layers::Layer, place: usize, lang: &str) -> String {
    let name = layer.name.trim();
    if name.is_empty() {
        format!("{} {}", tr(lang, "Layer", "Capa"), place + 1)
    } else {
        name.chars().take(80).collect()
    }
}

fn png(image: &DynamicImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// The whole picture as PNG, or a folder with each of its layers.
fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    if params.paths.is_empty() {
        return Err(tr(lang, "Choose an image", "Elige una imagen").into());
    }
    let mut said = String::new();
    for path in &params.paths {
        let data = read(path)?;
        let flat = flatten(&data);
        let name = |p: &Path| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        said = match params.action.as_str() {
            "png" => {
                params.ferret.progress(None, &name(path));
                let flat = flat?;
                if (flat.image.width(), flat.image.height()) != flat.size {
                    let why = tr(
                        lang,
                        "it only has a small copy of the whole picture",
                        "solo tiene una copia pequeña de la imagen entera",
                    );
                    return Err(format!("{}: {why}", name(path)));
                }
                let to = free_name(&path.with_extension("png"));
                save_new(&to, &png(&flat.image)?)?;
                format!("{} {}", tr(lang, "Saved as", "Guardado como"), name(&to))
            }
            "layers" => {
                // The layers are there also without the whole picture.
                let size = flat.map_or((0, 0), |f| f.size);
                let found = layers::read(&data, size)?;
                let all: Vec<_> = (0..found.list.len())
                    .filter(|i| found.can_draw(*i))
                    .collect();
                if all.is_empty() {
                    let why = tr(
                        lang,
                        "it has no layers that can be saved",
                        "no tiene capas que se puedan guardar",
                    );
                    return Err(format!("{}: {why}", name(path)));
                }
                let folder = free_name(&path.with_extension(""));
                std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
                let (mut saved, mut failed) = (0, 0);
                for (n, place) in all.iter().enumerate() {
                    let title = title(&found.list[*place], *place, lang);
                    let done = n as f32 / all.len() as f32;
                    params.ferret.progress(Some(done), &title);
                    let Ok((image, _)) = found.draw(&data, *place) else {
                        failed += 1;
                        continue;
                    };
                    let clean = |c: char| {
                        if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                            '_'
                        } else {
                            c
                        }
                    };
                    let title: String = title.chars().map(clean).collect();
                    let title = title.trim_end_matches(['.', ' ']);
                    let to = folder.join(format!("{:02} {title}.png", n + 1));
                    save_new(&free_name(&to), &png(&image.into())?)?;
                    saved += 1;
                }
                let count = trn(lang, saved, ("layer", "layers"), ("capa", "capas"));
                let mut said =
                    format!("{} {} {}", count, tr(lang, "saved in", "en"), name(&folder));
                if failed > 0 {
                    let not = tr(lang, "could not be read", "no se han podido leer");
                    said.push_str(&format!(". {failed} {not}"));
                }
                said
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

/// Krita and OpenRaster files are ZIPs holding the merged picture.
fn merged_in_zip(data: &[u8]) -> Result<Flat, String> {
    let mut zip =
        ZipArchive::new(Cursor::new(data)).map_err(|e| format!("Damaged image archive: {e}"))?;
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
    use std::io::Write;

    fn of(path: &Path) -> Params {
        let mut params = Params {
            path: Some(path.to_owned()),
            paths: vec![path.to_owned()],
            ..Default::default()
        };
        params.ferret.capabilities.push("controls".into());
        params
    }

    fn zipped(path: &Path, parts: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in parts {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn filled(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
        png(&image::RgbaImage::from_pixel(w, h, image::Rgba(color)).into()).unwrap()
    }

    fn pixel(resp: &Response, x: u32, y: u32) -> [u8; 4] {
        let picture = image::open(&resp.frames[0].path).unwrap().to_rgba8();
        picture.get_pixel(x, y).0
    }

    #[test]
    fn krita_merged_image() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.kra");
        zipped(&path, &[("mergedimage.png", &filled(9, 5, [0; 4]))]);
        let resp = preview(&of(&path)).unwrap();
        assert_eq!((resp.frames[0].width, resp.frames[0].height), (9, 5));
        std::fs::write(&path, b"something else").unwrap();
        assert!(preview(&of(&path)).is_err());
    }

    #[test]
    fn a_layer_alone_and_all_of_them_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.ora");
        let stack = r#"<image w="9" h="5"><stack><stack name="Group">
            <layer name="Eye/left" src="data/1.png" x="2" y="1" visibility="hidden"/></stack>
            <layer name="Back" src="data/2.png"/></stack></image>"#;
        let red = [255, 0, 0, 255];
        let whole = filled(9, 5, [0, 0, 255, 255]);
        zipped(
            &path,
            &[
                ("mergedimage.png", &whole),
                ("stack.xml", stack.as_bytes()),
                ("data/1.png", &filled(3, 2, red)),
                ("data/2.png", &whole),
            ],
        );
        let mut params = of(&path);
        let resp = preview(&params).unwrap();
        let names: Vec<_> = resp.controls[0].options.iter().map(|o| &o.label).collect();
        assert_eq!(names, ["All", "Eye/left", "Back"]);
        assert!(format!("{:?}", resp.blocks).contains("(hidden)"));
        assert_eq!(pixel(&resp, 2, 1), [0, 0, 255, 255]);
        let one = OptionValue::Text(resp.controls[0].options[1].id.clone());
        params.options.insert("layer".into(), one);
        let resp = preview(&params).unwrap();
        assert_eq!((pixel(&resp, 2, 1), pixel(&resp, 1, 1)), (red, [0; 4]));
        params.action = "layers".into();
        save(&params).unwrap();
        let eye = image::open(dir.path().join("a/01 Eye_left.png")).unwrap();
        assert_eq!((eye.width(), eye.height()), (3, 2));
        params.action = "png".into();
        save(&params).unwrap();
        assert!(dir.path().join("a.png").is_file());
    }

    /// The layer record of a PSD: a group with a layer of 2 × 1 in it.
    #[test]
    fn the_layers_of_photoshop() {
        let word = |v: u32| v.to_be_bytes();
        let record = |rect: [u32; 4], name: &[u8], section: Option<u32>, channels: &[u32]| {
            let mut out: Vec<u8> = rect.iter().flat_map(|v| word(*v)).collect();
            out.extend((channels.len() as u16).to_be_bytes());
            for (i, len) in channels.iter().enumerate() {
                // The first one is how solid it is.
                out.extend((i as i16 - 1).to_be_bytes());
                out.extend(word(*len));
            }
            out.extend(b"8BIMnorm\xff\0\0\0");
            let mut extra = vec![0; 8];
            extra.push(name.len() as u8);
            extra.extend(name);
            extra.resize(8 + (1 + name.len()).next_multiple_of(4), 0);
            if let Some(section) = section {
                extra.extend(b"8BIMlsct");
                extra.extend([word(4), word(section)].concat());
            }
            out.extend(word(extra.len() as u32));
            out.extend(extra);
            out
        };
        let mut info = 3u16.to_be_bytes().to_vec();
        info.extend(record([0; 4], b"end", Some(3), &[]));
        info.extend(record([0, 1, 1, 3], b"kiwi", None, &[4, 4, 7, 4]));
        info.extend(record([0; 4], b"Fruit", Some(1), &[]));
        info.extend([0, 0, 255, 128]);
        info.extend([0, 0, 10, 20]);
        info.extend([0, 1, 0, 3, 1, 30, 40]); // Packed.
        info.extend([0, 0, 50, 60]);
        let mut f = b"8BPS\0\x01\0\0\0\0\0\0\0\x03".to_vec();
        f.extend([word(1), word(3)].concat());
        f.extend([0, 8, 0, 3]);
        f.extend([0; 8]);
        f.extend(word(info.len() as u32 + 4));
        f.extend(word(info.len() as u32));
        f.extend(&info);
        f.extend([0; 11]);
        let found = layers::read(&f, (3, 1)).unwrap();
        let list: Vec<_> = found
            .list
            .iter()
            .map(|l| (l.name.as_str(), l.depth))
            .collect();
        assert_eq!(list, [("Fruit", 0), ("kiwi", 1)]);
        let one = found.placed(&f, 1).unwrap();
        let pixels: Vec<_> = one.pixels().map(|p| p.0).collect();
        assert_eq!(pixels, [[0; 4], [10, 30, 50, 255], [20, 40, 60, 128]]);
    }
}
