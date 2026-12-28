//! Comics: every page, drawn when it is looked at, alone or two at a time as in a book.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod archive;
mod layout;

use std::path::Path;

use ferret_plugin_sdk::{
    ImageFrame, OptionValue, Params, Part, PreviewBlock, Response, image_frame, run_plugin,
    write_rgba_png,
};
use image::RgbaImage;

use archive::Comic;
use layout::{Layout, Leaf};

/// Pages for a Ferret that wants them all in the answer.
const MAX_PAGES: usize = 20;
/// Those that come with the answer when the others are asked for one by one.
const FIRST: usize = 2;
const THREADS: usize = 4;
/// Pages kept as they are drawn: a page seen very large is asked for in pieces.
const DRAWN: usize = 4;

fn main() {
    let mut reader = Reader::default();
    run_plugin(
        &["preview/render", "preview/page"],
        move |method, params| reader.answer(method, params),
    );
}

#[derive(Default)]
struct Reader {
    comic: Option<Comic>,
    drawn: Vec<(usize, RgbaImage)>,
}

impl Reader {
    fn answer(&mut self, method: &str, params: &Params) -> Result<Response, String> {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        self.open(path)?;
        let Some(comic) = &mut self.comic else {
            return Err("There is no comic".into());
        };
        let chosen = params.options.get("layout").and_then(OptionValue::as_str);
        let leaves = Layout::named(chosen).leaves(&comic.sizes);
        if method == "preview/page" {
            // Pictures have no text to search.
            let frames = params.parts.iter().map(|part| {
                let leaf = usize::try_from(part.page).ok()?.checked_sub(1);
                self.draw(leaves.get(leaf?)?, part).ok()
            });
            return Ok(Response {
                frames: frames.map(Option::unwrap_or_default).collect(),
                ..Default::default()
            });
        }
        if !params.ferret.can("lazy-pages") {
            return first_pages(comic);
        }
        let total = u32::try_from(leaves.len()).ok();
        let page_sizes: Vec<[u32; 2]> = leaves.iter().map(Leaf::size).collect();
        let mut frames = Vec::new();
        for (i, leaf) in leaves.iter().enumerate().take(FIRST) {
            let part = Part {
                page: u32::try_from(i).unwrap_or_default() + 1,
                width: leaf.size()[0].min(1200),
                area: None,
            };
            // They have to be the first ones: after one that fails there are no more.
            let Ok(frame) = self.draw(leaf, &part) else {
                break;
            };
            frames.push(frame);
        }
        Ok(Response {
            frames,
            total_pages: total,
            page_sizes,
            ..Default::default()
        })
    }

    fn open(&mut self, path: &Path) -> Result<(), String> {
        if !self.comic.as_ref().is_some_and(|c| c.is(path)) {
            self.drawn.clear();
            self.comic = None;
            self.comic = Some(Comic::open(path)?);
        }
        Ok(())
    }

    /// Makes sure that these pages are among the drawn ones.
    fn decode(&mut self, pages: &[usize]) -> Result<(), String> {
        let missing: Vec<usize> = pages
            .iter()
            .copied()
            .filter(|p| !self.drawn.iter().any(|(d, _)| d == p))
            .collect();
        let Some(comic) = self.comic.as_mut().filter(|_| !missing.is_empty()) else {
            return Ok(());
        };
        for (page, bytes) in missing.iter().zip(comic.read(&missing)?) {
            let picture = image::load_from_memory(&bytes)
                .map_err(|e| format!("Page {} cannot be read: {e}", page + 1))?;
            // The oldest one goes, but not the other half of what is being drawn.
            if self.drawn.len() >= DRAWN
                && let Some(old) = self.drawn.iter().position(|(d, _)| !pages.contains(d))
            {
                self.drawn.remove(old);
            }
            self.drawn.push((*page, picture.into_rgba8()));
        }
        Ok(())
    }

    /// One or two pages as a picture, or the piece of it that is asked for.
    fn draw(&mut self, leaf: &Leaf, part: &Part) -> Result<ImageFrame, String> {
        self.decode(&leaf.numbers())?;
        let find = |page: usize| self.drawn.iter().find(|(d, _)| *d == page).map(|(_, p)| p);
        let picture = leaf.draw(part, find).ok_or("There is nothing there")?;
        let (width, height) = picture.dimensions();
        Ok(ImageFrame {
            path: write_rgba_png("comic", part.page as usize, width, height, picture.as_raw())?,
            width,
            height,
            ..Default::default()
        })
    }
}

