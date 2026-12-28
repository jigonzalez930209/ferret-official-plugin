//! The text of a document, and the pieces of it that fit in the head of a model.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{PreviewBlock, StyledSpan, tr};
use ferret_plugin_text::{Content, read};

const MAX_BYTES: u64 = 100 << 20;
/// Letters. A book of 300 pages has some 600,000: at a page of it every few seconds, more
/// would take hours.
const MOST: usize = 400_000;

pub struct Document {
    pub text: String,
    /// Only its beginning was read.
    pub cut: bool,
}

impl Document {
    pub fn read(path: &Path, lang: &str) -> Result<Self, String> {
        let size = path.metadata().map_err(|e| e.to_string())?.len();
        if size > MAX_BYTES {
            return Err(tr(lang, "it is too large", "es demasiado grande").into());
        }
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let text = match read(path, &bytes)? {
            Content::Prose(t) | Content::Lines(t) => t,
            Content::Binary => return Err(tr(lang, "it is not a text", "no es un texto").into()),
        };
        // Tags and scripts are not what a page says.
        let html = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html"));
        let text = if html { page(&text) } else { text };
        let text = squeeze(&text);
        if text.chars().filter(|c| c.is_alphanumeric()).count() < 10 {
            return Err(tr(
                lang,
                "it has no text to read. If it is a scan, the plugin \u{201c}Text in Images\u{201d} can read it",
                "no tiene texto que leer. Si es un escaneo, el plugin \u{201c}Texto en imágenes\u{201d} puede leerlo",
            )
            .into());
        }
        let short = shorten(&text, MOST);
        Ok(Self {
            cut: short.len() < text.len(),
            text: short,
        })
    }

    /// In parts of `room` letters at most, cut between paragraphs when it can be.
    pub fn pieces(&self, room: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for line in self.text.split_inclusive('\n') {
            let mut line = line;
            while !line.is_empty() {
                let head = &line[..floor(line, room)];
                match out.last_mut() {
                    Some(last) if last.len() + head.len() <= room => last.push_str(head),
                    _ => out.push(head.to_owned()),
                }
                line = &line[head.len()..];
            }
        }
        out
    }

    /// What of it speaks of the question, in its order, and whether that is all of it.
    #[cfg(test)]
    pub fn about(&self, question: &str, room: usize) -> (String, bool) {
        let (mut found, whole) = about(std::slice::from_ref(self), question, room);
        (found.pop().map(|f| f.1).unwrap_or_default(), whole)
    }
}

/// What of some documents speaks of the question: the number of each and its text, in their
/// order, and whether that is all of them.
pub fn about(docs: &[Document], question: &str, room: usize) -> (Vec<(usize, String)>, bool) {
    if docs.iter().map(|d| d.text.len()).sum::<usize>() <= room {
        let all = docs.iter().map(|d| d.text.clone()).enumerate();
        return (all.collect(), true);
    }
    let asked = words(question);
    // Of one, some long pieces; of many, more and shorter, to have something of each.
    let size = if docs.len() == 1 { room / 6 } else { room / 12 };
    let mut pieces: Vec<(usize, String)> = Vec::new();
    for (n, doc) in docs.iter().enumerate() {
        pieces.extend(doc.pieces(size.max(200)).into_iter().map(|p| (n, p)));
    }
    let found: Vec<BTreeSet<String>> = pieces.iter().map(|p| words(&p.1)).collect();
    // A word that is everywhere says little of where to look.
    let weight = |word: &String| {
        let times = found.iter().filter(|f| f.contains(word)).count();
        (pieces.len() as f64 / (times as f64 + 0.5)).ln().max(0.0)
    };
    let weights: Vec<_> = asked.iter().map(|w| (w, weight(w))).collect();
    let score = |f: &BTreeSet<String>| {
        let own = weights.iter().filter(|(w, _)| f.contains(*w));
        own.map(|(_, n)| n).sum::<f64>()
    };
    let mut best: Vec<(usize, f64)> = found.iter().map(score).enumerate().collect();
    if docs.len() == 1 {
        // The first one, which says what the document is, always goes.
        best[0].1 = f64::INFINITY;
    }
    best.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut taken: Vec<usize> = Vec::new();
    let mut length = 0;
    for (i, _) in best {
        if length + pieces[i].1.len() <= room {
            length += pieces[i].1.len();
            taken.push(i);
        }
    }
    taken.sort_unstable();
    let mut out: Vec<(usize, String)> = Vec::new();
    for i in taken {
        let (doc, text) = &pieces[i];
        match out.last_mut() {
            Some((last, all)) if last == doc => {
                all.push_str("\n[…]\n");
                all.push_str(text);
            }
            _ => out.push((*doc, text.clone())),
        }
    }
    (out, false)
}

