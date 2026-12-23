#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Electronic invoices as people read them, and many of them as a table.
//!
//! Its id is `official-bills` so that it comes before `official-code`: Ferret asks the
//! plugins that show `.xml` in that order.

mod bill;
mod sheet;

use std::path::{Path, PathBuf};

use bill::Bill;
use ferret_plugin_sdk::{
    Host, Params, PreviewBlock, Response, free_name, read_limited, run_plugin, save_new, tr, trn,
};

const MAX_FILE: u64 = 64 * 1024 * 1024;
/// Those shown whole in a window; more are a table.
const MAX_WHOLE: usize = 3;
const MAX_LINES: usize = 500;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "preview/render" {
            return preview(
                params.path.as_deref().ok_or("Missing params.path")?,
                &params.ferret,
            );
        }
        match params.action.as_str() {
            "show" => show(&params.paths, &params.ferret.language),
            "table" => table(params),
            other => Err(format!("Unknown action: {other}")),
        }
    });
}

fn preview(path: &Path, host: &Host) -> Result<Response, String> {
    let bytes = load(path)?;
    let xml = bill::decode(&bytes);
    let bills = bill::read(&xml);
    if !bills.is_empty() {
        let blocks = bills.iter().flat_map(|b| blocks(b, &host.language));
        return Ok(Response {
            blocks: blocks.collect(),
            ..Default::default()
        });
    }
    // Any other XML is for the next plugin, when this Ferret asks it.
    if host.capabilities.iter().any(|c| c == "next-previewer") {
        return Ok(Response::default());
    }
    let block = PreviewBlock::code(Some("xml"), xml.lines().take(2000));
    Ok(Response {
        blocks: vec![block],
        ..Default::default()
    })
}

fn load(path: &Path) -> Result<Vec<u8>, String> {
    let file =
        std::fs::File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    read_limited(file, MAX_FILE, &name(path))
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// The invoices of a file: an XML, or a PDF with one inside (Factur-X, ZUGFeRD).
fn bills_of(path: &Path) -> Result<Vec<Bill>, String> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
    {
        return Ok(bill::read(&bill::decode(&load(path)?)));
    }
    let doc = lopdf::Document::load(path).map_err(|e| format!("{}: {e}", name(path)))?;
    let inside = doc.objects.values().filter_map(|o| {
        let file = doc
            .dereference(o.as_dict().ok()?.get(b"EF").ok()?)
            .ok()?
            .1
            .as_dict()
            .ok()?;
        let file = file.get(b"F").or_else(|_| file.get(b"UF")).ok()?;
        let file = doc.dereference(file).ok()?.1.as_stream().ok()?;
        file.decompressed_content_with_limit(MAX_FILE as usize).ok()
    });
    Ok(inside
        .map(|b| bill::read(&bill::decode(&b)))
        .find(|b| !b.is_empty())
        .unwrap_or_default())
}

/// The invoices of these files, and how many had none.
fn all_of(paths: &[PathBuf]) -> (Vec<(String, Bill)>, usize) {
    let (mut found, mut none) = (Vec::new(), 0);
    for path in paths {
        match bills_of(path) {
            Ok(bills) if !bills.is_empty() => {
                found.extend(bills.into_iter().map(|b| (name(path), b)))
            }
            _ => none += 1,
        }
    }
    (found, none)
}

fn without(none: usize, lang: &str) -> String {
    trn(
        lang,
        none,
        (
            "file has no invoice Ferret can read",
            "files have no invoice Ferret can read",
        ),
        (
            "archivo no tiene una factura que Ferret sepa leer",
            "archivos no tienen una factura que Ferret sepa leer",
        ),
    )
}

