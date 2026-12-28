//! The pages of a PDF, each one drawn when it is looked at and at the size it is seen.
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render};
use craft_pdf::syntax::Pdf;
use ferret_plugin_sdk::{
    Fill, ImageFrame, PageTextRange, Params, Part, Response, draw_pages, paged_text, tr,
    write_rgba_png,
};
use image::{DynamicImage, RgbaImage};

/// Pages for a Ferret that wants them all in the answer.
const MAX_PAGES: usize = 30;
const TARGET_WIDTH: u32 = 1100;
/// Those that come with the answer when the others are asked for one by one.
const FIRST: usize = 2;
/// Over this, reading everything again for its text would take too long.
const MOST_TEXT: usize = 40 << 20;
/// Up to here, the text comes already with the first pages.
const TEXT_AT_ONCE: usize = 4 << 20;

/// The document that is being read, for the pages that will be asked for after.
#[derive(Default)]
pub struct Reader(Option<Open>);

pub struct Open {
    path: PathBuf,
    stamp: Option<(u64, SystemTime)>,
    bytes: Arc<Vec<u8>>,
    pdf: Pdf,
    /// To read the text. It is another program inside, so only when it is needed.
    words: Option<Option<lopdf::Document>>,
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let about = fs::metadata(path).ok()?;
    Some((about.len(), about.modified().ok()?))
}

impl Reader {
    pub fn answer(&mut self, method: &str, params: &Params) -> Result<Response, String> {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        let now = stamp(path);
        let same = |o: &Open| o.path == path && now.is_some() && o.stamp == now;
        if !self.0.as_ref().is_some_and(same) {
            self.0 = None;
            self.0 = Some(Open::new(path, &params.ferret.language)?);
        }
        let Some(open) = &mut self.0 else {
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
            open.begin()
        } else {
            open.first_pages()
        }
    }
}

impl Open {
    pub fn new(path: &Path, lang: &str) -> Result<Self, String> {
        let stamp = stamp(path);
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
        Ok(Self {
            path: path.to_path_buf(),
            stamp,
            bytes,
            pdf,
            words: None,
        })
    }

    /// The sizes of all the pages, and the first ones.
    fn begin(&mut self) -> Result<Response, String> {
        // In tenths of a point: Ferret takes whole numbers.
        let size = |v: f32| (v * 10.0).round().clamp(1.0, 1_000_000.0) as u32;
        let sizes: Vec<[u32; 2]> = self
            .pdf
            .pages()
            .iter()
            .map(|p| p.render_dimensions())
            .map(|(w, h)| [size(w), size(h)])
            .collect();
        let first: Vec<Part> = (1..=sizes.len().min(FIRST) as u32)
            .map(|page| Part {
                page,
                width: TARGET_WIDTH,
                area: None,
            })
            .collect();
        let mut frames = self.parts(&first);
        // They have to be the first ones: after one that fails there are no more.
        let good = frames.iter().take_while(|f| f.width > 0).count();
        frames.truncate(good);
        // For the rest, Ferret asks when something is searched.
        let text = (self.bytes.len() <= TEXT_AT_ONCE)
            .then(|| {
                self.texts(PageTextRange {
                    first: 1,
                    count: MAX_PAGES as u32,
                })
            })
            .filter(|t| t.chars().any(char::is_alphanumeric));
        let (fill, signed) = self.form().unwrap_or_default();
        Ok(Response {
            text,
            frames,
            total_pages: Some(sizes.len() as u32),
            page_sizes: sizes,
            outline: crate::marks::read(&self.pdf),
            arrange: Some("arrange".into()),
            fill,
            // Whoever gets a signed document wants to know if it is good.
            actions: signed.then(|| "signatures".into()).into_iter().collect(),
            ..Default::default()
        })
    }

