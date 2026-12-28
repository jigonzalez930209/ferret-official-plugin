//! What the readable blocks of a page leave out: who wrote it, its tables and its pictures.
use std::collections::BTreeMap;

use encoding_rs::Encoding;
use ferret_plugin_sdk::html::decode_entities;

/// Around the number of a table or a picture, in its place in the text.
const MARK: char = '\u{e000}';
const MAX_TABLES: usize = 200;
const MAX_IMAGES: usize = 200;
/// A cell can say that it takes millions of them.
const MAX_SPAN: usize = 100;
const MAX_COLUMNS: usize = 200;
/// Bytes of a cell that is a whole text, and not a piece of data.
const LONG_CELL: usize = 1500;

type Attributes = BTreeMap<String, String>;

pub struct Image {
    pub src: String,
    pub alt: String,
}

pub struct Grid {
    pub title: Option<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Default)]
pub struct Page {
    pub title: Option<String>,
    /// What the page says of itself, by its name in the head.
    about: BTreeMap<String, String>,
    pub images: Vec<Image>,
    pub tables: Vec<Grid>,
    /// The page, with a mark where each table and picture was.
    pub body: String,
}

pub enum Place {
    Table(usize),
    Image(usize),
}

/// What a text of [`Page::body`] stands for, when it is a mark.
pub fn place(text: &str) -> Option<Place> {
    let inside = text.trim().strip_prefix(MARK)?.strip_suffix(MARK)?;
    let number = inside.get(1..)?.parse().ok()?;
    match inside.as_bytes()[0] {
        b't' => Some(Place::Table(number)),
        b'i' => Some(Place::Image(number)),
        _ => None,
    }
}

/// The text of a page in the letters it says that it has.
pub fn decode(raw: &[u8]) -> String {
    let start = String::from_utf8_lossy(&raw[..raw.len().min(4096)]).to_ascii_lowercase();
    let said = start.split_once("charset=").and_then(|(_, rest)| {
        let name = rest.trim_start_matches(['"', '\'', ' ']);
        let end = name.find(|c: char| !c.is_ascii_alphanumeric() && !"-_:.".contains(c));
        Encoding::for_label(&name.as_bytes()[..end.unwrap_or(name.len())])
    });
    let whole = match std::str::from_utf8(raw) {
        Ok(_) => true,
        // Only the end is cut.
        Err(e) => e.error_len().is_none(),
    };
    let encoding = match said {
        // Many pages say another one and are UTF-8.
        _ if whole => encoding_rs::UTF_8,
        Some(e) if e != encoding_rs::UTF_8 => e.output_encoding(),
        Some(e) => e,
        None => encoding_rs::WINDOWS_1252,
    };
    encoding.decode(raw).0.into_owned()
}

enum Piece<'a> {
    Text(&'a str),
    Open(String, &'a str),
    Close(String),
    /// Comments, scripts and the like, as they are.
    Other(&'a str),
}

/// The parts of a page, one after another, with the text that each one was.
struct Pieces<'a>(&'a str);

impl<'a> Pieces<'a> {
    fn take(&mut self, n: usize) -> &'a str {
        let (first, rest) = self.0.split_at(n);
        self.0 = rest;
        first
    }
}

impl<'a> Iterator for Pieces<'a> {
    type Item = (Piece<'a>, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let s = self.0;
        if s.is_empty() {
            return None;
        }
        if s.starts_with("<!--") {
            let end = s.find("-->").map_or(s.len(), |i| i + 3);
            let all = self.take(end);
            return Some((Piece::Other(all), all));
        }
        let is_tag = s.starts_with('<')
            && s[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c));
        if !is_tag {
            let end = s.bytes().skip(1).position(|b| b == b'<');
            let all = self.take(end.map_or(s.len(), |i| i + 1));
            return Some((Piece::Text(all), all));
        }
        let all = self.take(tag_end(s));
        let inside = all[1..].trim_end_matches('>');
        let (closing, inside) = match inside.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (false, inside),
        };
        let end = inside.find(|c: char| c.is_ascii_whitespace() || c == '/');
        let (name, rest) = inside.split_at(end.unwrap_or(inside.len()));
        let name = name.to_ascii_lowercase();
        if closing {
            return Some((Piece::Close(name), all));
        }
        let raw = matches!(
            name.as_str(),
            "script" | "style" | "noscript" | "template" | "svg" | "textarea"
        );
        if raw && !rest.ends_with('/') {
            let whole = &s[..all.len() + closed_at(self.0, &name)];
            self.0 = &s[whole.len()..];
            return Some((Piece::Other(whole), whole));
        }
        Some((Piece::Open(name, rest), all))
    }
}

