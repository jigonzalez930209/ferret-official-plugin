//! All the rows of the table chosen, which the database itself sorts and searches.
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, GridColumn, GridData, GridQuery, OptionValue, Params,
    PreviewBlock, Response, tr,
};
use ferret_plugin_table::{Facts, Table, beside, shows_columns, to_xlsx, view_control};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, params_from_iter};

use crate::{Object, read};

/// Letters of a cell that are shown.
const SHOWN: usize = 500;
const MOST_COLUMNS: usize = 2000;
/// Columns whose values are counted.
const COUNTED: usize = 100;
/// The rows of a query are asked for with it, and Ferret takes this much.
const MOST_QUERY: usize = 1000;
/// What goes before a query, in the id of its rows.
const ASKED: &str = "sql:";
/// Ferret waits 10 seconds for a preview and 60 for the rows.
const PREVIEW: Duration = Duration::from_secs(7);
const ROWS: Duration = Duration::from_secs(50);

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
fn columns(conn: &Connection, from: &str) -> Result<Vec<GridColumn>, String> {
    let read = || -> rusqlite::Result<Vec<GridColumn>> {
        let query = conn.prepare(&format!("SELECT * FROM {from}"))?;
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

/// What the user wrote, as something to take rows from. Only what reads: the database is
/// open to be read, and this says it in better words.
fn asked(sql: &str, lang: &str) -> Result<String, String> {
    let sql = sql
        .trim()
        .trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    let first = sql.split(|c: char| !c.is_alphabetic()).next().unwrap_or("");
    let reads = ["select", "with", "values"];
    if !reads.iter().any(|w| first.eq_ignore_ascii_case(w)) {
        let why = tr(
            lang,
            "Only queries that read: they begin with SELECT, WITH or VALUES",
            "Solo consultas que leen: empiezan por SELECT, WITH o VALUES",
        );
        return Err(why.into());
    }
    if sql.len() > MOST_QUERY {
        let why = tr(
            lang,
            "The query is too long: 1000 letters at most",
            "La consulta es demasiado larga: 1000 letras como mucho",
        );
        return Err(why.into());
    }
    // In its own lines: it can end with a comment.
    Ok(format!("(\n{sql}\n)"))
}

/// Does something with the database, which is stopped if it takes longer than `most`.
fn within<T>(
    conn: &Connection,
    most: Duration,
    lang: &str,
    work: impl FnOnce() -> rusqlite::Result<T>,
) -> Result<T, String> {
    let handle = conn.get_interrupt_handle();
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let clock = std::thread::spawn(move || {
        if wait.recv_timeout(most) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            handle.interrupt();
        }
    });
    let out = work();
    drop(done);
    let _ = clock.join();
    out.map_err(|e| {
        if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted) {
            let why = tr(lang, "It takes too long", "Tarda demasiado");
            return why.to_owned();
        }
        format!("SQLite: {e}")
    })
}

/// The rows of a query, to sort and to search as those of a table.
fn answer(
    conn: &Connection,
    sql: &str,
    most: Duration,
    lang: &str,
) -> Result<PreviewBlock, String> {
    let from = asked(sql, lang)?;
    let columns = columns(conn, &from)?;
    let count = format!("SELECT count(*) FROM {from}");
    let rows = within(conn, most, lang, || {
        conn.query_row(&count, [], |r| r.get::<_, i64>(0))
    })?;
    Ok(PreviewBlock::Datagrid {
        id: format!("{ASKED}{from}"),
        columns,
        rows: rows.unsigned_abs(),
        sort: true,
        filter: true,
    })
}

/// The window with what a query says.
pub fn run_query(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let [path] = params.paths.as_slice() else {
        return Err(tr(lang, "Choose one database", "Elige una base de datos").into());
    };
    let sql = params.input.as_deref().unwrap_or("");
    let (conn, _) = read(path)?;
    let rows = answer(&conn, sql, ROWS, lang)?;
    Ok(Response {
        blocks: vec![PreviewBlock::code(Some("sql"), sql.lines()), rows],
        ..Default::default()
    })
}

