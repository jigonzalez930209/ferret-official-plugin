#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! A table of any size, for the plugins that show data: its cells one after another in a
//! single text, the order in which they are asked for, and the same as other kinds of file.

mod profile;

use std::cmp::Ordering;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ferret_plugin_sdk::{
    GridColumn, GridData, GridFilter, GridQuery, GridSort, PreviewBlock, Response, free_name,
    save_new, tr,
};
use rust_xlsxwriter::{Format, Workbook, XlsxError};
use serde_json::{Map, Value};

/// Cells kept in the memory. More would not fit in many computers.
pub const MOST_CELLS: usize = 40_000_000;
/// Letters of a cell that are shown.
const SHOWN: usize = 500;
/// Rows that are looked at to tell a column of numbers.
const LOOKED: usize = 1000;
/// This bit says that there is nothing in the cell, which is not the same as an empty text.
const NOTHING: u64 = 1 << 63;

pub use profile::{Facts, shows_columns, view_control};

/// What was read of the last file, while it does not change.
pub struct Kept<T>(Option<(PathBuf, u64, SystemTime, T)>);

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Kept<T> {
    pub fn of(
        &mut self,
        path: &Path,
        read: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<&mut T, String> {
        let about = std::fs::metadata(path)
            .and_then(|m| Ok((m.len(), m.modified()?)))
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let same = |k: &(PathBuf, u64, SystemTime, T)| k.0 == path && (k.1, k.2) == about;
        if !self.0.as_ref().is_some_and(same) {
            // The one before is let go first: both could be too much.
            self.0 = None;
            self.0 = Some((path.to_owned(), about.0, about.1, read(path)?));
        }
        let kept = self.0.as_mut().map(|k| &mut k.3);
        kept.ok_or_else(|| "It was not read".to_owned())
    }
}

/// Saves it next to the file, with another extension and a name that is free.
pub fn beside(path: &Path, extension: &str, bytes: &[u8], lang: &str) -> Result<Response, String> {
    let to = free_name(&path.with_extension(extension));
    save_new(&to, bytes)?;
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
        ..Default::default()
    })
}

#[derive(Default)]
pub struct Table {
    pub headers: Vec<String>,
    /// All the cells, row after row.
    text: String,
    /// Where each one ends.
    ends: Vec<u64>,
    /// `1,5` is a number, as in the files of half the world.
    pub comma: bool,
    /// The last order asked for, since it is asked for again for each part of the table.
    order: Option<Order>,
}

struct Order {
    sort: Option<GridSort>,
    filter: Option<GridFilter>,
    rows: Vec<u32>,
}

/// A number, unless it is a code: `007` and the 20 digits of an account are not.
pub fn number(text: &str, comma: bool) -> Option<f64> {
    let text = text.trim();
    let digits = text.trim_start_matches(['-', '+']);
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == ',')
        || digits.bytes().filter(u8::is_ascii_digit).count() > 15
    {
        return None;
    }
    let second = digits.as_bytes().get(1);
    if digits.starts_with('0') && second.is_some_and(u8::is_ascii_digit) {
        return None;
    }
    if comma && text.matches(',').count() == 1 && !text.contains('.') {
        return text.replace(',', ".").parse().ok();
    }
    text.parse().ok().filter(|n: &f64| n.is_finite())
}

impl Table {
    pub fn new(headers: Vec<String>) -> Self {
        Self {
            headers,
            ..Default::default()
        }
    }

    pub fn rows(&self) -> usize {
        self.ends.len() / self.headers.len().max(1)
    }

    pub fn is_full(&self) -> bool {
        self.ends.len() + self.headers.len() > MOST_CELLS
    }

    /// Adds a row. What is missing is nothing, and what is left over is left out.
    pub fn push<S: AsRef<str>>(&mut self, cells: impl IntoIterator<Item = Option<S>>) {
        let mut cells = cells.into_iter();
        for _ in 0..self.headers.len() {
            let empty = match cells.next().flatten() {
                Some(cell) => {
                    self.text.push_str(cell.as_ref());
                    0
                }
                None => NOTHING,
            };
            self.ends.push(self.text.len() as u64 | empty);
        }
        self.order = None;
    }

