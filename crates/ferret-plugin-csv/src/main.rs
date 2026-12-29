#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod whole;

use std::fs::File;
use std::io::Read;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, run_plugin, tr};
use ferret_plugin_table::{Kept, beside, shows_columns, view_control};
use serde_json::Value;

/// Bytes read: far more than the rows shown need.
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ROWS: usize = 200;
const MAX_COLS: usize = 24;
const MAX_CELL: usize = 80;

fn main() {
    let mut kept = Kept::default();
    let methods = ["preview/render", "data/query", "action/run"];
    run_plugin(&methods, move |method, params| {
        let lang = params.ferret.language.as_str();
        if method == "action/run" {
            let [path] = params.paths.as_slice() else {
                return Err(tr(lang, "Choose one table", "Elige una tabla").into());
            };
            let data = whole::read(path)?;
            return beside(
                path,
                &params.action,
                &data.table.save(&params.action, path)?,
                lang,
            );
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        if method == "data/query" {
            let query = params.query.as_ref().ok_or("Missing params.query")?;
            let data = kept.of(path, whole::read)?.table.query(query);
            return Ok(Response {
                data: Some(data),
                ..Default::default()
            });
        }
        if params.ferret.can("datagrid") {
            let data = kept.of(path, whole::read)?;
            let mut shown = whole::show(data, shows_columns(params), lang)?;
            if params.ferret.can("controls") && !data.table.headers.is_empty() {
                shown.controls = vec![view_control(params, lang)];
            }
            return Ok(shown);
        }
        render(path)
    });
}

#[derive(Default)]
struct Table {
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
    more_rows: bool,
    columns: usize,
}

/// The first rows, for a Ferret that has no large tables.
fn render(path: &Path) -> Result<Response, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (text, cut) = read_text(path)?;
    let mut table = match ext.as_str() {
        "jsonl" => read_jsonl(&text),
        "tsv" => read_delimited(&text, b'\t')?,
        _ => read_delimited(&text, sniff_delimiter(&text))?,
    };
    table.more_rows |= cut;
    if table.columns == 0 {
        return Ok(Response {
            blocks: vec![PreviewBlock::note("This file has no rows.")],
            ..Default::default()
        });
    }
    let shown = table.rows.len();
    let mut notes = Vec::new();
    if table.more_rows {
        notes.push(format!("Only the first {shown} rows are shown."));
    }
    if table.columns > MAX_COLS {
        notes.push(format!(
            "Only the first {MAX_COLS} of {} columns are shown.",
            table.columns
        ));
    }
    let mut blocks = vec![PreviewBlock::Table {
        title: Some(if table.more_rows {
            format!("First {shown} rows")
        } else if shown == 1 {
            "1 row".into()
        } else {
            format!("{shown} rows")
        }),
        headers: table.headers,
        rows: table.rows,
    }];
    if !notes.is_empty() {
        blocks.push(PreviewBlock::note(notes.join(" ")));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// The start of the file as text, whole lines only, and whether anything was left out.
/// Reads UTF-8, UTF-16 with a byte order mark (Excel) and falls back to Latin-1.
fn read_text(path: &Path) -> Result<(String, bool), String> {
    let cannot = |e| format!("Cannot read {}: {e}", path.display());
    let file = File::open(path).map_err(cannot)?;
    let cut = file.metadata().map_err(cannot)?.len() > MAX_BYTES;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .map_err(cannot)?;
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| unit([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let mut text = if bytes.starts_with(&[0xFF, 0xFE]) {
        utf16(u16::from_le_bytes)
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        utf16(u16::from_be_bytes)
    } else {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
        match std::str::from_utf8(body) {
            Ok(s) => s.to_owned(),
            // Only the character split by the cut is bad.
            Err(e) if e.error_len().is_none() => {
                String::from_utf8_lossy(&body[..e.valid_up_to()]).into_owned()
            }
            Err(_) => body.iter().map(|&b| char::from(b)).collect(),
        }
    };
    if cut && let Some(end) = text.rfind('\n') {
        text.truncate(end + 1);
    }
    Ok((text, cut))
}

/// The separator that appears most outside quotes in the first line: spreadsheets in
/// Spanish, French or German export `;`.
fn sniff_delimiter(text: &str) -> u8 {
    const CANDIDATES: [u8; 4] = *b",;\t|";
    let mut counts = [0usize; 4];
    let mut quoted = false;
    for b in text.trim_start().bytes() {
        match b {
            b'"' => quoted = !quoted,
            b'\n' if !quoted => break,
            _ if !quoted => {
                if let Some(i) = CANDIDATES.iter().position(|c| *c == b) {
                    counts[i] += 1;
                }
            }
            _ => {}
        }
    }
    let mut best = 0;
    for i in 1..CANDIDATES.len() {
        if counts[i] > counts[best] {
            best = i;
        }
    }
    CANDIDATES[best]
}

fn clip(cell: &str) -> String {
    let mut chars = cell.chars();
    let mut out: String = chars.by_ref().take(MAX_CELL).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn read_delimited(text: &str, delim: u8) -> Result<Table, String> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers = rdr.headers().map_err(|e| format!("CSV header: {e}"))?;
    let mut table = Table {
        columns: headers.len(),
        headers: headers.iter().take(MAX_COLS).map(clip).collect(),
        ..Default::default()
    };
    for rec in rdr.records() {
        if table.rows.len() >= MAX_ROWS {
            table.more_rows = true;
            break;
        }
        let rec = rec.map_err(|e| format!("CSV row: {e}"))?;
        table.columns = table.columns.max(rec.len());
        table
            .rows
            .push(rec.iter().take(MAX_COLS).map(clip).collect());
    }
    Ok(table)
}

fn json_cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => clip(s),
        other => clip(&other.to_string()),
    }
}

/// One row per line. Columns are the keys of every object shown; lines that are not
/// objects (or not JSON at all) go in a `value` column instead of failing the file.
fn read_jsonl(text: &str) -> Table {
    let mut table = Table::default();
    let mut values = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if values.len() >= MAX_ROWS {
            table.more_rows = true;
            break;
        }
        values.push(match serde_json::from_str(line) {
            Ok(Value::Object(obj)) => obj,
            Ok(other) => std::iter::once(("value".to_owned(), other)).collect(),
            Err(_) => std::iter::once(("value".to_owned(), Value::from(line))).collect(),
        });
    }
    let mut keys: Vec<&String> = Vec::new();
    for key in values.iter().flat_map(|v| v.keys()) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    table.columns = keys.len();
    keys.truncate(MAX_COLS);
    table.headers = keys.iter().map(|k| clip(k)).collect();
    table.rows = values
        .iter()
        .map(|v| {
            keys.iter()
                .map(|k| v.get(*k).map(json_cell).unwrap_or_default())
                .collect()
        })
        .collect();
    table
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn table(name: &str, bytes: &[u8]) -> (Vec<String>, Vec<Vec<String>>, usize) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        let mut blocks = render(&path).unwrap().blocks;
        let n = blocks.len();
        match blocks.remove(0) {
            PreviewBlock::Table { headers, rows, .. } => (headers, rows, n),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn csv_table() {
        let (headers, rows, blocks) = table("t.csv", b"name,qty\napple,3\nkiwi,12\n");
        assert_eq!(headers, ["name", "qty"]);
        assert_eq!(rows, [["apple", "3"], ["kiwi", "12"]]);
        assert_eq!(blocks, 1);
    }

    #[test]
    fn semicolons_and_other_encodings() {
        let (headers, rows, _) = table("t.csv", b"a\xF1o;\"x,y,z\"\n2024;1,5\n");
        assert_eq!(headers, ["año", "x,y,z"]);
        assert_eq!(rows, [["2024", "1,5"]]);
        let utf16: Vec<u8> = "\u{FEFF}é\tb\n1\t2\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(table("t.csv", &utf16).0, ["é", "b"]);
    }

    #[test]
    fn long_files_say_so() {
        let body = format!("n\n{}", "1\n".repeat(300));
        let (_, rows, blocks) = table("t.csv", body.as_bytes());
        assert_eq!((rows.len(), blocks), (MAX_ROWS, 2));
    }

    #[test]
    fn json_lines_with_mixed_rows() {
        let (headers, rows, _) = table(
            "t.jsonl",
            b"{\"a\":\"x\"}\n{\"a\":1,\"b\":[2]}\n[3]\nbroken{\n",
        );
        assert_eq!(headers, ["a", "b", "value"]);
        assert_eq!(rows[0], ["x", "", ""]);
        assert_eq!(rows[1], ["1", "[2]", ""]);
        assert_eq!(rows[3], ["", "", "broken{"]);
    }

    #[test]
    fn empty_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e.csv");
        fs::write(&path, "").unwrap();
        assert!(matches!(
            render(&path).unwrap().blocks[0],
            PreviewBlock::Quote { .. }
        ));
    }
}
