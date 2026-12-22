#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{
    ImageFrame, PreviewBlock, Response, read_limited, run_preview_plugin, write_rgba_png,
};
use fontdue::{Font, FontSettings};

const MAX_BYTES: u64 = 64 * 1024 * 1024;
const WIDTH: u32 = 880;
const MARGIN: f32 = 24.0;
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
    run_preview_plugin(render);
}

fn render(path: &Path, dark: bool) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = unpack(read_limited(file, MAX_BYTES, "This font")?)?;
    let font = Font::from_bytes(bytes, FontSettings::default())
        .map_err(|e| format!("Cannot parse font: {e}"))?;
    let lines = sample_lines(&font);
    let mut blocks = vec![
        PreviewBlock::heading(
            1,
            font.name()
                .or_else(|| path.file_name().and_then(|n| n.to_str()))
                .unwrap_or("Font"),
        ),
        PreviewBlock::field("Glyphs", font.glyph_count().to_string()),
        PreviewBlock::field("Characters", font.chars().len().to_string()),
    ];
    if lines.is_empty() {
        blocks.push(PreviewBlock::note("This font has no characters to show."));
        return Ok(Response {
            blocks,
            ..Default::default()
        });
    }
    let (height, rgba) = draw(&font, &lines, dark);
    Ok(Response {
        blocks,
        frames: vec![ImageFrame {
            path: write_rgba_png("font", 0, WIDTH, height, &rgba)?,
            delay_ms: 0,
            width: WIDTH,
            height,
            label: None,
        }],
        ..Default::default()
    })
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

/// The usual sample, or the font's own characters for icon and non-Latin fonts.
fn sample_lines(font: &Font) -> Vec<(String, f32)> {
    let has = |c: char| c == ' ' || font.has_glyph(c);
    if "AaBbCc".chars().all(has) {
        return SAMPLE
            .iter()
            .map(|(text, size)| (text.chars().filter(|c| has(*c)).collect(), *size))
            .collect();
    }
    let mut own: Vec<char> = font
        .chars()
        .iter()
        .filter(|(c, glyph)| {
            !c.is_control() && !c.is_whitespace() && {
                let m = font.metrics_indexed(glyph.get(), 40.0);
                m.width > 0 && m.height > 0
            }
        })
        .map(|(c, _)| *c)
        .collect();
    own.sort_unstable();
    own.truncate(60);
    own.chunks(12)
        .map(|line| (line.iter().flat_map(|c| [*c, ' ']).collect(), 44.0))
        .collect()
}

fn draw(font: &Font, lines: &[(String, f32)], dark: bool) -> (u32, Vec<u8>) {
    let (bg, fg) = if dark {
        ([22, 27, 34, 255], [230u32, 237, 243])
    } else {
        ([255, 255, 255, 255], [31u32, 35, 40])
    };
    // Long lines shrink to fit instead of being cut.
    let sized: Vec<(&str, f32)> = lines
        .iter()
        .map(|(text, size)| {
            let width: f32 = text
                .chars()
                .map(|c| font.metrics(c, *size).advance_width)
                .sum();
            let room = WIDTH as f32 - 2.0 * MARGIN;
            (text.as_str(), size * (room / width.max(1.0)).min(1.0))
        })
        .collect();
    let height = (sized.iter().map(|(_, s)| s * 1.45).sum::<f32>() + MARGIN * 2.0).ceil() as u32;
    let mut rgba = bg.repeat((WIDTH * height) as usize);
    let mut top = MARGIN;
    for (text, size) in sized {
        let baseline = (top + size * 1.05).round() as i32;
        let mut x = MARGIN;
        for ch in text.chars() {
            let (m, bitmap) = font.rasterize(ch, size);
            for (i, alpha) in bitmap.iter().enumerate().filter(|(_, a)| **a > 0) {
                let dx = x.round() as i32 + m.xmin + (i % m.width) as i32;
                let dy = baseline - m.height as i32 - m.ymin + (i / m.width) as i32;
                if dx < 0 || dy < 0 || dx >= WIDTH as i32 || dy >= height as i32 {
                    continue;
                }
                let at = ((dy as u32 * WIDTH + dx as u32) * 4) as usize;
                let alpha = u32::from(*alpha);
                for c in 0..3 {
                    let under = u32::from(rgba[at + c]);
                    rgba[at + c] = ((fg[c] * alpha + under * (255 - alpha)) / 255) as u8;
                }
            }
            x += m.advance_width;
        }
        top += size * 1.45;
    }
    (height, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejects_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.ttf");
        for bytes in [&b"not a font"[..], b"wOFFxxxx", b"wOF2xxxx", b""] {
            fs::write(&path, bytes).unwrap();
            assert!(render(&path, false).is_err());
        }
    }

    /// `tests/tiny.*`: one square glyph for "A", made with fontTools.
    #[test]
    fn ttf_woff_and_woff2_look_the_same() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        let pixels: Vec<Vec<u8>> = ["tiny.ttf", "tiny.woff", "tiny.woff2"]
            .iter()
            .map(|name| {
                let resp = render(&dir.join(name), true).unwrap();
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
