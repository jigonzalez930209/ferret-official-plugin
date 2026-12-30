#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! PDFs: their pages as pictures, and tools to merge, split, turn, shrink and protect them.

mod comments;
mod fill;
mod marks;
mod pages;
mod shrink;
mod signed;
mod tools;
mod view;

use ferret_plugin_sdk::run_plugin;

fn main() {
    let mut reader = view::Reader::default();
    let methods = ["preview/render", "preview/page", "action/run"];
    run_plugin(&methods, move |method, params| {
        if method == "action/run" {
            return tools::run(params);
        }
        reader.answer(method, params)
    });
}

/// The answer to a Ferret that does not ask for each page.
#[cfg(test)]
fn render(path: &std::path::Path, language: &str) -> Result<ferret_plugin_sdk::Response, String> {
    let mut params = ferret_plugin_sdk::Params {
        path: Some(path.to_path_buf()),
        ..Default::default()
    };
    params.ferret.language = language.into();
    view::Reader::default().answer("preview/render", &params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