/// Where the tag at the start of `s` ends: a `>` inside quotes does not count.
fn tag_end(s: &str) -> usize {
    let mut quote = None;
    let mut before = b' ';
    for (i, b) in s.bytes().enumerate().skip(1) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if matches!(b, b'"' | b'\'') && before == b'=' => quote = Some(b),
            None if b == b'>' => return i + 1,
            None => {}
        }
        if !b.is_ascii_whitespace() {
            before = b;
        }
    }
    s.find('>').map_or(s.len(), |i| i + 1)
}

/// How much there is up to the end of `</name>`.
fn closed_at(s: &str, name: &str) -> usize {
    let mut from = 0;
    while let Some(at) = s[from..].find("</") {
        let start = from + at + 2;
        let found = s.as_bytes().get(start..start + name.len());
        if found.is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes())) {
            return s[start..].find('>').map_or(s.len(), |i| start + i + 1);
        }
        from = start;
    }
    s.len()
}

fn attributes(mut s: &str) -> Attributes {
    let mut out = Attributes::new();
    loop {
        s = s.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if s.is_empty() {
            return out;
        }
        let end = s
            .char_indices()
            .skip(1)
            .find(|(_, c)| c.is_ascii_whitespace() || matches!(c, '=' | '/'))
            .map_or(s.len(), |(i, _)| i);
        let name = s[..end].to_ascii_lowercase();
        s = s[end..].trim_start();
        let mut value = "";
        if let Some(rest) = s.strip_prefix('=') {
            let rest = rest.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
            (value, s) = match quote {
                Some(q) => rest[1..].split_once(q).unwrap_or((&rest[1..], "")),
                None => rest.split_at(
                    rest.find(|c: char| c.is_ascii_whitespace())
                        .unwrap_or(rest.len()),
                ),
            };
        }
        out.entry(name).or_insert_with(|| decode_entities(value));
    }
}

