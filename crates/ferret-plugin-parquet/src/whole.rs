//! The rows of Parquet, Arrow, Feather and Avro files.
use std::fs::File;
use std::io::{BufReader, Read, Seek};
use std::path::Path;

use apache_avro::types::Value;
use arrow_array::{Array, RecordBatch};
use arrow_cast::display::{ArrayFormatter, FormatOptions};
use arrow_ipc::reader::{FileReader as ArrowFile, StreamReader};
use arrow_schema::ArrowError;
use ferret_plugin_sdk::{PreviewBlock, tr};
use ferret_plugin_table::{Facts, Table};
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::Field;

use crate::said;

pub use ferret_plugin_table::MOST_CELLS;
/// Those that are read to be shown, so that nobody waits.
pub const SHOWN_CELLS: usize = 12_000_000;
/// Rows of a file for a Ferret without large tables.
const FEW: usize = 50;

pub struct Data {
    pub table: Table,
    /// There are more rows than those.
    pub cut: bool,
}

pub fn kind(path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    ext.to_ascii_lowercase()
}

pub fn read(path: &Path, most: usize) -> Result<Data, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    match kind(path).as_str() {
        "avro" => avro(BufReader::new(file), most),
        "arrow" | "feather" => arrow(file, most).map_err(|e| format!("Cannot read it: {e}")),
        _ => parquet(file, most).map_err(|e| format!("Cannot read Parquet file: {e}")),
    }
}

/// Whether another row is too much.
fn full(table: &Table, most: usize) -> bool {
    table.is_full() || table.rows().saturating_mul(table.headers.len()) >= most
}

fn parquet(file: File, most: usize) -> Result<Data, parquet::errors::ParquetError> {
    let reader = SerializedFileReader::new(file)?;
    let schema = reader.metadata().file_metadata().schema();
    let names = schema.get_fields().iter().map(|f| f.name().to_owned());
    let mut table = Table::new(names.collect());
    for row in reader.get_row_iter(None)? {
        if full(&table, most) {
            return Ok(Data { table, cut: true });
        }
        table.push(row?.get_column_iter().map(|(_, value)| match value {
            Field::Null => None,
            other => Some(said(other)),
        }));
    }
    Ok(Data { table, cut: false })
}

/// As a file, or one piece after another as it goes through a network.
fn arrow(mut file: File, most: usize) -> Result<Data, ArrowError> {
    let mut start = [0; 6];
    let seen = file.read(&mut start)?;
    file.rewind()?;
    if start[..seen].starts_with(b"FEA1") {
        let old = "it is the first version of Feather, which is not used any more";
        return Err(ArrowError::NotYetImplemented(old.into()));
    }
    let mut table = Table::default();
    let mut add = |batches: &mut dyn Iterator<Item = Result<RecordBatch, ArrowError>>,
                   names: Vec<String>|
     -> Result<bool, ArrowError> {
        table = Table::new(names);
        let how = FormatOptions::default().with_display_error(true);
        for batch in batches {
            let batch = batch?;
            let columns = batch
                .columns()
                .iter()
                .map(|c| Ok((c, ArrayFormatter::try_new(c.as_ref(), &how)?)))
                .collect::<Result<Vec<_>, ArrowError>>()?;
            for r in 0..batch.num_rows() {
                if full(&table, most) {
                    return Ok(true);
                }
                table.push(
                    columns
                        .iter()
                        .map(|(c, text)| (!c.is_null(r)).then(|| text.value(r).to_string())),
                );
            }
        }
        Ok(false)
    };
    let names = |s: &arrow_schema::Schema| s.fields().iter().map(|f| f.name().clone()).collect();
    let cut = if start[..seen] == *b"ARROW1" {
        let mut from = ArrowFile::try_new(BufReader::new(file), None)?;
        let names = names(&from.schema());
        add(&mut from, names)?
    } else {
        let mut from = StreamReader::try_new(BufReader::new(file), None)?;
        let names = names(&from.schema());
        add(&mut from, names)?
    };
    Ok(Data { table, cut })
}

