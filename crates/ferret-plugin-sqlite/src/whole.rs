//! All the rows of the table chosen, which the database itself sorts and searches.
use std::collections::BTreeMap;
use std::path::Path;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, GridColumn, GridData, GridQuery, OptionValue, Params,
    PreviewBlock, Response, tr,
};
use ferret_plugin_table::{Table, beside, to_xlsx};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, params_from_iter};

use crate::{Object, read};

/// Letters of a cell that are shown.
const SHOWN: usize = 500;
const MOST_COLUMNS: usize = 2000;

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn cell(value: ValueRef) -> Option<String> {
    Some(match value {
        ValueRef::Null => return None,
        ValueRef::Integer(v) => v.to_string(),
        ValueRef::Real(v) => v.to_string(),
        ValueRef::Text(v) => String::from_utf8_lossy(v).into_owned(),
        ValueRef::Blob(v) => format!("<{} bytes>", v.len()),
    })
}

/// The names of the columns, and whether each one was declared as a number.
fn columns(conn: &Connection, table: &str) -> Result<Vec<GridColumn>, String> {
    let read = || -> rusqlite::Result<Vec<GridColumn>> {
        let query = conn.prepare(&format!("SELECT * FROM {}", quoted(table)))?;
        let columns = query.columns();
        let number = |kind: Option<&str>| {
            let kind = kind.unwrap_or("").to_uppercase();
            let kinds = ["INT", "REAL", "FLOA", "DOUB", "NUM", "DEC"];
            kinds.iter().any(|k| kind.contains(k))
        };
        Ok(columns
            .take(MOST_COLUMNS)
            .map(|c| GridColumn {
                title: c.name().to_owned(),
                number: number(c.decl_type()),
            })
            .collect())
    };
    read().map_err(|e| format!("SQLite: {e}"))
}

fn id(place: usize) -> String {
    format!("t{place}")
}

fn at<'a>(objects: &'a [Object], id: &str) -> Option<(usize, &'a Object)> {
    let place: usize = id.strip_prefix('t')?.parse().ok()?;
    Some((place, objects.get(place)?))
}

pub fn show(path: &Path, params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let (conn, objects) = read(path)?;
    let chosen = params.options.get("table").and_then(|v| v.as_str());
    let Some((place, (name, sql, _))) = chosen
        .and_then(|c| at(&objects, c))
        .or_else(|| at(&objects, "t0"))
    else {
        let empty = tr(
            lang,
            "This database has no tables.",
            "Esta base de datos no tiene tablas.",
        );
        return Ok(Response {
            blocks: vec![PreviewBlock::note(empty)],
            ..Default::default()
        });
    };
    let mut blocks = Vec::new();
    let count = format!("SELECT count(*) FROM {}", quoted(name));
    let rows = conn.query_row(&count, [], |r| r.get::<_, i64>(0));
    match (rows, columns(&conn, name)) {
        (Ok(rows), Ok(columns)) => blocks.push(PreviewBlock::Datagrid {
            id: id(place),
            columns,
            rows: rows.unsigned_abs(),
            sort: true,
            filter: true,
        }),
        // A view of something that is not there any more.
        (Err(e), _) => blocks.push(PreviewBlock::note(format!("SQLite: {e}"))),
        (_, Err(e)) => blocks.push(PreviewBlock::note(e)),
    }
    if !sql.is_empty() {
        let title = tr(lang, "How it was made", "Cómo se creó");
        blocks.push(PreviewBlock::heading(2, title));
        blocks.push(PreviewBlock::code(Some("sql"), sql.lines()));
    }
    let label = |(name, _, view): &Object| match view {
        true => format!("{name} ({})", tr(lang, "view", "vista")),
        false => name.clone(),
    };
    let options = objects.iter().enumerate().map(|(i, o)| ControlOption {
        id: id(i),
        label: label(o),
        labels: BTreeMap::new(),
    });
    let control = Control {
        id: "table".into(),
        kind: ControlKind::Choice,
        label: tr(lang, "Table", "Tabla").into(),
        labels: BTreeMap::new(),
        options: options.collect(),
        value: Some(OptionValue::Text(id(place))),
    };
    Ok(Response {
        blocks,
        controls: if objects.len() > 1 {
            vec![control]
        } else {
            Vec::new()
        },
        ..Default::default()
    })
}