    pub fn cell(&self, row: usize, column: usize) -> Option<&str> {
        let i = row * self.headers.len() + column;
        let end = *self.ends.get(i).filter(|_| column < self.headers.len())?;
        if end & NOTHING != 0 {
            return None;
        }
        let start = i.checked_sub(1).map_or(0, |b| self.ends[b] & !NOTHING);
        self.text.get(start as usize..end as usize)
    }

    /// Whether the first cells of a column are numbers.
    pub fn is_number(&self, column: usize) -> bool {
        let cells = (0..self.rows().min(LOOKED)).filter_map(|r| self.cell(r, column));
        let mut some = false;
        for cell in cells.filter(|c| !c.trim().is_empty()) {
            if number(cell, self.comma).is_none() {
                return false;
            }
            some = true;
        }
        some
    }

    /// The block that shows it, which asks for its rows with `id`.
    pub fn grid(&self, id: &str) -> PreviewBlock {
        let column = |(i, title): (usize, &String)| GridColumn {
            title: title.clone(),
            number: self.is_number(i),
        };
        PreviewBlock::Datagrid {
            id: id.to_owned(),
            columns: self.headers.iter().enumerate().map(column).collect(),
            rows: self.rows() as u64,
            sort: true,
            filter: true,
        }
    }

    fn arrange(&self, sort: Option<GridSort>, filter: Option<&GridFilter>) -> Vec<u32> {
        let mut rows: Vec<u32> = (0..self.rows() as u32).collect();
        if let Some(filter) = filter {
            let wanted = filter.text.trim().to_lowercase();
            let columns = match filter.column {
                Some(c) => c..c + 1,
                None => 0..self.headers.len(),
            };
            rows.retain(|r| {
                let mut cells = columns.clone().filter_map(|c| self.cell(*r as usize, c));
                cells.any(|c| c.to_lowercase().contains(&wanted))
            });
        }
        if let Some(sort) = sort {
            // Numbers, then texts; and nothing at the end, whichever way it is.
            let mut keys: Vec<(Option<(f64, String)>, u32)> = rows
                .iter()
                .map(|r| {
                    let cell = self.cell(*r as usize, sort.column);
                    let cell = cell.filter(|c| !c.is_empty());
                    let key = cell.map(|c| match number(c, self.comma) {
                        Some(n) => (n, String::new()),
                        None => (f64::INFINITY, c.to_lowercase()),
                    });
                    (key, *r)
                })
                .collect();
            keys.sort_by(|(a, _), (b, _)| match (a, b) {
                (Some(a), Some(b)) => {
                    let way = a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1));
                    if sort.descending { way.reverse() } else { way }
                }
                (None, None) => Ordering::Equal,
                (None, _) => Ordering::Greater,
                (_, None) => Ordering::Less,
            });
            rows = keys.into_iter().map(|k| k.1).collect();
        }
        rows
    }

    /// The part of the table that is seen, in the order that was asked for.
    pub fn query(&mut self, query: &GridQuery) -> GridData {
        let filter = query.filter.clone().filter(|f| !f.text.trim().is_empty());
        let sort = query.sort.filter(|s| s.column < self.headers.len());
        if sort.is_none() && filter.is_none() {
            let rows = self.rows() as u64;
            return GridData {
                rows: self.part((query.first..rows).map(|r| r as usize), query.count),
                total: rows,
            };
        }
        let known = self
            .order
            .take()
            .filter(|o| o.sort == sort && o.filter == filter);
        let order = known.unwrap_or_else(|| Order {
            rows: self.arrange(sort, filter.as_ref()),
            sort,
            filter,
        });
        let first = usize::try_from(query.first).unwrap_or(usize::MAX);
        let seen = order.rows.iter().skip(first).map(|r| *r as usize);
        let out = GridData {
            rows: self.part(seen, query.count),
            total: order.rows.len() as u64,
        };
        self.order = Some(order);
        out
    }

    fn part(&self, rows: impl Iterator<Item = usize>, count: u32) -> Vec<Vec<Option<String>>> {
        let short = |c: &str| match c.char_indices().nth(SHOWN) {
            Some((end, _)) => format!("{}…", &c[..end]),
            None => c.to_owned(),
        };
        rows.take(count as usize)
            .map(|r| {
                (0..self.headers.len())
                    .map(|c| self.cell(r, c).map(short))
                    .collect()
            })
            .collect()
    }

    /// The table as another kind of file: `csv`, `json` or `xlsx`.
    pub fn save(&self, kind: &str, path: &Path) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        match kind {
            "csv" => self.to_csv(&mut out)?,
            "json" => self.to_json(&mut out)?,
            "xlsx" => {
                let name = path.file_stem().unwrap_or_default().to_string_lossy();
                let folder = path.parent().unwrap_or(Path::new("."));
                return to_xlsx(&[(name.into_owned(), self)], folder);
            }
            other => return Err(format!("Unknown action: {other}")),
        }
        Ok(out)
    }

    pub fn to_csv(&self, out: impl Write) -> Result<(), String> {
        let mut out = csv::Writer::from_writer(out);
        let mut write = || {
            out.write_record(&self.headers)?;
            for r in 0..self.rows() {
                let cells = (0..self.headers.len()).map(|c| self.cell(r, c).unwrap_or(""));
                out.write_record(cells)?;
            }
            out.flush().map_err(csv::Error::from)
        };
        write().map_err(|e| e.to_string())
    }

    /// A list with an object for each row.
    pub fn to_json(&self, mut out: impl Write) -> Result<(), String> {
        let numbers: Vec<bool> = (0..self.headers.len()).map(|c| self.is_number(c)).collect();
        let mut write = || {
            out.write_all(b"[")?;
            for r in 0..self.rows() {
                let value = |c: usize| match self.cell(r, c) {
                    None => Value::Null,
                    Some(t) => numbers[c]
                        .then(|| number(t, self.comma))
                        .flatten()
                        .map_or_else(|| Value::from(t), whole),
                };
                let row: Map<String, Value> = self
                    .headers
                    .iter()
                    .enumerate()
                    .map(|(c, h)| (h.clone(), value(c)))
                    .collect();
                out.write_all(if r == 0 { b"\n" } else { b",\n" })?;
                serde_json::to_writer(&mut out, &row)?;
            }
            out.write_all(b"\n]\n")?;
            out.flush()
        };
        write().map_err(|e: std::io::Error| e.to_string())
    }
}