fn avro(file: impl Read, most: usize) -> Result<Data, String> {
    let from = apache_avro::Reader::new(file).map_err(|e| format!("Cannot read it: {e}"))?;
    let mut table: Option<Table> = None;
    for value in from {
        let value = value.map_err(|e| format!("Cannot read it: {e}"))?;
        let fields = match value {
            Value::Record(fields) => fields,
            // A list of single things.
            other => vec![("value".to_owned(), other)],
        };
        let table = table.get_or_insert_with(|| {
            Table::new(fields.iter().map(|(name, _)| name.clone()).collect())
        });
        if full(table, most) {
            let table = std::mem::take(table);
            return Ok(Data { table, cut: true });
        }
        table.push(fields.into_iter().map(|(_, value)| plain(value)));
    }
    Ok(Data {
        table: table.unwrap_or_default(),
        cut: false,
    })
}

fn plain(value: Value) -> Option<String> {
    Some(match value {
        Value::Null => return None,
        Value::Union(_, inside) => return plain(*inside),
        Value::Boolean(v) => v.to_string(),
        Value::Int(v) => v.to_string(),
        Value::Long(v) => v.to_string(),
        Value::Float(v) => v.to_string(),
        Value::Double(v) => v.to_string(),
        Value::String(v) | Value::Enum(_, v) => v,
        Value::Bytes(v) | Value::Fixed(_, v) => format!("<{} bytes>", v.len()),
        Value::Uuid(v) => v.to_string(),
        Value::Date(days) => day(i64::from(days)),
        Value::TimestampMillis(v) | Value::LocalTimestampMillis(v) => moment(v),
        Value::TimestampMicros(v) | Value::LocalTimestampMicros(v) => moment(v.div_euclid(1000)),
        Value::Array(all) => {
            let all: Vec<_> = all
                .into_iter()
                .map(|v| plain(v).unwrap_or_default())
                .collect();
            format!("[{}]", all.join(", "))
        }
        Value::Record(all) => {
            let one = |(k, v): (String, Value)| format!("{k}: {}", plain(v).unwrap_or_default());
            format!(
                "{{{}}}",
                all.into_iter().map(one).collect::<Vec<_>>().join(", ")
            )
        }
        Value::Map(all) => {
            let one = |(k, v): (String, Value)| format!("{k}: {}", plain(v).unwrap_or_default());
            let mut all: Vec<_> = all.into_iter().map(one).collect();
            all.sort();
            format!("{{{}}}", all.join(", "))
        }
        other => format!("{other:?}"),
    })
}

/// `2026-05-01`, from the days since 1970.
fn day(days: i64) -> String {
    let days = days + 719_468;
    let (era, doe) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let d = doy - (153 * mp + 2) / 5 + 1;
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

fn moment(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000) / 1000);
    let (h, m, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{} {h:02}:{m:02}:{s:02}", day(days))
}