/// The beginning of the comic, for a Ferret that does not ask for each page.
fn first_pages(comic: &mut Comic) -> Result<Response, String> {
    let total = comic.len();
    let wanted: Vec<usize> = (0..total.min(MAX_PAGES)).collect();
    let pages: Vec<(usize, Vec<u8>)> = wanted.iter().copied().zip(comic.read(&wanted)?).collect();
    let frames = decode_pages(&pages, total);
    if frames.is_empty() {
        return Err("The pages of this comic cannot be read".into());
    }
    let mut blocks = Vec::new();
    if frames.len() < pages.len() {
        blocks.push(PreviewBlock::note(format!(
            "{} damaged or unsupported pages were skipped.",
            pages.len() - frames.len()
        )));
    }
    Ok(Response {
        blocks,
        frames,
        total_pages: u32::try_from(total).ok(),
        ..Default::default()
    })
}

/// Decodes and scales the pages on a few threads; unreadable ones are left out.
fn decode_pages(pages: &[(usize, Vec<u8>)], total: usize) -> Vec<ImageFrame> {
    let per_thread = pages.len().div_ceil(THREADS).max(1);
    let decode = |page: &(usize, Vec<u8>)| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::path::PathBuf;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn png(width: u32, height: u32, shade: u8) -> Vec<u8> {
        let mut out = Vec::new();
        RgbaImage::from_pixel(width, height, image::Rgba([shade, 20, 30, 255]))
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        out
    }

    fn cbz(dir: &Path, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
        let path = dir.join(name);
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    fn params(path: &Path, layout: &str, parts: Vec<Part>) -> Params {
        let mut params = Params {
            path: Some(path.to_owned()),
            parts,
            ..Default::default()
        };
        params.ferret.capabilities.push("lazy-pages".into());
        let layout = OptionValue::Text(layout.into());
        params.options.insert("layout".into(), layout);
        params
    }

    fn part(page: u32, width: u32, area: Option<[u32; 4]>) -> Part {
        Part { page, width, area }
    }

    fn open(frame: &ImageFrame) -> RgbaImage {
        let picture = image::open(&frame.path).unwrap().into_rgba8();
        std::fs::remove_file(&frame.path).unwrap();
        assert_eq!(picture.dimensions(), (frame.width, frame.height));
        picture
    }

    #[test]
    fn an_older_ferret_gets_the_first_pages_without_the_broken_one() {
        let dir = tempfile::tempdir().unwrap();
        // A ZIP named .cbr, as many are.
        let files = [
            ("p10.png", png(10, 10, 0)),
            ("p2.png", png(2, 2, 0)),
            ("p3.png", b"broken".to_vec()),
            ("__MACOSX/._p1.png", b"x".to_vec()),
            ("notes.txt", b"x".to_vec()),
        ];
        let path = cbz(dir.path(), "c.cbr", &files);
        let asked = Params {
            path: Some(path),
            ..Default::default()
        };
        let resp = Reader::default().answer("preview/render", &asked).unwrap();
        let widths: Vec<u32> = resp.frames.iter().map(|f| f.width).collect();
        assert_eq!(widths, [2, 10]);
        assert_eq!(resp.frames[1].label.as_deref(), Some("Page 3 of 3"));
        assert_eq!(resp.total_pages, Some(3));
        assert_eq!(resp.blocks.len(), 1);
    }

    #[test]
    fn any_page_can_be_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let mut files: Vec<(String, Vec<u8>)> = (1..=40u32)
            .map(|i| (format!("{i}.png"), png(20, 30, i as u8 * 5)))
            .collect();
        files[29].1 = b"broken".to_vec();
        let files: Vec<_> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let path = cbz(dir.path(), "c.cbz", &files);
        let mut reader = Reader::default();
        let first = reader.answer("preview/render", &params(&path, "single", vec![]));
        let first = first.unwrap();
        assert_eq!((first.total_pages, first.page_sizes.len()), (Some(40), 40));
        assert_eq!(first.frames.len(), FIRST);
        let parts = vec![
            part(40, 40, None),
            part(30, 40, None),
            part(33, 200, Some([50, 0, 100, 60])),
        ];
        let pages = reader.answer("preview/page", &params(&path, "single", parts));
        let pages = pages.unwrap().frames;
        assert_eq!(pages.len(), 3);
        let last = open(&pages[0]);
        assert_eq!(
            (last.dimensions(), last.get_pixel(5, 5)[0]),
            ((40, 60), 200)
        );
        // The broken one leaves its place empty.
        assert_eq!(pages[1], ImageFrame::default());
        let piece = open(&pages[2]);
        assert_eq!(
            (piece.dimensions(), piece.get_pixel(0, 0)[0]),
            ((100, 60), 165)
        );
    }

    #[test]
    fn two_pages_side_by_side() {
        let dir = tempfile::tempdir().unwrap();
        // The cover, two pages, a picture across two, and one that is left alone.
        let files = [
            ("1.png", png(20, 30, 10)),
            ("2.png", png(20, 30, 20)),
            ("3.png", png(40, 60, 30)),
            ("4.png", png(60, 30, 40)),
            ("5.png", png(20, 30, 50)),
        ];
        let path = cbz(dir.path(), "c.cbz", &files);
        let mut reader = Reader::default();
        for (layout, left, right) in [("spread", 20, 30), ("manga", 30, 20)] {
            let first = reader.answer("preview/render", &params(&path, layout, vec![]));
            let sizes = first.unwrap().page_sizes;
            assert_eq!(sizes, [[20, 30], [80, 60], [60, 30], [20, 30]]);
            let asked = params(&path, layout, vec![part(2, 80, None)]);
            let pair = open(&reader.answer("preview/page", &asked).unwrap().frames[0]);
            assert_eq!(pair.dimensions(), (80, 60));
            assert_eq!(pair.get_pixel(10, 30)[0], left);
            assert_eq!(pair.get_pixel(70, 30)[0], right);
        }
    }

    #[test]
    fn a_page_drawn_long_ago_still_has_its_pair() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<(String, Vec<u8>)> = (1..=9u32)
            .map(|i| (format!("{i}.png"), png(20, 30, i as u8)))
            .collect();
        let files: Vec<_> = files.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let path = cbz(dir.path(), "c.cbz", &files);
        let mut reader = Reader::default();
        // Page 4 is the oldest of those kept when 4 and 5 are asked for together.
        let alone = [4, 1, 2, 3].map(|p| part(p, 20, None)).to_vec();
        for (layout, parts) in [("single", alone), ("spread", vec![part(3, 40, None)])] {
            let pages = reader.answer("preview/page", &params(&path, layout, parts));
            for frame in pages.unwrap().frames {
                open(&frame);
            }
        }
    }

    /// `two-pages.cbr` is a RAR 5 and `two-pages.cb7` a solid 7z, both with page10.png and
    /// page2.png.
    #[test]
    fn rar_and_7z_comics() {
        for name in ["two-pages.cbr", "two-pages.cb7"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(name);
            let mut reader = Reader::default();
            let first = reader.answer("preview/render", &params(&path, "single", vec![]));
            let first = first.unwrap();
            assert_eq!(first.page_sizes, [[2, 2], [10, 10]], "{name}");
            let asked = params(&path, "single", vec![part(2, 50, None)]);
            let page = open(&reader.answer("preview/page", &asked).unwrap().frames[0]);
            assert_eq!(page.dimensions(), (50, 50), "{name}");
        }
    }

    #[test]
    fn a_comic_that_changes_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let one = [("1.png", png(20, 30, 10))];
        let path = cbz(dir.path(), "c.cbz", &one);
        let mut reader = Reader::default();
        let asked = params(&path, "single", vec![]);
        let before = reader.answer("preview/render", &asked).unwrap();
        cbz(
            dir.path(),
            "c.cbz",
            &[one[0].clone(), ("2.png", png(20, 30, 10))],
        );
        let after = reader.answer("preview/render", &asked).unwrap();
        assert_eq!((before.total_pages, after.total_pages), (Some(1), Some(2)));
    }
}
