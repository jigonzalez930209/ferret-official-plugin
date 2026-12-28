#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, ImageFrame, OptionValue, Params, PreviewBlock, Response,
    draw_pages, read_limited, run_plugin, tr,
};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Transform};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag, name_id};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const WIDTH: u32 = 880;
const MARGIN: f32 = 24.0;
/// The characters in a page of the map.
const COLUMNS: usize = 12;
const ROWS: usize = 14;
const CELL: f32 = (WIDTH as f32 - 2.0 * MARGIN) / COLUMNS as f32;
const MAX_MAPS: usize = 40;
const MAX_TEXT: usize = 200;
const SAMPLE: [(&str, f32); 5] = [
    ("Aa Bb Cc 123", 72.0),
    ("The quick brown fox jumps over the lazy dog", 34.0),
    (
        "El veloz murciélago hindú comía feliz cardillo y kiwi",
        26.0,
    ),
    ("ABCDEFGHIJKLMNÑOPQRSTUVWXYZ", 26.0),
    ("abcdefghijklmnñopqrstuvwxyz 0123456789 .,;:!?¿¡&@€$%", 20.0),
];

fn main() {
    run_plugin(&["preview/render"], |_, params| preview(params));
}

fn preview(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let lang = params.ferret.language.as_str();
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = unpack(read_limited(file, MAX_BYTES, "This font")?)?;
    let mut face = Face::parse(&bytes, 0).map_err(|e| format!("Cannot parse font: {e}"))?;
    let chosen = |id: &str| params.options.get(id).and_then(|v| v.as_str());

    // One of a font that has many in one file.
    let styles = styles(&face);
    let style = chosen("style")
        .and_then(|id| id.strip_prefix('s')?.parse::<usize>().ok())
        .filter(|i| *i < styles.len());
    if let Some((_, values)) = style.and_then(|i| styles.get(i)) {
        for (axis, value) in face.variation_axes().into_iter().zip(values) {
            face.set_variation(axis.tag, *value);
        }
    }

    let chars = characters(&face);
    let map = chosen("show") == Some("map");
    let own = chosen("text").map(str::trim).filter(|t| !t.is_empty());
    let mut blocks = about(&face, &chars, path, lang);
    let frames = if map {
        let left = chars.len().saturating_sub(MAX_MAPS * COLUMNS * ROWS);
        if left > 0 {
            let more = tr(
                lang,
                "Characters that are not shown here:",
                "Caracteres que no se ven aquí:",
            );
            blocks.push(PreviewBlock::note(format!("{more} {left}")));
        }
        maps(&face, &chars, params.dark)?
    } else {
        let lines = sample_lines(&face, &chars, own);
        if lines.is_empty() {
            let empty = tr(
                lang,
                "This font has no characters to show.",
                "Este tipo de letra no tiene caracteres que mostrar.",
            );
            blocks.push(PreviewBlock::note(empty));
            Vec::new()
        } else {
            draw_pages("font", 1, |_| draw(&face, &lines, params.dark))?
        }
    };
    let mut controls = Vec::new();
    if params.ferret.can("controls") && !chars.is_empty() {
        let option = |id: String, label: String| ControlOption {
            id,
            label,
            labels: BTreeMap::new(),
        };
        controls.push(Control {
            id: "show".into(),
            kind: ControlKind::Choice,
            label: tr(lang, "Show", "Mostrar").into(),
            labels: BTreeMap::new(),
            options: vec![
                option("sample".into(), tr(lang, "A sample", "Una muestra").into()),
                option(
                    "map".into(),
                    tr(lang, "All its characters", "Todos sus caracteres").into(),
                ),
            ],
            value: Some(OptionValue::Text(if map { "map" } else { "sample" }.into())),
        });
        if styles.len() > 1 {
            let options = styles.iter().enumerate();
            controls.push(Control {
                id: "style".into(),
                kind: ControlKind::Choice,
                label: tr(lang, "Style", "Estilo").into(),
                labels: BTreeMap::new(),
                options: options
                    .map(|(i, (name, _))| option(format!("s{i}"), name.clone()))
                    .collect(),
                value: Some(OptionValue::Text(format!(
                    "s{}",
                    style.unwrap_or_else(|| usual(&face, &styles))
                ))),
            });
        }
        if !map {
            controls.push(Control {
                id: "text".into(),
                kind: ControlKind::Text,
                label: tr(lang, "Your text", "Tu texto").into(),
                labels: BTreeMap::new(),
                options: Vec::new(),
                value: Some(OptionValue::Text(own.unwrap_or("").into())),
            });
        }
    }
    Ok(Response {
        blocks,
        frames,
        controls,
        ..Default::default()
    })
}

