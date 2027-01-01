//! The pictures of microscopes: atomic force scans and the TIFF files of confocal and
//! fluorescence microscopes, with their brightness fitted to what they have.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod czi;
mod fits;
mod nanoscope;
mod paint;
mod series;
mod tiff;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use ferret_plugin_sdk::{
    MAX_FRAME_SIDE, PreviewBlock, Response, image_frame, read_limited, run_plugin, tr,
};
use image::DynamicImage;

use paint::{Layer, Plane, Range, fit, merge};
use series::Series;
use tiff::{Image, Tiff, tag};

/// The most pictures shown of one file.
const MOST: usize = 24;
/// The part of the values that may be darker or brighter than what is shown.
const CUT: f64 = 0.001;
/// The same for a scan: one particle is much higher than the rest.
const SCAN_CUT: f64 = 0.005;
/// Files that only the general decoder of pictures knows are read whole.
const MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The colors of the channels that bring none, as ImageJ gives them.
const COLORS: [[u8; 3]; 7] = [
    [255, 0, 0],
    [0, 255, 0],
    [0, 0, 255],
    [255, 255, 255],
    [0, 255, 255],
    [255, 0, 255],
    [255, 255, 0],
];
const WHITE: [u8; 3] = [255; 3];

fn main() {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, &params.ferret.language)
    });
}

fn render(path: &Path, lang: &str) -> Result<Response, String> {
    let open = |e| format!("Cannot read {}: {e}", path.display());
    let mut file = File::open(path).map_err(open)?;
    let mut head = Vec::new();
    file.by_ref()
        .take(64)
        .read_to_end(&mut head)
        .map_err(open)?;
    if nanoscope::is_one(&head) {
        return scan(&mut file, lang);
    }
    if fits::is_one(&head) {
        return sky(&mut file, lang);
    }
    if czi::is_one(&head) {
        return zeiss(&mut file, lang);
    }
    file.seek(SeekFrom::Start(0)).map_err(open)?;
    match Tiff::open(file)? {
        Some(tiff) => picture(path, tiff, lang),
        // `.001` is also the first part of a split archive: not for this plugin.
        None if is_picture(path) => Err(tr(
            lang,
            "This file is not a picture of a microscope, or it is damaged",
            "Este archivo no es una imagen de microscopio, o está dañado",
        )
        .into()),
        None => Ok(Response::default()),
    }
}

fn is_picture(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    ["tif", "tiff", "lsm", "czi", "fits", "fts"].contains(&ext.to_ascii_lowercase().as_str())
}

/// A number with three figures that count.
fn short(value: f64) -> String {
    let size = value.abs();
    if size > 0.0 && size < 0.001 {
        return format!("{value:.2e}");
    }
    let digits = if size == 0.0 {
        0
    } else {
        (2.0 - size.log10().floor()).max(0.0) as usize
    };
    let text = format!("{value:.digits$}");
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').into()
    } else {
        text
    }
}

fn with_unit(text: String, unit: &str) -> String {
    match unit {
        "" => text,
        "°" => text + unit,
        _ => format!("{text} {unit}"),
    }
}

// --- Atomic force ---------------------------------------------------------------------------

fn channel_name<'a>(lang: &str, name: &'a str) -> &'a str {
    match name {
        "Height" => tr(lang, "Height", "Altura"),
        "Height Sensor" => tr(lang, "Height Sensor", "Sensor de altura"),
        "Phase" => tr(lang, "Phase", "Fase"),
        "Amplitude" => tr(lang, "Amplitude", "Amplitud"),
        "Amplitude Error" => tr(lang, "Amplitude Error", "Error de amplitud"),
        "Peak Force Error" => tr(lang, "Peak Force Error", "Error de fuerza máxima"),
        "Deflection" => tr(lang, "Deflection", "Deflexión"),
        "Deflection Error" => tr(lang, "Deflection Error", "Error de deflexión"),
        "Friction" => tr(lang, "Friction", "Fricción"),
        "Adhesion" => tr(lang, "Adhesion", "Adhesión"),
        "Deformation" => tr(lang, "Deformation", "Deformación"),
        "" => tr(lang, "Image", "Imagen"),
        other => other,
    }
}

