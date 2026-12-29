#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod whole;

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, human_size, run_plugin, tr};
use ferret_plugin_table::{Kept, beside, shows_columns, view_control};
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::Field;
use parquet::schema::types::Type;

const MAX_ROWS: usize = 50;
const MAX_COLS: usize = 24;
const MAX_SCHEMA: usize = 200;
const MAX_CELL: usize = 80;
/// Rows are decoded a group at a time; a bigger first group would take too long.
const MAX_GROUP_BYTES: i64 = 512 * 1024 * 1024;

fn main() {
    let mut kept = Kept::default();
    let methods = ["preview/render", "data/query", "action/run"];
    run_plugin(&methods, move |method, params| {
        let lang = params.ferret.language.as_str();
        if method == "action/run" {
            let [path] = params.paths.as_slice() else {
                return Err(tr(lang, "Choose one table", "Elige una tabla").into());
            };
            let data = whole::read(path, whole::MOST_CELLS)?;
            if data.cut {
                let why = tr(
                    lang,
                    "It is too large to be saved as another kind of file",
                    "Es demasiado grande para guardarla como otro tipo de archivo",
                );
                return Err(why.into());
            }
            let bytes = data.table.save(&params.action, path)?;
            return beside(path, &params.action, &bytes, lang);
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        let read = |p: &Path| whole::read(p, whole::SHOWN_CELLS);
        if method == "data/query" {
            let query = params.query.as_ref().ok_or("Missing params.query")?;
            return Ok(Response {
                data: Some(kept.of(path, read)?.table.query(query)),
                ..Default::default()
            });
        }
        let grid = params.ferret.can("datagrid");
        let parquet = whole::kind(path) == "parquet";
        // What the file says of itself, and its rows.
        let mut blocks = if parquet {
            about(path, !grid, lang)?.blocks
        } else {
            Vec::new()
        };
        let mut controls = Vec::new();
        if grid || !parquet {
            let columns = shows_columns(params);
            match kept.of(path, read) {
                Ok(data) => {
                    if params.ferret.can("controls") && !data.table.headers.is_empty() {
                        controls.push(view_control(params, lang));
                    }
                    blocks.splice(0..0, whole::show(data, grid, columns, lang))
                }
                Err(e) if parquet => {
                    let why = tr(lang, "Rows are not shown:", "No se muestran las filas:");
                    blocks.splice(0..0, vec![PreviewBlock::note(format!("{why} {e}"))])
                }
                Err(e) => return Err(e),
            };
        }
        Ok(Response {
            blocks,
            controls,
            ..Default::default()
        })
    });
}

fn about(path: &Path, rows: bool, lang: &str) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let reader =
        SerializedFileReader::new(file).map_err(|e| format!("Cannot read Parquet file: {e}"))?;
    let meta = reader.metadata();
    let info = meta.file_metadata();
    let fields = info.schema().get_fields();
    let mut blocks = vec![
        PreviewBlock::heading(
            1,
            format!(
                "{} {}, {} {}",
                info.num_rows(),
                tr(lang, "rows", "filas"),
                fields.len(),
                tr(lang, "columns", "columnas")
            ),
        ),
        PreviewBlock::field(
            tr(lang, "Row groups", "Grupos de filas"),
            meta.num_row_groups().to_string(),
        ),
    ];
    if let Some(column) = meta.row_groups().first().and_then(|g| g.columns().first()) {
        blocks.push(PreviewBlock::field(
            tr(lang, "Compression", "Compresión"),
            column.compression().to_string(),
        ));
    }
    if let Some(by) = info.created_by() {
        blocks.push(PreviewBlock::field(
            tr(lang, "Created by", "Creado con"),
            by,
        ));
    }
    blocks.push(PreviewBlock::Table {
        title: Some(tr(lang, "Columns", "Columnas").into()),
        headers: vec![
            tr(lang, "Column", "Columna").into(),
            tr(lang, "Type", "Tipo").into(),
            tr(lang, "Can be empty", "Puede estar vacía").into(),
        ],
        rows: fields
            .iter()
            .take(MAX_SCHEMA)
            .map(|f| {
                let optional = f.get_basic_info().has_repetition() && f.is_optional();
                vec![
                    f.name().to_owned(),
                    type_name(f),
                    if optional {
                        tr(lang, "yes", "sí")
                    } else {
                        "no"
                    }
                    .to_owned(),
                ]
            })
            .collect(),
    });
    let group_size = meta.row_groups().first().map_or(0, |g| g.total_byte_size());
    if rows && info.num_rows() > 0 {
        blocks.push(if group_size > MAX_GROUP_BYTES {
            PreviewBlock::note(format!(
                "Rows are not shown: the first group is {}.",
                human_size(group_size.unsigned_abs())
            ))
        } else {
            sample(&reader)
                .unwrap_or_else(|e| PreviewBlock::note(format!("Rows are not shown: {e}")))
        });
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

fn type_name(field: &Type) -> String {
    if field.is_group() {
        let kind = field.get_basic_info().converted_type().to_string();
        return if kind == "NONE" {
            "STRUCT".into()
        } else {
            kind
        };
    }
    let physical = field.get_physical_type().to_string();
    match field.get_basic_info().converted_type().to_string() {
        kind if kind == "NONE" => physical,
        kind => format!("{kind} ({physical})"),
    }
}

fn sample(reader: &SerializedFileReader<File>) -> Result<PreviewBlock, String> {
    let mut headers = Vec::new();
    let mut rows = Vec::new();
    let iter = reader.get_row_iter(None).map_err(|e| e.to_string())?;
    for row in iter.take(MAX_ROWS) {
        let row = row.map_err(|e| e.to_string())?;
        if headers.is_empty() {
            headers = row
                .get_column_iter()
                .take(MAX_COLS)
                .map(|(name, _)| name.clone())
                .collect();
        }
        rows.push(
            row.get_column_iter()
                .take(MAX_COLS)
                .map(|(_, value)| cell(value))
                .collect(),
        );
    }
    Ok(PreviewBlock::Table {
        title: Some(format!("First {} rows", rows.len())),
        headers,
        rows,
    })
}

/// All of a cell.
fn said(value: &Field) -> String {
    match value {
        Field::Null => String::new(),
        Field::Str(s) => s.clone(),
        Field::Bytes(b) => match std::str::from_utf8(b.data()) {
            Ok(s) => s.to_owned(),
            Err(_) => format!("<{} bytes>", b.len()),
        },
        other => other.to_string(),
    }
}

fn cell(value: &Field) -> String {
    let text = said(value);
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(MAX_CELL).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From apache/parquet-testing (Apache-2.0).
    #[test]
    fn schema_and_rows() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/alltypes_plain.snappy.parquet");
        let blocks = about(&path, true, "en").unwrap().blocks;
        assert_eq!(blocks[0], PreviewBlock::heading(1, "2 rows, 11 columns"));
        let tables: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b {
                PreviewBlock::Table { headers, rows, .. } => Some((headers, rows)),
                _ => None,
            })
            .collect();
        assert_eq!(tables[0].1[0], ["id", "INT32", "yes"]);
        assert_eq!(tables[1].0[..2], ["id", "bool_col"]);
        assert_eq!(tables[1].1.len(), 2);
        assert_eq!(tables[1].1[0][..2], ["6", "true"]);
    }

    #[test]
    fn rejects_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.parquet");
        std::fs::write(&path, b"PAR1 nothing here PAR1").unwrap();
        assert!(about(&path, true, "en").is_err());
    }
}
