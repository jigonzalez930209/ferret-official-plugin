#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Diagrams: draw.io, Excalidraw, Mermaid and Graphviz. All of them become SVG, which is
//! drawn as sharp as it is looked at.

mod canvas;
mod drawio;
mod excalidraw;
mod pdf;
mod text;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ferret_plugin_sdk::{
    ImageFrame, OutlineItem, PageTextRange, Params, Part, PreviewBlock, Response, free_name,
    paged_text, run_plugin, save_new, tr, write_rgba_png,
};
use image::{ImageFormat, RgbaImage};
use resvg::render;
use tiny_skia::Pixmap;
use usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Transform, Tree};

/// Of the file.
const MOST: u64 = 64 * 1024 * 1024;
/// Sheets for a Ferret that wants them all in the answer.
const MAX_PAGES: usize = 30;
const FIRST: usize = 2;
const WIDTH: u32 = 1400;
/// Of a picture that is saved.
const LONGEST: f32 = 8000.0;

/// A sheet of a diagram.
pub struct Page {
    pub title: String,
    pub svg: String,
}

fn main() {
    let mut reader = Reader::default();
    let methods = ["preview/render", "preview/page", "action/run"];
    run_plugin(&methods, move |method, params| {
        if method == "action/run" {
            return export(&params.action, &params.paths, &params.ferret.language);
        }
        reader.answer(method, params)
    });
}

/// The sheets of a diagram, as SVG.
fn read(path: &Path, lang: &str) -> Result<Vec<Page>, String> {
    let about = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if about.len() > MOST {
        return Err(tr(
            lang,
            "The diagram is too large",
            "El diagrama es demasiado grande",
        )
        .into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    if ext == "excalidraw" {
        return excalidraw::read(&bytes);
    }
    // Word called its templates in the same way.
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) {
        let why = tr(
            lang,
            "It is a Word template, not a diagram",
            "Es una plantilla de Word, no un diagrama",
        );
        return Err(why.into());
    }
    let source = String::from_utf8_lossy(&bytes).into_owned();
    let source = source.trim_start_matches('\u{feff}').to_owned();
    let drawing = std::thread::Builder::new()
        .stack_size(64 * 1024 * 1024)
        .spawn(move || match ext.as_str() {
            "drawio" | "dio" => drawio::read(&source),
            "dot" | "gv" => text::graphviz(&source),
            _ => text::mermaid(&source),
        });
    // The programs that place the shapes can give up on a strange one.
    let drawing = drawing.map_err(|e| e.to_string())?.join();
    drawing.unwrap_or_else(|_| {
        let why = tr(
            lang,
            "This diagram cannot be drawn",
            "Este diagrama no se puede dibujar",
        );
        Err(why.into())
    })
}

fn fonts() -> FontdbResolver {
    FontdbResolver::new(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let has = |db: &fontdb::Database, name: &str| {
            db.faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name))
        };
        let plain = [
            "Arial",
            "Liberation Sans",
            "Noto Sans",
            "DejaVu Sans",
            "Segoe UI",
        ];
        if let Some(name) = plain.into_iter().find(|n| has(&db, n)) {
            db.set_sans_serif_family(name);
        }
        let mono = [
            "Consolas",
            "Liberation Mono",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Courier New",
        ];
        if let Some(name) = mono.into_iter().find(|n| has(&db, n)) {
            db.set_monospace_family(name);
        }
        db
    })
}

fn tree(svg: &str, fonts: &FontdbResolver) -> Result<Tree, String> {
    let resolvers = Resolvers {
        font: fonts,
        // Only the pictures it has inside: never a file or an address.
        image_href: ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
    };
    Tree::from_str(svg, &Options::default(), &resolvers).map_err(|e| format!("Cannot draw it: {e}"))
}

/// A piece of a sheet. `by` is how much it is enlarged.
fn paint(tree: &Tree, [x, y, w, h]: [u32; 4], by: f32) -> Result<RgbaImage, String> {
    let mut out = Pixmap::new(w.max(1), h.max(1)).ok_or("The picture is too large")?;
    out.fill(tiny_skia::Color::WHITE);
    let place = Transform::from_scale(by, by).post_translate(-(x as f32), -(y as f32));
    render(tree, place, &mut out.as_mut());
    // On white paper nothing is seen through.
    RgbaImage::from_raw(out.width(), out.height(), out.take())
        .ok_or_else(|| "Cannot draw it".into())
}