fn show(paths: &[PathBuf], lang: &str) -> Result<Response, String> {
    // Why the only one cannot be read is worth telling.
    if let [one] = paths {
        bills_of(one)?;
    }
    let (found, none) = all_of(paths);
    if found.is_empty() {
        return Err(without(none, lang));
    }
    let mut out = Vec::new();
    if found.len() <= MAX_WHOLE {
        out.extend(found.iter().flat_map(|(_, b)| blocks(b, lang)));
    } else {
        out.push(summary(&found, lang));
    }
    if none > 0 {
        out.push(PreviewBlock::note(without(none, lang)));
    }
    Ok(Response {
        blocks: out,
        actions: vec!["table".into()],
        ..Default::default()
    })
}

fn table(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let (found, none) = all_of(&params.paths);
    let Some(first) = params.paths.first().filter(|_| !found.is_empty()) else {
        return Err(without(none, lang));
    };
    let file = free_name(&first.with_file_name(tr(lang, "Invoices.xlsx", "Facturas.xlsx")));
    save_new(
        &file,
        &sheet::workbook(&found, lang).map_err(|e| e.to_string())?,
    )?;
    let count = trn(
        lang,
        found.len(),
        ("invoice", "invoices"),
        ("factura", "facturas"),
    );
    let mut message = format!("{count} {} {}", tr(lang, "in", "en"), name(&file));
    if none > 0 {
        message.push_str(&format!(". {}", without(none, lang)));
    }
    Ok(Response {
        message: Some(message),
        refresh: true,
        ..Default::default()
    })
}

fn title(b: &Bill, lang: &str) -> String {
    let kind = if b.credit {
        tr(lang, "Credit note", "Factura rectificativa")
    } else {
        tr(lang, "Invoice", "Factura")
    };
    format!("{kind} {}", b.number)
}

fn summary(found: &[(String, Bill)], lang: &str) -> PreviewBlock {
    let headers = [
        ("Number", "Número"),
        ("Date", "Fecha"),
        ("From", "Emisor"),
        ("To", "Receptor"),
        ("Total", "Total"),
    ];
    PreviewBlock::Table {
        title: Some(trn(
            lang,
            found.len(),
            ("invoice", "invoices"),
            ("factura", "facturas"),
        )),
        headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
        rows: found
            .iter()
            .map(|(_, b)| {
                vec![
                    b.number.clone(),
                    day(&b.date, lang),
                    b.seller.name.clone(),
                    b.buyer.name.clone(),
                    b.total
                        .map_or(String::new(), |t| money(t, &b.currency, lang)),
                ]
            })
            .collect(),
    }
}

