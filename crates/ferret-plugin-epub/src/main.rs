#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{
    PreviewBlock, Response, html, image_frame, read_limited, run_preview_plugin,
};
use zip::ZipArchive;

const MAX_BLOCKS: usize = 80;
const MAX_CHAPTERS: usize = 12;
/// Text after which the preview has shown enough pages.
const MIN_LETTERS: usize = 1500;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let mut zip = ZipArchive::new(file).map_err(|e| format!("EPUB is not a valid ZIP: {e}"))?;
    let container = read_zip(&mut zip, "META-INF/container.xml")?;
    let opf_path = opf_from_container(&container)?;
    let opf = read_zip(&mut zip, &opf_path)?;
    let base = Path::new(&opf_path)
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let meta = parse_opf(&opf, &base)?;

    let mut frames = Vec::new();
    if let Some(cover) = &meta.cover
        && let Ok(bytes) = read_zip_bytes(&mut zip, cover)
        && let Ok(img) = image::load_from_memory(&bytes)
    {
        frames.push(image_frame("epub", 0, img, Some("Cover".into()))?);
    }

    let mut blocks = vec![PreviewBlock::heading(
        1,
        meta.title.unwrap_or_else(|| "EPUB".into()),
    )];
    for (label, value) in [
        ("Author", meta.author),
        ("Publisher", meta.publisher),
        ("Language", meta.language),
    ] {
        blocks.extend(value.map(|v| PreviewBlock::field(label, v)));
    }
    // The first files are often a cover, a title page and a license: go on until there
    // is something to read.
    blocks.push(PreviewBlock::Rule);
    let mut letters = 0;
    for chapter in meta.spine.iter().take(MAX_CHAPTERS) {
        let Ok(page) = read_zip(&mut zip, chapter) else {
            continue;
        };
        let (text, _) = html::to_blocks(&page, MAX_BLOCKS);
        letters += page_letters(&text);
        blocks.extend(text);
        if letters > MIN_LETTERS || blocks.len() > MAX_BLOCKS {
            break;
        }
    }
    blocks.truncate(MAX_BLOCKS);
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

fn page_letters(blocks: &[PreviewBlock]) -> usize {
    blocks
        .iter()
        .map(|b| match b {
            PreviewBlock::Paragraph { spans } => spans.iter().map(|s| s.text.len()).sum(),
            _ => 0,
        })
        .sum()
}

