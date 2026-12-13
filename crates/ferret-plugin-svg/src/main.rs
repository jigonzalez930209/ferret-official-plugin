#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod svg_anim;

use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use ferret_plugin_sdk::{ImageFrame, Response, run_preview_plugin, write_rgba_png};
use flate2::read::GzDecoder;
use usvg::{Options, Transform, Tree};

const MAX_DIM: f32 = 900.0;
const MAX_ANIM_FRAMES: usize = 36;
const TARGET_FPS: f32 = 15.0;

fn main() {
    run_preview_plugin(render);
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

fn rasterize_svg(xml: &str, fontdb: &Arc<fontdb::Database>) -> Result<(u32, u32, Vec<u8>), String> {
    let opts = Options {
        fontdb: Arc::clone(fontdb),
        ..Options::default()
    };
    let tree = Tree::from_str(xml, &opts).map_err(|e| format!("Invalid SVG: {e}"))?;
    let size = tree.size();
    let w = size.width().max(1.0);
    let h = size.height().max(1.0);
    let scale = (MAX_DIM / w.max(h)).clamp(0.1, 2.0);
    let pw = (w * scale).round().clamp(1.0, MAX_DIM) as u32;
    let ph = (h * scale).round().clamp(1.0, MAX_DIM) as u32;

    let mut pixmap =
        tiny_skia::Pixmap::new(pw, ph).ok_or_else(|| "Cannot allocate SVG pixmap".to_owned())?;
    let transform = Transform::from_scale(pw as f32 / w, ph as f32 / h);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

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

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let xml = load_svg_text(path)?;
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let fontdb = Arc::new(db);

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
            let (w, h, rgba) = rasterize_svg(&frame_xml, &fontdb)?;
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

    let (w, h, rgba) = rasterize_svg(&xml, &fontdb)?;
    let out_path = write_rgba_png("svg", 0, w, h, &rgba)?;
    Ok(Response {
        frames: vec![ImageFrame {
            path: out_path,
            delay_ms: 0,
            width: w,
            height: h,
            label: Some(format!("{w} × {h} px")),
        }],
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
        let resp = render(&static_svg, false).unwrap();
        assert_eq!(resp.frames.len(), 1);
        assert!(resp.frames[0].path.is_file());

        let anim_svg = dir.path().join("spin.svg");
        fs::write(
            &anim_svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect x="10" y="10" width="20" height="20" fill="#00ff00"><animate attributeName="x" from="10" to="40" dur="1s" repeatCount="indefinite"/></rect></svg>"##,
        )
        .unwrap();
        let anim_resp = render(&anim_svg, false).unwrap();
        assert!(anim_resp.frames.len() > 1);
        assert!(anim_resp.frames[0].delay_ms > 0);
    }
}