fn plain(html: &str) -> String {
    let mut out = String::new();
    for (piece, _) in Pieces(html) {
        match piece {
            Piece::Text(t) => out.push_str(&decode_entities(t)),
            Piece::Open(name, _) | Piece::Close(name)
                if matches!(name.as_str(), "br" | "p" | "div" | "li") =>
            {
                out.push(' ');
            }
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Page {
    pub fn read(source: &str) -> Self {
        let source = source.replace(MARK, "");
        let mut page = Self::default();
        let mut pieces = Pieces(&source);
        loop {
            let here = pieces.0;
            let Some((piece, all)) = pieces.next() else {
                return page;
            };
            match piece {
                Piece::Open(name, rest) if name == "table" => {
                    // One with others inside only puts things in their place.
                    if let Some((inside, len)) = table(here, all.len())
                        && page.tables.len() < MAX_TABLES
                        && let Some(mut grid) = grid(inside)
                    {
                        let named = attributes(rest).remove("aria-label");
                        grid.title = grid.title.or(named);
                        page.mark('t', page.tables.len());
                        page.tables.push(grid);
                        pieces.0 = &here[len..];
                        continue;
                    }
                }
                Piece::Open(name, rest) if name == "img" => {
                    let mut a = attributes(rest);
                    if page.images.len() < MAX_IMAGES
                        && let Some(src) = a.remove("src")
                    {
                        page.mark('i', page.images.len());
                        let alt = a.remove("alt").unwrap_or_default();
                        page.images.push(Image { src, alt });
                    }
                }
                Piece::Open(name, _) if name == "title" && page.title.is_none() => {
                    let end = closed_at(pieces.0, "title");
                    let title = plain(pieces.0.get(..end).unwrap_or(""));
                    page.title = Some(title);
                }
                Piece::Open(name, rest) if name == "meta" => {
                    let mut a = attributes(rest);
                    let key = a.remove("property").or_else(|| a.remove("name"));
                    if let (Some(key), Some(value)) = (key, a.remove("content")) {
                        page.says(&key, &value);
                    }
                }
                Piece::Open(name, rest) if name == "link" => {
                    let mut a = attributes(rest);
                    if a.get("rel")
                        .is_some_and(|r| r.eq_ignore_ascii_case("canonical"))
                        && let Some(address) = a.remove("href")
                    {
                        page.says("canonical", &address);
                    }
                }
                // Browsers write where a page comes from: `saved from url=(0020)https://…`.
                Piece::Other(text) if text.starts_with("<!--") => {
                    if let Some((_, rest)) = text.split_once("saved from url=(")
                        && let Some((_, address)) = rest.split_once(')')
                    {
                        page.says("saved", address.trim_end_matches("-->"));
                    }
                }
                _ => {}
            }
            page.body.push_str(all);
        }
    }

    fn says(&mut self, key: &str, value: &str) {
        let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if !value.is_empty() {
            self.about.entry(key.to_ascii_lowercase()).or_insert(value);
        }
    }

    /// The first of these names that the page gives.
    pub fn about(&self, names: &[&str]) -> Option<&str> {
        names.iter().find_map(|n| self.about.get(*n)).map(|s| &**s)
    }

    fn mark(&mut self, kind: char, number: usize) {
        self.body
            .push_str(&format!("<p>{MARK}{kind}{number}{MARK}</p>"));
    }
}

/// What is inside the table at the start of `s`, and how long all of it is. Nothing when
/// there are more tables inside, or it has no end.
fn table(s: &str, start: usize) -> Option<(&str, usize)> {
    let mut at = start;
    for (piece, all) in Pieces(&s[start..]) {
        match piece {
            Piece::Open(name, _) if name == "table" => return None,
            Piece::Close(name) if name == "table" => return Some((&s[start..at], at + all.len())),
            _ => at += all.len(),
        }
    }
    None
}

/// The rows of a table, all as long. Nothing when it is there only for the looks: with a
/// single row or column, with whole paragraphs, or with pictures and no names of columns.
fn grid(inside: &str) -> Option<Grid> {
    let mut title = None;
    let mut rows: Vec<Vec<String>> = Vec::new();
    // Cells that come down from the rows above, by column.
    let mut down: BTreeMap<usize, (usize, String)> = BTreeMap::new();
    let (mut picture, mut named) = (false, false);
    let mut pieces = Pieces(inside);
    while let Some((piece, _)) = pieces.next() {
        let Piece::Open(name, rest) = piece else {
            continue;
        };
        match name.as_str() {
            "h1" | "h2" | "pre" => return None,
            "caption" => {
                let text = plain(&pieces.0[..closed_at(pieces.0, "caption")]);
                title = Some(text).filter(|t| !t.is_empty());
            }
            "tr" => {
                if let Some(row) = rows.last_mut() {
                    fill(row, &mut down);
                }
                rows.push(Vec::new());
            }
            "td" | "th" => {
                named |= name == "th";
                if rows.is_empty() {
                    rows.push(Vec::new());
                }
                let Some(row) = rows.last_mut() else { continue };
                fill(row, &mut down);
                let start = pieces.0;
                let mut len = 0;
                for (piece, all) in Pieces(start) {
                    let ends = match &piece {
                        Piece::Open(n, _) => {
                            picture |= n == "img";
                            matches!(n.as_str(), "td" | "th" | "tr")
                        }
                        Piece::Close(n) => matches!(n.as_str(), "td" | "th" | "tr"),
                        _ => false,
                    };
                    if ends {
                        break;
                    }
                    len += all.len();
                }
                let text = plain(&start[..len]);
                if text.len() > LONG_CELL {
                    return None;
                }
                pieces.0 = &start[len..];
                let a = attributes(rest);
                let span = |key: &str| {
                    let n = a.get(key).and_then(|v| v.trim().parse().ok());
                    n.unwrap_or(1usize).clamp(1, MAX_SPAN)
                };
                for i in 0..span("colspan") {
                    // The text is only in the first of the columns it takes.
                    let cell = if i == 0 { text.clone() } else { String::new() };
                    if row.len() >= MAX_COLUMNS {
                        break;
                    }
                    if span("rowspan") > 1 {
                        down.insert(row.len(), (span("rowspan") - 1, cell.clone()));
                    }
                    row.push(cell);
                }
            }
            _ => {}
        }
    }
    if let Some(row) = rows.last_mut() {
        fill(row, &mut down);
    }
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    if rows.len() < 2 || columns < 2 || (picture && !named) {
        return None;
    }
    for row in &mut rows {
        row.resize(columns, String::new());
    }
    Some(Grid { title, rows })
}

/// Puts the cells that come from above where the row has got to.
fn fill(row: &mut Vec<String>, down: &mut BTreeMap<usize, (usize, String)>) {
    while let Some((left, text)) = down.get_mut(&row.len()) {
        let at = row.len();
        row.push(text.clone());
        *left -= 1;
        if *left == 0 {
            down.remove(&at);
        }
    }
}