fn name(face: &Face, id: u16) -> Option<String> {
    let names = face.names().into_iter().filter(|n| n.name_id == id);
    let mut names: Vec<_> = names.filter(|n| n.is_unicode()).collect();
    // In English if it is there.
    names.sort_by_key(|n| n.language_id != 0x409);
    let name = names.iter().find_map(|n| n.to_string())?;
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// The styles with a name of a variable font, with a value for each of its axes. Those are in
/// `fvar`, after the axes.
fn styles(face: &Face) -> Vec<(String, Vec<f32>)> {
    let read = || {
        let table = face.raw_face().table(Tag::from_bytes(b"fvar"))?;
        let u16_at = |at: usize| {
            let b = table.get(at..at + 2)?;
            Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
        };
        let (first, axes, size) = (u16_at(4)?, u16_at(8)?, u16_at(10)?);
        let (count, each) = (u16_at(12)?, u16_at(14)?);
        let mut out = Vec::new();
        for i in 0..count.min(200) {
            let at = first + axes * size + i * each;
            let id = u16_at(at)? as u16;
            let values = (0..axes).map(|a| {
                let b = table.get(at + 4 + a * 4..at + 8 + a * 4)?;
                Some(i32::from_be_bytes([b[0], b[1], b[2], b[3]]) as f32 / 65536.0)
            });
            let values = values.collect::<Option<Vec<_>>>()?;
            out.push((
                name(face, id).unwrap_or_else(|| format!("{}", i + 1)),
                values,
            ));
        }
        Some(out)
    };
    read().unwrap_or_default()
}

/// The one it has when nothing is chosen.
fn usual(face: &Face, styles: &[(String, Vec<f32>)]) -> usize {
    let axes: Vec<f32> = face
        .variation_axes()
        .into_iter()
        .map(|a| a.def_value)
        .collect();
    styles.iter().position(|(_, v)| *v == axes).unwrap_or(0)
}

fn characters(face: &Face) -> Vec<char> {
    let mut all = BTreeSet::new();
    for table in face.tables().cmap.into_iter().flat_map(|c| c.subtables) {
        if table.is_unicode() {
            table.codepoints(|c| {
                let c = char::from_u32(c).filter(|c| !c.is_control() && !c.is_whitespace());
                all.extend(c);
            });
        }
    }
    all.retain(|c| {
        let glyph = face.glyph_index(*c);
        glyph.is_some_and(|g| face.glyph_bounding_box(g).is_some())
    });
    all.into_iter().collect()
}

fn about(face: &Face, chars: &[char], path: &Path, lang: &str) -> Vec<PreviewBlock> {
    let title = name(face, name_id::FULL_NAME)
        .or_else(|| name(face, name_id::FAMILY))
        .or_else(|| Some(path.file_name()?.to_string_lossy().into_owned()));
    let mut out = vec![PreviewBlock::heading(1, title.unwrap_or_default())];
    let mut field = |en, es, value: String| {
        out.push(PreviewBlock::field(tr(lang, en, es), value));
    };
    field("Characters", "Caracteres", chars.len().to_string());
    field("Glyphs", "Glifos", face.number_of_glyphs().to_string());
    for (id, en, es) in [
        (name_id::VERSION, "Version", "Versión"),
        (name_id::DESIGNER, "Designer", "Diseño"),
        (name_id::LICENSE, "License", "Licencia"),
    ] {
        if let Some(value) = name(face, id) {
            let short: String = value.chars().take(300).collect();
            field(en, es, short);
        }
    }
    let mut features = BTreeSet::new();
    let tables = face.tables();
    for table in [tables.gsub, tables.gpos].into_iter().flatten() {
        features.extend(table.features.into_iter().map(|f| f.tag.to_string()));
    }
    if !features.is_empty() {
        let all: Vec<_> = features.into_iter().collect();
        field("OpenType features", "Funciones OpenType", all.join(", "));
    }
    let axes: Vec<_> = face.variation_axes().into_iter().collect();
    if !axes.is_empty() {
        let rows = axes.iter().map(|a| {
            let title = name(face, a.name_id).unwrap_or_else(|| a.tag.to_string());
            let values = [a.min_value, a.def_value, a.max_value].map(|v| v.to_string());
            [title, a.tag.to_string()]
                .into_iter()
                .chain(values)
                .collect()
        });
        out.push(PreviewBlock::Table {
            title: Some(tr(lang, "What can vary", "Lo que puede variar").into()),
            headers: vec![
                tr(lang, "Axis", "Eje").into(),
                tr(lang, "Code", "Código").into(),
                tr(lang, "Least", "Mínimo").into(),
                tr(lang, "Usual", "Habitual").into(),
                tr(lang, "Most", "Máximo").into(),
            ],
            rows: rows.collect(),
        });
    }
    out
}

/// WOFF and WOFF2 are compressed TTF / OTF files.
fn unpack(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    match bytes.get(..4) {
        Some(b"wOFF") => wuff::decompress_woff1(&bytes),
        Some(b"wOF2") => wuff::decompress_woff2(&bytes),
        _ => return Ok(bytes),
    }
    .map_err(|e| format!("Cannot unpack web font: {e:?}"))
}

/// The text of the user, the usual sample, or its own characters for icon and non-Latin fonts.
fn sample_lines(face: &Face, chars: &[char], own: Option<&str>) -> Vec<(String, f32)> {
    let has = |c: char| c == ' ' || chars.binary_search(&c).is_ok();
    if let Some(text) = own {
        let text: String = text.chars().take(MAX_TEXT).collect();
        return [72.0, 44.0, 28.0, 18.0, 13.0]
            .iter()
            .flat_map(|size| wrapped(face, &text, *size).into_iter().map(|l| (l, *size)))
            .collect();
    }
    if "AaBbCc".chars().all(has) {
        return SAMPLE
            .iter()
            .map(|(text, size)| (text.chars().filter(|c| has(*c)).collect(), *size))
            .collect();
    }
    chars[..chars.len().min(60)]
        .chunks(COLUMNS)
        .map(|line| (line.iter().flat_map(|c| [*c, ' ']).collect(), 44.0))
        .collect()
}

fn glyph(face: &Face, c: char) -> GlyphId {
    // The one of what is missing.
    face.glyph_index(c).unwrap_or(GlyphId(0))
}

fn width(face: &Face, text: &str, size: f32) -> f32 {
    let zoom = size / f32::from(face.units_per_em().max(1));
    let wide = |c| f32::from(face.glyph_hor_advance(glyph(face, c)).unwrap_or(0)) * zoom;
    text.chars().map(wide).sum()
}

/// Cut where its words are, to fit.
fn wrapped(face: &Face, text: &str, size: f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let Some(line) = lines.last_mut() else { break };
        let longer = format!("{line} {word}");
        if line.is_empty() {
            line.push_str(word);
        } else if width(face, &longer, size) <= WIDTH as f32 - 2.0 * MARGIN {
            *line = longer;
        } else {
            lines.push(word.to_owned());
        }
    }
    lines
}