fn scan(file: &mut File, lang: &str) -> Result<Response, String> {
    let scan = nanoscope::read(file)?;
    let mut blocks = Vec::new();
    let first = scan.channels.first();
    if let Some(first) = first {
        if let Some((x, y, unit)) = &first.size {
            let size = format!("{} × {} {unit}", short(*x), short(*y));
            blocks.push(PreviewBlock::field(tr(lang, "Scan", "Barrido"), size));
        }
        let points = format!("{} × {}", first.plane.width, first.plane.height);
        blocks.push(PreviewBlock::field(tr(lang, "Points", "Puntos"), points));
    }
    for (label, value) in [
        (tr(lang, "Mode", "Modo"), &scan.mode),
        (tr(lang, "Microscope", "Microscopio"), &scan.microscope),
        (tr(lang, "Date", "Fecha"), &scan.date),
    ] {
        if !value.is_empty() {
            blocks.push(PreviewBlock::field(label, value.as_str()));
        }
    }
    let mut frames = Vec::new();
    let mut leveled = false;
    let missing = scan.channels.iter().map(|c| c.missing).max().unwrap_or(0);
    for (i, channel) in scan.channels.into_iter().take(MOST).enumerate() {
        let is_height = channel.is_height();
        let mut plane = channel.plane;
        let mut name = channel_name(lang, &channel.name).to_owned();
        if is_height {
            paint::level(&mut plane);
            leveled = true;
            let label = tr(lang, "Roughness (Rq)", "Rugosidad (Rq)");
            let label = format!("{label}, {}", name.to_lowercase());
            let value = with_unit(short(paint::roughness(&plane)), &channel.unit);
            blocks.push(PreviewBlock::field(&label, value));
        }
        let set = channel.shown.filter(|_| is_height);
        let set = set.and_then(|size| paint::around(&plane, size));
        let range = set.unwrap_or_else(|| fit([&plane], SCAN_CUT));
        let direction = match channel.direction.as_str() {
            "Trace" => tr(lang, "trace", "ida"),
            "Retrace" => tr(lang, "retrace", "vuelta"),
            _ => "",
        };
        if !direction.is_empty() {
            name = format!("{name} ({direction})");
        }
        let label = if is_height {
            // Where zero is says nothing of a surface.
            let span = f64::from(range.high) - f64::from(range.low);
            format!("{name} · {}", with_unit(short(span), &channel.unit))
        } else {
            let (low, high) = (short(range.low.into()), short(range.high.into()));
            let to = tr(lang, "to", "a");
            format!(
                "{name} · {}",
                with_unit(format!("{low} {to} {high}"), &channel.unit)
            )
        };
        let img = paint::surface(&plane, range);
        frames.push(image_frame("micro", i, img, Some(label))?);
    }
    if missing > 0 {
        let text = tr(
            lang,
            "The scan was stopped: the last lines have no data.",
            "El barrido se paró: las últimas líneas no tienen datos.",
        );
        blocks.push(PreviewBlock::note(text));
    }
    blocks.push(PreviewBlock::note(if frames.is_empty() {
        tr(
            lang,
            "This file has measurements but no image: force curves are not shown.",
            "Este archivo tiene medidas pero ninguna imagen: las curvas de fuerza no se muestran.",
        )
    } else if leveled {
        tr(
            lang,
            "The tilt of the sample and the jumps between lines are taken away to show the height. The file does not change.",
            "Para mostrar la altura se quitan la inclinación de la muestra y los saltos entre líneas. El archivo no cambia.",
        )
    } else {
        tr(
            lang,
            "The colors go from the lowest value to the highest.",
            "Los colores van del valor más bajo al más alto.",
        )
    }));
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

// --- Astronomy ------------------------------------------------------------------------------

/// Brightens what is faint, as the programs of astronomy do: a star is thousands of times
/// brighter than the nebula around it.
fn stretch(plane: &mut Plane) {
    const BEND: f32 = 10.0;
    let range = fit([&*plane], SCAN_CUT);
    for value in &mut plane.values {
        let place = ((*value - range.low) / (range.high - range.low)).clamp(0.0, 1.0);
        *value = (BEND * place).asinh() / BEND.asinh();
    }
}

fn gray(plane: &Plane) -> DynamicImage {
    let layer = Layer {
        plane,
        range: Range {
            low: 0.0,
            high: 1.0,
        },
        color: WHITE,
    };
    merge(&[layer])
}

fn sky(file: &mut File, lang: &str) -> Result<Response, String> {
    let parts = fits::read(file);
    let main = parts.first().ok_or_else(|| {
        tr(
            lang,
            "This FITS file is damaged",
            "Este archivo FITS está dañado",
        )
    })?;
    let mut blocks = Vec::new();
    let image = parts.iter().find_map(|p| p.image().map(|size| (p, size)));
    if let Some((part, (w, h, planes))) = image {
        let mut size = format!("{w} × {h} px");
        if planes > 1 {
            size = format!("{size} × {planes}");
        }
        blocks.push(PreviewBlock::field(tr(lang, "Size", "Tamaño"), size));
        let bits = part.bits();
        let depth = if bits < 0 {
            let kind = tr(lang, "real numbers", "números reales");
            format!("{} bits, {kind}", bits.unsigned_abs())
        } else {
            format!("{bits} bits")
        };
        blocks.push(PreviewBlock::field(tr(lang, "Depth", "Profundidad"), depth));
    }
    // What the telescope says of itself, in the first part that says it.
    for (label, key) in [
        (tr(lang, "Object", "Objeto"), "OBJECT"),
        (tr(lang, "Telescope", "Telescopio"), "TELESCOP"),
        (tr(lang, "Instrument", "Instrumento"), "INSTRUME"),
        (tr(lang, "Filter", "Filtro"), "FILTER"),
        (tr(lang, "Exposure (s)", "Exposición (s)"), "EXPTIME"),
        (tr(lang, "Date", "Fecha"), "DATE-OBS"),
    ] {
        let found = parts
            .iter()
            .find_map(|p| p.get(key).filter(|v| !v.is_empty()));
        if let Some(value) = found {
            blocks.push(PreviewBlock::field(label, value));
        }
    }
    let mut frames = Vec::new();
    let mut shown = 0;
    let mut total = 0;
    for part in &parts {
        let Some((w, h, planes)) = part.image() else {
            continue;
        };
        total += planes;
        let room = MOST - shown;
        if room == 0 {
            continue;
        }
        let step = step_of(w, h);
        for at in spread(planes, room) {
            let Ok(mut plane) = part.plane(file, at, step) else {
                blocks.push(PreviewBlock::note(tr(
                    lang,
                    "The file is cut short: not every picture could be read.",
                    "El archivo está cortado: no se pudieron leer todas las imágenes.",
                )));
                break;
            };
            stretch(&mut plane);
            let mut label = part.get("EXTNAME").unwrap_or_default().to_owned();
            if planes > 1 {
                let number = format!("{}/{planes}", at + 1);
                label = format!("{label} {number}").trim_start().to_owned();
            }
            let label = Some(label).filter(|l| !l.is_empty());
            frames.push(image_frame("micro", frames.len(), gray(&plane), label)?);
            shown += 1;
        }
    }
    for part in &parts {
        if let Some((rows, names)) = part.table() {
            if part.compressed() {
                blocks.push(PreviewBlock::note(tr(
                    lang,
                    "This file has compressed pictures, which cannot be shown yet.",
                    "Este archivo tiene imágenes comprimidas, que todavía no se pueden mostrar.",
                )));
                continue;
            }
            let name = part.get("EXTNAME").unwrap_or(tr(lang, "Table", "Tabla"));
            let count = tr(lang, "rows", "filas");
            let value = format!("{rows} {count}: {}", names.join(", "));
            blocks.push(PreviewBlock::field(name, value));
        }
    }
    if shown < total && shown == MOST {
        blocks.push(PreviewBlock::note(some_of(lang, shown, total)));
    }
    if shown > 0 {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "What is faint is brightened so that it can be seen. The file does not change.",
            "Lo tenue se aclara para que se vea. El archivo no cambia.",
        )));
    } else if main.image().is_none() && blocks.is_empty() {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "This file has no pictures or tables.",
            "Este archivo no tiene imágenes ni tablas.",
        )));
    }
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

