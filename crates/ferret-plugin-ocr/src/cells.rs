//! The table that there is in a picture, by where each text is.
use ferret_plugin_table::Table;

use crate::find::Told;

/// A row with fewer is a title or a note.
const FEW: usize = 2;

struct Cell<'a> {
    left: f32,
    right: f32,
    text: &'a str,
}

/// The rows of a page, each with a cell for each column. Nothing when there are no columns.
pub fn of(told: &Told) -> Option<Table> {
    let rows = rows(told);
    // The columns are where the texts of the rows with several are.
    let mut spans: Vec<(f32, f32)> = Vec::new();
    for cell in rows.iter().filter(|r| r.len() >= FEW).flatten() {
        let mut span = (cell.left, cell.right);
        spans.retain(|s| {
            let apart = s.1 <= span.0 || s.0 >= span.1;
            if !apart {
                span = (s.0.min(span.0), s.1.max(span.1));
            }
            apart
        });
        spans.push(span);
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let whole = rows.iter().filter(|r| r.len() >= FEW).count();
    if spans.len() < 2 || whole < 2 {
        return None;
    }
    let mut lines = rows.iter().map(|row| {
        let mut line = vec![String::new(); spans.len()];
        for cell in row {
            let shared = |s: &(f32, f32)| s.1.min(cell.right) - s.0.max(cell.left);
            let best = (0..spans.len()).max_by(|a, b| {
                shared(&spans[*a])
                    .total_cmp(&shared(&spans[*b]))
                    // Of two as good, the first one.
                    .then(b.cmp(a))
            });
            let place = &mut line[best.unwrap_or(0)];
            if !place.is_empty() {
                place.push(' ');
            }
            place.push_str(cell.text);
        }
        line
    });
    let mut table = Table::new(lines.next()?);
    let cells: Vec<Vec<String>> = lines.collect();
    // `1,20` are numbers when none is written as `1.20`.
    let like = |mark: char| {
        cells.iter().flatten().any(|c| {
            c.split_once(mark).is_some_and(|(a, b)| {
                let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
                digits(a) && digits(b) && b.len() != 3
            })
        })
    };
    table.comma = like(',') && !like('.');
    for line in &cells {
        table.push(line.iter().map(|c| Some(c).filter(|c| !c.is_empty())));
    }
    Some(table)
}

/// The texts that are at the same height, from left to right.
fn rows(told: &Told) -> Vec<Vec<Cell<'_>>> {
    let mut all: Vec<_> = told.places.iter().collect();
    let middle = |a: &[f32; 4]| a[1] + a[3] / 2.0;
    all.sort_by(|a, b| middle(&a.0).total_cmp(&middle(&b.0)));
    let mut rows: Vec<(f32, Vec<Cell>)> = Vec::new();
    for (area, text) in all {
        let cell = Cell {
            left: area[0],
            right: area[0] + area[2],
            text: text.trim(),
        };
        let at = middle(area);
        match rows.last_mut() {
            Some((row, cells)) if (at - *row).abs() < area[3] * 0.5 => cells.push(cell),
            _ => rows.push((at, vec![cell])),
        }
    }
    for (_, row) in &mut rows {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
    }
    rows.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(cells: &[(f32, f32, f32, &str)]) -> Told {
        Told {
            text: String::new(),
            places: cells
                .iter()
                .map(|(x, y, w, t)| ([*x, *y, *w, 0.04], (*t).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn each_text_goes_to_its_column() {
        let table = of(&told(&[
            (0.3, 0.0, 0.4, "A title over all"),
            (0.1, 0.1, 0.1, "Fruit"),
            (0.5, 0.101, 0.1, "Units"),
            (0.8, 0.1, 0.1, "Price"),
            (0.1, 0.2, 0.2, "Kiwi"),
            (0.55, 0.2, 0.02, "3"),
            (0.82, 0.21, 0.1, "1,20"),
            (0.1, 0.3, 0.05, "Lime"),
            (0.83, 0.3, 0.05, "0,5"),
        ]))
        .unwrap();
        assert_eq!(table.headers, ["", "A title over all", ""]);
        assert_eq!(table.cell(0, 2), Some("Price"));
        assert_eq!(table.cell(1, 1), Some("3"));
        // What is missing leaves its place empty.
        assert_eq!(table.cell(2, 1), None);
        assert_eq!(table.cell(2, 2), Some("0,5"));
        assert!(table.comma);
    }

    #[test]
    fn prose_is_not_a_table() {
        let prose = [(0.1, 0.1, 0.8, "one line"), (0.1, 0.2, 0.7, "another")];
        assert!(of(&told(&prose)).is_none());
    }
}
