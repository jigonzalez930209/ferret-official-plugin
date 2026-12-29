#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod whole;

use std::fs::File;
use std::io::Read;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, run_plugin};
use rusqlite::{Connection, OpenFlags};

const MAX_TABLES: usize = 20;
const MAX_ROWS: usize = 40;
const MAX_COLS: usize = 12;

fn main() {
    let methods = ["preview/render", "data/query", "action/run"];
    run_plugin(&methods, |method, params| {
        if method == "action/run" {
            return match params.action.as_str() {
                "query" => whole::run_query(params),
                _ => whole::save(params),
            };
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        if method == "data/query" {
            let query = params.query.as_ref().ok_or("Missing params.query")?;
            return whole::query(path, query, &params.ferret.language);
        }
        if params.ferret.can("datagrid") && params.ferret.can("controls") {
            return whole::show(path, params);
        }
        render(path)
    });
}

/// A table or a view: its name, how it was made, and whether it is a view.
type Object = (String, String, bool);

/// The database and what is in it.
fn read(path: &Path) -> Result<(Connection, Vec<Object>), String> {
    let mut magic = Vec::new();
    File::open(path)
        .and_then(|f| f.take(16).read_to_end(&mut magic))
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if !magic.is_empty() && magic != b"SQLite format 3\0" {
        return Err("Not a SQLite database, or an encrypted one".into());
    }
    let conn = open(path).map_err(|e| format!("Cannot open SQLite database: {e}"))?;
    let mut stmt = conn
        .prepare(
            "SELECT name, sql, type FROM sqlite_master \
             WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' \
             ORDER BY type, name",
        )
        .map_err(|e| format!("SQLite schema: {e}"))?;
    let objects = stmt
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get::<_, String>(2)? == "view",
            ))
        })
        .map_err(|e| format!("SQLite schema: {e}"))?
        .filter_map(Result::ok)
        .collect();
    drop(stmt);
    Ok((conn, objects))
}