pub fn query(path: &Path, query: &GridQuery) -> Result<Response, String> {
    let (conn, objects) = read(path)?;
    let (_, (name, ..)) = at(&objects, &query.grid).ok_or("This table is not there any more")?;
    let columns = columns(&conn, name)?;
    let mut from = format!("FROM {}", quoted(name));
    let mut wanted = Vec::new();
    if let Some(filter) = query.filter.as_ref().filter(|f| !f.text.trim().is_empty()) {
        let looked: Vec<String> = columns
            .iter()
            .enumerate()
            .filter(|(i, _)| filter.column.is_none_or(|c| c == *i))
            .map(|(_, c)| format!("{} LIKE ?1 ESCAPE '\\'", quoted(&c.title)))
            .collect();
        if !looked.is_empty() {
            from.push_str(&format!(" WHERE {}", looked.join(" OR ")));
            let mut text = String::from("%");
            for c in filter.text.trim().chars() {
                if matches!(c, '%' | '_' | '\\') {
                    text.push('\\');
                }
                text.push(c);
            }
            wanted.push(text + "%");
        }
    }
    let read = || -> rusqlite::Result<GridData> {
        let count = format!("SELECT count(*) {from}");
        let total = conn.query_row(&count, params_from_iter(&wanted), |r| r.get::<_, i64>(0))?;
        let sort = query
            .sort
            .and_then(|s| Some((columns.get(s.column)?, s.descending)))
            .map(|(c, down)| {
                let name = quoted(&c.title);
                // What has nothing goes at the end, whichever way it is.
                let way = if down { "DESC" } else { "ASC" };
                format!(" ORDER BY {name} IS NULL, {name} {way}")
            });
        let first = i64::try_from(query.first).unwrap_or(i64::MAX);
        let part = format!(
            "SELECT * {from}{} LIMIT {} OFFSET {first}",
            sort.unwrap_or_default(),
            query.count
        );
        let mut rows = conn.prepare(&part)?;
        let mut rows = rows.query(params_from_iter(&wanted))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let mut cells = Vec::with_capacity(columns.len());
            for i in 0..columns.len() {
                let text = cell(row.get_ref(i)?);
                cells.push(text.map(|t| match t.char_indices().nth(SHOWN) {
                    Some((end, _)) => format!("{}…", &t[..end]),
                    None => t,
                }));
            }
            out.push(cells);
        }
        Ok(GridData {
            rows: out,
            total: total.unsigned_abs(),
        })
    };
    let data = read().map_err(|e| format!("SQLite: {e}"))?;
    Ok(Response {
        data: Some(data),
        ..Default::default()
    })
}

fn whole(conn: &Connection, name: &str) -> Result<Table, String> {
    let titles = columns(conn, name)?.into_iter().map(|c| c.title);
    let mut table = Table::new(titles.collect());
    let mut read = || -> rusqlite::Result<bool> {
        let mut rows = conn.prepare(&format!("SELECT * FROM {}", quoted(name)))?;
        let mut rows = rows.query([])?;
        while let Some(row) = rows.next()? {
            if table.is_full() {
                return Ok(false);
            }
            let mut cells = Vec::with_capacity(table.headers.len());
            for i in 0..table.headers.len() {
                cells.push(cell(row.get_ref(i)?));
            }
            table.push(cells);
        }
        Ok(true)
    };
    if !read().map_err(|e| format!("SQLite: {e}"))? {
        return Err(format!("“{name}” is too large to be saved"));
    }
    Ok(table)
}

