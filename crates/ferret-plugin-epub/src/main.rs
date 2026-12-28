//! Books: the cover, what they say of themselves and the text of each chapter.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod epub;
mod fb2;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Params, PreviewBlock, Response, image_frame,
    run_plugin, tr,
};

/// The most that is shown of a chapter.
const MAX_BLOCKS: usize = 3000;
/// The most of the beginning of the book.
const BEGINNING: usize = 80;
/// Text after which the beginning has shown enough pages.
const MIN_LETTERS: usize = 1500;
const START: &str = "start";

#[derive(Default)]
struct Book {
    title: Option<String>,
    author: Option<String>,
    publisher: Option<String>,
    language: Option<String>,
    cover: Option<Vec<u8>>,
    chapters: Vec<Chapter>,
}

struct Chapter {
    title: String,
    /// How many chapters it is inside of.
    depth: usize,
}

fn main() {
    run_plugin(&["preview/render"], |_, params| render(params));
}

fn render(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let chosen = params.options.get("chapter").and_then(OptionValue::as_str);
    let chosen = chosen.and_then(|id| id.parse::<usize>().ok());
    let is_fb2 = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("fb2"));
    let (book, chosen, text) = if is_fb2 {
        let xml = fb2::read(path)?;
        let doc = fb2::parse(&xml)?;
        let (inside, book) = fb2::Fb2::open(&doc)?;
        let chosen = chosen.filter(|c| *c < book.chapters.len());
        let text = match chosen {
            Some(chapter) => inside.chapter(chapter),
            None => (inside.beginning(enough), false),
        };
        (book, chosen, text)
    } else {
        let (mut inside, book) = epub::Epub::open(path)?;
        let chosen = chosen.filter(|c| *c < book.chapters.len());
        let text = match chosen {
            Some(chapter) => inside.chapter(chapter),
            None => (inside.beginning(enough), false),
        };
        (book, chosen, text)
    };
    Ok(answer(book, chosen, text, params))
}

fn answer(
    mut book: Book,
    chosen: Option<usize>,
    (text, cut): (Vec<PreviewBlock>, bool),
    params: &Params,
) -> Response {
    let language = &params.ferret.language;
    let mut response = Response::default();
    if params.ferret.can("controls") && !book.chapters.is_empty() {
        response.controls = vec![list(&book.chapters, chosen, language)];
    }
    if let Some(chapter) = chosen {
        // Many chapters do not say their name, or say it with a picture.
        let named = text
            .iter()
            .take(3)
            .any(|b| matches!(b, PreviewBlock::Heading { .. }));
        if !named {
            let title = book.chapters.swap_remove(chapter).title;
            response.blocks.push(PreviewBlock::heading(1, title));
        }
        response.blocks.extend(text);
        if cut {
            response.blocks.push(PreviewBlock::note(tr(
                language,
                "The chapter goes on. Open the book to read the rest.",
                "El capítulo sigue. Abre el libro para leer el resto.",
            )));
        }
        return response;
    }
    // One picture that cannot be read does not hide the book.
    let cover = book.cover.and_then(|c| image::load_from_memory(&c).ok());
    let label = || Some(tr(language, "Cover", "Portada").to_owned());
    response.frames = cover
        .and_then(|c| image_frame("epub", 0, c, label()).ok())
        .into_iter()
        .collect();
    let title = book.title.unwrap_or_else(|| "EPUB".into());
    response.blocks.push(PreviewBlock::heading(1, title));
    for (label, value) in [
        (tr(language, "Author", "Autor"), book.author),
        (tr(language, "Publisher", "Editorial"), book.publisher),
        (tr(language, "Language", "Idioma"), book.language),
    ] {
        let field = value.map(|v| PreviewBlock::field(label, v));
        response.blocks.extend(field);
    }
    response.blocks.push(PreviewBlock::Rule);
    response.blocks.extend(text);
    response.blocks.truncate(BEGINNING);
    response
}

