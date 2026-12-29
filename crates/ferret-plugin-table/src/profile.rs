//! What each column has: how many cells are filled in, how many are different, from which to
//! which they go and the one that is there the most.
use std::collections::{BTreeMap, HashMap};

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Params, PreviewBlock, tr,
};

use crate::{Table, number};

/// Columns that are looked at.
const MOST_COLUMNS: usize = 200;
/// Different values that are counted in a column. With more, only that there are more.
const MOST_VALUES: usize = 100_000;
/// Letters of a value.
const SHOWN: usize = 40;

/// What is known of a column.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub name: String,
    pub number: bool,
    pub filled: u64,
    pub empty: u64,
    pub different: u64,
    /// There are more than those.
    pub more: bool,
    pub least: String,
    pub most: String,
    pub mean: Option<f64>,
    /// The one that is there the most, and how many times.
    pub common: Option<(String, u64)>,
}

/// To choose between the rows and what is known of each column.
pub fn view_control(params: &Params, lang: &str) -> Control {
    let option = |id: &str, label: &str| ControlOption {
        id: id.into(),
        label: label.into(),
        labels: BTreeMap::new(),
    };
    let on = if shows_columns(params) {
        "columns"
    } else {
        "rows"
    };
    Control {
        id: "view".into(),
        kind: ControlKind::Choice,
        label: tr(lang, "View", "Vista").into(),
        labels: BTreeMap::new(),
        options: vec![
            option("rows", tr(lang, "Rows", "Filas")),
            option(
                "columns",
                tr(lang, "About its columns", "Sobre sus columnas"),
            ),
        ],
        value: Some(OptionValue::Text(on.into())),
    }
}

pub fn shows_columns(params: &Params) -> bool {
    params.options.get("view").and_then(OptionValue::as_str) == Some("columns")
}

impl Facts {
    /// The table with those of all the columns.
    pub fn block(all: &[Self], lang: &str) -> PreviewBlock {
        let headers = [
            ("Column", "Columna"),
            ("Kind", "Tipo"),
            ("With a value", "Con valor"),
            ("Empty", "Vacías"),
            ("Different", "Distintos"),
            ("From", "Desde"),
            ("To", "Hasta"),
            ("Mean", "Media"),
            ("The most common", "El más repetido"),
        ];
        let row = |f: &Self| {
            let common = f
                .common
                .as_ref()
                .map(|(text, n)| format!("{} ({n})", short(text)));
            vec![
                f.name.clone(),
                match (f.filled, f.number) {
                    (0, _) => String::new(),
                    (_, true) => tr(lang, "Number", "Número").into(),
                    (_, false) => tr(lang, "Text", "Texto").into(),
                },
                f.filled.to_string(),
                f.empty.to_string(),
                format!("{}{}", f.different, if f.more { "+" } else { "" }),
                short(&f.least),
                short(&f.most),
                f.mean.map(rounded).unwrap_or_default(),
                common.unwrap_or_default(),
            ]
        };
        PreviewBlock::Table {
            title: None,
            headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
            rows: all.iter().map(row).collect(),
        }
    }
}

fn short(text: &str) -> String {
    let line = text.replace(['\n', '\r'], " ");
    match line.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn rounded(n: f64) -> String {
    let text = format!("{n:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Table {
    /// What each of its first columns has.
    pub fn facts(&self) -> Vec<Facts> {
        let columns = self.headers.len().min(MOST_COLUMNS);
        (0..columns).map(|c| self.facts_of(c)).collect()
    }

    fn facts_of(&self, column: usize) -> Facts {
        let mut facts = Facts {
            name: self.headers[column].clone(),
            number: self.is_number(column),
            ..Default::default()
        };
        let mut times: HashMap<&str, u64> = HashMap::new();
        let mut ends: Option<(&str, &str)> = None;
        let mut numbers: Option<((f64, &str), (f64, &str))> = None;
        let (mut sum, mut summed) = (0.0, 0u64);
        for row in 0..self.rows() {
            let Some(cell) = self.cell(row, column).filter(|c| !c.trim().is_empty()) else {
                facts.empty += 1;
                continue;
            };
            facts.filled += 1;
            if let Some(n) = times.get_mut(cell) {
                *n += 1;
            } else if times.len() < MOST_VALUES {
                times.insert(cell, 1);
            } else {
                facts.more = true;
            }
            if facts.number {
                // One further down may not be one.
                let Some(n) = number(cell, self.comma) else {
                    continue;
                };
                sum += n;
                summed += 1;
                let (low, high) = numbers.get_or_insert(((n, cell), (n, cell)));
                if n < low.0 {
                    *low = (n, cell);
                }
                if n > high.0 {
                    *high = (n, cell);
                }
            } else {
                let (low, high) = ends.get_or_insert((cell, cell));
                *low = (*low).min(cell);
                *high = (*high).max(cell);
            }
        }
        facts.different = times.len() as u64;
        let ends = numbers.map(|(low, high)| (low.1, high.1)).or(ends);
        if let Some((least, most)) = ends {
            (facts.least, facts.most) = (least.trim().into(), most.trim().into());
        }
        facts.mean = (summed > 0).then(|| sum / summed as f64);
        // When all are different, none is the most common. Of those that are there as many
        // times, always the same one.
        let common = times
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)));
        facts.common = common
            .filter(|(_, n)| *n > 1)
            .map(|(text, n)| (text.to_owned(), n));
        facts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_column_has() {
        let mut t = Table::new(vec!["fruit".into(), "units".into(), "none".into()]);
        t.comma = true;
        for (fruit, units) in [
            ("kiwi", "10"),
            ("lima", "9,5"),
            ("kiwi", ""),
            ("pera", "-1"),
        ] {
            t.push([Some(fruit), Some(units), None]);
        }
        let facts = t.facts();
        assert_eq!((facts[0].filled, facts[0].different), (4, 3));
        assert_eq!(facts[0].common, Some(("kiwi".into(), 2)));
        assert_eq!(
            (facts[0].least.as_str(), facts[0].most.as_str()),
            ("kiwi", "pera")
        );
        // By their value, and not by their letters.
        assert!(facts[1].number);
        assert_eq!(
            (facts[1].least.as_str(), facts[1].most.as_str()),
            ("-1", "10")
        );
        assert_eq!((facts[1].filled, facts[1].empty), (3, 1));
        assert!((facts[1].mean.unwrap() - 18.5 / 3.0).abs() < 1e-9);
        assert_eq!(facts[1].common, None);
        assert_eq!((facts[2].filled, facts[2].empty), (0, 4));
        let PreviewBlock::Table { headers, rows, .. } = Facts::block(&facts, "es") else {
            panic!("not a table");
        };
        assert_eq!((headers.len(), rows[1][7].as_str()), (9, "6.1667"));
    }
}