/// All of its tables in a workbook, or in a folder with a CSV for each one.
pub fn save(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let [path] = params.paths.as_slice() else {
        return Err(tr(lang, "Choose one database", "Elige una base de datos").into());
    };
    let (conn, objects) = read(path)?;
    let mut tables = Vec::new();
    for (name, _, view) in &objects {
        if !view {
            params.ferret.progress(None, name);
            tables.push((name.clone(), whole(&conn, name)?));
        }
    }
    if tables.is_empty() {
        let empty = tr(
            lang,
            "This database has no tables",
            "Esta base de datos no tiene tablas",
        );
        return Err(empty.into());
    }
    if params.action == "xlsx" {
        let all: Vec<_> = tables.iter().map(|(n, t)| (n.clone(), t)).collect();
        let folder = path.parent().unwrap_or(Path::new("."));
        return beside(path, "xlsx", &to_xlsx(&all, folder)?, lang);
    }
    if params.action != "csv" {
        return Err(format!("Unknown action: {}", params.action));
    }
    if let [(_, table)] = tables.as_slice() {
        return beside(path, "csv", &table.save("csv", path)?, lang);
    }
    let folder = ferret_plugin_sdk::free_name(&path.with_extension(""));
    std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
    for (name, table) in &tables {
        let clean: String = name
            .chars()
            .map(|c| {
                if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .take(100)
            .collect();
        let file = ferret_plugin_sdk::free_name(&folder.join(format!("{clean}.csv")));
        ferret_plugin_sdk::save_new(&file, &table.save("csv", path)?)?;
    }
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved in", "Guardado en"))),
        refresh: true,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferret_plugin_sdk::{GridFilter, GridSort};

    #[test]
    fn a_table_is_chosen_sorted_searched_and_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE empty(a); CREATE TABLE \"fru\"\"it\"(name TEXT, \"un its\" INT);
             INSERT INTO \"fru\"\"it\" VALUES ('kiwi', 9), ('100%', 10), ('lima', NULL);
             CREATE VIEW broken AS SELECT * FROM gone;",
        )
        .unwrap();
        drop(conn);
        let mut params = Params {
            path: Some(path.clone()),
            paths: vec![path.clone()],
            ..Default::default()
        };
        params.ferret.language = "es".into();
        let shown = show(&path, &params).unwrap();
        let names: Vec<_> = shown.controls[0].options.iter().map(|o| &o.label).collect();
        assert_eq!(names, ["empty", "fru\"it", "broken (vista)"]);
        params
            .options
            .insert("table".into(), OptionValue::Text("t1".into()));
        let shown = show(&path, &params).unwrap();
        assert!(
            matches!(&shown.blocks[0], PreviewBlock::Datagrid { rows: 3, columns, .. } if columns[1].number)
        );
        params
            .options
            .insert("table".into(), OptionValue::Text("t2".into()));
        assert!(show(&path, &params).is_ok());

        let mut ask = GridQuery {
            grid: "t1".into(),
            count: 2,
            sort: Some(GridSort {
                column: 1,
                descending: true,
            }),
            ..Default::default()
        };
        let data = query(&path, &ask).unwrap().data.unwrap();
        assert_eq!((data.rows[0][0].as_deref(), data.total), (Some("100%"), 3));
        ask.first = 2;
        let data = query(&path, &ask).unwrap().data.unwrap();
        assert_eq!(data.rows, [[Some("lima".to_owned()), None]]);
        ask.first = 0;
        // Its sign is only a letter.
        ask.filter = Some(GridFilter {
            text: "%".into(),
            column: None,
        });
        assert_eq!(query(&path, &ask).unwrap().data.unwrap().total, 1);

        params.action = "xlsx".into();
        save(&params).unwrap();
        assert!(path.with_extension("xlsx").is_file());
        params.action = "csv".into();
        save(&params).unwrap();
        let text = std::fs::read_to_string(dir.path().join("t/fru_it.csv")).unwrap();
        assert_eq!(text, "name,un its\nkiwi,9\n100%,10\nlima,\n");
    }
}
