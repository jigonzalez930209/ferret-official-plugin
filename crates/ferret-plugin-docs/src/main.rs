#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Documents of a word processor as their pages, drawn by the engine of WordCraft.

mod markdown;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ferret_plugin_sdk::{
    ImageFrame, OutlineItem, PageTextRange, Params, Part, Response, draw_pages, free_name,
    paged_text, run_plugin, save_new, tr, write_rgba_png,
};
use image::{DynamicImage, RgbaImage};
use wordcraft_doc::{Document, StoryRef};
use wordcraft_geom::Rect;
use wordcraft_layout::{DocLayout, LayoutCache, LayoutOptions, layout};
use wordcraft_render::{RenderOptions, render_area_to, render_page};

/// Pages for a Ferret that wants them all in the answer.
const MAX_PAGES: usize = 30;
/// Enough to read them at full window.
const WIDTH: f32 = 1100.0;
/// Those that come with the answer when the others are asked for one by one.
const FIRST: usize = 2;

fn main() {
    let mut reader = Reader::default();
    let methods = ["preview/render", "preview/page", "action/run"];
    run_plugin(&methods, move |method, params| {
        if method == "action/run" {
            return match (params.action.as_str(), params.paths.as_slice()) {
                ("pdf", [path]) => pdf(path, &params.ferret.language),
                (other, _) => Err(format!("Unknown action: {other}")),
            };
        }
        reader.answer(method, params)
    });
}

fn open(path: &Path, lang: &str) -> Result<Document, String> {
    if markdown::is_it(path) {
        return markdown::open(path, lang);
    }
    wordcraft_engine::io::open_path(path).map_err(|e| {
        if wordcraft_engine::io::needs_password(&e) {
            let why = tr(
                lang,
                "This document is protected with a password: open it to see it.",
                "Este documento está protegido con contraseña: ábrelo para verlo.",
            );
            return why.to_owned();
        }
        format!("Cannot read this document: {e}")
    })
}

/// A PDF next to the document, with its links and its headings.
fn pdf(path: &Path, lang: &str) -> Result<Response, String> {
    let doc = open(path, lang)?;
    let options = wordcraft_engine::io::ExportOptions::default();
    let bytes = wordcraft_engine::io::save_bytes_opts("document.pdf", &doc, &options)?;
    let file = free_name(&path.with_extension("pdf"));
    save_new(&file, &bytes)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
        ..Default::default()
    })
}

/// The document that is being read, for the pages that will be asked for after.
#[derive(Default)]
struct Reader(Option<Open>);

struct Open {
    path: PathBuf,
    stamp: Option<(u64, SystemTime)>,
    doc: Document,
    pages: DocLayout,
    /// The text of each page.
    text: Vec<String>,
    outline: Vec<OutlineItem>,
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let about = std::fs::metadata(path).ok()?;
    Some((about.len(), about.modified().ok()?))
}

impl Reader {
    fn answer(&mut self, method: &str, params: &Params) -> Result<Response, String> {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        let now = stamp(path);
        let same = |o: &Open| o.path == path && now.is_some() && o.stamp == now;
        if !self.0.as_ref().is_some_and(same) {
            self.0 = None;
            self.0 = Some(Open::new(path, &params.ferret.language)?);
        }
        let Some(open) = &self.0 else {
            return Err("There is no document".into());
        };
        if method == "preview/page" {
            return Ok(match params.text {
                Some(range) => Response {
                    text: Some(open.texts(range)),
                    ..Default::default()
                },
                None => Response {
                    frames: open.parts(&params.parts),
                    ..Default::default()
                },
            });
        }
        if params.ferret.can("lazy-pages") {
            Ok(open.begin())
        } else {
            open.first_pages()
        }
    }
}