fn read_zip(zip: &mut ZipArchive<File>, name: &str) -> Result<String, String> {
    let bytes = read_zip_bytes(zip, name)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn read_zip_bytes(zip: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>, String> {
    let file = zip
        .by_name(name)
        .map_err(|_| format!("EPUB is missing {name}"))?;
    read_limited(file, 32 * 1024 * 1024, name)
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

fn opf_from_container(xml: &str) -> Result<String, String> {
    parse_xml(xml, "container.xml")?
        .descendants()
        .find(|n| n.tag_name().name() == "rootfile")
        .and_then(|n| n.attribute("full-path"))
        .map(ToOwned::to_owned)
        .ok_or_else(|| "EPUB container has no rootfile".into())
}

struct OpfMeta {
    title: Option<String>,
    author: Option<String>,
    publisher: Option<String>,
    language: Option<String>,
    cover: Option<String>,
    /// The book's pages, in reading order.
    spine: Vec<String>,
}

/// An archive path for `href`, which is a URL relative to the folder `base`.
fn resolve(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let mut bytes = Vec::with_capacity(href.len());
    let mut rest = href.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = (*first == b'%')
            .then(|| std::str::from_utf8(tail.get(..2)?).ok())
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        bytes.push(hex.unwrap_or(*first));
        rest = if hex.is_some() { &tail[2..] } else { tail };
    }
    let href = String::from_utf8_lossy(&bytes).into_owned();
    let mut parts: Vec<&str> = Vec::new();
    for part in base.split('/').chain(href.split('/')) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn parse_opf(xml: &str, base: &str) -> Result<OpfMeta, String> {
    let doc = parse_xml(xml, "OPF")?;
    let named = |tag: &'static str| {
        doc.descendants()
            .filter(move |n| n.tag_name().name() == tag)
    };
    let text = |tag| {
        named(tag)
            .filter_map(|n| n.text())
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            .find(|s| !s.is_empty())
    };
    let items: Vec<_> = named("item").collect();
    let by_id = |id: &str| items.iter().find(|n| n.attribute("id") == Some(id));
    let is_image = |n: &&roxmltree::Node| {
        n.attribute("media-type")
            .is_some_and(|m| m.starts_with("image/"))
    };
    let href = |n: &roxmltree::Node| n.attribute("href").map(|h| resolve(base, h));
    // EPUB 3 marks the cover, EPUB 2 names it in a <meta>; else guess from the id.
    let cover = items
        .iter()
        .find(|n| {
            n.attribute("properties")
                .is_some_and(|p| p.split_whitespace().any(|p| p == "cover-image"))
        })
        .or_else(|| {
            named("meta")
                .find(|n| n.attribute("name") == Some("cover"))
                .and_then(|n| by_id(n.attribute("content")?))
                .filter(is_image)
        })
        .or_else(|| {
            items.iter().filter(is_image).find(|n| {
                n.attribute("id")
                    .is_some_and(|id| id.to_ascii_lowercase().contains("cover"))
            })
        })
        .and_then(href);
    let spine = named("itemref")
        .filter_map(|n| href(by_id(n.attribute("idref")?)?))
        .collect();
    Ok(OpfMeta {
        title: text("title"),
        author: text("creator"),
        publisher: text("publisher"),
        language: text("language"),
        cover,
        spine,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    #[test]
    fn reads_title_and_chapter() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        let file = File::create(&path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zip.start_file("META-INF/container.xml", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#,
        )
        .unwrap();
        zip.start_file("OEBPS/content.opf", opts).unwrap();
        zip.write_all(
            br#"<?xml version="1.0"?><package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:title>Dune</dc:title><dc:creator>Herbert</dc:creator><dc:language>en</dc:language></metadata><manifest><item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>"#,
        )
        .unwrap();
        zip.start_file("OEBPS/ch1.xhtml", opts).unwrap();
        zip.write_all(br#"<html><body><p>A beginning is a very delicate time.</p></body></html>"#)
            .unwrap();
        zip.finish().unwrap();
        let resp = render(&path, false).unwrap();
        assert!(matches!(&resp.blocks[0], PreviewBlock::Heading { text, .. } if text == "Dune"));
        assert!(
            resp.blocks
                .iter()
                .any(|b| format!("{b:?}").contains("delicate"))
        );
    }

    #[test]
    fn paths_inside_the_book() {
        assert_eq!(
            resolve("OEBPS/text", "../img/a%20b.jpg#x"),
            "OEBPS/img/a b.jpg"
        );
        assert_eq!(resolve("", "./c.xhtml"), "c.xhtml");
        assert_eq!(resolve("a", "100%.html"), "a/100%.html");
    }

    #[test]
    fn cover_from_metadata_wins_over_the_name() {
        let opf = r#"<!DOCTYPE package><package xmlns:dc="d"><metadata><dc:title> A
            B </dc:title><meta name="cover" content="pic"/></metadata><manifest>
            <item id="cover-page" href="cover.xhtml" media-type="application/xhtml+xml"/>
            <item id="cover-small" href="s.jpg" media-type="image/jpeg"/>
            <item id="pic" href="big.jpg" media-type="image/jpeg"/></manifest>
            <spine><itemref idref="cover-page"/></spine></package>"#;
        let meta = parse_opf(opf, "O").unwrap();
        assert_eq!(meta.title.as_deref(), Some("A B"));
        assert_eq!(meta.cover.as_deref(), Some("O/big.jpg"));
        assert_eq!(meta.spine, ["O/cover.xhtml"]);
    }
}
