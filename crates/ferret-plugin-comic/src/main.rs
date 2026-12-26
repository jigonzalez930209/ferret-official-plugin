#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::cmp::Ordering;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use ferret_plugin_sdk::{
    ImageFrame, PreviewBlock, Response, image_frame, read_limited, run_preview_plugin,
};
use zip::ZipArchive;

const MAX_PAGES: usize = 20;
const MAX_PAGE_BYTES: u64 = 64 * 1024 * 1024;
const THREADS: usize = 4;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let mut magic = Vec::new();
    File::open(path)
        .and_then(|f| f.take(8).read_to_end(&mut magic))
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    // The extension is often wrong: many .cbr files are ZIPs and the other way round.
    let (total, pages) = if magic.starts_with(b"Rar!") {
        rar_pages(path)?
    } else if magic.starts_with(b"PK") {
        zip_pages(path)?
    } else {
        return Err("This comic is neither a ZIP nor a RAR archive".into());
    };
    if total == 0 {
        return Err("No page images found in the comic".into());
    }
    let shown = pages.len();
    let frames = decode_pages(pages, total);
    if frames.is_empty() {
        return Err("The pages of this comic cannot be read".into());
    }
    let mut blocks = Vec::new();
    if frames.len() < shown {
        blocks.push(PreviewBlock::note(format!(
            "{} damaged or unsupported pages were skipped.",
            shown - frames.len()
        )));
    }
    Ok(Response {
        blocks,
        frames,
        total_pages: u32::try_from(total).ok(),
        ..Default::default()
    })
}

/// A page number and its image file.
type Page = (usize, Vec<u8>);

fn zip_pages(path: &Path) -> Result<(usize, Vec<Page>), String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut zip = ZipArchive::new(file).map_err(|e| format!("Damaged comic archive: {e}"))?;
    let mut names: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| is_page(n))
        .map(std::borrow::Cow::into_owned)
        .collect();
    names.sort_by(|a, b| natural(a, b));
    let pages = names
        .iter()
        .take(MAX_PAGES)
        .enumerate()
        .map(|(i, name)| {
            let bytes = zip
                .by_name(name)
                .ok()
                .and_then(|entry| read_limited(entry, MAX_PAGE_BYTES, name).ok());
            (i, bytes.unwrap_or_default())
        })
        .collect();
    Ok((names.len(), pages))
}

fn rar_pages(path: &Path) -> Result<(usize, Vec<Page>), String> {
    let cannot = |e: rars::Error| format!("Cannot read this RAR comic: {e}");
    let archive = rars::ArchiveReader::read_path(path).map_err(cannot)?;
    let mut names: Vec<(String, usize)> = archive
        .members()
        .enumerate()
        .map(|(i, m)| (m.meta.name_lossy(), i))
        .filter(|(n, _)| is_page(n))
        .collect();
    names.sort_by(|a, b| natural(&a.0, &b.0));
    let wanted: Vec<usize> = names.iter().take(MAX_PAGES).map(|(_, i)| *i).collect();
    // One pass, in archive order: solid archives cannot be read out of order.
    let options = rars::ArchiveReadOptions::new()
        .with_max_member_output_bytes(MAX_PAGE_BYTES)
        .with_max_total_output_bytes(1 << 30);
    let mut pages: Vec<Page> = Vec::new();
    let mut failure = None;
    for item in archive
        .read_members_iter(&wanted, options)
        .map_err(cannot)?
    {
        match item {
            Ok((index, data)) => {
                if let Some(at) = wanted.iter().position(|i| *i == index) {
                    pages.push((at, data));
                }
            }
            Err(e) => failure = Some(e),
        }
    }
    if pages.is_empty()
        && let Some(e) = failure
    {
        return Err(cannot(e));
    }
    pages.sort_by_key(|(at, _)| *at);
    Ok((names.len(), pages))
}

/// Decodes and scales the pages on a few threads; unreadable ones are left out.
fn decode_pages(pages: Vec<Page>, total: usize) -> Vec<ImageFrame> {
    let per_thread = pages.len().div_ceil(THREADS).max(1);
    let decode = |page: &Page| {
        let img = image::load_from_memory(&page.1).ok()?;
        let label = format!("Page {} of {total}", page.0 + 1);
        image_frame("comic", page.0, img, Some(label)).ok()
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = pages
            .chunks(per_thread)
            .map(|chunk| scope.spawn(move || chunk.iter().filter_map(decode).collect::<Vec<_>>()))
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_default())
            .collect()
    })
}

fn is_page(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let file = lower.rsplit(['/', '\\']).next().unwrap_or("");
    // macOS adds `__MACOSX/._page.jpg` files that are not pictures.
    !file.starts_with('.')
        && !lower.starts_with("__macosx")
        && [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
            .iter()
            .any(|ext| file.ends_with(ext))
}

/// Page 2 comes before page 10.
fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.as_str(), b.as_str());
    loop {
        let (Some(cx), Some(cy)) = (x.chars().next(), y.chars().next()) else {
            return x.len().cmp(&y.len()).then_with(|| a.cmp(&b));
        };
        if cx.is_ascii_digit() && cy.is_ascii_digit() {
            let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
            let (nx, rx) = x.split_at(digits(x));
            let (ny, ry) = y.split_at(digits(y));
            let (nx, ny) = (nx.trim_start_matches('0'), ny.trim_start_matches('0'));
            let order = nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny));
            if order != Ordering::Equal {
                return order;
            }
            (x, y) = (rx, ry);
        } else {
            if cx != cy {
                return cx.cmp(&cy);
            }
            (x, y) = (&x[cx.len_utf8()..], &y[cy.len_utf8()..]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn png(side: u32) -> Vec<u8> {
        let mut out = Vec::new();
        image::RgbaImage::from_pixel(side, side, image::Rgba([10, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn pages_in_reading_order_without_the_broken_one() {
        let dir = tempfile::tempdir().unwrap();
        // A ZIP named .cbr, as many are.
        let path = dir.path().join("c.cbr");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, body) in [
            ("p10.png", png(10)),
            ("p2.png", png(2)),
            ("p3.png", b"broken".to_vec()),
            ("__MACOSX/._p1.png", b"x".to_vec()),
            ("notes.txt", b"x".to_vec()),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(&body).unwrap();
        }
        zip.finish().unwrap();
        let resp = render(&path, false).unwrap();
        let widths: Vec<u32> = resp.frames.iter().map(|f| f.width).collect();
        assert_eq!(widths, [2, 10]);
        assert_eq!(resp.frames[1].label.as_deref(), Some("Page 3 of 3"));
        assert_eq!(resp.total_pages, Some(3));
        assert_eq!(resp.blocks.len(), 1);
    }

    /// `tests/two-pages.cbr`: a RAR 5 archive with page10.png and page2.png.
    #[test]
    fn rar_comic() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/two-pages.cbr");
        let resp = render(&path, false).unwrap();
        let widths: Vec<u32> = resp.frames.iter().map(|f| f.width).collect();
        assert_eq!(widths, [2, 10]);
    }

    #[test]
    fn natural_order() {
        let mut names = ["b1", "a10", "a2", "a02b", "A1", "ñ"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["A1", "a2", "a02b", "a10", "b1", "ñ"]);
    }
}