fn blocks(b: &Bill, lang: &str) -> Vec<PreviewBlock> {
    let mut out = vec![PreviewBlock::heading(1, title(b, lang))];
    let mut field = |en, es, value: String| {
        if !value.is_empty() {
            out.push(PreviewBlock::field(tr(lang, en, es), value));
        }
    };
    field("Date", "Fecha", day(&b.date, lang));
    field("Due", "Vence", day(&b.due, lang));
    if let Some(total) = b.total {
        field("Total", "Total", money(total, &b.currency, lang));
    }
    let who = [
        ("Name", "Nombre", &b.seller.name, &b.buyer.name),
        ("Tax ID", "NIF", &b.seller.tax_id, &b.buyer.tax_id),
        ("Address", "Dirección", &b.seller.address, &b.buyer.address),
    ];
    let row = |(en, es, a, b): (&str, &str, &String, &String)| {
        vec![tr(lang, en, es).to_owned(), a.clone(), b.clone()]
    };
    out.push(PreviewBlock::Table {
        title: None,
        headers: vec![
            String::new(),
            tr(lang, "From", "Emisor").into(),
            tr(lang, "To", "Receptor").into(),
        ],
        rows: who
            .into_iter()
            .filter(|w| !w.2.is_empty() || !w.3.is_empty())
            .map(row)
            .collect(),
    });
    if !b.lines.is_empty() {
        let headers = [
            ("Item", "Concepto"),
            ("Quantity", "Cantidad"),
            ("Price", "Precio"),
            ("Amount", "Importe"),
        ];
        let amount = |v: Option<f64>, least| v.map_or(String::new(), |v| figure(v, least, lang));
        out.push(PreviewBlock::Table {
            title: None,
            headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
            rows: b
                .lines
                .iter()
                .take(MAX_LINES)
                .map(|l| {
                    vec![
                        l.what.clone(),
                        amount(l.quantity, 0),
                        amount(l.price, 2),
                        amount(l.total, 2),
                    ]
                })
                .collect(),
        });
        if b.lines.len() > MAX_LINES {
            let more = b.lines.len() - MAX_LINES;
            out.push(PreviewBlock::note(format!("… +{more}")));
        }
    }
    let mut sums = Vec::new();
    let mut sum =
        |what: String, amount: f64| sums.push(vec![what, money(amount, &b.currency, lang)]);
    if let Some(base) = b.base {
        sum(tr(lang, "Before taxes", "Base imponible").into(), base);
    }
    let tax = |name: &str| {
        if name.is_empty() {
            tr(lang, "Taxes", "Impuestos").to_owned()
        } else {
            name.to_owned()
        }
    };
    for (name, amount) in &b.taxes {
        sum(tax(name), *amount);
    }
    for (name, amount) in &b.withheld {
        sum(
            format!("{} {name}", tr(lang, "Withheld", "Retención"))
                .trim()
                .to_owned(),
            -amount.abs(),
        );
    }
    if let Some(total) = b.total {
        sum(tr(lang, "Total", "Total").into(), total);
    }
    if let Some(left) = b
        .payable
        .filter(|p| b.total.is_none_or(|t| (t - p).abs() > 0.004))
    {
        sum(tr(lang, "To pay", "A pagar").into(), left);
    }
    out.push(PreviewBlock::Table {
        title: None,
        headers: vec![tr(lang, "Summary", "Resumen").into(), String::new()],
        rows: sums,
    });
    if !b.account.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Account", "Cuenta"),
            &b.account,
        ));
    }
    if !b.id.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Tax office ID", "Identificador fiscal"),
            &b.id,
        ));
    }
    out.extend(
        b.notes
            .iter()
            .filter(|n| !n.is_empty())
            .map(PreviewBlock::text),
    );
    out.push(PreviewBlock::note(format!(
        "{} · {}",
        b.format,
        tr(
            lang,
            "This is what the file says: its signature and its state at the tax office are not checked.",
            "Es lo que dice el archivo: no se comprueban su firma ni su estado en Hacienda.",
        )
    )));
    out
}

/// `2026-03-31`, or `31/03/2026` in Spanish.
fn day(date: &str, lang: &str) -> String {
    match date.split('-').collect::<Vec<_>>().as_slice() {
        [y, m, d] if lang == "es" => format!("{d}/{m}/{y}"),
        _ => date.to_owned(),
    }
}

fn money(amount: f64, currency: &str, lang: &str) -> String {
    let currency = if currency == "EUR" { "€" } else { currency };
    format!(
        "{} {currency}",
        figure((amount * 100.0).round() / 100.0, 2, lang)
    )
    .trim_end()
    .to_owned()
}

