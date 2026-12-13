#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs;
use std::path::Path;
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render as render_page};
use ferret_plugin_sdk::{ImageFrame, Response, run_preview_plugin, write_rgba_png};

const MAX_PAGES: usize = 20;
const TARGET_WIDTH: f32 = 880.0;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let pdf = craft_pdf::open(Arc::new(bytes), None).map_err(|e| format!("PDF open error: {e}"))?;
    let pages = pdf.pages();
    let total = pages.len();
    let cache = RenderCache::new();
    let settings = InterpreterSettings::default();

    let mut frames = Vec::with_capacity(total.min(MAX_PAGES));
    for (i, page) in pages.iter().take(MAX_PAGES).enumerate() {
        let (pw, _ph) = page.render_dimensions();
        let base_w = pw.max(1.0);
        let scale = (TARGET_WIDTH / base_w).clamp(0.5, 2.5);
        let opts = RasterOptions {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        let raster = render_page(page, &cache, &settings, &opts)
            .map_err(|e| format!("PDF page {} render error: {e:?}", i + 1))?;
        let mut rgba = raster.bytes().to_vec();
        // Un-premultiply if needed (background is opaque white, so alpha == 255).
        for px in rgba.as_chunks_mut::<4>().0 {
            if px[3] > 0 && px[3] < 255 {
                let af = f32::from(px[3]) / 255.0;
                px[0] = (f32::from(px[0]) / af).min(255.0) as u8;
                px[1] = (f32::from(px[1]) / af).min(255.0) as u8;
                px[2] = (f32::from(px[2]) / af).min(255.0) as u8;
            }
        }
        let frame_path = write_rgba_png("pdf", i, raster.width, raster.height, &rgba)?;
        frames.push(ImageFrame {
            path: frame_path,
            delay_ms: 0,
            width: raster.width,
            height: raster.height,
            label: Some(format!("Page {} of {total}", i + 1)),
        });
    }

    Ok(Response {
        frames,
        total_pages: Some(total as u32),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_minimal_pdf_page() {
        // Minimal valid 1-page PDF fixture.
        let pdf_bytes = b"%PDF-1.4\n\
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n\
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R>>endobj\n\
4 0 obj<</Length 34>>stream\n1 0 0 rg 10 10 180 80 re f\nendstream\nendobj\n\
xref\n0 5\n0000000000 65535 f \n0000000009 00000 n \n0000000056 00000 n \n0000000111 00000 n \n0000000187 00000 n \n\
trailer<</Size 5/Root 1 0 R>>\nstartxref\n270\n%%EOF\n";
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.pdf");
        fs::write(&file, pdf_bytes).unwrap();
        let resp = render(&file, false).unwrap();
        assert_eq!(resp.total_pages, Some(1));
        assert_eq!(resp.frames.len(), 1);
        assert!(resp.frames[0].path.is_file());
        assert!(resp.frames[0].width > 0);
        assert!(resp.frames[0].height > 0);
    }
}
