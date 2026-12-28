//! What a cell gave: its texts, its tables and its plots.
use base64::Engine as _;
use ferret_plugin_sdk::{PreviewBlock, html::decode_entities};
use image::DynamicImage;
use serde_json::Value;

use crate::{join_source, strip_ansi};

const SHOWN: usize = 4000;
const SHOWN_ROWS: usize = 60;
const SHOWN_COLUMNS: usize = 40;
/// The longest side of a plot, on the screen.
const SIDE: u32 = 1400;

pub enum Output {
    Text(String),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Picture(Picture),
}

pub struct Picture {
    pub mime: &'static str,
    /// Of the file with it.
    pub extension: &'static str,
    pub bytes: Vec<u8>,
}

pub fn read(out: &Value) -> Option<Output> {
    if matches!(
        out.get("output_type").and_then(Value::as_str),
        Some("error" | "pyerr")
    ) {
        let part = |key| out.get(key).and_then(Value::as_str).unwrap_or("");
        return Some(Output::Text(format!(
            "{}: {}",
            part("ename"),
            part("evalue")
        )));
    }
    // Version 3 has them without `data` and with short names.
    let data = out.get("data").unwrap_or(out);
    let of = |key: &str| Some(join_source(data.get(key))).filter(|t| !t.trim().is_empty());
    for (keys, mime, extension) in [
        (["image/png", "png"], "image/png", "png"),
        (["image/jpeg", "jpeg"], "image/jpeg", "jpg"),
        (["image/gif", "gif"], "image/gif", "gif"),
        (["image/svg+xml", "svg"], "image/svg+xml", "svg"),
    ] {
        if let Some(text) = keys.iter().find_map(|k| of(k)) {
            let bytes = if extension == "svg" {
                text.into_bytes()
            } else {
                let packed: String = text.split_whitespace().collect();
                let whole = base64::engine::general_purpose::STANDARD.decode(packed);
                whole.unwrap_or_default()
            };
            return Some(Output::Picture(Picture {
                mime,
                extension,
                bytes,
            }));
        }
    }
    let html = of("text/html").or_else(|| of("html"));
    if let Some((headers, rows)) = html.as_deref().and_then(table_of) {
        return Some(Output::Table { headers, rows });
    }
    let text = of("text").or_else(|| of("text/plain"))?;
    let text = strip_ansi(text.trim_end());
    (!text.trim().is_empty()).then_some(Output::Text(text))
}

pub fn shorter(text: &str) -> String {
    match text.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

pub fn table(headers: &[String], rows: &[Vec<String>]) -> PreviewBlock {
    let few = |cells: &[String]| cells.iter().take(SHOWN_COLUMNS).cloned().collect();
    PreviewBlock::Table {
        title: None,
        headers: few(headers),
        rows: rows.iter().take(SHOWN_ROWS).map(|r| few(r)).collect(),
    }
}

/// The first table of a page, as those of pandas. One with a table in a cell is not of data.
fn table_of(html: &str) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    // Of the same length, so that the places are the same.
    let low = html.to_ascii_lowercase();
    let start = low.find("<table")?;
    let end = start + low[start..].find("</table")?;
    if low[start + 6..end].contains("<table") {
        return None;
    }
    let mut rows: Vec<(bool, Vec<String>)> = Vec::new();
    let mut at = start;
    // Where the text of the open cell begins.
    let mut open: Option<usize> = None;
    let mut wide = 1;
    while let Some(lt) = low[at..end].find('<').map(|i| at + i) {
        let close = low[lt..end].find('>').map_or(end, |i| lt + i + 1);
        let tag = &low[lt..close];
        let name = |n: &str| {
            let rest = tag.strip_prefix('<').and_then(|t| t.strip_prefix(n));
            rest.is_some_and(|r| r.starts_with(|c: char| !c.is_ascii_alphanumeric()))
        };
        let cell = name("td") || name("th");
        if (cell || name("tr") || name("/td") || name("/th") || name("/tr"))
            && let Some(from) = open.take()
            && let Some((_, row)) = rows.last_mut()
        {
            row.push(plain(&html[from..lt]));
            row.extend((1..wide).map(|_| String::new()));
        }
        if name("tr") {
            rows.push((true, Vec::new()));
        }
        if cell {
            let number = tag.split("colspan=").nth(1).unwrap_or("");
            let number = number.trim_start_matches(['"', '\'']);
            let digits = number.split(|c: char| !c.is_ascii_digit()).next();
            wide = digits
                .and_then(|d| d.parse().ok())
                .unwrap_or(1)
                .clamp(1, 100);
            open = Some(close);
            if let Some((only_titles, _)) = rows.last_mut() {
                *only_titles &= name("th");
            }
        }
        at = close;
    }
    rows.retain(|(_, cells)| !cells.is_empty());
    let titles = rows.first()?.0;
    let mut rows: Vec<_> = rows.into_iter().map(|(_, cells)| cells).collect();
    let headers = if titles { rows.remove(0) } else { Vec::new() };
    Some((headers, rows))
}

fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut inside = false;
    for c in html.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            _ if !inside => text.push(c),
            _ => {}
        }
    }
    let text = decode_entities(&text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Picture {
    pub fn draw(&self) -> Result<DynamicImage, String> {
        if self.extension == "svg" {
            return draw_svg(&String::from_utf8_lossy(&self.bytes));
        }
        let image = image::load_from_memory(&self.bytes).map_err(|_| "it is damaged".to_owned())?;
        Ok(if image.width().max(image.height()) > SIDE {
            image.thumbnail(SIDE, SIDE)
        } else {
            image
        })
    }
}

fn draw_svg(svg: &str) -> Result<DynamicImage, String> {
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default(), &resolvers)
        .map_err(|e| e.to_string())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let zoom = (SIDE as f32 / w.max(h)).min(1.5);
    let size = |v: f32| (v * zoom).ceil().max(1.0) as u32;
    let mut out = tiny_skia::Pixmap::new(size(w), size(h)).ok_or("it is too large")?;
    // Plots are thought for paper: on a dark window their letters would not be seen.
    out.fill(tiny_skia::Color::WHITE);
    let zoom = usvg::Transform::from_scale(zoom, zoom);
    resvg::render(&tree, zoom, &mut out.as_mut());
    let image = image::RgbaImage::from_raw(out.width(), out.height(), out.take());
    Ok(image.ok_or("it cannot be drawn")?.into())
}