/// The outline of a glyph, with its feet at `y`.
struct Outline {
    path: PathBuilder,
    x: f32,
    y: f32,
    zoom: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.zoom, self.y - y * self.zoom)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

struct Sheet {
    out: Pixmap,
    ink: Paint<'static>,
    pale: Paint<'static>,
}

impl Sheet {
    fn new(height: f32, dark: bool) -> Result<Self, String> {
        let mut out = Pixmap::new(WIDTH, height.ceil().max(1.0) as u32).ok_or("Too large")?;
        let paint = |[r, g, b, a]: [u8; 4]| {
            let mut paint = Paint::default();
            paint.set_color_rgba8(r, g, b, a);
            paint.anti_alias = true;
            paint
        };
        let (under, ink, pale) = if dark {
            ([22, 27, 34], [230, 237, 243, 255], [230, 237, 243, 26])
        } else {
            ([255, 255, 255], [31, 35, 40, 255], [31, 35, 40, 26])
        };
        out.fill(Color::from_rgba8(under[0], under[1], under[2], 255));
        Ok(Self {
            out,
            ink: paint(ink),
            pale: paint(pale),
        })
    }

    fn write(&mut self, face: &Face, text: &str, size: f32, mut x: f32, y: f32) {
        let zoom = size / f32::from(face.units_per_em().max(1));
        let mut path = PathBuilder::new();
        for c in text.chars() {
            let glyph = glyph(face, c);
            let mut outline = Outline { path, x, y, zoom };
            face.outline_glyph(glyph, &mut outline);
            path = outline.path;
            x += f32::from(face.glyph_hor_advance(glyph).unwrap_or(0)) * zoom;
        }
        if let Some(path) = path.finish() {
            let usual = Transform::identity();
            self.out
                .fill_path(&path, &self.ink, FillRule::Winding, usual, None);
        }
    }

    fn done(self) -> Result<image::DynamicImage, String> {
        // It has no transparency.
        let (w, h) = (self.out.width(), self.out.height());
        let image = image::RgbaImage::from_raw(w, h, self.out.take());
        Ok(image.ok_or("Cannot draw it")?.into())
    }
}

fn draw(face: &Face, lines: &[(String, f32)], dark: bool) -> Result<image::DynamicImage, String> {
    // Long lines shrink to fit instead of being cut.
    let sized: Vec<(&str, f32)> = lines
        .iter()
        .map(|(text, size)| {
            let room = WIDTH as f32 - 2.0 * MARGIN;
            let wide = width(face, text, *size).max(1.0);
            (text.as_str(), size * (room / wide).min(1.0))
        })
        .collect();
    let height = sized.iter().map(|(_, s)| s * 1.45).sum::<f32>() + MARGIN * 2.0;
    let mut sheet = Sheet::new(height, dark)?;
    let mut top = MARGIN;
    for (text, size) in sized {
        sheet.write(face, text, size, MARGIN, top + size * 1.05);
        top += size * 1.45;
    }
    sheet.done()
}