    /// The fields that can be filled in. Reading the document in the other way takes longer,
    /// so only when it has some.
    fn form(&self) -> Option<(Option<Fill>, bool)> {
        use craft_pdf::syntax::object::{Array, Dict};
        let root: Dict<'_> = self.pdf.xref().get(self.pdf.xref().root_id())?;
        let form = root.get::<Dict<'_>>(b"AcroForm".as_slice())?;
        let fields = form.get::<Array<'_>>(b"Fields".as_slice())?;
        fields.raw_iter().next()?;
        if self.bytes.len() > MOST_TEXT {
            return None;
        }
        // It must not take the pages away when it does not understand something.
        let read = || {
            let doc = lopdf::Document::load_mem(&self.bytes).ok()?;
            let locked = doc.is_encrypted() || doc.was_encrypted();
            if locked {
                None
            } else {
                Some((
                    crate::fill::read(&doc, "fill"),
                    crate::fill::is_signed(&doc),
                ))
            }
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok()?
    }

    /// Every page or piece asked for, at once. An empty one for what cannot be drawn.
    fn parts(&self, parts: &[Part]) -> Vec<ImageFrame> {
        std::thread::scope(|scope| {
            let workers: Vec<_> = parts
                .iter()
                .map(|part| scope.spawn(|| self.draw(part).ok()))
                .collect();
            workers
                .into_iter()
                .map(|w| w.join().ok().flatten().unwrap_or_default())
                .collect()
        })
    }

    #[cfg(test)]
    pub fn pdf(&self) -> &Pdf {
        &self.pdf
    }

    pub fn len(&self) -> usize {
        self.pdf.pages().len()
    }

    /// A page, from 1, as large as it is on paper with these dots per inch.
    pub fn at_dpi(&self, page: usize, dpi: f32) -> Result<RgbaImage, String> {
        const MOST: f32 = 60_000_000.0;
        let pages = self.pdf.pages();
        let place = page.checked_sub(1).and_then(|i| pages.get(i));
        let (w, h) = place.ok_or("There is no such page")?.render_dimensions();
        let by = (dpi / 72.0).min((MOST / (w * h).max(1.0)).sqrt());
        self.picture(&Part {
            page: page as u32,
            width: (w * by).round().max(1.0) as u32,
            area: None,
        })
    }

    fn draw(&self, part: &Part) -> Result<ImageFrame, String> {
        let picture = self.picture(part)?;
        let (width, height) = picture.dimensions();
        Ok(ImageFrame {
            path: write_rgba_png("pdf", part.page as usize, width, height, picture.as_raw())?,
            width,
            height,
            ..Default::default()
        })
    }

    pub(crate) fn picture(&self, part: &Part) -> Result<RgbaImage, String> {
        let index = (part.page as usize).checked_sub(1);
        let page = index
            .and_then(|i| self.pdf.pages().get(i))
            .ok_or("There is no such page")?;
        let (w, h) = page.render_dimensions();
        let width = part.width.max(1);
        let height = (width as f32 * h / w.max(0.01)).round().max(1.0) as u32;
        let [x, y, across, down] = part.area.unwrap_or([0, 0, width, height]);
        let options = RasterOptions {
            scale: [width as f32 / w, height as f32 / h],
            size: Some([across, down]),
            offset: [x as f32, y as f32],
            // Over white paper nothing is left to see through.
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        let settings = InterpreterSettings::default();
        let raster = render(page, &RenderCache::new(), &settings, &options)
            .map_err(|e| format!("PDF page {} render error: {e:?}", part.page))?;
        RgbaImage::from_raw(raster.width, raster.height, raster.bytes().to_vec())
            .ok_or_else(|| "Cannot draw a page".into())
    }

    /// The text of some pages, to find words in it and to copy it.
    fn texts(&mut self, range: PageTextRange) -> String {
        let bytes = &self.bytes;
        let doc = self.words.get_or_insert_with(|| {
            // It must not take the pages away when it does not understand something.
            let read = || lopdf::Document::load_mem(bytes).ok();
            let small = bytes.len() <= MOST_TEXT;
            small
                .then(|| std::panic::catch_unwind(read).ok())
                .flatten()
                .flatten()
        });
        let total = self.pdf.pages().len() as u32;
        let last = range
            .first
            .saturating_add(range.count)
            .min(total.saturating_add(1));
        paged_text((range.first.max(1)..last).map(|page| {
            let read = || doc.as_ref().and_then(|d| d.extract_text(&[page]).ok());
            let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
            read.ok().flatten().unwrap_or_default()
        }))
    }

    /// The beginning, for a Ferret that does not ask for each page.
    fn first_pages(&mut self) -> Result<Response, String> {
        let total = self.pdf.pages().len();
        let shown = total.min(MAX_PAGES);
        let frames = draw_pages("pdf", shown, |i| {
            let part = Part {
                page: i as u32 + 1,
                width: TARGET_WIDTH,
                area: None,
            };
            self.picture(&part).map(DynamicImage::ImageRgba8)
        })?;
        let text = self.texts(PageTextRange {
            first: 1,
            count: shown as u32,
        });
        Ok(Response {
            text: Some(text).filter(|t| t.chars().any(char::is_alphanumeric)),
            frames,
            total_pages: Some(total as u32),
            ..Default::default()
        })
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ferret_plugin_sdk::Host;
    use image::GenericImageView;
    use lopdf::{Document, Stream, dictionary};

    /// Pages of 200 x 100, the last one upright, with a mark at the top left and their number.
    pub fn sample(dir: &Path, pages: u32) -> PathBuf {
        let mut doc = Document::with_version("1.5");
        let tree = doc.new_object_id();
        let font = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let kids: Vec<lopdf::Object> = (1..=pages)
            .map(|n| {
                let (w, h) = if n == pages { (100, 200) } else { (200, 100) };
                let draw = format!(
                    "1 0 0 rg 0 {} 10 10 re f 0 g BT /F 12 Tf 20 40 Td (Sheet {n}) Tj ET",
                    h - 10
                );
                let draw = doc.add_object(Stream::new(dictionary! {}, draw.into_bytes()));
                doc.add_object(dictionary! {
                    "Type" => "Page", "Parent" => tree, "Contents" => draw,
                    "MediaBox" => vec![0.into(), 0.into(), w.into(), h.into()],
                    "Resources" => dictionary! { "Font" => dictionary! { "F" => font } },
                })
                .into()
            })
            .collect();
        let count = i64::from(pages);
        let all = dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count };
        doc.objects.insert(tree, all.into());
        let root = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => tree });
        doc.trailer.set("Root", root);
        let path = dir.join("sheets.pdf");
        doc.save(&path).unwrap();
        path
    }