/// `3`, and not `3.0`.
fn whole(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }
}

/// Rows of a sheet of Excel, with that of the names.
const SHEET_ROWS: usize = 1_048_576;
const SHEET_COLUMNS: usize = 16_384;
/// Letters of a cell of Excel.
const SHEET_TEXT: usize = 32_767;

/// A workbook with a sheet for each table, as bytes. What does not fit in the memory goes for a
/// moment to `folder`: the temporary one is small in many computers.
pub fn to_xlsx(tables: &[(String, &Table)], folder: &Path) -> Result<Vec<u8>, String> {
    let bold = Format::new().set_bold();
    let mut book = Workbook::new();
    book.set_tempdir(folder).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = Vec::new();
    for (name, table) in tables {
        if table.rows() >= SHEET_ROWS || table.headers.len() > SHEET_COLUMNS {
            return Err(format!(
                "“{name}” does not fit in a sheet of Excel, which has {SHEET_ROWS} rows"
            ));
        }
        let mut write = || -> Result<(), XlsxError> {
            let sheet = book.add_worksheet_with_constant_memory()?;
            sheet.set_name(sheet_name(name, &names))?;
            sheet.set_freeze_panes(1, 0)?;
            for (c, title) in table.headers.iter().enumerate() {
                sheet.write_string_with_format(0, c as u16, cut(title), &bold)?;
            }
            let numbers: Vec<bool> = (0..table.headers.len())
                .map(|c| table.is_number(c))
                .collect();
            for r in 0..table.rows() {
                for (c, is_number) in numbers.iter().enumerate() {
                    let Some(text) = table.cell(r, c).filter(|t| !t.is_empty()) else {
                        continue;
                    };
                    let (row, column) = (r as u32 + 1, c as u16);
                    match number(text, table.comma).filter(|_| *is_number) {
                        Some(n) => sheet.write_number(row, column, n)?,
                        None => sheet.write_string(row, column, cut(text))?,
                    };
                }
            }
            names.push(sheet.name());
            Ok(())
        };
        write().map_err(|e| e.to_string())?;
    }
    book.save_to_buffer().map_err(|e| e.to_string())
}

