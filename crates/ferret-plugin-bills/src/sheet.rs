//! Invoices as an Excel workbook: a sheet with a row for each, a second with their lines,
//! and a third with a fiscal summary per currency.
use std::collections::BTreeMap;

use ferret_plugin_sdk::tr;
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook, Worksheet, XlsxError};

use crate::bill::Bill;

struct Styles {
    head: Format,
    day: Format,
    money: Format,
}

pub fn workbook(bills: &[(String, Bill)], lang: &str) -> Result<Vec<u8>, XlsxError> {
    let styles = Styles {
        head: Format::new().set_bold(),
        day: Format::new().set_num_format("yyyy-mm-dd"),
        money: Format::new().set_num_format("#,##0.00"),
    };
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name(tr(lang, "Invoices", "Facturas"))?;
    let heads = [
        ("Number", "Número"),
        ("Type", "Tipo"),
        ("Date", "Fecha"),
        ("Due", "Vencimiento"),
        ("From", "Emisor"),
        ("Tax ID (from)", "NIF emisor"),
        ("To", "Receptor"),
        ("Tax ID (to)", "NIF receptor"),
        ("Before taxes", "Base imponible"),
        ("Taxes", "Impuestos"),
        ("Withheld", "Retenciones"),
        ("Total", "Total"),
        ("To pay", "A pagar"),
        ("Currency", "Moneda"),
        ("Tax office ID", "Identificador fiscal"),
        ("Format", "Formato"),
        ("Signature", "Firma"),
        ("Signer", "Firmante"),
        ("File", "Archivo"),
    ];
    header(sheet, &heads, bills.len(), lang, &styles)?;
    for (row, (file, b)) in (1..).zip(bills) {
        let kind = if b.credit {
            tr(lang, "Credit note", "Rectificativa")
        } else {
            tr(lang, "Invoice", "Factura")
        };
        let sum = |t: &[(String, f64)]| (!t.is_empty()).then(|| t.iter().map(|t| t.1).sum::<f64>());
        text(sheet, row, 0, &b.number)?;
        text(sheet, row, 1, kind)?;
        day(sheet, row, 2, &b.date, &styles)?;
        day(sheet, row, 3, &b.due, &styles)?;
        for (col, t) in (4..).zip([
            &b.seller.name,
            &b.seller.tax_id,
            &b.buyer.name,
            &b.buyer.tax_id,
        ]) {
            text(sheet, row, col, t)?;
        }
        let sums = [
            b.base,
            sum(&b.taxes),
            sum(&b.withheld),
            b.total,
            b.payable.or(b.total),
        ];
        for (col, amount) in (8..).zip(sums) {
            money(sheet, row, col, amount, &styles)?;
        }
        let sig_state = b.signature.as_ref().map_or_else(
            || tr(lang, "Unsigned", "Sin firma"),
            |s| s.short_label(lang),
        );
        let signer = b.signature.as_ref().map_or("", |s| s.signer.as_str());
        for (col, t) in (13..).zip([
            b.currency.as_str(),
            &b.id,
            b.format,
            sig_state,
            signer,
            file,
        ]) {
            text(sheet, row, col, t)?;
        }
    }
    sheet.autofit();
    let sheet = book.add_worksheet();
    sheet.set_name(tr(lang, "Lines", "Líneas"))?;
    let heads = [
        ("Invoice", "Factura"),
        ("Date", "Fecha"),
        ("From", "Emisor"),
        ("Item", "Concepto"),
        ("Quantity", "Cantidad"),
        ("Price", "Precio"),
        ("Amount", "Importe"),
        ("Currency", "Moneda"),
    ];
    let lines = bills.iter().map(|(_, b)| b.lines.len()).sum();
    header(sheet, &heads, lines, lang, &styles)?;
    // Excel has no more rows.
    let all = bills
        .iter()
        .flat_map(|(_, b)| b.lines.iter().map(move |l| (b, l)));
    for (row, (b, l)) in (1..1_048_576).zip(all) {
        text(sheet, row, 0, &b.number)?;
        day(sheet, row, 1, &b.date, &styles)?;
        text(sheet, row, 2, &b.seller.name)?;
        text(sheet, row, 3, &l.what)?;
        if let Some(q) = l.quantity {
            sheet.write_number(row, 4, q)?;
        }
        if let Some(p) = l.price {
            sheet.write_number(row, 5, p)?;
        }
        money(sheet, row, 6, l.total, &styles)?;
        text(sheet, row, 7, &b.currency)?;
    }
    sheet.autofit();

    write_summary_sheet(&mut book, bills, lang, &styles)?;
    book.save_to_buffer()
}