pub fn show(data: &Data, grid: bool, columns: bool, lang: &str) -> Vec<PreviewBlock> {
    let table = &data.table;
    let mut blocks = Vec::new();
    if table.headers.is_empty() {
        let empty = tr(lang, "It has no rows.", "No tiene filas.");
        return vec![PreviewBlock::note(empty)];
    }
    let few = !grid && table.rows() > FEW;
    if data.cut || few {
        let first = tr(
            lang,
            "Only the first rows are shown:",
            "Solo se ven las primeras filas:",
        );
        let shown = if few { FEW } else { table.rows() };
        blocks.push(PreviewBlock::note(format!("{first} {shown}")));
    }
    blocks.push(if columns {
        Facts::block(&table.facts(), lang)
    } else if grid {
        table.grid("table")
    } else {
        let cells = |r: usize| {
            let cells = (0..table.headers.len()).map(|c| table.cell(r, c).unwrap_or(""));
            cells.map(|c| c.chars().take(80).collect()).collect()
        };
        PreviewBlock::Table {
            title: None,
            headers: table.headers.clone(),
            rows: (0..table.rows().min(FEW)).map(cells).collect(),
        }
    });
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use arrow_array::{Int64Array, StringArray};
    use arrow_ipc::writer::{FileWriter, StreamWriter};

    #[test]
    fn a_parquet_as_a_whole() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/alltypes_plain.snappy.parquet");
        let data = read(&path, MOST_CELLS).unwrap();
        assert_eq!((data.table.rows(), data.cut), (2, false));
        assert_eq!(data.table.cell(0, 1), Some("true"));
        assert!(read(&path, 1).unwrap().cut);
    }

    #[test]
    fn arrow_as_a_file_and_as_a_stream() {
        let names: Arc<dyn Array> = Arc::new(StringArray::from(vec![Some("kiwi"), None]));
        let units: Arc<dyn Array> = Arc::new(Int64Array::from(vec![3, 4]));
        let batch = RecordBatch::try_from_iter([("name", names), ("units", units)]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("a.feather"), dir.path().join("b.arrow"));
        let mut out = FileWriter::try_new(File::create(&one).unwrap(), &batch.schema()).unwrap();
        out.write(&batch).unwrap();
        out.finish().unwrap();
        let mut out = StreamWriter::try_new(File::create(&two).unwrap(), &batch.schema()).unwrap();
        out.write(&batch).unwrap();
        out.finish().unwrap();
        for path in [&one, &two] {
            let t = read(path, MOST_CELLS).unwrap().table;
            assert_eq!(t.headers, ["name", "units"]);
            assert_eq!(
                (t.cell(0, 0), t.cell(1, 0), t.cell(1, 1)),
                (Some("kiwi"), None, Some("4"))
            );
        }
        std::fs::write(&one, "hello").unwrap();
        assert!(read(&one, MOST_CELLS).is_err());
    }

    /// Writes again the samples of the end-to-end tests.
    #[test]
    #[ignore = "it writes in the repository"]
    fn samples() {
        let to = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e/fixtures");
        let names: Arc<dyn Array> = Arc::new(StringArray::from(vec!["kiwi", "apple"]));
        let units: Arc<dyn Array> = Arc::new(Int64Array::from(vec![3, 12]));
        let batch = RecordBatch::try_from_iter([("fruit", names), ("units", units)]).unwrap();
        for name in ["sample.arrow", "sample.feather"] {
            let file = File::create(to.join(name)).unwrap();
            let mut out = FileWriter::try_new(file, &batch.schema()).unwrap();
            out.write(&batch).unwrap();
            out.finish().unwrap();
        }
        let schema = r#"{"type":"record","name":"f","fields":[{"name":"fruit","type":"string"},
            {"name":"units","type":"long"}]}"#;
        let schema = apache_avro::Schema::parse_str(schema).unwrap();
        let mut out = apache_avro::Writer::new(&schema, Vec::new()).unwrap();
        for (name, units) in [("kiwi", 3), ("apple", 12)] {
            let name = ("fruit".into(), Value::String(name.into()));
            let one = Value::Record(vec![name, ("units".into(), Value::Long(units))]);
            out.append_value(one).unwrap();
        }
        std::fs::write(to.join("sample.avro"), out.into_inner().unwrap()).unwrap();
    }

    #[test]
    fn avro_records() {
        let schema = r#"{"type":"record","name":"f","fields":[{"name":"name","type":"string"},
            {"name":"day","type":["null",{"type":"int","logicalType":"date"}]}]}"#;
        let schema = apache_avro::Schema::parse_str(schema).unwrap();
        let mut out = apache_avro::Writer::new(&schema, Vec::new()).unwrap();
        for day in [
            Value::Union(1, Value::Date(20_574).into()),
            Value::Union(0, Value::Null.into()),
        ] {
            let one = Value::Record(vec![
                ("name".into(), Value::String("kiwi".into())),
                ("day".into(), day),
            ]);
            out.append_value(one).unwrap();
        }
        let bytes = out.into_inner().unwrap();
        let t = avro(bytes.as_slice(), MOST_CELLS).unwrap().table;
        assert_eq!((t.cell(0, 1), t.cell(1, 1)), (Some("2026-05-01"), None));
        assert_eq!(moment(-1000), "1969-12-31 23:59:59");
    }
}