fn export(action: &str, paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    let [path] = paths else {
        return Err("Choose one diagram".into());
    };
    let pages = read(path, lang)?;
    if action == "pdf" {
        let file = free_name(&path.with_extension("pdf"));
        save_new(&file, &pdf::of(&pages)?)?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        return Ok(Response {
            message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
            refresh: true,
            ..Default::default()
        });
    }
    let fonts = fonts();
    let many = pages.len() > 1;
    let mut last = String::new();
    for page in &pages {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let title: String = page
            .title
            .chars()
            .map(|c| {
                if r#"/\:*?"<>|"#.contains(c) || c.is_control() {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        let name = if many {
            format!("{stem} - {}", title.trim().trim_end_matches('.'))
        } else {
            stem.into_owned()
        };
        let bytes = match action {
            "svg" => page.svg.clone().into_bytes(),
            "png" => {
                let tree = tree(&page.svg, &fonts)?;
                let size = tree.size();
                let by = 2.0_f32.min(LONGEST / size.width().max(size.height()));
                let [w, h] = [size.width(), size.height()].map(|v| (v * by).ceil().max(1.0) as u32);
                let mut png = std::io::Cursor::new(Vec::new());
                let picture = paint(&tree, [0, 0, w, h], by)?;
                picture
                    .write_to(&mut png, ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                png.into_inner()
            }
            other => return Err(format!("Unknown action: {other}")),
        };
        let file = free_name(&path.with_file_name(format!("{name}.{action}")));
        save_new(&file, &bytes)?;
        last = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
    }
    let message = if many {
        format!(
            "{} {}",
            pages.len(),
            tr(lang, "files saved next to it", "archivos guardados al lado")
        )
    } else {
        format!("{} {last}", tr(lang, "Saved as", "Guardado como"))
    };
    Ok(Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    })
}

/// The diagram that is being looked at.
#[derive(Default)]
struct Reader(Option<Open>);

struct Open {
    path: PathBuf,
    stamp: Option<(u64, SystemTime)>,
    pages: Vec<Drawn>,
}

struct Drawn {
    title: String,
    tree: Tree,
    text: String,
}

fn stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let about = std::fs::metadata(path).ok()?;
    Some((about.len(), about.modified().ok()?))
}