    fn params(path: &Path, parts: Vec<Part>) -> Params {
        Params {
            path: Some(path.to_path_buf()),
            parts,
            ferret: Host {
                api: 4,
                capabilities: vec!["lazy-pages".into()],
                language: "en".into(),
            },
            ..Default::default()
        }
    }

    fn part(page: u32, width: u32, area: Option<[u32; 4]>) -> Part {
        Part { page, width, area }
    }

    fn take(frame: &ImageFrame) -> DynamicImage {
        let picture = image::open(&frame.path).unwrap();
        fs::remove_file(&frame.path).unwrap();
        picture
    }

    #[test]
    fn any_page_at_the_size_it_is_seen() {
        let dir = tempfile::tempdir().unwrap();
        let path = sample(dir.path(), 40);
        let mut reader = Reader::default();
        let first = reader
            .answer("preview/render", &params(&path, vec![]))
            .unwrap();
        assert_eq!((first.total_pages, first.frames.len()), (Some(40), 2));
        assert_eq!(
            (first.page_sizes[0], first.page_sizes[39]),
            ([2000, 1000], [1000, 2000])
        );
        assert!(first.text.unwrap().contains("Sheet 1"));
        first.frames.iter().for_each(|f| drop(take(f)));

        let asked = vec![
            part(40, 300, None),
            part(41, 300, None),
            part(3, 4000, Some([0, 0, 1024, 512])),
        ];
        let pages = reader
            .answer("preview/page", &params(&path, asked))
            .unwrap()
            .frames;
        assert_eq!(take(&pages[0]).dimensions(), (300, 600));
        // There is no page 41, and the others are not lost.
        assert_eq!(pages[1].width, 0);
        // The mark is 10 of 200 points: 200 of 4000, with a sharp edge.
        let piece = take(&pages[2]);
        assert_eq!(piece.dimensions(), (1024, 512));
        assert_eq!(piece.get_pixel(197, 197).0, [255, 0, 0, 255]);
        assert_eq!(piece.get_pixel(203, 203).0, [255; 4]);
    }

    #[test]
    fn the_text_of_the_pages_that_are_searched() {
        let dir = tempfile::tempdir().unwrap();
        let path = sample(dir.path(), 40);
        let mut asked = params(&path, vec![]);
        asked.text = Some(PageTextRange {
            first: 38,
            count: 20,
        });
        let text = Reader::default()
            .answer("preview/page", &asked)
            .unwrap()
            .text
            .unwrap();
        let pages: Vec<&str> = text.split('\u{c}').map(str::trim).collect();
        assert_eq!(pages, ["Sheet 38", "Sheet 39", "Sheet 40"]);
    }

    #[test]
    fn a_document_that_changes_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let mut reader = Reader::default();
        for pages in [3, 5] {
            let path = sample(dir.path(), pages);
            let answer = reader
                .answer("preview/render", &params(&path, vec![]))
                .unwrap();
            assert_eq!(answer.total_pages, Some(pages));
            answer.frames.iter().for_each(|f| drop(take(f)));
        }
    }
}