// --- Zeiss ----------------------------------------------------------------------------------

/// The names and colors of the channels, and the side of a pixel in µm.
struct About {
    names: Vec<String>,
    colors: Vec<Option<[u8; 3]>>,
    pixel: Option<(f64, f64)>,
    objective: String,
    date: String,
}

/// `#AARRGGBB`, as they are written.
fn color_of(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#')?;
    let hex = hex.get(hex.len().checked_sub(6)?..)?;
    let value = u32::from_str_radix(hex, 16).ok()?;
    let [_, r, g, b] = value.to_be_bytes();
    Some([r, g, b])
}

fn about(xml: &str) -> About {
    let mut about = About {
        names: Vec::new(),
        colors: Vec::new(),
        pixel: None,
        objective: String::new(),
        date: String::new(),
    };
    let Ok(doc) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) else {
        return about;
    };
    let all = |name: &'static str| doc.descendants().filter(move |n| n.has_tag_name(name));
    let inside = |node: roxmltree::Node<'_, '_>, name: &str| {
        let found = node.children().find(|c| c.has_tag_name(name));
        found.and_then(|c| c.text()).unwrap_or_default().to_owned()
    };
    let channels = |parent: &'static str| {
        all("Channel").filter(move |c| {
            let list = c.parent().and_then(|p| p.parent());
            list.is_some_and(|p| p.has_tag_name(parent))
        })
    };
    let image: Vec<_> = channels("Dimensions").collect();
    // Those chosen to look at it go before those of the camera.
    let shown: Vec<_> = channels("DisplaySetting").collect();
    for (i, channel) in image.iter().enumerate() {
        about
            .names
            .push(channel.attribute("Name").unwrap_or_default().to_owned());
        let chosen = shown.get(i).and_then(|c| color_of(&inside(*c, "Color")));
        about
            .colors
            .push(chosen.or_else(|| color_of(&inside(*channel, "Color"))));
    }
    let side = |id: &str| {
        let item = all("Distance").find(|d| d.attribute("Id") == Some(id))?;
        let metres: f64 = inside(item, "Value").parse().ok()?;
        (metres > 0.0 && metres.is_finite()).then_some(metres * 1e6)
    };
    about.pixel = side("X").zip(side("Y"));
    let first = |name: &'static str| {
        all(name)
            .find_map(|n| n.text())
            .unwrap_or_default()
            .to_owned()
    };
    about.objective = first("ObjectiveName");
    about.date = first("AcquisitionDateAndTime").chars().take(10).collect();
    about
}