/// The beginning of each table, for a Ferret that has no large ones.
fn render(path: &Path) -> Result<Response, String> {
    let (conn, objects) = read(path)?;
    if objects.is_empty() {
        return Ok(Response {
            blocks: vec![PreviewBlock::text("This database has no user tables.")],
            ..Default::default()
        });
    }
    let views = objects.iter().filter(|(_, _, view)| *view).count();
    let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
    let mut title = count(objects.len() - views, "table");
    if views > 0 {
        title = format!("{title}, {}", count(views, "view"));
    }
    let mut blocks = vec![PreviewBlock::heading(1, title)];
    for (name, sql, _) in objects.iter().take(MAX_TABLES) {
        blocks.push(PreviewBlock::heading(2, name));
        if !sql.is_empty() {
            blocks.push(PreviewBlock::code(Some("sql"), sql.lines()));
        }
        blocks.push(sample_table(&conn, name).unwrap_or_else(PreviewBlock::note));
    }
    if objects.len() > MAX_TABLES {
        blocks.push(PreviewBlock::note(format!(
            "Only the first {MAX_TABLES} are shown."
        )));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

/// Opens the database without writing next to it. A plain read-only connection to a
/// WAL database creates `-shm` and `-wal` files (or fails in the sandbox), so the file is
/// opened as immutable unless a running program already has both, whose newest rows
/// are only in the WAL.
fn open(path: &Path) -> rusqlite::Result<Connection> {
    let beside = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        Path::new(&name).exists()
    };
    if beside("-wal")
        && beside("-shm")
        && let Ok(conn) = open_uri(path, "mode=ro")
        && conn
            .query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .is_ok()
    {
        return Ok(conn);
    }
    open_uri(path, "mode=ro&immutable=1")
}

fn open_uri(path: &Path, query: &str) -> rusqlite::Result<Connection> {
    let mut uri = String::from("file:");
    if cfg!(windows) {
        uri.push_str("///");
    }
    let raw = path.as_os_str().as_encoded_bytes();
    // Windows' long form of a path (`\\?\C:\…`) has no URI.
    for &b in raw.strip_prefix(br"\\?\").unwrap_or(raw) {
        match b {
            b'\\' if cfg!(windows) => uri.push('/'),
            b'/' | b':' | b'.' | b'-' | b'_' => uri.push(char::from(b)),
            b if b.is_ascii_alphanumeric() => uri.push(char::from(b)),
            b => uri.push_str(&format!("%{b:02X}")),
        }
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    Connection::open_with_flags(format!("{uri}?{query}"), flags)
}

fn sample_table(conn: &Connection, name: &str) -> Result<PreviewBlock, String> {
    let ident = name.replace('"', "\"\"");
    let mut stmt = conn
        .prepare(&format!("SELECT * FROM \"{ident}\" LIMIT {}", MAX_ROWS + 1))
        .map_err(|e| format!("SQLite query: {e}"))?;
    let headers: Vec<String> = stmt
        .column_names()
        .take(MAX_COLS)
        .map(ToOwned::to_owned)
        .collect();
    let col_count = headers.len();
    let mut rows = Vec::new();
    let mut query = stmt.query([]).map_err(|e| format!("SQLite query: {e}"))?;
    while let Some(row) = query.next().map_err(|e| format!("SQLite row: {e}"))? {
        let mut cells = Vec::new();
        for i in 0..col_count {
            let value = row.get_ref(i).map_err(|e| format!("SQLite cell: {e}"))?;
            cells.push(match value {
                rusqlite::types::ValueRef::Null => String::new(),
                rusqlite::types::ValueRef::Integer(v) => v.to_string(),
                rusqlite::types::ValueRef::Real(v) => v.to_string(),
                rusqlite::types::ValueRef::Text(v) => {
                    String::from_utf8_lossy(v).chars().take(80).collect()
                }
                rusqlite::types::ValueRef::Blob(v) => format!("<{} bytes>", v.len()),
            });
        }
        rows.push(cells);
    }
    let title = if rows.len() > MAX_ROWS {
        rows.truncate(MAX_ROWS);
        format!("First {MAX_ROWS} rows")
    } else {
        format!("{} rows", rows.len())
    };
    Ok(PreviewBlock::Table {
        title: Some(title),
        headers,
        rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_table_and_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute("CREATE TABLE fruit(name TEXT, qty INT)", [])
            .unwrap();
        conn.execute("INSERT INTO fruit VALUES ('kiwi', 12)", [])
            .unwrap();
        drop(conn);
        let resp = render(&path).unwrap();
        assert!(
            resp.blocks
                .iter()
                .any(|b| matches!(b, PreviewBlock::Heading { text, .. } if text == "fruit"))
        );
        assert!(resp.blocks.iter().any(|b| matches!(b, PreviewBlock::Table { rows, .. } if rows.iter().any(|r| r.iter().any(|c| c == "kiwi")))));
    }
    #[test]
    fn wal_database_is_read_without_leaving_files() {
        let dir = tempfile::tempdir().unwrap();
        // A name with characters that mean something in a URI.
        let name = if cfg!(windows) {
            "a b#d%20.db"
        } else {
            "a b?c#d%20.db"
        };
        let path = dir.path().join(name);
        let conn = Connection::open(&path).unwrap();
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
            .unwrap();
        conn.execute_batch(
            "CREATE TABLE t(x); INSERT INTO t VALUES (7); CREATE VIEW v AS SELECT x FROM t;",
        )
        .unwrap();
        // While it is open the rows are only in the WAL.
        let live = render(&path).unwrap();
        assert!(format!("{:?}", live.blocks).contains("\"7\""));
        conn.close().unwrap();
        let resp = render(&path).unwrap();
        assert!(
            matches!(&resp.blocks[0], PreviewBlock::Heading { text, .. } if text == "1 table, 1 view")
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn rejects_other_db_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Thumbs.db");
        std::fs::write(&path, [0xD0; 64]).unwrap();
        assert!(render(&path).unwrap_err().contains("Not a SQLite"));
    }
}