/// What each column of a table has, counted by the database.
fn facts(conn: &Connection, name: &str, lang: &str) -> Result<Vec<Facts>, String> {
    let from = quoted(name);
    let columns = columns(conn, &from)?;
    let text = |v: ValueRef| cell(v).unwrap_or_default();
    within(conn, PREVIEW, lang, || {
        let mut all = Vec::new();
        for column in columns.into_iter().take(COUNTED) {
            let c = quoted(&column.title);
            let numbers = format!("typeof({c}) IN ('integer', 'real')");
            let sql = format!(
                "SELECT count(*), count({c}), count(DISTINCT {c}), min({c}), max({c}), \
                 avg(CASE WHEN {numbers} THEN {c} END), \
                 count(CASE WHEN {numbers} THEN 1 END) FROM {from}"
            );
            let mut facts = conn.query_row(&sql, [], |r| {
                let (rows, filled, different): (i64, i64, i64) = (r.get(0)?, r.get(1)?, r.get(2)?);
                let numbers: i64 = r.get(6)?;
                Ok(Facts {
                    name: column.title.clone(),
                    number: filled > 0 && numbers == filled,
                    filled: filled.unsigned_abs(),
                    empty: (rows - filled).unsigned_abs(),
                    different: different.unsigned_abs(),
                    least: text(r.get_ref(3)?),
                    most: text(r.get_ref(4)?),
                    mean: r.get(5)?,
                    ..Default::default()
                })
            })?;
            let common = format!(
                "SELECT {c}, count(*) FROM {from} WHERE {c} IS NOT NULL \
                 GROUP BY {c} ORDER BY 2 DESC, 1 LIMIT 1"
            );
            let mut rows = conn.prepare(&common)?;
            let mut rows = rows.query([])?;
            if let Some(row) = rows.next()? {
                let times = row.get::<_, i64>(1)?.unsigned_abs();
                facts.common = (times > 1).then_some((text(row.get_ref(0)?), times));
            }
            all.push(facts);
        }
        Ok(all)
    })
}