/// Those that are read of a folder.
const MANY: usize = 200;
const KINDS: [&str; 17] = [
    "txt", "md", "markdown", "log", "csv", "json", "xml", "html", "pdf", "docx", "odt", "pptx",
    "odp", "xlsx", "xls", "ods", "srt",
];

/// The documents of a folder and of those inside it, and whether there are more.
pub fn inside(folder: &Path) -> (Vec<PathBuf>, bool) {
    let (mut out, mut left) = (Vec::new(), vec![(folder.to_owned(), 0)]);
    while let Some((folder, depth)) = left.pop() {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        let mut entries: Vec<PathBuf> = entries.map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let hidden = path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            // A link could go round in circles, or out of the folder.
            if hidden || path.is_symlink() {
                continue;
            }
            if path.is_dir() {
                if depth < 5 {
                    left.push((path, depth + 1));
                }
                continue;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if KINDS.iter().any(|k| k.eq_ignore_ascii_case(ext)) {
                if out.len() == MANY {
                    return (out, true);
                }
                out.push(path);
            }
        }
    }
    (out, false)
}

/// What a web page says.
fn page(html: &str) -> String {
    let joined = |spans: &[StyledSpan]| spans.iter().map(|s| s.text.as_str()).collect::<String>();
    let (blocks, _) = ferret_plugin_sdk::html::to_blocks(html, 20_000);
    let lines = blocks.iter().map(|b| match b {
        PreviewBlock::Heading { text, .. } | PreviewBlock::Quote { text } => text.clone(),
        PreviewBlock::Paragraph { spans } => joined(spans),
        PreviewBlock::Item { spans, .. } => format!("- {}", joined(spans)),
        PreviewBlock::Code { lines, .. } => lines
            .iter()
            .map(|l| joined(l))
            .collect::<Vec<_>>()
            .join("\n"),
        PreviewBlock::Table { headers, rows, .. } => std::iter::once(headers)
            .chain(rows)
            .map(|r| r.join(" | "))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The words of a text as they are compared: without accents, and by their beginning, so
/// that `pagos` finds `pago`.
fn words(text: &str) -> BTreeSet<String> {
    let plain = |c: char| match c {
        'á' | 'à' | 'ä' | 'â' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        other => other,
    };
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2 || w.chars().any(char::is_numeric))
        .map(|w| w.chars().map(plain).take(5).collect())
        .collect()
}

/// Without the spaces and the empty lines that only take room.
fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut empty = 0;
    for line in text.lines() {
        let before = out.len();
        for word in line.split_whitespace() {
            if out.len() > before {
                out.push(' ');
            }
            out.push_str(word);
        }
        empty = if out.len() == before { empty + 1 } else { 0 };
        if empty < 2 {
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

/// The beginning of a text, up to `most` bytes.
pub fn shorten(text: &str, most: usize) -> String {
    text[..floor(text, most)].to_owned()
}

/// The end of the last letter before `at`.
fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_ones_are_read_by_parts() {
        let mut text = "Contrato de alquiler.\n".to_owned();
        for i in 0..300 {
            text += &format!("Cláusula {i}: relleno de otras cosas ñandú.\n");
            if i == 200 {
                text += "La fianza es de 900 euros.\n";
            }
        }
        let doc = Document { text, cut: false };
        let pieces = doc.pieces(1000);
        assert!(pieces.iter().all(|p| p.len() <= 1000));
        assert_eq!(pieces.concat(), doc.text);
        let (some, whole) = doc.about("¿Cuánto es la fianza?", 2000);
        assert!(!whole && some.len() < 2100);
        assert!(
            some.starts_with("Contrato") && some.contains("900 euros"),
            "{some}"
        );
        assert!(doc.about("x", 1 << 20).1);
        // Without a single line to cut at.
        let one = Document {
            text: "ñ".repeat(1000),
            cut: false,
        };
        assert!(one.pieces(333).iter().all(|p| p.len() <= 333));
    }
}
