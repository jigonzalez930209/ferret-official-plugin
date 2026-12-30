//! The formulas and the diagrams of a text, as pictures in their place.
use ferret_plugin_draw::{fonts, paint, tree, written};
use ferret_plugin_sdk::{ImageFrame, PreviewBlock, Response, StyledSpan, tr, write_rgba_png};
use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_svg::{SvgOptions, render_to_svg};
use ratex_types::color::Color;
use ratex_types::math_style::MathStyle;

/// What a formula is until it is drawn.
pub const FORMULA: &str = "math";
/// Pictures of a file: the rest are left as they are written.
const MOST: usize = 40;
/// Pixels of the side of a picture.
const LONGEST: f32 = 1400.0;
/// Of a letter.
const SIZE: f64 = 20.0;

enum Kind {
    Formula,
    Mermaid,
    Graphviz,
}

fn kind(block: &PreviewBlock) -> Option<Kind> {
    let PreviewBlock::Code {
        language: Some(language),
        ..
    } = block
    else {
        return None;
    };
    Some(match language.to_ascii_lowercase().as_str() {
        FORMULA => Kind::Formula,
        "mermaid" => Kind::Mermaid,
        "dot" | "graphviz" => Kind::Graphviz,
        _ => return None,
    })
}

fn source(block: &PreviewBlock) -> String {
    let PreviewBlock::Code { lines, .. } = block else {
        return String::new();
    };
    let line = |spans: &Vec<StyledSpan>| spans.iter().map(|s| s.text.as_str()).collect::<String>();
    lines.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Draws what can be drawn. Something with a mistake stays as it is written, to be repaired.
pub fn draw(answer: &mut Response, dark: bool, lang: &str) {
    let found: Vec<(usize, Kind, String)> = answer
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((i, kind(b)?, source(b))))
        .take(MOST)
        .collect();
    // Finding the letters of the computer takes a while: only for what has them.
    let one = |i: usize, kind: &Kind, source: &str| -> Result<ImageFrame, String> {
        let (svg, clear) = match kind {
            Kind::Formula => (formula(source, dark)?, true),
            Kind::Mermaid => (written::mermaid(source)?, false),
            Kind::Graphviz => (written::graphviz(source)?, false),
        };
        let tree = tree(&svg, &fonts())?;
        let size = tree.size();
        let by = 1.0_f32.min(LONGEST / size.width().max(size.height()));
        let area = [size.width(), size.height()].map(|v| (v * by).ceil().max(1.0) as u32);
        let picture = paint(&tree, [0, 0, area[0], area[1]], by, clear)?;
        let (width, height) = picture.dimensions();
        Ok(ImageFrame {
            path: write_rgba_png("markdown", i, width, height, picture.as_raw())?,
            width,
            height,
            ..Default::default()
        })
    };
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 6);
    let mut drawn = Vec::new();
    for some in found.chunks(threads) {
        std::thread::scope(|scope| {
            let workers: Vec<_> = some
                .iter()
                .map(|(i, kind, source)| {
                    let worker = std::thread::Builder::new().stack_size(64 * 1024 * 1024);
                    worker.spawn_scoped(scope, move || one(*i, kind, source))
                })
                .collect();
            drawn.extend(workers.into_iter().map(|w| w.ok()?.join().ok()?.ok()));
        });
    }
    for ((i, kind, source), frame) in found.into_iter().zip(drawn) {
        let Some(frame) = frame else { continue };
        let text = match kind {
            Kind::Formula => source,
            _ => tr(lang, "Diagram", "Diagrama").to_owned(),
        };
        answer.blocks[i] = PreviewBlock::Picture {
            frame: answer.frames.len() as u32,
            text,
        };
        answer.frames.push(frame);
    }
}

fn formula(tex: &str, dark: bool) -> Result<String, String> {
    let tree = ratex_parser::parser::parse(tex).map_err(|e| e.to_string())?;
    let color = if dark {
        Color::rgb(0.9, 0.9, 0.9)
    } else {
        Color::BLACK
    };
    let options = LayoutOptions::default()
        .with_style(MathStyle::Display)
        .with_color(color);
    let options_svg = SvgOptions {
        font_size: SIZE,
        padding: 6.0,
        stroke_width: 1.0,
        embed_glyphs: true,
        ..Default::default()
    };
    Ok(render_to_svg(
        &to_display_list(&layout(&tree, &options)),
        &options_svg,
    ))
}