/// How the tables go with one another: `orders.customer → customers.id`.
fn links(conn: &Connection, objects: &[Object], name: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for (table, _, view) in objects {
        if *view {
            continue;
        }
        let read = || -> rusqlite::Result<Vec<(String, String, Option<String>)>> {
            let sql =
                r#"SELECT "from", "table", "to" FROM pragma_foreign_key_list(?1) ORDER BY id, seq"#;
            let mut keys = conn.prepare(sql)?;
            let keys = keys.query_map([table], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            keys.collect()
        };
        for (from, other, to) in read().unwrap_or_default() {
            if table == name || other.eq_ignore_ascii_case(name) {
                // Without a column it is the key of the other one.
                let to = to.map(|t| format!(".{t}")).unwrap_or_default();
                out.push(vec![format!("{table}.{from}"), format!("{other}{to}")]);
            }
        }
    }
    out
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
    let written = params.options.get("sql").and_then(OptionValue::as_str);
    let written = written.unwrap_or("").trim();
    let from = quoted(name);
    let count = || {
        let count = format!("SELECT count(*) FROM {from}");
        conn.query_row(&count, [], |r| r.get::<_, i64>(0))
    };
    if !written.is_empty() {
        blocks.push(answer(&conn, written, PREVIEW, lang).unwrap_or_else(PreviewBlock::note));
    } else if shows_columns(params) {
        blocks.push(match facts(&conn, name, lang) {
            Ok(facts) => Facts::block(&facts, lang),
            Err(why) => PreviewBlock::note(why),
        });
    } else {
        match (count(), columns(&conn, &from)) {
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
    }
    let links = links(&conn, &objects, name);
    if !links.is_empty() && written.is_empty() {
        blocks.push(PreviewBlock::Table {
            title: Some(tr(lang, "Tables it goes with", "Tablas con las que va").into()),
            headers: vec![
                tr(lang, "Column", "Columna").into(),
                tr(lang, "Is one of", "Es una de").into(),
            ],
            rows: links,
        });
    }
    if !sql.is_empty() && written.is_empty() {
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
    let query = Control {
        id: "sql".into(),
        kind: ControlKind::Text,
        label: tr(lang, "Query (SELECT…)", "Consulta (SELECT…)").into(),
        labels: BTreeMap::new(),
        options: Vec::new(),
        value: Some(OptionValue::Text(written.into())),
    };
    let mut controls = Vec::new();
    if objects.len() > 1 {
        controls.push(control);
    }
    controls.extend([view_control(params, lang), query]);
    Ok(Response {
        blocks,
        controls,
        ..Default::default()
    })
}

pub fn query(path: &Path, query: &GridQuery, lang: &str) -> Result<Response, String> {
    let (conn, objects) = read(path)?;
    let from = match query.grid.strip_prefix(ASKED) {
        Some(from) => from.to_owned(),
        None => {
            let table = at(&objects, &query.grid).ok_or("This table is not there any more")?;
            quoted(&table.1.0)
        }
    };
    let columns = columns(&conn, &from)?;
    let mut from = format!("FROM {from}");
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
    let data = within(&conn, ROWS, lang, read)?;
    Ok(Response {
        data: Some(data),
        ..Default::default()
    })
}

fn whole(conn: &Connection, name: &str) -> Result<Table, String> {
    let titles = columns(conn, &quoted(name))?.into_iter().map(|c| c.title);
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
        let data = query(&path, &ask, "es").unwrap().data.unwrap();
        assert_eq!((data.rows[0][0].as_deref(), data.total), (Some("100%"), 3));
        ask.first = 2;
        let data = query(&path, &ask, "es").unwrap().data.unwrap();
        assert_eq!(data.rows, [[Some("lima".to_owned()), None]]);
        ask.first = 0;
        // Its sign is only a letter.
        ask.filter = Some(GridFilter {
            text: "%".into(),
            column: None,
        });
        assert_eq!(query(&path, &ask, "es").unwrap().data.unwrap().total, 1);

        params
            .options
            .insert("table".into(), OptionValue::Text("t1".into()));
        params
            .options
            .insert("view".into(), OptionValue::Text("columns".into()));
        let shown = format!("{:?}", show(&path, &params).unwrap().blocks);
        assert!(
            shown.contains(r#"["un its", "Número", "2", "1", "2", "9", "10", "9.5", ""]"#),
            "{shown}"
        );

        params.action = "xlsx".into();
        save(&params).unwrap();
        assert!(path.with_extension("xlsx").is_file());
        params.action = "csv".into();
        save(&params).unwrap();
        let text = std::fs::read_to_string(dir.path().join("t/fru_it.csv")).unwrap();
        assert_eq!(text, "name,un its\nkiwi,9\n100%,10\nlima,\n");
    }

    #[test]
    fn a_query_is_read_sorted_and_never_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE people(id INTEGER PRIMARY KEY, name TEXT);
             CREATE TABLE orders(id INT, who INT REFERENCES people(id), total REAL);
             INSERT INTO people VALUES (1, 'Ana'), (2, 'Luz');
             INSERT INTO orders VALUES (1, 1, 5), (2, 2, 7), (3, 2, 1);",
        )
        .unwrap();
        drop(conn);
        let before = std::fs::read(&path).unwrap();
        let mut params = Params {
            paths: vec![path.clone()],
            ..Default::default()
        };
        let shown = show(&path, &params).unwrap();
        assert!(format!("{:?}", shown.blocks).contains(r#"["orders.who", "people.id"]"#));

        let sql = "SELECT p.name, p.name, sum(total) AS spent FROM orders JOIN people p ON p.id = who\nGROUP BY p.id ORDER BY spent DESC; -- the best";
        for sql in [sql.replace(';', ""), sql.replace(" -- the best", "")] {
            params.input = Some(sql.clone());
            let shown = run_query(&params).unwrap();
            let PreviewBlock::Datagrid {
                id, rows, columns, ..
            } = &shown.blocks[1]
            else {
                panic!("no rows: {shown:?}");
            };
            assert_eq!((*rows, columns.len()), (2, 3));
            let mut ask = GridQuery {
                grid: id.clone(),
                count: 9,
                ..Default::default()
            };
            let first = |ask: &GridQuery| {
                let data = query(&path, ask, "en").unwrap().data.unwrap();
                (data.rows[0][0].clone().unwrap(), data.total)
            };
            // In the order of the query, and then in another.
            assert_eq!(first(&ask), ("Luz".into(), 2));
            ask.sort = Some(GridSort {
                column: 2,
                descending: false,
            });
            assert_eq!(first(&ask), ("Ana".into(), 2));
            ask.filter = Some(GridFilter {
                text: "lu".into(),
                column: None,
            });
            assert_eq!(first(&ask), ("Luz".into(), 1));
            // The same, in the preview.
            params.options.insert("sql".into(), OptionValue::Text(sql));
            let shown = show(&path, &params).unwrap();
            assert!(matches!(
                &shown.blocks[..],
                [PreviewBlock::Datagrid { rows: 2, .. }]
            ));
        }
        for bad in [
            "DROP TABLE people",
            "",
            "SELECT nothing FROM",
            "SELECT 1; DROP TABLE people",
        ] {
            params.input = Some(bad.into());
            assert!(run_query(&params).is_err(), "{bad}");
        }
        let endless =
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT i FROM n";
        let conn = read(&path).unwrap().0;
        let why = answer(&conn, endless, Duration::from_millis(100), "en").unwrap_err();
        assert_eq!(why, "It takes too long");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
