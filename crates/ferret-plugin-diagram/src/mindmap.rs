//! Maps of ideas: XMind, FreeMind (`.mm`) and OPML outlines. The three are trees of
//! titles, drawn from left to right with a color for each branch.

use std::fmt::Write;
use std::io::{Cursor, Read};

use roxmltree::{Document, Node};
use serde_json::Value;

use crate::Page;

/// What is drawn of one map: past this nothing can be read, and drawing it takes long.
const MOST_IDEAS: usize = 3000;
/// Levels of one inside another.
const DEEPEST: usize = 40;
const MOST_SHEETS: usize = 30;
/// Letters in a line of an idea, and lines of one.
const WIDE: usize = 40;
const LINES: usize = 4;

const LETTER: f32 = 7.6;
const LINE: f32 = 18.0;
const PAD: f32 = 10.0;
const BETWEEN: f32 = 12.0;
const ACROSS: f32 = 48.0;
const COLORS: [&str; 6] = [
    "#2f6fdb", "#d9632b", "#2e9a62", "#8a55c9", "#c4455f", "#8c7a1f",
];

#[derive(Default)]
struct Idea {
    lines: Vec<String>,
    under: Vec<Idea>,
}

/// What is read, and how many more ideas fit.
struct Room(usize);

impl Room {
    fn idea(
        &mut self,
        title: &str,
        under: impl FnOnce(&mut Self) -> Vec<Idea>,
        depth: usize,
    ) -> Option<Idea> {
        self.0 = self.0.checked_sub(1)?;
        let under = if depth < DEEPEST {
            under(self)
        } else {
            Vec::new()
        };
        Some(Idea {
            lines: wrapped(title),
            under,
        })
    }
}

/// `None` when the file is not a map of this kind.
pub fn freemind(source: &str) -> Option<Vec<Page>> {
    let xml = Document::parse(source).ok()?;
    let map = xml.root_element();
    if !map.has_tag_name("map") {
        return None;
    }
    let root = child(map, "node")?;
    let idea = mm_node(root, &mut Room(MOST_IDEAS), 0)?;
    Some(vec![page(String::new(), &idea)])
}

fn mm_node(node: Node, room: &mut Room, depth: usize) -> Option<Idea> {
    // A node with formats keeps its words in a page of its own.
    let rich = || {
        let content = node
            .children()
            .find(|c| c.has_tag_name("richcontent") && c.attribute("TYPE") == Some("NODE"))?;
        let words = content.descendants().filter(Node::is_text);
        Some(words.filter_map(|n| n.text()).collect::<Vec<_>>().join(" "))
    };
    let title = node.attribute("TEXT").map(str::to_owned).or_else(rich);
    let under = |room: &mut Room| {
        let nodes = node.children().filter(|c| c.has_tag_name("node"));
        nodes.map_while(|c| mm_node(c, room, depth + 1)).collect()
    };
    room.idea(title.as_deref().unwrap_or(""), under, depth)
}

pub fn opml(source: &str, name: &str) -> Option<Vec<Page>> {
    let xml = Document::parse(source).ok()?;
    let opml = xml.root_element();
    if !opml.has_tag_name("opml") {
        return None;
    }
    let body = child(opml, "body")?;
    let mut room = Room(MOST_IDEAS);
    let mut under: Vec<Idea> = outlines(body, &mut room, 0);
    // Several at the top hang from the title of the file.
    let idea = if under.len() == 1 {
        under.pop()?
    } else {
        let title = child(opml, "head")
            .and_then(|h| child(h, "title"))
            .and_then(|t| t.text())
            .unwrap_or(name);
        Idea {
            lines: wrapped(title),
            under,
        }
    };
    Some(vec![page(String::new(), &idea)])
}

fn outlines(node: Node, room: &mut Room, depth: usize) -> Vec<Idea> {
    let below = node.children().filter(|c| c.has_tag_name("outline"));
    below
        .map_while(|c| {
            let title = c.attribute("text").or_else(|| c.attribute("title"));
            room.idea(
                title.unwrap_or(""),
                |room| outlines(c, room, depth + 1),
                depth,
            )
        })
        .collect()
}

/// A `.xmind` is a zip: JSON in the ones made today, XML in the old ones.
pub fn xmind(bytes: &[u8], most: u64) -> Option<Vec<Page>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut inside = |name: &str| {
        let mut text = String::new();
        let file = zip.by_name(name).ok()?;
        file.take(most).read_to_string(&mut text).ok()?;
        Some(text)
    };
    let mut room = Room(MOST_IDEAS);
    let pages: Vec<Page> = if let Some(json) = inside("content.json") {
        let sheets: Value = serde_json::from_str(&json).ok()?;
        let sheets = sheets.as_array()?.iter().take(MOST_SHEETS);
        sheets
            .filter_map(|sheet| {
                let idea = json_topic(sheet.get("rootTopic")?, &mut room, 0)?;
                let title = sheet.get("title").and_then(Value::as_str).unwrap_or("");
                Some(page(title.to_owned(), &idea))
            })
            .collect()
    } else {
        let old = inside("content.xml")?;
        let xml = Document::parse(&old).ok()?;
        let sheets = xml.root_element().children().filter(|c| named(*c, "sheet"));
        sheets
            .take(MOST_SHEETS)
            .filter_map(|sheet| {
                let idea = xml_topic(sheet.children().find(|c| named(*c, "topic"))?, &mut room, 0)?;
                let title = sheet.children().find(|c| named(*c, "title"));
                let title = title.and_then(|t| t.text()).unwrap_or("");
                Some(page(title.to_owned(), &idea))
            })
            .collect()
    };
    Some(pages).filter(|p| !p.is_empty())
}

