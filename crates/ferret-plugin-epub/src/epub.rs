//! An EPUB: a ZIP with a list of pages in HTML and a table of contents.
use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, html, read_limited};
use zip::ZipArchive;

use crate::{Book, Chapter, MAX_BLOCKS, parse_xml, squeeze};

/// Pages read to find their names when the book has no table of contents.
const MOST_NAMED: usize = 300;

pub struct Epub {
    zip: ZipArchive<File>,
    meta: OpfMeta,
    /// Where each chapter begins: the page and the place in it.
    starts: Vec<(usize, usize)>,
}

/// A line of a table of contents, with the page it goes to.
struct Entry {
    title: String,
    depth: usize,
    file: String,
    fragment: String,
}

impl Epub {
    pub fn open(path: &Path) -> Result<(Self, Book), String> {
        let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let mut zip = ZipArchive::new(file).map_err(|e| format!("EPUB is not a valid ZIP: {e}"))?;
        let container = read_zip(&mut zip, "META-INF/container.xml")?;
        let opf_path = opf_from_container(&container)?;
        let opf = read_zip(&mut zip, &opf_path)?;
        let mut meta = parse_opf(&opf, folder_of(&opf_path))?;
        let cover = meta
            .cover
            .take()
            .and_then(|c| read_zip_bytes(&mut zip, &c).ok());
        let book = Book {
            title: meta.title.take(),
            author: meta.author.take(),
            publisher: meta.publisher.take(),
            language: meta.language.take(),
            cover,
            chapters: Vec::new(),
        };
        let mut epub = Self {
            zip,
            meta,
            starts: Vec::new(),
        };
        let chapters = epub.chapters();
        Ok((epub, Book { chapters, ..book }))
    }

    fn chapters(&mut self) -> Vec<Chapter> {
        let mut found: Vec<((usize, usize), Chapter)> = Vec::new();
        let mut last: Option<(usize, String)> = None;
        for entry in self.contents() {
            let Some(page) = self.meta.spine.iter().position(|p| *p == entry.file) else {
                continue;
            };
            let mut at = 0;
            if !entry.fragment.is_empty() {
                if last.as_ref().is_none_or(|(p, _)| *p != page) {
                    let text = read_zip(&mut self.zip, &entry.file).unwrap_or_default();
                    last = Some((page, text));
                }
                at = last
                    .as_ref()
                    .and_then(|(_, text)| place_of(text, &entry.fragment))
                    .unwrap_or(0);
            }
            let (title, depth) = (entry.title, entry.depth);
            found.push(((page, at), Chapter { title, depth }));
        }
        if found.is_empty() {
            for page in 0..self.meta.spine.len().min(MOST_NAMED) {
                if let Some(title) = self.first_heading(page) {
                    found.push(((page, 0), Chapter { title, depth: 0 }));
                }
            }
        }
        // The table of a few books is not in the order of the text.
        found.sort_by_key(|(at, _)| *at);
        let (starts, chapters) = found.into_iter().unzip();
        self.starts = starts;
        chapters
    }

    fn contents(&mut self) -> Vec<Entry> {
        let mut entries = Vec::new();
        if let Some(nav) = self.meta.nav.clone()
            && let Ok(xml) = read_zip(&mut self.zip, &nav)
        {
            entries = parse_nav(&xml, &nav);
        }
        if entries.is_empty()
            && let Some(ncx) = self.meta.ncx.clone()
            && let Ok(xml) = read_zip(&mut self.zip, &ncx)
        {
            entries = parse_ncx(&xml, &ncx);
        }
        entries
    }

    fn first_heading(&mut self, page: usize) -> Option<String> {
        let text = read_zip(&mut self.zip, self.meta.spine.get(page)?).ok()?;
        html::to_blocks(&text, 20)
            .0
            .into_iter()
            .find_map(|b| match b {
                PreviewBlock::Heading { text, .. } => Some(text),
                _ => None,
            })
    }

