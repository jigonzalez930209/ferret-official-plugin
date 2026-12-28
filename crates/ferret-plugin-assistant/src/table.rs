//! The same data of many documents, in a table with a row for each one.
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::{Host, PreviewBlock, Response, free_name, save_new, tr, trn};
use ferret_plugin_table::{Table, to_xlsx};
use serde_json::{Map, Value, json};

use crate::documents::{self, Document};
use crate::model::{self, Asked, Model};
use crate::{confused, name, pictures, rules, telling, wrap};

const MAX_COLUMNS: usize = 20;
/// More would not be done before Ferret stops it.
const MANY: usize = 60;

/// `date, company, total`: what is asked for, each once.
fn columns(wanted: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for one in wanted.split([',', ';', '\n']) {
        let one: String = one.split_whitespace().collect::<Vec<_>>().join(" ");
        let same = |o: &String| o.to_lowercase() == one.to_lowercase();
        if !one.is_empty() && !out.iter().any(same) {
            out.push(one.chars().take(60).collect());
        }
    }
    out
}

pub fn take(
    paths: &[PathBuf],
    wanted: &str,
    model: &Model,
    host: &Host,
) -> Result<Response, String> {
    let lang = host.language.as_str();
    let columns = columns(wanted);
    if columns.is_empty() || columns.len() > MAX_COLUMNS {
        return Err(tr(
            lang,
            "Write which data to look for, from 1 to 20, with commas: date, company, total",
            "Escribe qué datos buscar, de 1 a 20, con comas: fecha, empresa, total",
        )
        .into());
    }
    let first = tr(lang, "File", "Archivo").to_owned();
    let mut table = Table::new(std::iter::once(first).chain(columns.clone()).collect());
    let (mut rows, mut failed) = (Vec::new(), Vec::new());
    let all = paths.len().min(MANY);
    for (n, path) in paths.iter().take(MANY).enumerate() {
        match one(path, &columns, (n, all), model, host) {
            Ok(found) => {
                let row: Vec<Option<String>> =
                    std::iter::once(Some(name(path))).chain(found).collect();
                table.push(row.iter().map(Option::as_ref));
                rows.push(row.into_iter().map(|c| c.unwrap_or("—".into())).collect());
            }
            Err(why) => failed.push(format!("{}: {why}", name(path))),
        }
    }
    if rows.is_empty() {
        return Err(failed.join("\n"));
    }
    if paths.len() > MANY {
        failed.push(format!(
            "{} {MANY}.",
            tr(
                lang,
                "Only the first ones were read:",
                "Solo se han leído los primeros:"
            )
        ));
    }
    let folder = paths[0].parent().unwrap_or(Path::new("."));
    let file = tr(lang, "Data taken out.xlsx", "Datos sacados.xlsx");
    let to = free_name(&folder.join(file));
    let sheet = tr(lang, "Data", "Datos").to_owned();
    save_new(&to, &to_xlsx(&[(sheet, &table)], folder)?)?;
    let mut blocks = vec![PreviewBlock::Table {
        title: Some(name(&to)),
        headers: table.headers.clone(),
        rows,
    }];
    blocks.extend(failed.into_iter().map(PreviewBlock::note));
    let count = trn(
        lang,
        table.rows(),
        ("document", "documents"),
        ("documento", "documentos"),
    );
    Ok(Response {
        message: Some(format!(
            "{} {} ({count})",
            tr(lang, "Saved as", "Guardado como"),
            name(&to)
        )),
        refresh: true,
        blocks,
        ..Default::default()
    })
}

/// The data of a document, in the order of the columns. What it does not say is nothing.
fn one(
    path: &Path,
    columns: &[String],
    step: (usize, usize),
    model: &Model,
    host: &Host,
) -> Result<Vec<Option<String>>, String> {
    let lang = host.language.as_str();
    // Names that are the same for every model, whatever the user has written.
    let key = |n: usize| format!("field_{}", n + 1);
    let text = json!({ "type": "string" });
    let fields: Map<String, Value> = (0..columns.len()).map(|n| (key(n), text.clone())).collect();
    let shape = json!({
        "type": "object",
        "properties": fields,
        "required": (0..columns.len()).map(key).collect::<Vec<_>>(),
        "additionalProperties": false,
    });
    let list: String = columns
        .iter()
        .enumerate()
        .map(|(n, c)| format!("- {}: {c}\n", key(n)))
        .collect();
    let order = "Take these data out of it, without words of your own. Write dates as YYYY-MM-DD, and amounts with their number and nothing else, such as 1234.50. Only for what it does not say at all, write an empty text: never invent it. Answer in JSON.";
    let picture = if pictures::is_one(path) {
        Some(pictures::read(path, lang)?)
    } else {
        None
    };
    let what = if picture.is_some() {
        format!("The document is this picture. {order}\n{list}")
    } else {
        let doc = Document::read(path, lang)?;
        let (found, _) =
            documents::about(std::slice::from_ref(&doc), &columns.join(" "), model.room());
        let text = found.first().map_or("", |f| f.1.as_str());
        format!("{}\n\n{order}\n{list}", wrap(text))
    };
    let asked = Asked {
        text: &what,
        picture: picture.as_deref(),
    };
    let said = model.write(
        &rules(lang),
        asked,
        Some(&shape),
        host,
        &telling(path, Some(step)),
    )?;
    let said = model::json(&said).ok_or_else(|| confused(lang))?;
    let found: Vec<Option<String>> = (0..columns.len())
        .map(|n| match &said[key(n)] {
            Value::String(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty() && s != "null"),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    if found.iter().all(Option::is_none) {
        return Err(tr(lang, "it does not say any of that", "no dice nada de eso").into());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_asked_for_is_a_column_once() {
        let all = super::columns(" fecha, Empresa ;total\nfecha,, FECHA, iva  21 % ");
        assert_eq!(all, ["fecha", "Empresa", "total", "iva 21 %"]);
        assert!(super::columns(" , ").is_empty());
    }
}