/// The words of a drawing, for the search.
fn words(svg: &str) -> String {
    let Ok(xml) = roxmltree::Document::parse(svg) else {
        return String::new();
    };
    let texts = xml
        .descendants()
        .filter(|n| n.has_tag_name(("http://www.w3.org/2000/svg", "text")));
    let texts = texts.map(|t| {
        t.descendants()
            .filter_map(|n| n.text().filter(|_| n.is_text()))
            .collect::<String>()
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// What is written, when it cannot be drawn: whoever writes it needs to see where it fails.
fn as_source(path: &Path, why: &str) -> Option<Response> {
    let ext = path.extension()?.to_str()?.to_lowercase();
    if !["mmd", "mermaid", "dot", "gv"].contains(&ext.as_str()) {
        return None;
    }
    let source = String::from_utf8(std::fs::read(path).ok()?).ok()?;
    if source.len() > 256 * 1024 {
        return None;
    }
    Some(Response {
        blocks: vec![
            PreviewBlock::note(why),
            PreviewBlock::code(None, source.lines()),
        ],
        ..Default::default()
    })
}

impl Reader {
    fn answer(&mut self, method: &str, params: &Params) -> Result<Response, String> {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        let now = stamp(path);
        let same = |o: &Open| o.path == path && now.is_some() && o.stamp == now;
        if !self.0.as_ref().is_some_and(same) {
            self.0 = None;
            match Open::new(path, &params.ferret.language) {
                Ok(open) => self.0 = Some(open),
                Err(why) if method == "preview/render" => return as_source(path, &why).ok_or(why),
                Err(why) => return Err(why),
            }
        }
        let Some(open) = &self.0 else {
            return Err("There is no diagram".into());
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
        Ok(open.begin(params.ferret.can("lazy-pages")))
    }
}

impl Open {
    fn new(path: &Path, lang: &str) -> Result<Self, String> {
        let stamp = stamp(path);
        let fonts = fonts();
        let drawn = read(path, lang)?.into_iter().map(|page| {
            Ok(Drawn {
                tree: tree(&page.svg, &fonts)?,
                text: words(&page.svg),
                title: page.title,
            })
        });
        Ok(Self {
            path: path.to_path_buf(),
            stamp,
            pages: drawn.collect::<Result<_, String>>()?,
        })
    }

    fn begin(&self, lazy: bool) -> Response {
        let first = if lazy { FIRST } else { MAX_PAGES };
        // A small one is not made larger than it is worth.
        let width = |p: &Drawn| (p.tree.size().width() * 2.0).clamp(64.0, WIDTH as f32) as u32;
        let first: Vec<Part> = self
            .pages
            .iter()
            .take(first)
            .zip(1..)
            .map(|(p, page)| Part {
                page,
                width: width(p),
                area: None,
            })
            .collect();
        let mut frames = self.parts(&first);
        let good = frames.iter().take_while(|f| f.width > 0).count();
        frames.truncate(good);
        let total = self.pages.len() as u32;
        let mut answer = Response {
            text: Some(self.texts(PageTextRange {
                first: 1,
                count: total,
            })),
            frames,
            total_pages: Some(total),
            ..Default::default()
        };
        if lazy {
            // In tenths: Ferret takes whole numbers.
            let size = |v: f32| (v * 10.0).round().clamp(1.0, 1_000_000.0) as u32;
            let sizes = self
                .pages
                .iter()
                .map(|p| [size(p.tree.size().width()), size(p.tree.size().height())]);
            answer.page_sizes = sizes.collect();
            if total > 1 {
                let titles = self.pages.iter().zip(1..).map(|(p, page)| OutlineItem {
                    title: p.title.clone(),
                    level: 1,
                    page,
                });
                answer.outline = titles.collect();
            }
        }
        answer
    }

    fn parts(&self, parts: &[Part]) -> Vec<ImageFrame> {
        let draw = |part: &Part| -> Result<ImageFrame, String> {
            let index = (part.page as usize).checked_sub(1);
            let page = index
                .and_then(|i| self.pages.get(i))
                .ok_or("There is no such sheet")?;
            let size = page.tree.size();
            let by = part.width.max(1) as f32 / size.width();
            let height = (size.height() * by).round().max(1.0) as u32;
            let area = part.area.unwrap_or([0, 0, part.width.max(1), height]);
            let picture = paint(&page.tree, area, by)?;
            let (width, height) = picture.dimensions();
            Ok(ImageFrame {
                path: write_rgba_png(
                    "diagram",
                    part.page as usize,
                    width,
                    height,
                    picture.as_raw(),
                )?,
                width,
                height,
                label: Some(page.title.clone()).filter(|t| !t.is_empty()),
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

    fn texts(&self, range: PageTextRange) -> String {
        let first = (range.first.max(1) as usize - 1).min(self.pages.len());
        let last = first
            .saturating_add(range.count as usize)
            .min(self.pages.len());
        paged_text(self.pages[first..last].iter().map(|p| p.text.as_str()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use std::io::Write;

    const SHEET: &str = r##"<mxGraphModel><root><mxCell id="0"/><mxCell id="1" parent="0"/>
        <mxCell id="a" value="Uno &amp;lt;b&amp;gt;" style="rounded=1;fillColor=#ff0000;html=1;whiteSpace=wrap;" vertex="1" parent="1"><mxGeometry x="10" y="10" width="120" height="60" as="geometry"/></mxCell>
        <object id="b" label="%who%" who="Dos" placeholders="1"><mxCell style="ellipse;fillColor=light-dark(#0000ff,#000000);" vertex="1" parent="1"><mxGeometry x="300" y="200" width="100" height="100" as="geometry"/></mxCell></object>
        <mxCell id="e" value="une" style="edgeStyle=orthogonalEdgeStyle;" edge="1" source="a" target="b" parent="1"><mxGeometry relative="1" as="geometry"/></mxCell>
        </root></mxGraphModel>"##;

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

    fn see(path: &Path) -> (Response, Vec<RgbaImage>) {
        let mut answer = Reader::default()
            .answer("preview/render", &params(path, true))
            .unwrap();
        let take = |f: &ImageFrame| {
            let picture = image::open(&f.path).unwrap().to_rgba8();
            std::fs::remove_file(&f.path).unwrap();
            picture
        };
        let pictures = answer.frames.iter().map(take).collect();
        answer.frames.clear();
        (answer, pictures)
    }

    fn has(picture: &RgbaImage, color: [u8; 3]) -> bool {
        picture.pixels().any(|p| p.0[..3] == color)
    }

    #[test]
    fn the_sheets_of_drawio_packed_or_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("two.drawio");
        let mut packed =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let address: String = SHEET.bytes().map(|b| format!("%{b:02X}")).collect();
        packed.write_all(address.as_bytes()).unwrap();
        let packed = base64::engine::general_purpose::STANDARD.encode(packed.finish().unwrap());
        let file = format!(
            "<mxfile><diagram name=\"First\">{SHEET}</diagram><diagram name=\"Se/cond\">{packed}</diagram></mxfile>"
        );
        std::fs::write(&path, file).unwrap();
        let (answer, pictures) = see(&path);
        assert_eq!(answer.total_pages, Some(2));
        assert_eq!(answer.outline[1].title, "Se/cond");
        let text = answer.text.unwrap();
        let pages: Vec<_> = text.split('\u{c}').collect();
        for page in &pages[..2] {
            assert!(
                page.contains("Uno <b>") && page.contains("Dos") && page.contains("une"),
                "{page}"
            );
        }
        for p in &pictures {
            assert!(has(p, [255, 0, 0]) && has(p, [0, 0, 255]));
        }

        export("pdf", std::slice::from_ref(&path), "en").unwrap();
        let pdf = std::fs::read(path.with_extension("pdf")).unwrap();
        assert!(String::from_utf8_lossy(&pdf).contains("/Count 2"));
        let done = export("png", std::slice::from_ref(&path), "en").unwrap();
        assert_eq!(done.message.unwrap(), "2 files saved next to it");
        assert!(dir.path().join("two - First.png").is_file());
        assert!(dir.path().join("two - Se-cond.png").is_file());
    }

    #[test]
    fn a_drawing_made_by_hand() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.excalidraw");
        let scene = r##"{"type":"excalidraw","elements":[
            {"id":"r","type":"rectangle","x":0,"y":0,"width":200,"height":100,"strokeColor":"#1e1e1e","backgroundColor":"#00ff00","fillStyle":"solid","strokeWidth":2,"roughness":1,"seed":5,"roundness":{"type":3}},
            {"id":"t","type":"text","x":50,"y":40,"width":100,"height":25,"text":"kiwi ñ","fontSize":20,"fontFamily":5,"strokeColor":"#1e1e1e","textAlign":"center"},
            {"id":"w","type":"arrow","x":200,"y":50,"width":100,"height":0,"points":[[0,0],[100,0]],"endArrowhead":"arrow","strokeColor":"#ff0000","strokeWidth":2,"roughness":0},
            {"id":"i","type":"image","x":0,"y":0,"width":9,"height":9,"fileId":"f"},
            {"id":"gone","type":"text","x":5000,"y":0,"width":10,"height":10,"text":"hidden","isDeleted":true}],
            "files":{"f":{"dataURL":"file:///etc/passwd"}},"appState":{"viewBackgroundColor":"#fff"}}"##;
        std::fs::write(&path, scene).unwrap();
        let (answer, pictures) = see(&path);
        assert_eq!(answer.text.unwrap().trim(), "kiwi ñ");
        assert!(has(&pictures[0], [0, 255, 0]) && has(&pictures[0], [255, 0, 0]));
        assert!(answer.page_sizes[0][0] < 4000);
        std::fs::write(&path, "{}").unwrap();
        assert!(
            Reader::default()
                .answer("preview/render", &params(&path, true))
                .is_err()
        );
    }

    #[test]
    fn diagrams_that_are_written() {
        let dir = tempfile::tempdir().unwrap();
        for (name, source) in [
            ("a.mmd", "flowchart TD\n  A[kiwi] --> B{ñ?}\n"),
            ("b.mermaid", "mindmap\n  root((kiwi))\n    dos\n"),
            ("c.mmd", "sequenceDiagram\n  kiwi->>B: hola\n"),
            ("d.dot", "digraph { kiwi -> b [label=\"x\"]; }"),
            ("e.gv", "graph { kiwi -- b }"),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, source).unwrap();
            let (answer, pictures) = see(&path);
            assert!(answer.text.unwrap().contains("kiwi"), "{name}");
            assert!(
                pictures[0].pixels().any(|p| p.0[0] < 120),
                "{name} is empty"
            );
        }
        // With a mistake, it is told, and what is written is there.
        for (name, source) in [
            ("f.mmd", "flowchart TD\n  A[kiwi"),
            ("g.dot", "digraph { kiwi -> "),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, source).unwrap();
            let (answer, _) = see(&path);
            assert_eq!(answer.blocks.len(), 2, "{name}");
        }
        let word = dir.path().join("h.dot");
        std::fs::write(&word, [0xd0, 0xcf, 0x11, 0xe0, 0xa1]).unwrap();
        let why = Reader::default().answer("preview/render", &params(&word, true));
        assert_eq!(why.unwrap_err(), "It is a Word template, not a diagram");
    }

    #[test]
    fn a_piece_is_that_place_of_the_sheet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one.dio");
        std::fs::write(&path, SHEET).unwrap();
        let mut params = params(&path, true);
        let whole = Part {
            page: 1,
            width: 800,
            area: None,
        };
        let piece = Part {
            area: Some([40, 30, 200, 100]),
            ..whole
        };
        params.parts = vec![whole, piece, Part { page: 7, ..whole }];
        let frames = Reader::default()
            .answer("preview/page", &params)
            .unwrap()
            .frames;
        let open = |i: usize| image::open(&frames[i].path).unwrap().to_rgba8();
        let (whole, piece) = (open(0), open(1));
        assert_eq!((piece.dimensions(), frames[2].width), ((200, 100), 0));
        let far = |(x, y, p): &(u32, u32, &image::Rgba<u8>)| {
            p.0[0].abs_diff(whole.get_pixel(x + 40, y + 30).0[0]) > 40
        };
        assert!(piece.enumerate_pixels().filter(far).count() < 40);
        assert!(has(&piece, [255, 0, 0]));
        for f in &frames[..2] {
            std::fs::remove_file(&f.path).unwrap();
        }
    }
}
