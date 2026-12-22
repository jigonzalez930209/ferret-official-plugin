#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Documents of a word processor as their pages, drawn by the engine of WordCraft.

use std::path::Path;

use ferret_plugin_sdk::{Response, draw_pages, paged_text, run_plugin, tr};
use image::{DynamicImage, RgbaImage};
use wordcraft_doc::StoryRef;
use wordcraft_layout::{DocLayout, LayoutCache, LayoutOptions, layout};
use wordcraft_render::{RenderOptions, render_page};

/// Pages shown at once.
const MAX_PAGES: usize = 30;
/// Enough to read them at full window.
const WIDTH: f32 = 1100.0;

fn main() {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, &params.ferret.language)
    });
}

fn render(path: &Path, lang: &str) -> Result<Response, String> {
    let doc = wordcraft_engine::io::open_path(path).map_err(|e| {
        if wordcraft_engine::io::needs_password(&e) {
            let why = tr(
                lang,
                "This document is protected with a password: open it to see it.",
                "Este documento está protegido con contraseña: ábrelo para verlo.",
            );
            return why.to_owned();
        }
        format!("Cannot read this document: {e}")
    })?;
    let options = LayoutOptions {
        proofing: false,
        // As it would be printed, with the changes accepted.
        hide_deleted: true,
        ..Default::default()
    };
    let DocLayout { pages, index, .. } = layout(&doc, &mut LayoutCache::new(), &options);
    let frames = draw_pages("document", pages.len().min(MAX_PAGES), |i| {
        let page = &pages[i];
        let scale = (WIDTH / page.w.max(1.0)).clamp(0.25, 3.0);
        let drawn = render_page(&doc, page, scale, &RenderOptions::default());
        RgbaImage::from_raw(drawn.width, drawn.height, drawn.to_straight())
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| "Cannot draw a page".into())
    })?;
    // Each paragraph, also those of the tables, in the page where it begins.
    let mut text = vec![String::new(); pages.len()];
    let mut now = 0;
    for path in doc.para_paths(StoryRef::Body) {
        let Some(para) = doc.para(StoryRef::Body, &path) else {
            continue;
        };
        if let Some((page, _)) = index.get(&(StoryRef::Body, path)).and_then(|p| p.first()) {
            now = (*page).min(pages.len().saturating_sub(1));
        }
        // A page break inside it takes the rest to the next page.
        for (i, piece) in para.plain_text().split('\u{c}').enumerate() {
            if i > 0 {
                now = (now + 1).min(pages.len().saturating_sub(1));
            }
            if let Some(out) = text.get_mut(now) {
                out.push_str(piece);
                out.push('\n');
            }
        }
    }
    Ok(Response {
        text: Some(paged_text(text)),
        frames,
        total_pages: u32::try_from(pages.len()).ok(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_as_its_pages() {
        let dir = tempfile::tempdir().unwrap();
        let rtf = dir.path().join("sample.rtf");
        std::fs::write(
            &rtf,
            r"{\rtf1\ansi Hello \b Bold\b0  World\par\page Second one\par}",
        )
        .unwrap();
        let resp = render(&rtf, "en").unwrap();
        assert_eq!((resp.frames.len(), resp.total_pages), (2, Some(2)));
        let text = resp.text.unwrap();
        let pages: Vec<_> = text.split('\u{c}').collect();
        assert!(pages[0].contains("Hello Bold World"), "{text:?}");
        assert!(pages[1].contains("Second one"), "{text:?}");
        // Paper is white and has something written.
        let page = image::open(&resp.frames[0].path).unwrap().to_rgba8();
        assert_eq!(page.get_pixel(2, 2).0, [255; 4]);
        assert!(page.pixels().any(|p| p.0[0] < 100));
        for f in resp.frames {
            std::fs::remove_file(f.path).unwrap();
        }
    }
}