#[derive(Default)]
struct CurrencyTotals {
    invoices: u32,
    credits: u32,
    base: f64,
    taxes: f64,
    withheld: f64,
    total: f64,
    verified: u32,
}

fn write_summary_sheet(
    book: &mut Workbook,
    bills: &[(String, Bill)],
    lang: &str,
    styles: &Styles,
) -> Result<(), XlsxError> {
    let mut by_currency: BTreeMap<String, CurrencyTotals> = BTreeMap::new();
    for (_, b) in bills {
        let cur = if b.currency.is_empty() {
            "—".to_owned()
        } else {
            b.currency.clone()
        };
        let entry = by_currency.entry(cur).or_default();
        let sign = if b.credit && b.total.is_some_and(|t| t >= 0.0) {
            -1.0
        } else {
            1.0
        };
        if b.credit {
            entry.credits += 1;
        } else {
            entry.invoices += 1;
        }
        entry.base += sign * b.base.unwrap_or(0.0);
        entry.taxes += sign * b.taxes.iter().map(|t| t.1).sum::<f64>();
        entry.withheld += sign * b.withheld.iter().map(|t| t.1).sum::<f64>();
        entry.total += sign * b.total.unwrap_or(0.0);
        if b.signature.as_ref().is_some_and(|s| {
            matches!(
                s.state,
                crate::sign::SignatureState::Verified | crate::sign::SignatureState::Sealed
            )
        }) {
            entry.verified += 1;
        }
    }

    let sheet = book.add_worksheet();
    sheet.set_name(tr(lang, "Summary", "Resumen"))?;
    let heads = [
        ("Currency", "Moneda"),
        ("Invoices", "Facturas"),
        ("Credit notes", "Rectificativas"),
        ("Net before taxes", "Base neta"),
        ("Net taxes", "Impuestos netos"),
        ("Withheld", "Retenciones"),
        ("Net total", "Total neto"),
        ("Signed / sealed", "Firmadas / selladas"),
    ];
    header(sheet, &heads, by_currency.len(), lang, styles)?;
    for (row, (cur, tot)) in (1..).zip(by_currency) {
        text(sheet, row, 0, &cur)?;
        sheet.write_number(row, 1, f64::from(tot.invoices))?;
        sheet.write_number(row, 2, f64::from(tot.credits))?;
        money(sheet, row, 3, Some(tot.base), styles)?;
        money(sheet, row, 4, Some(tot.taxes), styles)?;
        money(sheet, row, 5, Some(tot.withheld), styles)?;
        money(sheet, row, 6, Some(tot.total), styles)?;
        sheet.write_number(row, 7, f64::from(tot.verified))?;
    }
    sheet.autofit();
    Ok(())
}

fn header(
    sheet: &mut Worksheet,
    heads: &[(&str, &str)],
    rows: usize,
    lang: &str,
    s: &Styles,
) -> Result<(), XlsxError> {
    for (col, (en, es)) in (0..).zip(heads) {
        sheet.write_string_with_format(0, col, tr(lang, en, es), &s.head)?;
    }
    sheet.set_freeze_panes(1, 0)?;
    let last = u32::try_from(rows).unwrap_or(u32::MAX).min(1_048_575);
    sheet.autofilter(0, 0, last, heads.len() as u16 - 1)?;
    Ok(())
}

/// Always as text: a name that begins with `=` is not a formula.
fn text(sheet: &mut Worksheet, row: u32, col: u16, value: &str) -> Result<(), XlsxError> {
    if !value.is_empty() {
        // The most a cell can hold.
        let value: String = value.chars().take(32_000).collect();
        sheet.write_string(row, col, value)?;
    }
    Ok(())
}

fn day(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    value: &str,
    s: &Styles,
) -> Result<(), XlsxError> {
    match ExcelDateTime::parse_from_str(value) {
        Ok(date) => sheet
            .write_datetime_with_format(row, col, &date, &s.day)
            .map(|_| ()),
        Err(_) => text(sheet, row, col, value),
    }
}

fn money(
    sheet: &mut Worksheet,
    row: u32,
    col: u16,
    value: Option<f64>,
    s: &Styles,
) -> Result<(), XlsxError> {
    if let Some(value) = value {
        sheet.write_number_with_format(row, col, value, &s.money)?;
    }
    Ok(())
}