fn zeiss(file: &mut File, lang: &str) -> Result<Response, String> {
    let mut czi = czi::Czi::read(file)?;
    let about = about(&czi.xml);
    let distinct = |of: fn(&czi::Part) -> i32| {
        let mut all: Vec<i32> = czi.parts.iter().map(of).collect();
        all.sort_unstable();
        all.dedup();
        all
    };
    let channels = distinct(|p| p.channel);
    let heights = distinct(|p| p.z);
    let moments = distinct(|p| p.t);
    let step = step_of(czi.width, czi.height);
    let camera = czi.samples() == 3;
    let count = channels.len().min(COLORS.len());
    let several = count > 1 && !camera;
    let total = heights.len() * moments.len();
    let pixels = czi.width.div_ceil(step) * czi.height.div_ceil(step) * count * czi.samples();
    let room = (100_000_000 / pixels.max(1)).clamp(1, MOST);
    let picked = spread(total, room);
    // The planes of each picture: the channels, or the three colors of a camera.
    let mut read: Vec<Vec<Plane>> = Vec::new();
    for at in &picked {
        let z = heights.get(at % heights.len()).copied().unwrap_or(0);
        let t = moments.get(at / heights.len()).copied().unwrap_or(0);
        let mut planes = Vec::new();
        for channel in channels.iter().take(if camera { 1 } else { count }) {
            planes.extend(czi.planes(file, (*channel, z, t), step)?);
        }
        read.push(planes);
    }
    let layers = if camera { 3 } else { count };
    // The colors of a camera share their brightness, so that white stays white.
    let ranges: Vec<Range> = (0..layers)
        .map(|c| {
            let (from, n) = if camera { (0, 3) } else { (c, 1) };
            fit(read.iter().flat_map(|p| p.iter().skip(from).take(n)), CUT)
        })
        .collect();
    let channel_color = |c: usize| {
        let own = channels.get(c).and_then(|i| usize::try_from(*i).ok());
        own.and_then(|i| about.colors.get(i).copied().flatten())
            .unwrap_or(COLORS[c % COLORS.len()])
    };
    let color = |c: usize| match () {
        () if camera => COLORS[c % 3],
        () if several => channel_color(c),
        () => WHITE,
    };
    let draw = |planes: &[Plane]| {
        let layers: Vec<Layer> = planes
            .iter()
            .enumerate()
            .zip(&ranges)
            .map(|((c, plane), range)| Layer {
                plane,
                range: *range,
                color: color(c),
            })
            .collect();
        merge(&layers)
    };
    let name = |c: usize| {
        let own = channels.get(c).and_then(|i| usize::try_from(*i).ok());
        let own = own
            .and_then(|i| about.names.get(i))
            .filter(|n| !n.is_empty());
        own.cloned()
            .unwrap_or_else(|| format!("{} {}", tr(lang, "Channel", "Canal"), c + 1))
    };
    let mut frames = Vec::new();
    let mut add = |img: DynamicImage, label: Option<String>| {
        image_frame("micro", frames.len(), img, label).map(|f| frames.push(f))
    };
    if heights.len() > 1 && moments.len() == 1 && picked.len() == total {
        let label = tr(
            lang,
            "All the heights (maximum)",
            "Todas las alturas (máximo)",
        );
        add(draw(&brightest(&read, layers)), Some(label.into()))?;
    }
    let scenes = czi.scenes;
    let scene = |n: usize| format!("{} {n}/{scenes}", tr(lang, "Scene", "Escena"));
    for (i, (at, planes)) in picked.iter().zip(&read).enumerate() {
        let mut parts = Vec::new();
        if scenes > 1 {
            parts.push(scene(1));
        }
        if several {
            parts.push(tr(lang, "Merge", "Combinada").to_owned());
        }
        if heights.len() > 1 {
            parts.push(format!("Z {}/{}", at % heights.len() + 1, heights.len()));
        }
        if moments.len() > 1 {
            parts.push(format!("T {}/{}", at / heights.len() + 1, moments.len()));
        }
        add(
            draw(planes),
            Some(parts.join(" · ")).filter(|p| !p.is_empty()),
        )?;
        if i > 0 || !several {
            continue;
        }
        for (c, (plane, range)) in planes.iter().zip(&ranges).enumerate() {
            let layer = Layer {
                plane,
                range: *range,
                color: channel_color(c),
            };
            add(merge(&[layer]), Some(name(c)))?;
        }
    }
    // One picture of each of the other scenes, with the same light as the first.
    let first = picked.first().copied().unwrap_or(0);
    let z = heights.get(first % heights.len()).copied().unwrap_or(0);
    let t = moments.get(first / heights.len()).copied().unwrap_or(0);
    for n in 1..scenes.min(MOST) {
        czi.show(n);
        let step = step_of(czi.width, czi.height);
        let mut planes = Vec::new();
        for channel in channels.iter().take(if camera { 1 } else { count }) {
            planes.extend(czi.planes(file, (*channel, z, t), step)?);
        }
        add(draw(&planes), Some(scene(n + 1)))?;
    }
    czi.show(0);
    let mut blocks = Vec::new();
    let size = format!("{} × {} px", czi.width, czi.height);
    blocks.push(PreviewBlock::field(tr(lang, "Size", "Tamaño"), size));
    let depth = format!("{} bits", czi.bits());
    blocks.push(PreviewBlock::field(tr(lang, "Depth", "Profundidad"), depth));
    if let Some((x, y)) = about.pixel {
        let real = format!(
            "{} × {} µm",
            short(x * czi.width as f64),
            short(y * czi.height as f64)
        );
        blocks.push(PreviewBlock::field(
            tr(lang, "Real size", "Tamaño real"),
            real,
        ));
        let pixel = format!("{} µm", short(x));
        blocks.push(PreviewBlock::field(tr(lang, "Pixel", "Píxel"), pixel));
    }
    if !camera {
        let names: Vec<String> = (0..count).map(name).collect();
        let label = tr(lang, "Channels", "Canales");
        blocks.push(PreviewBlock::field(label, names.join(", ")));
    }
    for (label, n) in [
        (tr(lang, "Heights", "Alturas"), heights.len()),
        (tr(lang, "Moments", "Momentos"), moments.len()),
    ] {
        if n > 1 {
            blocks.push(PreviewBlock::field(label, n.to_string()));
        }
    }
    for (label, value) in [
        (tr(lang, "Objective", "Objetivo"), &about.objective),
        (tr(lang, "Date", "Fecha"), &about.date),
    ] {
        if !value.is_empty() {
            blocks.push(PreviewBlock::field(label, value.as_str()));
        }
    }
    if scenes > 1 {
        let label = tr(lang, "Scenes", "Escenas");
        blocks.push(PreviewBlock::field(label, scenes.to_string()));
        let shown = scenes.min(MOST);
        let text = match lang {
            "es" => {
                format!("Los datos y los detalles son de la primera escena; se muestran {shown}.")
            }
            _ => format!("The facts and the details are of the first scene; {shown} are shown."),
        };
        blocks.push(PreviewBlock::note(text));
    }
    if picked.len() < total {
        blocks.push(PreviewBlock::note(some_of(lang, picked.len(), total)));
    }
    blocks.push(PreviewBlock::note(fitted(lang)));
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

// --- TIFF -----------------------------------------------------------------------------------

fn step_of(width: usize, height: usize) -> usize {
    width.max(height).div_ceil(MAX_FRAME_SIDE as usize).max(1)
}

/// Up to `most` of `count`, from the first to the last.
fn spread(count: usize, most: usize) -> Vec<usize> {
    if count <= most {
        return (0..count).collect();
    }
    let last = (count - 1) as f64 / (most.max(2) - 1) as f64;
    (0..most)
        .map(|i| (i as f64 * last).round() as usize)
        .collect()
}

fn upright(img: DynamicImage, orientation: u64) -> DynamicImage {
    let found = u8::try_from(orientation).ok();
    let found = found.and_then(image::metadata::Orientation::from_exif);
    let mut img = img;
    if let Some(found) = found {
        img.apply_orientation(found);
    }
    img
}

fn picture(path: &Path, mut tiff: Tiff, lang: &str) -> Result<Response, String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if let Some(series) = series::find(&mut tiff, name)
        && let Some(first) = tiff.images.first().cloned()
        && first.known()
    {
        return stack(tiff, &first, series, lang);
    }
    pages(path, tiff, lang)
}