/// The list of chapters for the header of the preview.
fn list(chapters: &[Chapter], chosen: Option<usize>, language: &str) -> Control {
    let start = ControlOption {
        id: START.into(),
        label: tr(language, "Cover and beginning", "Portada y comienzo").into(),
        labels: Default::default(),
    };
    let one = |(i, c): (usize, &Chapter)| ControlOption {
        id: i.to_string(),
        label: format!("{}{}", "\u{2003}".repeat(c.depth.min(4)), c.title),
        labels: Default::default(),
    };
    Control {
        id: "chapter".into(),
        kind: ControlKind::Choice,
        label: tr(language, "Chapter", "Capítulo").into(),
        labels: Default::default(),
        options: std::iter::once(start)
            .chain(chapters.iter().enumerate().map(one))
            .collect(),
        value: Some(OptionValue::Text(
            chosen.map_or_else(|| START.into(), |c| c.to_string()),
        )),
    }
}

fn enough(blocks: &[PreviewBlock]) -> bool {
    let letters: usize = blocks
        .iter()
        .map(|b| match b {
            PreviewBlock::Paragraph { spans } => spans.iter().map(|s| s.text.len()).sum(),
            _ => 0,
        })
        .sum();
    letters > MIN_LETTERS || blocks.len() > BEGINNING
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Books often declare a DTD, which the parser refuses unless told otherwise.
fn parse_xml<'a>(xml: &'a str, what: &str) -> Result<roxmltree::Document<'a>, String> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    roxmltree::Document::parse_with_options(xml.trim_start_matches('\u{feff}'), options)
        .map_err(|e| format!("{what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::path::Path;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    const CONTAINER: &str =
        r#"<container><rootfiles><rootfile full-path="O/b.opf"/></rootfiles></container>"#;

    fn epub(path: &Path, files: &[(&str, &str)]) {
        let mut zip = ZipWriter::new(File::create(path).unwrap());
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn ask(path: &Path, chapter: &str) -> Response {
        let mut params = Params {
            path: Some(path.to_owned()),
            ..Default::default()
        };
        params.ferret.capabilities.push("controls".into());
        let chapter = OptionValue::Text(chapter.into());
        params.options.insert("chapter".into(), chapter);
        render(&params).unwrap()
    }

    fn names(response: &Response) -> Vec<&str> {
        let options = &response.controls[0].options;
        options.iter().skip(1).map(|o| o.label.as_str()).collect()
    }

    /// The headings and the texts of an answer.
    fn said(response: &Response) -> Vec<&str> {
        let blocks = response.blocks.iter();
        blocks
            .filter_map(|b| match b {
                PreviewBlock::Heading { text, .. } => Some(text.as_str()),
                PreviewBlock::Paragraph { spans } => Some(spans[0].text.as_str()),
                _ => None,
            })
            .collect()
    }

    const PAGES: [(&str, &str); 2] = [
        (
            "O/a.xhtml",
            "<body><p>Before</p><h1 id=\"one\">One</h1><p>first</p><h2 class='x' id='two'>Two</h2><p>second</p></body>",
        ),
        ("O/b.xhtml", "<body><p>still two</p></body>"),
    ];

    fn opf(extra: &str) -> String {
        format!(
            r#"<package xmlns:dc="d"><metadata><dc:title>Dune</dc:title><dc:creator>Herbert</dc:creator></metadata>
            <manifest><item id="a" href="a.xhtml"/><item id="b" href="b.xhtml"/><item id="c" href="c.xhtml"/>{extra}</manifest>
            <spine><itemref idref="a"/><itemref idref="b"/><itemref idref="c"/></spine></package>"#
        )
    }

    #[test]
    fn the_chapters_of_an_epub_3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.epub");
        let opf = opf(r#"<item id="n" href="nav.xhtml" properties="nav"/>"#);
        let nav = r##"<!DOCTYPE html><html xmlns:epub="e"><body><nav epub:type="landmarks"><ol><li><a href="b.xhtml">No</a></li></ol></nav>
            <nav epub:type="toc"><ol><li><a href="a.xhtml#one">Part <b>One</b></a><ol><li><a href="a.xhtml#two">Two</a></li></ol></li>
            <li><a href="c.xhtml">Three</a></li><li><a href="gone.xhtml">Gone</a></li></ol></nav></body></html>"##;
        let mut files = vec![
            ("META-INF/container.xml", CONTAINER),
            ("O/b.opf", &opf),
            ("O/nav.xhtml", nav),
        ];
        files.extend(PAGES);
        files.push(("O/c.xhtml", "<body><p>third</p></body>"));
        epub(&path, &files);

        let start = ask(&path, START);
        assert_eq!(names(&start), ["Part One", "\u{2003}Two", "Three"]);
        assert_eq!(said(&start)[0], "Dune");
        assert!(said(&start).contains(&"Before"));
        assert_eq!(said(&ask(&path, "0")), ["One", "first"]);
        // It goes on in the next file.
        assert_eq!(said(&ask(&path, "1")), ["Two", "second", "still two"]);
        // It has no heading of its own.
        assert_eq!(said(&ask(&path, "2")), ["Three", "third"]);
        // A chapter of another book.
        assert_eq!(said(&ask(&path, "99"))[0], "Dune");
    }

    #[test]
    fn the_chapters_of_an_epub_2_and_of_one_without_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.epub");
        let with = opf(r#"<item id="n" href="toc.ncx" media-type="application/x-dtbncx+xml"/>"#);
        let ncx = r#"<ncx><navMap><navPoint><navLabel><text>First</text></navLabel><content src="a.xhtml"/>
            <navPoint><navLabel><text>Inside</text></navLabel><content src="b.xhtml"/></navPoint></navPoint></navMap></ncx>"#;
        let mut files = vec![
            ("META-INF/container.xml", CONTAINER),
            ("O/b.opf", with.as_str()),
            ("O/toc.ncx", ncx),
        ];
        files.extend(PAGES);
        epub(&path, &files);
        assert_eq!(names(&ask(&path, START)), ["First", "\u{2003}Inside"]);
        assert_eq!(said(&ask(&path, "1")), ["Inside", "still two"]);

        let without = opf("");
        files[1].1 = &without;
        epub(&path, &files);
        assert_eq!(names(&ask(&path, START)), ["One"]);
    }

    #[test]
    fn a_fiction_book() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.fb2");
        let xml = r##"<?xml version="1.0" encoding="windows-1251"?><FictionBook xmlns:l="x"><description><title-info>
            <author><first-name>Лев</first-name><last-name>Толстой</last-name></author><book-title>Детство</book-title>
            <coverpage><image l:href="#c.png"/></coverpage></title-info></description>
            <body><section><title><p>Глава</p><p>Первая</p></title><p>Привет, <emphasis>мир</emphasis></p>
            <section><title><p>Внутри</p></title><p>текст</p></section><section><p>без имени</p></section></section></body>
            <body name="notes"><section><title><p>1</p></title><p>note</p></section></body>
            <binary id="c.png">PNG</binary></FictionBook>"##;
        let mut png = Vec::new();
        image::DynamicImage::new_rgb8(4, 6)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        use base64::Engine as _;
        let code = base64::engine::general_purpose::STANDARD.encode(png);
        let xml = xml.replace(">PNG<", &format!(">\n{code}\n<"));
        std::fs::write(&path, encoding_rs::WINDOWS_1251.encode(&xml).0).unwrap();

        let start = ask(&path, START);
        assert_eq!(names(&start), ["Глава. Первая", "\u{2003}Внутри"]);
        assert_eq!((said(&start)[0], start.frames[0].width), ("Детство", 4));
        assert!(format!("{:?}", start.blocks).contains("Лев Толстой"));
        std::fs::remove_file(&start.frames[0].path).unwrap();
        let first = ask(&path, "0");
        assert_eq!(said(&first), ["Глава. Первая", "Привет, мир", "без имени"]);
        assert_eq!(said(&ask(&path, "1")), ["Внутри", "текст"]);
    }

    #[test]
    fn an_older_ferret_gets_no_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.epub");
        let opf = opf("");
        let mut files = vec![
            ("META-INF/container.xml", CONTAINER),
            ("O/b.opf", opf.as_str()),
        ];
        files.extend(PAGES);
        epub(&path, &files);
        let response = render(&Params {
            path: Some(path),
            ..Default::default()
        });
        assert!(response.unwrap().controls.is_empty());
    }
}