/// `1.234,5` in Spanish and `1,234.5` in English, with at least so many decimals.
fn figure(n: f64, least: usize, lang: &str) -> String {
    let text = format!("{:.6}", n.abs());
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let mut part = part.trim_end_matches('0').to_owned();
    while part.len() < least {
        part.push('0');
    }
    let (group, point) = if lang == "es" { ('.', ',') } else { (',', '.') };
    let mut out = String::new();
    if n < 0.0 {
        out.push('−');
    }
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(group);
        }
        out.push(c);
    }
    if !part.is_empty() {
        out.push(point);
        out.push_str(&part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{Stream, dictionary};
    use std::io::Read;

    fn write(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    const FACTURAE: &[u8] = include_bytes!("../tests/facturae.xml");
    const FACTUR_X: &[u8] = include_bytes!("../tests/factur-x.xml");

    fn host(capabilities: &[&str]) -> Host {
        Host {
            capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            language: "es".into(),
        }
    }

    #[test]
    fn figures() {
        assert_eq!(figure(1234567.5, 2, "es"), "1.234.567,50");
        assert_eq!(figure(-1234.125, 2, "en"), "−1,234.125");
        assert_eq!(figure(3.0, 0, "en"), "3");
        assert_eq!(money(0.1 + 0.2, "EUR", "es"), "0,30 €");
        assert_eq!(day("2026-03-31", "es"), "31/03/2026");
    }

    #[test]
    fn an_invoice_and_any_other_xml() {
        let dir = tempfile::tempdir().unwrap();
        let file = write(dir.path(), "f.xml", FACTURAE);
        let r = preview(&file, &host(&[])).unwrap();
        assert_eq!(r.blocks[0], PreviewBlock::heading(1, "Factura A 118"));
        let json = serde_json(&r);
        for text in [
            "31/03/2026",
            "1.060,00 €",
            "Retención IRPF 15 %",
            "−150,00 €",
            "ES9121",
        ] {
            assert!(json.contains(text), "{text}");
        }
        let other = write(dir.path(), "o.xml", b"<svg/>");
        assert_eq!(
            preview(&other, &host(&["next-previewer"])).unwrap(),
            Response::default()
        );
        let r = preview(&other, &host(&[])).unwrap();
        assert_eq!(r.blocks, [PreviewBlock::code(Some("xml"), ["<svg/>"])]);
    }

    fn serde_json(r: &Response) -> String {
        format!("{r:?}")
    }

    #[test]
    fn many_as_a_table_also_from_a_pdf() {
        let dir = tempfile::tempdir().unwrap();
        let mut pdf = lopdf::Document::with_version("1.7");
        let file = pdf.add_object(Stream::new(
            dictionary! { "Type" => "EmbeddedFile" },
            FACTUR_X.to_vec(),
        ));
        pdf.add_object(dictionary! { "Type" => "Filespec", "EF" => dictionary! { "F" => file } });
        pdf.compress();
        let catalog = pdf.add_object(dictionary! { "Type" => "Catalog" });
        pdf.trailer.set("Root", catalog);
        pdf.save(dir.path().join("b.pdf")).unwrap();
        let paths = vec![
            write(dir.path(), "a.xml", FACTURAE),
            dir.path().join("b.pdf"),
            write(dir.path(), "c.xml", b"<a/>"),
        ];
        let shown = show(&paths, "en").unwrap();
        assert_eq!(shown.actions, ["table"]);
        assert!(serde_json(&shown).contains("1 file has no invoice"));
        assert!(show(&paths[2..], "en").is_err());
        let mut params = Params {
            paths,
            ..Default::default()
        };
        params.ferret.language = "es".into();
        let r = table(&params).unwrap();
        assert!(
            r.message
                .unwrap()
                .starts_with("2 facturas en Facturas.xlsx. 1 archivo no")
        );
        let book = std::fs::File::open(dir.path().join("Facturas.xlsx")).unwrap();
        let mut book = zip::ZipArchive::new(book).unwrap();
        let mut part = |name: &str| {
            let mut s = String::new();
            book.by_name(name).unwrap().read_to_string(&mut s).unwrap();
            s
        };
        let texts = part("xl/sharedStrings.xml");
        assert!(texts.contains("Talleres Núñez, S.L.") && texts.contains("Käufer AG"));
        // Numbers and dates are numbers, to add them up and sort them.
        let sheet = part("xl/worksheets/sheet1.xml");
        assert!(
            sheet.contains("<v>1060</v>") && sheet.contains("<v>46112</v>"),
            "{sheet}"
        );
        assert!(part("xl/worksheets/sheet2.xml").contains("<v>2.5</v>"));
    }
}