    /// The text of a chapter, up to the next one. The flag says whether it was cut.
    pub fn chapter(&mut self, chapter: usize) -> (Vec<PreviewBlock>, bool) {
        let Some(from) = self.starts.get(chapter).copied() else {
            return (Vec::new(), false);
        };
        let end = (self.meta.spine.len(), 0);
        let to = self
            .starts
            .iter()
            .copied()
            .find(|at| *at > from)
            .unwrap_or(end);
        let mut blocks = Vec::new();
        for page in from.0..=to.0 {
            let Some(name) = self.meta.spine.get(page).filter(|_| (page, 0) < to) else {
                break;
            };
            let Ok(text) = read_zip(&mut self.zip, name) else {
                continue;
            };
            let until = if page == to.0 { to.1 } else { text.len() };
            let since = if page == from.0 { from.1 } else { 0 };
            let piece = text.get(since..until).unwrap_or_default();
            let (more, cut) = html::to_blocks(piece, MAX_BLOCKS - blocks.len());
            blocks.extend(more);
            if cut || blocks.len() >= MAX_BLOCKS {
                return (blocks, true);
            }
        }
        (blocks, false)
    }

    /// The first pages, until there is something to read: they are often a cover, a title
    /// page and a license.
    pub fn beginning(&mut self, enough: impl Fn(&[PreviewBlock]) -> bool) -> Vec<PreviewBlock> {
        let mut blocks = Vec::new();
        for page in self.meta.spine.iter().take(12) {
            if let Ok(text) = read_zip(&mut self.zip, page) {
                blocks.extend(html::to_blocks(&text, 80).0);
            }
            if enough(&blocks) {
                break;
            }
        }
        blocks
    }
}

fn folder_of(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// Where the element with this id begins.
fn place_of(html: &str, id: &str) -> Option<usize> {
    let at = ["id", "name"].iter().find_map(|attribute| {
        [
            format!("{attribute}=\"{id}\""),
            format!("{attribute}='{id}'"),
        ]
        .iter()
        .find_map(|what| html.find(what.as_str()))
    })?;
    html[..at].rfind('<')
}

fn entry(title: &str, href: &str, depth: usize, from: &str) -> Option<Entry> {
    let title = squeeze(title);
    let (_, fragment) = href.split_once('#').unwrap_or((href, ""));
    (!title.is_empty()).then(|| Entry {
        title,
        depth,
        file: resolve(folder_of(from), href),
        fragment: fragment.to_owned(),
    })
}

fn all_text(node: roxmltree::Node) -> String {
    node.descendants()
        .filter_map(|n| n.text().filter(|_| n.is_text()))
        .collect()
}

/// The lists inside the `<nav>` of an EPUB 3.
fn parse_nav(xml: &str, file: &str) -> Vec<Entry> {
    let Ok(doc) = parse_xml(xml, "nav") else {
        return Vec::new();
    };
    let navs = || doc.descendants().filter(|n| n.tag_name().name() == "nav");
    let is_toc = |n: &roxmltree::Node| {
        n.attributes()
            .any(|a| a.name() == "type" && a.value().split_whitespace().any(|v| v == "toc"))
    };
    let Some(nav) = navs().find(is_toc).or_else(|| navs().next()) else {
        return Vec::new();
    };
    nav.descendants()
        .filter(|n| n.tag_name().name() == "a")
        .filter_map(|a| {
            let lists = a.ancestors().take_while(|n| *n != nav);
            let depth = lists.filter(|n| n.tag_name().name() == "ol").count();
            entry(
                &all_text(a),
                a.attribute("href")?,
                depth.saturating_sub(1),
                file,
            )
        })
        .collect()
}

/// The `navPoint`s of an EPUB 2.
fn parse_ncx(xml: &str, file: &str) -> Vec<Entry> {
    let Ok(doc) = parse_xml(xml, "ncx") else {
        return Vec::new();
    };
    let points = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "navPoint");
    points
        .filter_map(|point| {
            let child = |name| point.children().find(move |n| n.tag_name().name() == name);
            let above = point.ancestors().skip(1);
            let depth = above.filter(|n| n.tag_name().name() == "navPoint").count();
            let href = child("content")?.attribute("src")?;
            entry(&all_text(child("navLabel")?), href, depth, file)
        })
        .collect()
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
    /// Its table of contents: that of EPUB 3 and that of EPUB 2.
    nav: Option<String>,
    ncx: Option<String>,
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
    let nav = items
        .iter()
        .find(|n| {
            n.attribute("properties")
                .is_some_and(|p| p.split_whitespace().any(|p| p == "nav"))
        })
        .and_then(href);
    let ncx = items
        .iter()
        .find(|n| n.attribute("media-type") == Some("application/x-dtbncx+xml"))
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
        nav,
        ncx,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
