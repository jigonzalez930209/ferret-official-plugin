//! All of the table, for a Ferret that asks for its rows as they are seen.
use std::borrow::Cow;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, tr};
use ferret_plugin_table::{Facts, Table};
use serde_json::{Map, Value};

use crate::{read_text, sniff_delimiter};

/// Different names of fields in the lines of a file.
const MOST_KEYS: usize = 1000;

pub struct Data {
    pub table: Table,
    /// It did not fit.
    cut: bool,
    /// Rows with more or fewer cells than there are names.
    uneven: usize,
}

/// Most are UTF-8, and the old ones Latin-1.
fn text(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.into(),
        Err(_) => bytes
            .iter()
            .map(|b| char::from(*b))
            .collect::<String>()
            .into(),
    }
}

pub fn read(path: &Path) -> Result<Data, String> {
    let cannot = |e: std::io::Error| format!("Cannot read {}: {e}", path.display());
    // Its beginning says the letters and the separator it has.
    let (start, _) = read_text(path)?;
    let mut file = File::open(path).map_err(cannot)?;
    let mut mark = [0; 3];
    let seen = file.read(&mut mark).map_err(cannot)?;
    let wide = matches!(&mark[..seen], [0xff, 0xfe, ..] | [0xfe, 0xff, ..]);
    let open = || -> std::io::Result<Box<dyn BufRead>> {
        let mut file = File::open(path)?;
        if wide {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            let little = bytes.starts_with(&[0xff, 0xfe]);
            let units = bytes[2..].as_chunks::<2>().0.iter().map(|b| {
                if little {
                    u16::from_le_bytes(*b)
                } else {
                    u16::from_be_bytes(*b)
                }
            });
            let text = String::from_utf16_lossy(&units.collect::<Vec<_>>());
            return Ok(Box::new(Cursor::new(text.into_bytes())));
        }
        if mark == *b"\xef\xbb\xbf" {
            file.read_exact(&mut mark.clone())?;
        }
        Ok(Box::new(BufReader::with_capacity(1 << 20, file)))
    };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "jsonl" => lines(open).map_err(cannot),
        "tsv" => delimited(open().map_err(cannot)?, b'\t'),
        _ => delimited(open().map_err(cannot)?, sniff_delimiter(&start)),
    }
}

fn delimited(from: impl Read, delimiter: u8) -> Result<Data, String> {
    let mut from = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .has_headers(false)
        .from_reader(from);
    let mut row = csv::ByteRecord::new();
    let mut next = |row: &mut csv::ByteRecord| {
        from.read_byte_record(row)
            .map_err(|e| format!("CSV row: {e}"))
    };
    next(&mut row)?;
    let mut table = Table::new(row.iter().map(|c| text(c).into_owned()).collect());
    // Those that separate with a comma have the decimals with a point.
    table.comma = delimiter != b',';
    let (mut cut, mut uneven) = (false, 0);
    while next(&mut row)? {
        if table.is_full() {
            cut = true;
            break;
        }
        uneven += usize::from(row.len() != table.headers.len());
        table.push(row.iter().map(|c| Some(text(c))));
    }
    Ok(Data { table, cut, uneven })
}

/// The names of the fields are those of all the lines, so it is read twice.
fn lines(open: impl Fn() -> std::io::Result<Box<dyn BufRead>>) -> std::io::Result<Data> {
    let object = |line: &[u8]| -> Map<String, Value> {
        let alone = |v: Value| std::iter::once(("value".to_owned(), v)).collect();
        match serde_json::from_slice(line) {
            Ok(Value::Object(o)) => o,
            Ok(other) => alone(other),
            Err(_) => alone(Value::from(text(line))),
        }
    };
    let each = |work: &mut dyn FnMut(Map<String, Value>) -> bool| -> std::io::Result<()> {
        let mut from = open()?;
        let mut line = Vec::new();
        while from.read_until(b'\n', &mut line)? > 0 {
            let clean = line.trim_ascii();
            if !clean.is_empty() && !work(object(clean)) {
                break;
            }
            line.clear();
        }
        Ok(())
    };
    let mut names: Vec<String> = Vec::new();
    each(&mut |o| {
        for key in o.keys() {
            if names.len() < MOST_KEYS && !names.contains(key) {
                names.push(key.clone());
            }
        }
        true
    })?;
    let mut table = Table::new(names.clone());
    let mut cut = false;
    each(&mut |o| {
        cut = table.is_full();
        if !cut {
            table.push(names.iter().map(|n| match o.get(n)? {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                other => Some(other.to_string()),
            }));
        }
        !cut
    })?;
    Ok(Data {
        table,
        cut,
        uneven: 0,
    })
}