impl Open {
    fn new(path: &Path, lang: &str) -> Result<Self, String> {
        let stamp = stamp(path);
        let doc = open(path, lang)?;
        let options = LayoutOptions {
            proofing: false,
            // As it would be printed, with the changes accepted.
            hide_deleted: true,
            ..Default::default()
        };
        let pages = layout(&doc, &mut LayoutCache::new(), &options);
        let last = pages.pages.len().saturating_sub(1);
        // Each paragraph, also those of the tables, in the page where it begins.
        let mut text = vec![String::new(); pages.pages.len()];
        let mut outline = Vec::new();
        let mut now = 0;
        for path in doc.para_paths(StoryRef::Body) {
            let Some(para) = doc.para(StoryRef::Body, &path) else {
                continue;
            };
            let level = doc.styles.resolve_para(&para.props).outline_level;
            let place = pages.index.get(&(StoryRef::Body, path));
            if let Some((page, _)) = place.and_then(|p| p.first()) {
                now = (*page).min(last);
            }
            let plain = para.plain_text();
            // A page break inside it takes the rest to the next page.
            for (i, piece) in plain.split('\u{c}').enumerate() {
                if i > 0 {
                    now = (now + 1).min(last);
                }
                if let Some(out) = text.get_mut(now) {
                    out.push_str(piece);
                    out.push('\n');
                }
            }
            // The ninth and after are the text itself.
            if let Some(level) = level.filter(|l| *l < 9)
                && !plain.trim().is_empty()
            {
                outline.push(OutlineItem {
                    title: plain.replace(['\u{c}', '\n'], " ").trim().to_owned(),
                    level: level + 1,
                    page: now as u32 + 1,
                });
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            stamp,
            doc,
            pages,
            text,
            outline,
        })
    }

    /// The sizes of all the pages, and the first ones.
    fn begin(&self) -> Response {
        // In tenths of a point: Ferret takes whole numbers.
        let size = |v: f32| (v * 10.0).round().clamp(1.0, 1_000_000.0) as u32;
        let pages = &self.pages.pages;
        let first: Vec<Part> = (1..=pages.len().min(FIRST) as u32)
            .map(|page| Part {
                page,
                width: WIDTH as u32,
                area: None,
            })
            .collect();
        let mut frames = self.parts(&first);
        // They have to be the first ones: after one that fails there are no more.
        let good = frames.iter().take_while(|f| f.width > 0).count();
        frames.truncate(good);
        Response {
            text: Some(self.texts(PageTextRange {
                first: 1,
                count: pages.len() as u32,
            })),
            frames,
            total_pages: Some(pages.len() as u32),
            page_sizes: pages.iter().map(|p| [size(p.w), size(p.h)]).collect(),
            outline: self.outline.clone(),
            ..Default::default()
        }
    }

    /// Every page or piece asked for. An empty one for what cannot be drawn.
    fn parts(&self, parts: &[Part]) -> Vec<ImageFrame> {
        let draw = |part: &Part| -> Result<ImageFrame, String> {
            let picture = self.picture(part)?;
            let (width, height) = picture.dimensions();
            Ok(ImageFrame {
                path: write_rgba_png(
                    "document",
                    part.page as usize,
                    width,
                    height,
                    picture.as_raw(),
                )?,
                width,
                height,
                ..Default::default()
            })
        };
        std::thread::scope(|scope| {
            let workers: Vec<_> = parts
                .iter()
                .map(|p| scope.spawn(move || draw(p).ok()))
                .collect();
            workers
                .into_iter()
                .map(|w| w.join().ok().flatten().unwrap_or_default())
                .collect()
        })
    }

    fn picture(&self, part: &Part) -> Result<RgbaImage, String> {
        let index = (part.page as usize).checked_sub(1);
        let page = index.and_then(|i| self.pages.pages.get(i));
        let page = page.ok_or("There is no such page")?;
        let width = part.width.max(1);
        let by = page.w.max(1.0) / width as f32;
        let height = (page.h / by).round().max(1.0) as u32;
        let [x, y, w, h] = part.area.unwrap_or([0, 0, width, height]);
        let area = Rect {
            x: x as f32 * by,
            y: y as f32 * by,
            w: w as f32 * by,
            h: h as f32 * by,
        };
        let drawn = render_area_to(&self.doc, page, area, w, h, &RenderOptions::default());
        RgbaImage::from_raw(drawn.width, drawn.height, drawn.to_straight())
            .ok_or_else(|| "Cannot draw a page".into())
    }

    fn texts(&self, range: PageTextRange) -> String {
        let first = (range.first.max(1) as usize - 1).min(self.text.len());
        let last = first
            .saturating_add(range.count as usize)
            .min(self.text.len());
        paged_text(self.text[first..last].iter().cloned())
    }

