//! A FictionBook: one XML with the text in sections and the pictures inside.
use std::path::Path;

use base64::Engine as _;
use ferret_plugin_sdk::{PreviewBlock, read_limited};
use roxmltree::{Document, Node};

use crate::{Book, Chapter, MAX_BLOCKS, parse_xml, squeeze};

const MOST_BYTES: u64 = 128 * 1024 * 1024;

/// The text of the file, in the encoding it says: many are not in UTF-8.
pub fn read(path: &Path) -> Result<String, String> {
    let cannot = |e| format!("Cannot read {}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(cannot)?;
    let bytes = read_limited(file, MOST_BYTES, "This book")?;
    let first = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).into_owned();
    let label = first.split_once("encoding=").and_then(|(_, rest)| {
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        rest[1..].split(quote).next()
    });
    let encoding = label.and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()));
    // A mark at the beginning of the file wins over what it says.
    let (text, _, _) = encoding.unwrap_or(encoding_rs::UTF_8).decode(&bytes);
    Ok(text.into_owned())
}

pub struct Fb2<'a> {
    doc: &'a Document<'a>,
    sections: Vec<Node<'a, 'a>>,
}

pub fn parse(text: &str) -> Result<Document<'_>, String> {
    parse_xml(text, "This book is damaged")
}

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|n| n.tag_name().name() == name)
}

fn text_of(node: Node) -> String {
    let texts = node.descendants().filter(|n| n.is_text());
    squeeze(&texts.filter_map(|n| n.text()).collect::<String>())
}

/// A title has a paragraph for each line.
fn title_of(node: Node) -> Option<String> {
    let lines = child(node, "title")?.children().filter(Node::is_element);
    let lines: Vec<String> = lines.map(text_of).filter(|t| !t.is_empty()).collect();
    (!lines.is_empty()).then(|| lines.join(". "))
}

impl<'a> Fb2<'a> {
    pub fn open(doc: &'a Document<'a>) -> Result<(Self, Book), String> {
        let root = doc.root_element();
        if root.tag_name().name() != "FictionBook" {
            return Err("This is not a FictionBook".into());
        }
        let description = child(root, "description");
        let info = description.and_then(|d| child(d, "title-info"));
        let value = |node: Option<Node<'a, 'a>>, name: &str| {
            let found = child(node?, name).map(text_of)?;
            (!found.is_empty()).then_some(found)
        };
        let author = info.and_then(|i| child(i, "author")).map(|a| {
            let names = ["first-name", "middle-name", "last-name", "nickname"];
            let names = names.iter().filter_map(|n| value(Some(a), n));
            names.collect::<Vec<_>>().join(" ")
        });
        let mut sections = Vec::new();
        let mut chapters = Vec::new();
        for body in root.children().filter(|n| n.tag_name().name() == "body") {
            for section in body
                .descendants()
                .filter(|n| n.tag_name().name() == "section")
            {
                // Each footnote is a section too.
                if let Some(title) = title_of(section).filter(|_| body.attribute("name").is_none())
                {
                    let above = section.ancestors().skip(1);
                    let depth = above.filter(|n| n.tag_name().name() == "section").count();
                    chapters.push(Chapter { title, depth });
                    sections.push(section);
                }
            }
        }
        let book = Book {
            title: value(info, "book-title"),
            author: author.filter(|a| !a.is_empty()),
            publisher: value(
                description.and_then(|d| child(d, "publish-info")),
                "publisher",
            ),
            language: value(info, "lang"),
            cover: info.and_then(|i| cover(root, i)),
            chapters,
        };
        Ok((Self { doc, sections }, book))
    }

    /// The text of a chapter without those inside it. The flag says whether it was cut.
    pub fn chapter(&self, chapter: usize) -> (Vec<PreviewBlock>, bool) {
        let mut blocks = Vec::new();
        if let Some(section) = self.sections.get(chapter) {
            self.add(*section, 2, &mut blocks);
        }
        let cut = blocks.len() > MAX_BLOCKS;
        blocks.truncate(MAX_BLOCKS);
        (blocks, cut)
    }

    /// What the book says of itself, and its text until there is enough.
    pub fn beginning(&self, enough: impl Fn(&[PreviewBlock]) -> bool) -> Vec<PreviewBlock> {
        let mut blocks = Vec::new();
        let elements = || self.doc.descendants().filter(Node::is_element);
        if let Some(about) = elements().find(|n| n.tag_name().name() == "annotation") {
            self.add(about, 2, &mut blocks);
        }
        for node in elements() {
            if matches!(node.tag_name().name(), "body" | "section") {
                self.add(node, 2, &mut blocks);
            }
            if enough(&blocks) {
                break;
            }
        }
        blocks
    }

    fn add(&self, node: Node<'a, 'a>, level: u8, blocks: &mut Vec<PreviewBlock>) {
        for part in node.children().filter(Node::is_element) {
            if blocks.len() > MAX_BLOCKS {
                return;
            }
            let text = || text_of(part);
            match part.tag_name().name() {
                "title" => blocks.extend(title_of(node).map(|t| PreviewBlock::heading(level, t))),
                "subtitle" => blocks.push(PreviewBlock::heading(level + 1, text())),
                "p" | "v" | "text-author" => {
                    blocks.extend(
                        Some(text())
                            .filter(|t| !t.is_empty())
                            .map(PreviewBlock::text),
                    );
                }
                "cite" | "epigraph" => blocks.push(PreviewBlock::note(text())),
                "poem" | "stanza" => self.add(part, level + 1, blocks),
                // One without a title is not in the list of chapters: it goes with this one.
                "section" if title_of(part).is_none() => self.add(part, level + 1, blocks),
                _ => {}
            }
        }
    }
}

fn cover(root: Node, info: Node) -> Option<Vec<u8>> {
    let page = info
        .children()
        .find(|n| n.tag_name().name() == "coverpage")?;
    let image = page
        .descendants()
        .find(|n| n.tag_name().name() == "image")?;
    let href = image.attributes().find(|a| a.name() == "href")?;
    let id = href.value().strip_prefix('#')?;
    let mut binaries = root.children().filter(|n| n.tag_name().name() == "binary");
    let binary = binaries.find(|n| n.attribute("id") == Some(id))?;
    let code: String = binary.text()?.split_whitespace().collect();
    base64::engine::general_purpose::STANDARD.decode(code).ok()
}