fn cut(text: &str) -> String {
    text.chars().take(SHEET_TEXT).collect()
}

/// Excel takes 31 letters, without some signs, and no name twice.
fn sheet_name(name: &str, taken: &[String]) -> String {
    let clean: String = name
        .chars()
        .map(|c| if r"[]:*?/\".contains(c) { ' ' } else { c })
        .collect();
    let clean = clean.trim().trim_matches('\'');
    let clean = if clean.is_empty() { "Sheet" } else { clean };
    let same = |a: &str| taken.iter().any(|t| t.to_lowercase() == a.to_lowercase());
    let short: String = clean.chars().take(31).collect();
    if !same(&short) {
        return short;
    }
    let start: String = clean.chars().take(26).collect();
    (2..)
        .map(|n| format!("{start} {n}"))
        .find(|n| !same(n))
        .unwrap_or(short)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        let mut t = Table::new(vec!["name".into(), "units".into()]);
        for (name, units) in [
            ("Kiwi", Some("10")),
            ("lima", Some("9")),
            ("Pera", None),
            ("ágata", Some("-1.5")),
        ] {
            t.push([Some(name), units]);
        }
        t
    }

    fn ask(t: &mut Table, sort: Option<(usize, bool)>, text: &str) -> (Vec<String>, u64) {
        let data = t.query(&GridQuery {
            first: 0,
            count: 10,
            sort: sort.map(|(column, descending)| GridSort { column, descending }),
            filter: Some(GridFilter {
                text: text.into(),
                column: None,
            }),
            ..Default::default()
        });
        let names = data.rows.iter().map(|r| r[0].clone().unwrap()).collect();
        (names, data.total)
    }

    #[test]
    fn it_is_sorted_and_filtered() {
        let mut t = table();
        assert_eq!((t.is_number(0), t.is_number(1)), (false, true));
        // As numbers, and what has none always at the end.
        let up = ask(&mut t, Some((1, false)), "").0;
        assert_eq!(up, ["ágata", "lima", "Kiwi", "Pera"]);
        let down = ask(&mut t, Some((1, true)), "").0;
        assert_eq!(down, ["Kiwi", "lima", "ágata", "Pera"]);
        assert_eq!(
            ask(&mut t, None, "I"),
            (vec!["Kiwi".into(), "lima".into()], 2)
        );
        assert_eq!(ask(&mut t, Some((9, true)), "ÁG").1, 1);
        t.push([Some("Kaki")]);
        assert_eq!(ask(&mut t, None, "k").1, 2);
        assert_eq!(
            (t.cell(4, 0), t.cell(4, 1), t.cell(9, 0)),
            (Some("Kaki"), None, None)
        );
    }

    #[test]
    fn codes_are_not_numbers() {
        for text in [
            "007",
            "12345678901234567890",
            "1,234.5",
            "x",
            "",
            "nan",
            "1,5",
            "-",
        ] {
            assert_eq!(number(text, false), None, "{text}");
        }
        assert_eq!(number("1,5", true), Some(1.5));
        assert_eq!(number("0.25", false), Some(0.25));
        assert_eq!(number("-3e2", false), Some(-300.0));
    }

    #[test]
    fn it_is_written_as_others() {
        let t = table();
        let mut out = Vec::new();
        t.to_csv(&mut out).unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with("Pera,\nágata,-1.5\n")
        );
        let mut out = Vec::new();
        t.to_json(&mut out).unwrap();
        let json: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(json[0]["units"], 10);
        assert_eq!(json[2]["units"], Value::Null);
        let long = "a[b]".repeat(20);
        let tables = [(long.clone(), &t), (long, &t), (String::new(), &t)];
        assert!(
            to_xlsx(&tables, &std::env::temp_dir())
                .unwrap()
                .starts_with(b"PK")
        );
    }
}