fn json_topic(topic: &Value, room: &mut Room, depth: usize) -> Option<Idea> {
    let title = topic.get("title").and_then(Value::as_str).unwrap_or("");
    let under = |room: &mut Room| {
        // Those of the branches, and those that float.
        let kinds = ["attached", "detached"].into_iter();
        let topics = kinds
            .filter_map(|kind| topic.get("children")?.get(kind)?.as_array())
            .flatten();
        topics
            .map_while(|t| json_topic(t, room, depth + 1))
            .collect()
    };
    room.idea(title, under, depth)
}

fn xml_topic(topic: Node, room: &mut Room, depth: usize) -> Option<Idea> {
    let title = topic.children().find(|c| named(*c, "title"));
    let under = |room: &mut Room| {
        let groups = topic.children().filter(|c| named(*c, "children"));
        let topics = groups
            .flat_map(|g| g.children().filter(|c| named(*c, "topics")))
            .flat_map(|g| g.children().filter(|c| named(*c, "topic")));
        topics
            .map_while(|t| xml_topic(t, room, depth + 1))
            .collect()
    };
    room.idea(title.and_then(|t| t.text()).unwrap_or(""), under, depth)
}

/// XMind puts its own namespace on everything.
fn named(node: Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children().find(|c| c.has_tag_name(name))
}

/// Letters of the East take the room of two.
fn room_of(c: char) -> usize {
    if ('\u{2e80}'..='\u{9fff}').contains(&c) || ('\u{ac00}'..='\u{d7af}').contains(&c) {
        2
    } else {
        1
    }
}

fn long(line: &str) -> usize {
    line.chars().map(room_of).sum()
}

fn wrapped(title: &str) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in title.split_whitespace() {
        let mut word: String = word.chars().filter(|c| !c.is_control()).collect();
        while let Some(last) = lines.last_mut() {
            let space = usize::from(!last.is_empty());
            if long(last) + space + long(&word) <= WIDE {
                if space == 1 {
                    last.push(' ');
                }
                last.push_str(&word);
                break;
            }
            if last.is_empty() {
                // A word longer than a line, such as an address: it is cut.
                let mut taken = 0;
                let cut = word.char_indices().find(|(_, c)| {
                    taken += room_of(*c);
                    taken > WIDE
                });
                let rest = word.split_off(cut.map_or(word.len(), |(at, _)| at));
                last.push_str(&word);
                word = rest;
                if word.is_empty() {
                    break;
                }
            }
            lines.push(String::new());
        }
        if lines.len() > LINES {
            break;
        }
    }
    if lines.len() > LINES {
        lines.truncate(LINES);
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    lines
}

impl Idea {
    fn size(&self) -> (f32, f32) {
        let letters = self.lines.iter().map(|l| long(l)).max().unwrap_or(0).max(2);
        (
            letters as f32 * LETTER + PAD * 2.0,
            self.lines.len() as f32 * LINE + PAD,
        )
    }
}

/// The widest of each level.
fn widths(idea: &Idea, depth: usize, found: &mut Vec<f32>) {
    if found.len() == depth {
        found.push(0.0);
    }
    if let Some(w) = found.get_mut(depth) {
        *w = w.max(idea.size().0);
    }
    for one in &idea.under {
        widths(one, depth + 1, found);
    }
}

struct Drawing<'a> {
    left: &'a [f32],
    lines: String,
    boxes: String,
    /// Where the next idea without others under it goes.
    next: f32,
}

impl Drawing<'_> {
    /// Draws an idea and what hangs from it; says at what height it is.
    fn put(&mut self, idea: &Idea, depth: usize, color: Option<&str>) -> f32 {
        let (width, height) = idea.size();
        let x = self.left.get(depth).copied().unwrap_or(0.0);
        let top = self.next;
        let mut heights = Vec::new();
        for (i, one) in idea.under.iter().enumerate() {
            let color = color.or_else(|| COLORS.get(i % COLORS.len()).copied());
            heights.push((self.put(one, depth + 1, color), color));
        }
        let middle = match (heights.first(), heights.last()) {
            (Some(first), Some(last)) => f32::midpoint(first.0, last.0).max(top + height / 2.0),
            _ => top + height / 2.0,
        };
        self.next = self.next.max(middle + height / 2.0 + BETWEEN);
        let to = self.left.get(depth + 1).copied().unwrap_or(0.0);
        for (at, color) in heights {
            let (from, half) = (x + width, f32::midpoint(x + width, to));
            let color = color.unwrap_or("#666");
            let _ = write!(
                self.lines,
                r#"<path d="M{from} {middle}C{half} {middle} {half} {at} {to} {at}" fill="none" stroke="{color}" stroke-width="2"/>"#
            );
        }
        let (fill, stroke, ink) = match color {
            None => ("#33373d", "#33373d", "#ffffff"),
            Some(color) => ("#ffffff", color, "#202124"),
        };
        let y = middle - height / 2.0;
        let _ = write!(
            self.boxes,
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="7" fill="{fill}" stroke="{stroke}" stroke-width="1.5"/>"#
        );
        for (line, n) in idea.lines.iter().zip(0..) {
            let base = y + PAD / 2.0 + LINE * n as f32 + 13.5;
            let _ = write!(
                self.boxes,
                r#"<text x="{}" y="{base}" font-family="sans-serif" font-size="14" fill="{ink}">{}</text>"#,
                x + PAD,
                escaped(line)
            );
        }
        middle
    }
}

