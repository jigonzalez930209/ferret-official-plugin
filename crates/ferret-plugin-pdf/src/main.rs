#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! PDFs: their pages as pictures, and tools to merge, split, turn, shrink and protect them.

mod pages;
mod shrink;
mod tools;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render as render_page};
use ferret_plugin_sdk::{Response, draw_pages, paged_text, run_plugin, tr};
use image::{DynamicImage, RgbaImage};

const MAX_PAGES: usize = 30;
const TARGET_WIDTH: f32 = 1100.0;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "action/run" {
            return tools::run(params);
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, &params.ferret.language)
    });
}

fn render(path: &Path, lang: &str) -> Result<Response, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = Arc::new(bytes);
    let pdf = craft_pdf::open(bytes.clone(), None).map_err(|e| {
        // Its own words for a password are for programmers.
        if format!("{e:?}").contains("Password") {
            let why = tr(
                lang,
                "It is protected with a password. To see it here, remove it with PDF Tools… in its menu",
                "Está protegido con contraseña. Para verlo aquí, quítasela con Herramientas PDF… en su menú",
            );
            return why.to_owned();
        }
        format!("PDF open error: {e}")
    })?;
    let pages = pdf.pages();
    let total = pages.len();
    let settings = InterpreterSettings::default();
    let draw = |i: usize| {
        let cache = RenderCache::new();
        let page = &pages[i];
        let (width, _) = page.render_dimensions();
        let scale = (TARGET_WIDTH / width.max(1.0)).clamp(0.5, 2.5);
        let opts = RasterOptions {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        // Over white paper nothing is left to see through.
        let raster = render_page(page, &cache, &settings, &opts)
            .map_err(|e| format!("PDF page {} render error: {e:?}", i + 1))?;
        RgbaImage::from_raw(raster.width, raster.height, raster.bytes().to_vec())
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| "Cannot draw a page".into())
    };
    let shown = total.min(MAX_PAGES);
    let frames = draw_pages("pdf", shown, draw)?;
    Ok(Response {
        text: text(&bytes, shown),
        frames,
        total_pages: Some(total as u32),
        ..Default::default()
    })
}

/// The text of the pages shown, to find words in it and to copy it.
fn text(bytes: &[u8], pages: usize) -> Option<String> {
    /// Over this, reading everything again would take too long for a preview.
    const MOST: usize = 40 << 20;
    if bytes.len() > MOST {
        return None;
    }
    // It must not take the pages away when it does not understand something.
    let found = std::panic::catch_unwind(|| {
        let doc = lopdf::Document::load_mem(bytes).ok()?;
        let page = |n: usize| {
            u32::try_from(n)
                .ok()
                .and_then(|n| doc.extract_text(&[n]).ok())
                .unwrap_or_default()
        };
        Some(paged_text((1..=pages).map(page)))
    });
    found
        .ok()
        .flatten()
        .filter(|t| t.chars().any(char::is_alphanumeric))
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
        let resp = render(&file, "en").unwrap();
        assert_eq!(resp.total_pages, Some(1));
        assert_eq!(resp.frames.len(), 1);
        assert!(resp.frames[0].path.is_file());
        assert!(resp.frames[0].width > 0);
        assert!(resp.frames[0].height > 0);
    }
}