fn sizes(blocks: &mut Vec<PreviewBlock>, image: &Image, lang: &str) {
    let size = format!("{} × {} px", image.width, image.height);
    blocks.push(PreviewBlock::field(tr(lang, "Size", "Tamaño"), size));
    let kind = match image.format {
        3 => tr(lang, "real numbers", "números reales"),
        2 => tr(lang, "with sign", "con signo"),
        _ => "",
    };
    let bits = format!("{} bits {kind}", image.bits);
    let label = tr(lang, "Depth", "Profundidad");
    blocks.push(PreviewBlock::field(label, bits.trim_end()));
}

/// The images of an experiment: channels, heights and moments.
fn stack(mut tiff: Tiff, first: &Image, series: Series, lang: &str) -> Result<Response, String> {
    let step = step_of(first.width, first.height);
    let count = series.channels.len();
    let several = count > 1;
    // Each channel by itself comes after the merge of the first plane shown.
    let alone = if several { count.min(7) } else { 0 };
    let total = series.slices * series.times;
    // Every plane read is kept: big ones or many channels leave room for fewer.
    let pixels = first.width.div_ceil(step) * first.height.div_ceil(step) * count;
    let room = (200_000_000 / pixels.max(1)).clamp(1, MOST);
    let picked = spread(total, room);
    let mut read: Vec<Vec<Plane>> = Vec::new();
    for at in &picked {
        let (z, t) = (at % series.slices, at / series.slices);
        let mut planes = Vec::new();
        let mut last: Option<(usize, u64, Vec<Plane>)> = None;
        for c in 0..count {
            let plane = series.source(c, z, t).and_then(|source| {
                let key = (source.image, source.shift);
                if last.as_ref().is_none_or(|(i, s, _)| (*i, *s) != key) {
                    let image = tiff.images.get(source.image)?.clone();
                    // One of another size cannot go with the others, and may be damaged.
                    if (image.width, image.height) != (first.width, first.height) {
                        return None;
                    }
                    let pixels = tiff.pixels(&image, step, source.shift).ok()?;
                    last = Some((key.0, key.1, pixels.planes));
                }
                let (_, _, planes) = last.as_mut()?;
                planes.get_mut(source.sample).map(std::mem::take)
            });
            planes.push(plane.unwrap_or_default());
        }
        read.push(planes);
    }
    let ranges: Vec<Range> = (0..count)
        .map(|c| fit(read.iter().filter_map(|p| p.get(c)), CUT))
        .collect();
    let color = |c: usize| match series.channels.get(c).and_then(|c| c.color) {
        _ if !several => WHITE,
        Some(color) => color,
        None => COLORS[c % COLORS.len()],
    };
    let shape = |planes: &[Plane]| {
        planes
            .iter()
            .find(|p| !p.values.is_empty())
            .map(|p| (p.width, p.height))
    };
    let draw = |planes: &[Plane]| {
        let size = shape(planes);
        // Planes of another size cannot be put one over the other.
        let layers: Vec<Layer> = planes
            .iter()
            .enumerate()
            .filter(|(_, p)| Some((p.width, p.height)) == size && !p.values.is_empty())
            .map(|(c, plane)| Layer {
                plane,
                range: ranges[c],
                color: color(c),
            })
            .collect();
        upright(merge(&layers), first.orientation)
    };
    let mut frames = Vec::new();
    let mut add = |img: DynamicImage, label: Option<String>| {
        image_frame("micro", frames.len(), img, label).map(|f| frames.push(f))
    };
    // All the heights at once, the way confocal images are looked at.
    if series.slices > 1 && series.times == 1 && picked.len() == total {
        let label = tr(
            lang,
            "All the heights (maximum)",
            "Todas las alturas (máximo)",
        );
        add(draw(&brightest(&read, count)), Some(label.into()))?;
    }
    for (i, (at, planes)) in picked.iter().zip(&read).enumerate() {
        let mut parts = Vec::new();
        if several {
            parts.push(tr(lang, "Merge", "Combinada").to_owned());
        }
        if series.slices > 1 {
            parts.push(format!("Z {}/{}", at % series.slices + 1, series.slices));
        }
        if series.times > 1 {
            parts.push(format!("T {}/{}", at / series.slices + 1, series.times));
        }
        add(
            draw(planes),
            Some(parts.join(" · ")).filter(|p| !p.is_empty()),
        )?;
        if i > 0 {
            continue;
        }
        for (c, plane) in planes.iter().enumerate().take(alone) {
            if plane.values.is_empty() {
                continue;
            }
            let layer = Layer {
                plane,
                range: ranges[c],
                color: WHITE,
            };
            let label = named(&series, c, lang);
            add(upright(merge(&[layer]), first.orientation), Some(label))?;
        }
    }
    let mut blocks = Vec::new();
    sizes(&mut blocks, first, lang);
    if let Some((x, y, unit)) = &series.pixel {
        let real = format!(
            "{} × {} {unit}",
            short(x * first.width as f64),
            short(y * first.height as f64)
        );
        let label = tr(lang, "Real size", "Tamaño real");
        blocks.push(PreviewBlock::field(label, real));
        let pixel = format!("{} {unit}", short(*x));
        blocks.push(PreviewBlock::field(tr(lang, "Pixel", "Píxel"), pixel));
        if let Some(depth) = series.depth.filter(|_| series.slices > 1) {
            let label = tr(lang, "Between heights", "Entre alturas");
            let depth = format!("{} {unit}", short(depth));
            blocks.push(PreviewBlock::field(label, depth));
        }
    }
    if several {
        let names: Vec<String> = (0..count).map(|c| named(&series, c, lang)).collect();
        let label = tr(lang, "Channels", "Canales");
        blocks.push(PreviewBlock::field(label, names.join(", ")));
    }
    for (label, n) in [
        (tr(lang, "Heights", "Alturas"), series.slices),
        (tr(lang, "Moments", "Momentos"), series.times),
    ] {
        if n > 1 {
            blocks.push(PreviewBlock::field(label, n.to_string()));
        }
    }
    let label = tr(lang, "Written by", "Escrito por");
    blocks.push(PreviewBlock::field(label, series.program));
    if picked.len() < total {
        blocks.push(PreviewBlock::note(some_of(lang, picked.len(), total)));
    }
    blocks.push(PreviewBlock::note(fitted(lang)));
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn named(series: &Series, c: usize, lang: &str) -> String {
    match series.channels.get(c) {
        Some(channel) if !channel.name.is_empty() => channel.name.clone(),
        _ => format!("{} {}", tr(lang, "Channel", "Canal"), c + 1),
    }
}

fn brightest(read: &[Vec<Plane>], count: usize) -> Vec<Plane> {
    (0..count)
        .map(|c| {
            let mut planes = read.iter().filter_map(|p| p.get(c));
            let mut top = planes.next().cloned().unwrap_or_default();
            for plane in planes.filter(|p| p.width == read[0][c].width) {
                for (a, b) in top.values.iter_mut().zip(&plane.values) {
                    *a = a.max(*b);
                }
            }
            top
        })
        .collect()
}

fn some_of(lang: &str, shown: usize, total: usize) -> String {
    match lang {
        "es" => format!("Se muestran {shown} de {total} imágenes, repartidas por todo el archivo."),
        _ => format!("{shown} of {total} images are shown, from all along the file."),
    }
}

fn fitted(lang: &str) -> &'static str {
    tr(
        lang,
        "The brightness is fitted to be seen. The file does not change.",
        "El brillo se ajusta para que se vea. El archivo no cambia.",
    )
}