fn escaped(text: &str) -> String {
    // What XML does not allow would spoil the whole picture.
    let allowed = text
        .chars()
        .filter(|c| !matches!(c, '\u{fffe}' | '\u{ffff}'));
    let text: String = allowed.collect();
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn page(title: String, root: &Idea) -> Page {
    let mut wide = Vec::new();
    widths(root, 0, &mut wide);
    let mut left = Vec::with_capacity(wide.len() + 1);
    let mut x = BETWEEN;
    for width in wide {
        left.push(x);
        x += width + ACROSS;
    }
    let mut drawing = Drawing {
        left: &left,
        lines: String::new(),
        boxes: String::new(),
        next: BETWEEN,
    };
    drawing.put(root, 0, None);
    let (width, height) = (x - ACROSS + BETWEEN, drawing.next);
    let (lines, boxes) = (drawing.lines, drawing.boxes);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}"><rect width="{width}" height="{height}" fill="#ffffff"/>{lines}{boxes}</svg>"##
    );
    Page { title, svg }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn zipped(name: &str, body: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn the_three_kinds_of_map() {
        let mm = r#"<map version="1.0.1"><node TEXT="fruit"><node TEXT="kiwi &amp; &lt;lime>"/>
            <node><richcontent TYPE="NODE"><html><body><p>rich</p></body></html></richcontent></node></node></map>"#;
        let svg = &freemind(mm).unwrap()[0].svg;
        for word in [">fruit<", ">kiwi &amp; &lt;lime&gt;<", ">rich<"] {
            assert!(svg.contains(word), "{word}: {svg}");
        }

        let list = r#"<opml version="2.0"><head><title>Shopping</title></head>
            <body><outline text="kiwi"/><outline title="pear"/></body></opml>"#;
        let svg = &opml(list, "file").unwrap()[0].svg;
        assert!(svg.contains(">Shopping<") && svg.contains(">pear<"));

        let json = r#"[{"title":"One","rootTopic":{"title":"fruit","children":{"attached":[{"title":"kiwi"}]}}},
            {"title":"Two","rootTopic":{"title":"ñame"}}]"#;
        let pages = xmind(&zipped("content.json", json), 1 << 20).unwrap();
        assert_eq!((pages.len(), pages[1].title.as_str()), (2, "Two"));
        assert!(pages[0].svg.contains(">kiwi<"));

        let old = r#"<xmap-content xmlns="urn:xmind:xmap:xmlns:content:2.0"><sheet><topic><title>fruit</title>
            <children><topics type="attached"><topic><title>kiwi</title></topic></topics></children></topic>
            <title>Old</title></sheet></xmap-content>"#;
        let pages = xmind(&zipped("content.xml", old), 1 << 20).unwrap();
        assert_eq!(pages[0].title, "Old");
        assert!(pages[0].svg.contains(">kiwi<"));
    }

    #[test]
    fn what_is_not_a_map_and_what_is_too_much() {
        // Objective-C++ ends in .mm too.
        assert!(freemind("#import <Foundation/Foundation.h>\n").is_none());
        assert!(opml("<html/>", "a").is_none());
        assert!(xmind(b"not a zip", 100).is_none());
        let many = "<node TEXT=\"x\"/>".repeat(MOST_IDEAS * 2);
        let svg = &freemind(&format!("<map><node TEXT=\"r\">{many}</node></map>")).unwrap()[0].svg;
        assert_eq!(svg.matches("<text").count(), MOST_IDEAS);
        let deep = "<node TEXT=\"d\">".repeat(500) + &"</node>".repeat(500);
        let svg = &freemind(&format!("<map>{deep}</map>")).unwrap()[0].svg;
        assert_eq!(svg.matches("<text").count(), DEEPEST + 1);
    }

    #[test]
    fn long_titles_are_wrapped_and_end() {
        assert_eq!(wrapped(&"a".repeat(90)).len(), 3);
        let lines = wrapped(&"word ".repeat(200));
        assert_eq!(lines.len(), LINES);
        assert!(lines[LINES - 1].ends_with('…'));
        assert!(wrapped(&"漢".repeat(60)).iter().all(|l| long(l) <= WIDE));
    }
}
