//! Where a file of data is wrong.
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::Path;

use ferret_plugin_sdk::read_limited;
use saphyr_parser::Parser;

/// Larger ones would make the preview wait.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Json,
    Toml,
    Yaml,
    Xml,
}

pub struct Mistake {
    /// Both from 1.
    pub line: usize,
    pub column: usize,
    why: String,
}

impl Mistake {
    pub fn say(&self, lang: &str) -> String {
        let (line, column) = if lang == "es" {
            ("Línea", "columna")
        } else {
            ("Line", "column")
        };
        format!(
            "{line} {}, {column} {}: {}",
            self.line, self.column, self.why
        )
    }
}

pub fn kind(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "json" => Kind::Json,
        "toml" => Kind::Toml,
        "yaml" | "yml" => Kind::Yaml,
        "xml" | "plist" | "csproj" => Kind::Xml,
        _ => return None,
    })
}

/// The first mistake of a file, when it is of a kind that can be told.
pub fn first(path: &Path, file: &mut File) -> Option<Mistake> {
    let kind = kind(path)?;
    file.seek(SeekFrom::Start(0)).ok()?;
    let bytes = read_limited(file, MAX_BYTES, "").ok()?;
    // Old XML can have other letters, and that is not a mistake.
    let whole = std::str::from_utf8(&bytes).ok()?;
    text(kind, whole.trim_start_matches('\u{feff}'))
}

pub fn text(kind: Kind, text: &str) -> Option<Mistake> {
    if text.trim().is_empty() {
        return None;
    }
    let (line, column, why) = match kind {
        Kind::Json => {
            let e = serde_json::from_str::<serde::de::IgnoredAny>(text).err()?;
            let why = e.to_string();
            let place = format!(" at line {} column {}", e.line(), e.column());
            (e.line(), e.column(), why.replace(&place, ""))
        }
        Kind::Toml => {
            let e = toml::from_str::<toml::Table>(text).err()?;
            let at = e.span().map_or(0, |s| s.start);
            let before = text.get(..at).unwrap_or(text);
            let start = before.rfind('\n').map_or(0, |i| i + 1);
            let line = before.matches('\n').count() + 1;
            (
                line,
                before[start..].chars().count() + 1,
                e.message().into(),
            )
        }
        Kind::Yaml => {
            let e = Parser::new_from_str(text).find_map(Result::err)?;
            let at = e.marker();
            (at.line(), at.col() + 1, e.info().into())
        }
        Kind::Xml => {
            let options = roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            };
            let e = roxmltree::Document::parse_with_options(text, options).err()?;
            let at = e.pos();
            let why = e.to_string();
            let place = format!(" at {at}");
            (at.row as usize, at.col as usize, why.replace(&place, ""))
        }
    };
    Some(Mistake {
        line: line.max(1),
        column: column.max(1),
        why,
    })
}