    /// The beginning, for a Ferret that does not ask for each page.
    fn first_pages(&self) -> Result<Response, String> {
        let pages = &self.pages.pages;
        let frames = draw_pages("document", pages.len().min(MAX_PAGES), |i| {
            let page = &pages[i];
            let scale = (WIDTH / page.w.max(1.0)).clamp(0.25, 3.0);
            let drawn = render_page(&self.doc, page, scale, &RenderOptions::default());
            RgbaImage::from_raw(drawn.width, drawn.height, drawn.to_straight())
                .map(DynamicImage::ImageRgba8)
                .ok_or_else(|| "Cannot draw a page".into())
        })?;
        Ok(Response {
            text: Some(paged_text(self.text.clone())),
            frames,
            total_pages: u32::try_from(pages.len()).ok(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(path: &Path, lazy: bool) -> Params {
        let mut params = Params {
            path: Some(path.to_path_buf()),
            paths: vec![path.to_path_buf()],
            ..Default::default()
        };
        params.ferret.language = "en".into();
        if lazy {
            params.ferret.capabilities.push("lazy-pages".into());
        }
        params
    }

    fn render(path: &Path) -> Response {
        let params = params(path, false);
        Reader::default().answer("preview/render", &params).unwrap()
    }

    #[test]
    fn a_document_as_its_pages() {
        let dir = tempfile::tempdir().unwrap();
        let rtf = dir.path().join("sample.rtf");
        std::fs::write(
            &rtf,
            r"{\rtf1\ansi Hello \b Bold\b0  World\par\page Second one\par}",
        )
        .unwrap();
        let resp = render(&rtf);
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

    #[test]
    fn a_long_document_is_read_page_by_page() {
        let dir = tempfile::tempdir().unwrap();
        let md = dir.path().join("long.md");
        let part = |n: usize| {
            format!(
                "# Part {n}\n\n{}\n\n## More of {n}\n\nEnd\n\n",
                "Some words. ".repeat(600)
            )
        };
        std::fs::write(&md, (1..=20).map(part).collect::<String>()).unwrap();
        let mut reader = Reader::default();
        let mut params = params(&md, true);
        let resp = reader.answer("preview/render", &params).unwrap();
        let total = resp.total_pages.unwrap() as usize;
        assert!(total > 20 && resp.page_sizes.len() == total && resp.frames.len() == FIRST);
        // Its headings, each one in the page where it is.
        assert_eq!(resp.outline.len(), 40);
        assert_eq!(
            (resp.outline[0].title.as_str(), resp.outline[0].level),
            ("Part 1", 1)
        );
        let last = &resp.outline[39];
        assert_eq!((last.title.as_str(), last.level), ("More of 20", 2));
        let text = resp.text.unwrap();
        let text: Vec<_> = text.split('\u{c}').collect();
        assert!(text[last.page as usize - 1].contains("More of 20"));

        // A piece is the same as that place of the whole page.
        let whole = Part {
            page: 1,
            width: 800,
            area: None,
        };
        let piece = Part {
            area: Some([100, 50, 300, 200]),
            ..whole
        };
        params.parts = vec![whole, piece, Part { page: 999, ..whole }];
        let frames = reader.answer("preview/page", &params).unwrap().frames;
        assert_eq!(
            (frames[1].width, frames[1].height, frames[2].width),
            (300, 200, 0)
        );
        let open = |i: usize| image::open(&frames[i].path).unwrap().to_rgba8();
        let (whole, piece) = (open(0), open(1));
        let far = piece.enumerate_pixels().filter(|(x, y, p)| {
            let other = whole.get_pixel(x + 100, y + 50);
            p.0[0].abs_diff(other.0[0]) > 40
        });
        assert!(far.count() < 60, "the piece is of another place");
        assert!(piece.pixels().any(|p| p.0[0] < 100));
        for f in resp.frames.iter().chain(&frames[..2]) {
            std::fs::remove_file(&f.path).unwrap();
        }
    }

    #[test]
    fn a_pdf_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let md = dir.path().join("notes.md");
        std::fs::write(
            &md,
            "# Título\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
        )
        .unwrap();
        for name in ["notes.pdf", "notes (2).pdf"] {
            let done = pdf(&md, "en").unwrap();
            assert_eq!(done.message.unwrap(), format!("Saved as {name}"));
            let made = std::fs::read(dir.path().join(name)).unwrap();
            assert!(made.starts_with(b"%PDF-") && made.len() > 2000);
        }
        assert!(pdf(&dir.path().join("nothing.docx"), "en").is_err());
    }
}