/// All its characters, by pages. Each one says from which to which it goes.
fn maps(face: &Face, chars: &[char], dark: bool) -> Result<Vec<ImageFrame>, String> {
    let pages: Vec<_> = chars.chunks(COLUMNS * ROWS).take(MAX_MAPS).collect();
    let mut frames = draw_pages("font-map", pages.len(), |i| {
        let page = pages[i];
        let rows = page.len().div_ceil(COLUMNS);
        let mut sheet = Sheet::new(rows as f32 * CELL + MARGIN * 2.0, dark)?;
        for (n, c) in page.iter().enumerate() {
            let left = MARGIN + (n % COLUMNS) as f32 * CELL;
            let top = MARGIN + (n / COLUMNS) as f32 * CELL;
            if let Some(cell) =
                tiny_skia::Rect::from_xywh(left + 1.0, top + 1.0, CELL - 2.0, CELL - 2.0)
            {
                let usual = Transform::identity();
                sheet.out.fill_rect(cell, &sheet.pale, usual, None);
            }
            let text = c.to_string();
            // The widest ones, smaller.
            let size = 34.0 * (52.0 / width(face, &text, 34.0).max(1.0)).min(1.0);
            let x = left + (CELL - width(face, &text, size)) / 2.0;
            sheet.write(face, &text, size, x, top + CELL * 0.66);
        }
        sheet.done()
    })?;
    for (frame, page) in frames.iter_mut().zip(&pages) {
        if let (Some(first), Some(last)) = (page.first(), page.last()) {
            frame.label = Some(format!("U+{:04X} – U+{:04X}", *first as u32, *last as u32));
        }
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn of(path: &Path) -> Params {
        let mut params = Params {
            path: Some(path.to_owned()),
            dark: true,
            ..Default::default()
        };
        params.ferret.capabilities.push("controls".into());
        params
    }

    #[test]
    fn all_its_characters_or_the_text_of_the_user() {
        let mut params = of(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/tiny.ttf"));
        let chosen = |v: &str| OptionValue::Text(v.into());
        params.options.insert("text".into(), chosen("AAA A"));
        let own = preview(&params).unwrap();
        assert_eq!(own.controls[1].value, Some(chosen("AAA A")));
        params.options.insert("show".into(), chosen("map"));
        let map = preview(&params).unwrap();
        assert_eq!(map.frames[0].label.as_deref(), Some("U+0041 – U+0041"));
        assert_eq!(map.controls.len(), 1);
    }

    /// Where there is one with this format.
    #[test]
    fn the_styles_of_a_variable_font() {
        let path = Path::new("/usr/share/fonts/truetype/ubuntu/UbuntuSansMono[wght].ttf");
        if !path.is_file() {
            return;
        }
        let mut params = of(path);
        let usual = preview(&params).unwrap();
        let styles = &usual.controls[1].options;
        assert!(styles.iter().any(|s| s.label == "Bold"), "{styles:?}");
        let bold = styles.iter().find(|s| s.label == "Bold").unwrap();
        let bold = OptionValue::Text(bold.id.clone());
        params.options.insert("style".into(), bold);
        let bold = preview(&params).unwrap();
        let ink = |r: &Response| {
            let picture = image::open(&r.frames[0].path).unwrap().to_luma8();
            picture.pixels().map(|p| u64::from(p.0[0])).sum::<u64>()
        };
        assert!(ink(&bold) > ink(&usual));
    }

    #[test]
    fn rejects_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ttf");
        for bytes in [&b"not a font"[..], b"wOFFxxxx", b"wOF2xxxx", b""] {
            fs::write(&path, bytes).unwrap();
            assert!(preview(&of(&path)).is_err());
        }
    }

    /// `tests/tiny.*`: one square glyph for "A", made with fontTools.
    #[test]
    fn ttf_woff_and_woff2_look_the_same() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let pixels: Vec<Vec<u8>> = ["tiny.ttf", "tiny.woff", "tiny.woff2"]
            .iter()
            .map(|name| {
                let resp = preview(&of(&dir.join(name))).unwrap();
                assert_eq!(
                    resp.blocks[0],
                    PreviewBlock::heading(1, "Ferret Tiny Regular")
                );
                let img = fs::read(&resp.frames[0].path).unwrap();
                fs::remove_file(&resp.frames[0].path).unwrap();
                img
            })
            .collect();
        assert_eq!(pixels[0], pixels[1]);
        assert_eq!(pixels[0], pixels[2]);
    }
}
