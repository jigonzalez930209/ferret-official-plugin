#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs::File;
use std::io::Read;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, html, run_preview_plugin};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_BLOCKS: usize = 600;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let cannot = |e| format!("Cannot read {}: {e}", path.display());
    let file = File::open(path).map_err(cannot)?;
    let size = file.metadata().map_err(cannot)?.len();
    let mut raw = Vec::new();
    file.take(MAX_BYTES).read_to_end(&mut raw).map_err(cannot)?;
    let (mut blocks, cut) = html::to_blocks(&String::from_utf8_lossy(&raw), MAX_BLOCKS);
    if blocks.is_empty() {
        blocks.push(PreviewBlock::note("This page has no readable text."));
    } else if cut || size > MAX_BYTES {
        blocks.push(PreviewBlock::note(
            "Preview truncated: open the file to see the rest.",
        ));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_a_page_and_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.html");
        std::fs::write(&path, "<h1>Hi</h1><p>there</p>").unwrap();
        let blocks = render(&path, false).unwrap().blocks;
        assert_eq!(
            blocks,
            vec![PreviewBlock::heading(1, "Hi"), PreviewBlock::text("there")]
        );
        std::fs::write(&path, "<script>x()</script>").unwrap();
        assert_eq!(render(&path, false).unwrap().blocks.len(), 1);
    }
}