/// The images of a TIFF that says nothing about them.
fn pages(path: &Path, mut tiff: Tiff, lang: &str) -> Result<Response, String> {
    let whole: Vec<Image> = tiff.images.iter().filter(|i| !i.reduced).cloned().collect();
    let images = if whole.is_empty() {
        tiff.images.clone()
    } else {
        whole
    };
    let Some(first) = images.first().cloned() else {
        return Err(tr(
            lang,
            "This TIFF has no image inside",
            "Este TIFF no tiene ninguna imagen dentro",
        )
        .into());
    };
    let mut blocks = Vec::new();
    sizes(&mut blocks, &first, lang);
    let known = images.iter().filter(|i| i.known()).count();
    if known == 0 {
        // JPEG, fax and the like: pictures and scanned sheets, not measurements.
        let img = general(path, lang)?;
        return Ok(Response {
            blocks,
            frames: vec![image_frame(
                "micro",
                0,
                upright(img, first.orientation),
                None,
            )?],
            ..Default::default()
        });
    }
    let picked = spread(images.len(), MOST);
    let mut frames = Vec::new();
    let mut changed = false;
    let mut failed = None;
    // The same brightness for all the images of a stack.
    let stack = images.iter().all(|i| {
        (i.width, i.height, i.bits, i.samples) == (first.width, first.height, first.bits, 1)
    });
    let mut shared: Option<Range> = None;
    for at in &picked {
        let image = &images[*at];
        let drawn = plain(&mut tiff, image, stack.then_some(&mut shared));
        let (img, fitted) = match drawn {
            Ok(done) => done,
            Err(e) => {
                failed = Some(e);
                continue;
            }
        };
        changed |= fitted;
        let label = (images.len() > 1).then(|| format!("{}/{}", at + 1, images.len()));
        let img = upright(img, image.orientation);
        frames.push(image_frame("micro", frames.len(), img, label)?);
    }
    if let (true, Some(e)) = (frames.is_empty(), failed) {
        return Err(e);
    }
    if images.len() > 1 {
        let label = tr(lang, "Images", "Imágenes");
        blocks.push(PreviewBlock::field(label, images.len().to_string()));
    }
    if let Some((x, y)) = resolution(&mut tiff, &first) {
        let real = format!(
            "{} × {} mm",
            short(x * first.width as f64),
            short(y * first.height as f64)
        );
        let label = tr(lang, "Real size", "Tamaño real");
        blocks.push(PreviewBlock::field(label, real));
    }
    if picked.len() < images.len() {
        blocks.push(PreviewBlock::note(some_of(
            lang,
            frames.len(),
            images.len(),
        )));
    }
    if changed {
        blocks.push(PreviewBlock::note(fitted(lang)));
    }
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

/// The millimeters of a pixel, when they are not those of a screen or a sheet of paper.
fn resolution(tiff: &mut Tiff, image: &Image) -> Option<(f64, f64)> {
    let unit = match tiff.value(image, tag::RESOLUTION_UNIT)? {
        2 => 25.4,
        3 => 10.0,
        _ => return None,
    };
    let x = tiff.fraction(image, tag::X_RESOLUTION)?;
    let y = tiff.fraction(image, tag::X_RESOLUTION + 1)?;
    // From 50 pixels in a millimeter on, it is something small.
    (x / unit > 50.0 && y / unit > 50.0).then_some((unit / x, unit / y))
}

/// What the general decoder of pictures makes of it.
fn general(path: &Path, lang: &str) -> Result<DynamicImage, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let bytes = read_limited(file, MAX_BYTES, tr(lang, "This picture", "Esta imagen"))?;
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Tiff).map_err(|e| {
        let what = tr(
            lang,
            "This kind of TIFF cannot be shown",
            "Este tipo de TIFF no se puede mostrar",
        );
        format!("{what}: {e}")
    })
}