pub fn show(data: &Data, columns: bool, lang: &str) -> Result<Response, String> {
    let table = &data.table;
    if table.headers.is_empty() {
        let empty = tr(
            lang,
            "This file has no rows.",
            "Este archivo no tiene filas.",
        );
        return Ok(Response {
            blocks: vec![PreviewBlock::note(empty)],
            ..Default::default()
        });
    }
    let mut blocks = Vec::new();
    if data.cut {
        blocks.push(PreviewBlock::note(format!(
            "{} {}",
            tr(
                lang,
                "The file is too large. Its first rows are shown:",
                "El archivo es demasiado grande. Se muestran sus primeras filas:",
            ),
            table.rows()
        )));
    }
    if data.uneven > 0 {
        blocks.push(PreviewBlock::note(format!(
            "{} {}",
            tr(
                lang,
                "Rows with more or fewer cells than columns:",
                "Filas con más o menos celdas que columnas:",
            ),
            data.uneven
        )));
    }
    blocks.push(if columns {
        Facts::block(&table.facts(), lang)
    } else {
        table.grid("table")
    });
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_plugin_sdk::{GridQuery, GridSort};

    fn data(name: &str, bytes: &[u8]) -> Data {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        read(&path).unwrap()
    }

    #[test]
    fn all_the_rows_are_there_and_in_order() {
        let body: String = (0..5000)
            .map(|i| format!("n{i};{},5\n", 5000 - i))
            .collect();
        let mut d = data("a.csv", format!("name;units\n{body}").as_bytes());
        assert_eq!((d.table.rows(), d.cut, d.uneven), (5000, false, 0));
        let query = GridQuery {
            first: 4999,
            count: 5,
            sort: Some(GridSort {
                column: 1,
                descending: true,
            }),
            ..Default::default()
        };
        let last = d.table.query(&query);
        assert_eq!(last.rows, [[Some("n4999".to_owned()), Some("1,5".into())]]);
        let shown = show(&d, false, "es").unwrap().blocks;
        assert!(
            matches!(&shown[0], PreviewBlock::Datagrid { rows: 5000, columns, .. } if columns[1].number)
        );
    }

    #[test]
    fn other_letters_and_uneven_rows() {
        let d = data("a.csv", b"a\xf1o,b\n1\n2,3,4\n");
        assert_eq!((d.table.headers[0].as_str(), d.uneven), ("año", 2));
        assert_eq!((d.table.cell(0, 1), d.table.cell(1, 1)), (None, Some("3")));
        let wide: Vec<u8> = "\u{feff}é\tb\n1\t2\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(data("a.tsv", &wide).table.headers, ["é", "b"]);
        assert_eq!(
            data("a.csv", b"\xef\xbb\xbfa,b\n1,2\n").table.headers,
            ["a", "b"]
        );
        assert!(show(&data("a.csv", b""), true, "es").is_ok());
    }

    #[test]
    fn lines_with_other_fields() {
        let d = data(
            "a.jsonl",
            b"{\"a\":\"x\"}\n\n{\"b\":[2],\"a\":null}\nbroken{\n",
        );
        assert_eq!(d.table.headers, ["a", "b", "value"]);
        assert_eq!(
            (d.table.cell(1, 0), d.table.cell(1, 1)),
            (None, Some("[2]"))
        );
        assert_eq!(d.table.cell(2, 2), Some("broken{"));
    }
}