/// One image, and whether its brightness was fitted.
fn plain(
    tiff: &mut Tiff,
    image: &Image,
    shared: Option<&mut Option<Range>>,
) -> Result<(DynamicImage, bool), String> {
    let step = step_of(image.width, image.height);
    let mut planes = tiff.pixels(image, step, 0)?.planes;
    let whole = 2f32.powi(image.bits.min(64) as i32) - 1.0;
    let full = Range {
        low: 0.0,
        high: whole,
    };
    // Eight bits of an ordinary picture are already what is to be seen.
    let ready = image.format == 1 && image.bits <= 8;
    if image.photometric == 3 {
        let map = tiff.values(image, tag::COLOR_MAP);
        let size = 1usize << image.bits.min(16);
        if let (Some(plane), true) = (planes.first(), map.len() >= size * 3) {
            return Ok((palette(plane, &map, size), false));
        }
    }
    if planes.len() >= 3 && matches!(image.photometric, 2 | 5 | 6 | 8) {
        let four = planes.len() >= 4 && image.photometric == 5;
        planes.truncate(if four { 4 } else { 3 });
        let range = fit(&planes, CUT);
        // Many cameras write 12 bits in the lower part of 16.
        let dim = !ready && (image.format != 1 || range.high < whole / 4.0);
        let range = if dim && image.photometric == 2 {
            Range {
                low: range.low.min(0.0),
                high: range.high,
            }
        } else {
            full
        };
        return Ok((colors(&planes, range, image.photometric), range != full));
    }
    planes.truncate(1);
    let Some(plane) = planes.first_mut() else {
        return Err("This picture is empty".into());
    };
    let mut range = if ready {
        full
    } else {
        let own = fit([&*plane], CUT);
        match shared {
            Some(all) => *all.get_or_insert(own),
            None => own,
        }
    };
    if image.photometric == 0 {
        // Zero is white.
        plane.values.iter_mut().for_each(|v| *v = -*v);
        range = Range {
            low: -range.high,
            high: -range.low,
        };
    }
    let layer = Layer {
        plane,
        range,
        color: WHITE,
    };
    Ok((merge(&[layer]), !ready))
}

fn palette(plane: &Plane, map: &[u64], size: usize) -> DynamicImage {
    let width = plane.width.max(1);
    let img = image::RgbImage::from_fn(width as u32, plane.height as u32, |x, y| {
        let value = plane.values.get(y as usize * width + x as usize);
        let at = value.map_or(0, |v| v.max(0.0) as usize).min(size - 1);
        image::Rgb([0, 1, 2].map(|c| (map[c * size + at] >> 8) as u8))
    });
    img.into()
}

/// Red, green and blue from the numbers of each pixel.
fn colors(planes: &[Plane], range: Range, photometric: u64) -> DynamicImage {
    let width = planes.first().map_or(1, |p| p.width.max(1));
    let height = planes.first().map_or(0, |p| p.height);
    let span = (range.high - range.low).max(f32::MIN_POSITIVE);
    let img = image::RgbImage::from_fn(width as u32, height as u32, |x, y| {
        let at = y as usize * width + x as usize;
        let get = |c: usize| {
            let value = planes.get(c).and_then(|p| p.values.get(at));
            value.copied().filter(|v| v.is_finite()).unwrap_or(0.0)
        };
        let part = |c: usize| ((get(c) - range.low) / span).clamp(0.0, 1.0);
        let light = match photometric {
            5 => {
                let black = if planes.len() > 3 { part(3) } else { 0.0 };
                [0, 1, 2].map(|c| (1.0 - part(c)) * (1.0 - black))
            }
            6 => {
                let (l, b, r) = (part(0), part(1) - 128.0 / 255.0, part(2) - 128.0 / 255.0);
                [
                    l + 1.402 * r,
                    l - 0.344_14 * b - 0.714_14 * r,
                    l + 1.772 * b,
                ]
            }
            8 => lab(part(0) * 100.0, [get(1), get(2)].map(|v| signed(v, span))),
            _ => [0, 1, 2].map(part),
        };
        image::Rgb(light.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8))
    });
    img.into()
}

/// The two colors of Lab are numbers with sign, whatever the file says of the others.
fn signed(value: f32, span: f32) -> f32 {
    let value = value / span * 255.0;
    if value >= 128.0 { value - 256.0 } else { value }
}

/// CIELab in the light of printed paper (D50), to the colors of a screen.
fn lab(l: f32, [a, b]: [f32; 2]) -> [f32; 3] {
    let y = (l + 16.0) / 116.0;
    let back = |t: f32| {
        if t > 6.0 / 29.0 {
            t.powi(3)
        } else {
            (t - 4.0 / 29.0) * 0.128_418_55
        }
    };
    let (x, y, z) = (
        0.9642 * back(y + a / 500.0),
        back(y),
        0.8251 * back(y - b / 200.0),
    );
    let screen = |v: f32| {
        if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    };
    [
        screen(3.1339 * x - 1.6169 * y - 0.4906 * z),
        screen(-0.9788 * x + 1.9161 * y + 0.0335 * z),
        screen(0.0719 * x - 0.2290 * y + 1.4052 * z),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../e2e/fixtures")
            .join(name)
    }

    fn labels(answer: &Response) -> Vec<&str> {
        let labels = answer.frames.iter().map(|f| f.label.as_deref());
        labels.map(Option::unwrap_or_default).collect()
    }

    fn open(frame: &ferret_plugin_sdk::ImageFrame) -> image::RgbImage {
        image::open(&frame.path).unwrap().into_rgb8()
    }

    fn save(name: &str, img: DynamicImage) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        img.save_with_format(&path, image::ImageFormat::Tiff)
            .unwrap();
        (dir, path)
    }

    #[test]
    fn a_scan_has_its_units_and_the_first_line_below() {
        let mut file = File::open(sample("sample.003")).unwrap();
        let scan = nanoscope::read(&mut file).unwrap();
        let height = &scan.channels[0];
        assert_eq!((height.unit.as_str(), height.missing), ("nm", 0));
        let row = &height.plane.values[63 * 64..];
        // Along the first line: 31 points of 0.5 nm, and then the step of 10 nm.
        assert!((row[31] - row[0] - 15.5).abs() < 0.01);
        assert!((row[32] - row[31] - 10.5).abs() < 0.01);
        // 63 lines later it is 12.6 nm higher.
        assert!((height.plane.values[0] - row[0] - 12.6).abs() < 0.01);
        let answer = render(&sample("sample.003"), "en").unwrap();
        assert_eq!(answer.frames.len(), 2);
        assert_eq!(labels(&answer)[0], "Height (trace) · 20 nm");
        assert!(labels(&answer)[1].ends_with('°'));
    }

    #[test]
    fn a_czi_has_its_channels_and_colors() {
        let answer = render(&sample("sample.czi"), "en").unwrap();
        assert_eq!(
            labels(&answer),
            ["Scene 1/2 · Merge", "Kiwi green", "Kiwi red", "Scene 2/2"]
        );
        // The red one is in JPEG XR: its spot is where it was put.
        let red = open(&answer.frames[2]);
        assert!(red.get_pixel(40, 30)[0] > 200 && red.get_pixel(8, 8)[0] < 20);
        let green = open(&answer.frames[1]);
        assert!(green.pixels().all(|p| p[0] == 0 && p[2] == 0));
        assert!(green.pixels().any(|p| p[1] > 200));
        let said = format!("{:?}", answer.blocks);
        assert!(
            said.contains("32 µm") && said.contains("Kiwi 63x") && said.contains("Scenes"),
            "{said}"
        );
        // Half of it, and a head that lies about its sizes: an answer, never a fall.
        let bytes = std::fs::read(sample("sample.czi")).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.czi");
        for end in [10, 40, bytes.len() / 2, bytes.len() - 1] {
            std::fs::write(&path, &bytes[..end]).unwrap();
            let _ = render(&path, "en");
        }
        for at in (16..bytes.len()).step_by(61) {
            let mut wrong = bytes.clone();
            wrong[at] = 0xff;
            std::fs::write(&path, wrong).unwrap();
            let _ = render(&path, "en");
        }
    }

    #[test]
    fn a_stopped_scan_says_so() {
        let answer = render(&sample("sample.spm"), "en").unwrap();
        assert!(format!("{:?}", answer.blocks).contains("was stopped"));
        let top = open(&answer.frames[0]);
        assert_eq!(top.get_pixel(40, 2).0, [0, 0, 0]);
        assert_ne!(top.get_pixel(40, 60).0, [0, 0, 0]);
    }

    #[test]
    fn a_split_archive_is_left_to_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backup.7z.001");
        std::fs::write(&path, b"7z\xBC\xAF\x27\x1C and more").unwrap();
        let answer = render(&path, "en").unwrap();
        assert!(answer.frames.is_empty() && answer.blocks.is_empty());
        let path = dir.path().join("notes.tif");
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(render(&path, "en").is_err());
    }

    #[test]
    fn a_confocal_file_has_its_channels_and_heights() {
        let answer = render(&sample("sample.lsm"), "en").unwrap();
        assert_eq!(
            labels(&answer),
            [
                "All the heights (maximum)",
                "Merge · Z 1/2",
                "Kiwi green",
                "Kiwi red",
                "Merge · Z 2/2"
            ]
        );
        let merged = open(&answer.frames[1]);
        assert_eq!(merged.get_pixel(20, 20).0[..2], [0, 255]);
        assert_eq!(merged.get_pixel(44, 30).0[..2], [255, 0]);
        let said = format!("{:?}", answer.blocks);
        assert!(said.contains("12.8 × 12.8 µm"), "{said}");
    }

    #[test]
    fn a_dark_picture_of_16_bits_is_seen() {
        let img = image::ImageBuffer::<image::Luma<u16>, _>::from_fn(64, 64, |x, _| {
            image::Luma([x as u16 * 40])
        });
        let (_dir, path) = save("dark.tif", img.into());
        let answer = render(&path, "en").unwrap();
        let shown = open(&answer.frames[0]);
        assert_eq!(shown.get_pixel(0, 0).0, [0; 3]);
        assert_eq!(shown.get_pixel(63, 9).0, [255; 3]);
    }

    #[test]
    fn a_photo_keeps_its_colors() {
        let photo = image::RgbImage::from_fn(40, 30, |x, y| image::Rgb([x as u8, y as u8, 90]));
        let (_dir, path) = save("photo.tif", photo.clone().into());
        let answer = render(&path, "en").unwrap();
        assert_eq!(open(&answer.frames[0]), photo);
        assert!(!format!("{:?}", answer.blocks).contains("brightness"));
    }

    #[test]
    fn a_stack_is_shown_whole_and_a_damaged_file_does_not_stop_it() {
        let answer = render(&sample("stack.tif"), "en").unwrap();
        assert_eq!(labels(&answer), ["1/3", "2/3", "3/3"]);
        let dir = tempfile::tempdir().unwrap();
        for name in ["stack.tif", "sample.lsm", "sample.003", "sample.tif"] {
            let whole = std::fs::read(sample(name)).unwrap();
            for step in 0..30 {
                // Cut in many places, and with a wrong byte in many others.
                let cut = whole.len() * step / 30;
                let path = dir.path().join(name);
                std::fs::write(&path, &whole[..cut]).unwrap();
                let _ = render(&path, "en");
                let mut wrong = whole.clone();
                let at = wrong.len() - 1 - step * 7;
                wrong[at] ^= 0xFF;
                std::fs::write(&path, &wrong).unwrap();
                let _ = render(&path, "en");
            }
        }
    }

    #[test]
    fn numbers_are_short() {
        let all = [0.0, 0.05, 1.234, 25.0, 1032.4, 0.0001].map(short);
        assert_eq!(all, ["0", "0.05", "1.23", "25", "1032", "1.00e-4"]);
        assert_eq!(spread(100, 3), [0, 50, 99]);
    }
}
