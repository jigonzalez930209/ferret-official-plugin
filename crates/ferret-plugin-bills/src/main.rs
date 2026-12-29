#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Electronic invoices as people read them, and many of them as a table.
//!
//! Its id is `official-bills` so that it comes before `official-code`: Ferret asks the
//! plugins that show `.xml` in that order.

mod bill;
mod original;
mod sheet;
mod sign;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use bill::Bill;
use ferret_plugin_sdk::{
    Host, Params, PreviewBlock, Response, StyledSpan, free_name, read_limited, run_plugin,
    save_new, tr, trn,
};
use sign::{SignatureReport, SignatureState};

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
    if found.len() > 1 {
        out.push(ledger_summary(&found, lang));
    }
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
        ("Signature", "Firma"),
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
                let sig = b.signature.as_ref().map_or_else(
                    || tr(lang, "Unsigned", "Sin firma").to_owned(),
                    |s| s.short_label(lang).to_owned(),
                );
                vec![
                    b.number.clone(),
                    day(&b.date, lang),
                    b.seller.name.clone(),
                    b.buyer.name.clone(),
                    b.total
                        .map_or(String::new(), |t| money(t, &b.currency, lang)),
                    sig,
                ]
            })
            .collect(),
    }
}

fn ledger_summary(found: &[(String, Bill)], lang: &str) -> PreviewBlock {
    #[derive(Default)]
    struct Bucket {
        count: usize,
        credits: usize,
        base: f64,
        taxes: f64,
        withheld: f64,
        total: f64,
        signed: usize,
    }
    let mut by_cur: BTreeMap<String, Bucket> = BTreeMap::new();
    for (_, b) in found {
        let cur = if b.currency.is_empty() {
            "—".to_owned()
        } else {
            b.currency.clone()
        };
        let entry = by_cur.entry(cur).or_default();
        let sign = if b.credit && b.total.is_some_and(|t| t >= 0.0) {
            -1.0
        } else {
            1.0
        };
        if b.credit {
            entry.credits += 1;
        } else {
            entry.count += 1;
        }
        entry.base += sign * b.base.unwrap_or(0.0);
        entry.taxes += sign * b.taxes.iter().map(|t| t.1).sum::<f64>();
        entry.withheld += sign * b.withheld.iter().map(|t| t.1).sum::<f64>();
        entry.total += sign * b.total.unwrap_or(0.0);
        if b.signature
            .as_ref()
            .is_some_and(|s| matches!(s.state, SignatureState::Verified | SignatureState::Sealed))
        {
            entry.signed += 1;
        }
    }
    let headers = [
        ("Currency", "Moneda"),
        ("Invoices", "Facturas"),
        ("Before taxes", "Base neta"),
        ("Taxes", "Impuestos"),
        ("Withheld", "Retenciones"),
        ("Net total", "Total neto"),
        ("Signed", "Firmadas"),
    ];
    let rows = by_cur
        .into_iter()
        .map(|(cur, b)| {
            let docs = if b.credits > 0 {
                format!("{} (+{} {})", b.count, b.credits, tr(lang, "cr.", "rect."))
            } else {
                b.count.to_string()
            };
            let cur_code = if cur == "—" { "" } else { cur.as_str() };
            vec![
                cur.clone(),
                docs,
                money(b.base, cur_code, lang),
                money(b.taxes, cur_code, lang),
                money(b.withheld, cur_code, lang),
                money(b.total, cur_code, lang),
                format!("{}/{}", b.signed, b.count + b.credits),
            ]
        })
        .collect();
    PreviewBlock::Table {
        title: Some(tr(lang, "Tax & invoice summary", "Resumen fiscal").to_owned()),
        headers: headers.map(|(en, es)| tr(lang, en, es).to_owned()).to_vec(),
        rows,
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
        (
            "Peppol ID",
            "ID Peppol",
            &b.seller.endpoint,
            &b.buyer.endpoint,
        ),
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
    if !b.payment_ref.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Payment reference", "Referencia de pago"),
            &b.payment_ref,
        ));
    }
    if !b.buyer_ref.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Buyer reference", "Referencia del comprador"),
            &b.buyer_ref,
        ));
    }
    if !b.order_ref.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Order reference", "Pedido"),
            &b.order_ref,
        ));
    }
    if !b.id.is_empty() {
        out.push(PreviewBlock::field(
            tr(lang, "Tax office ID", "Identificador fiscal"),
            &b.id,
        ));
    }
    if let Some(sig) = &b.signature {
        out.extend(signature_blocks(sig, lang));
    }
    out.extend(
        b.notes
            .iter()
            .filter(|n| !n.is_empty())
            .map(PreviewBlock::text),
    );
    let footer = match &b.signature {
        Some(sig) if sig.state == SignatureState::Verified => tr(
            lang,
            "Nothing has changed since it was signed. It is not checked that the certificate is trusted or still valid, nor its state at the tax office.",
            "Nada ha cambiado desde que se firmó. No se comprueba que el certificado sea de confianza ni que siga vigente, ni su estado en Hacienda.",
        ),
        Some(sig) if sig.state == SignatureState::Invalid => tr(
            lang,
            "Warning: the digital signature of this file did not pass offline verification.",
            "Atención: la firma digital de este archivo no superó la comprobación sin conexión.",
        ),
        Some(_) => tr(
            lang,
            "This is what the file says: its signature is not checked, nor its state at the tax office.",
            "Es lo que dice el archivo: no se comprueban su firma ni su estado en Hacienda.",
        ),
        None => tr(
            lang,
            "Unsigned file: its state at the tax office is not checked.",
            "Archivo sin firma digital: no se comprueba su estado en Hacienda.",
        ),
    };
    out.push(PreviewBlock::note(format!("{} · {footer}", b.format)));
    out
}

fn signature_blocks(sig: &SignatureReport, lang: &str) -> Vec<PreviewBlock> {
    let (status_color, status_text) = match sig.state {
        SignatureState::Verified => (
            "#2da44e",
            tr(
                lang,
                "Verified offline (intact since signing)",
                "Verificada sin conexión (íntegra desde la firma)",
            ),
        ),
        SignatureState::Sealed => (
            "#2da44e",
            tr(
                lang,
                "CFDI seal and certificate present",
                "Sello y certificado CFDI presentes",
            ),
        ),
        SignatureState::Invalid => (
            "#cf222e",
            tr(
                lang,
                "Invalid signature or modified invoice",
                "Firma no válida o factura modificada",
            ),
        ),
        SignatureState::Unchecked => (
            "#9a6700",
            tr(
                lang,
                "Signed, but not checked",
                "Firmada, pero sin comprobar",
            ),
        ),
    };
    let mut blocks = vec![PreviewBlock::Paragraph {
        spans: vec![
            StyledSpan {
                text: format!("{}: ", tr(lang, "Digital signature", "Firma digital")),
                bold: true,
                ..Default::default()
            },
            StyledSpan {
                text: format!("{status_text} ({})", sig.algorithm),
                color: Some(status_color.into()),
                bold: true,
                ..Default::default()
            },
        ],
    }];
    if let Some(why) = sig.reason_text(lang) {
        blocks.push(PreviewBlock::note(why));
    }
    let mut rows = Vec::new();
    if !sig.signer.is_empty() {
        let who = if sig.signer_id.is_empty() {
            sig.signer.clone()
        } else {
            format!("{} ({})", sig.signer, sig.signer_id)
        };
        rows.push(vec![tr(lang, "Signed by", "Firmante").into(), who]);
    }
    if !sig.issuer.is_empty() {
        rows.push(vec![
            tr(lang, "Certificate authority", "Autoridad emisora").into(),
            sig.issuer.clone(),
        ]);
    }
    if !sig.signed_at.is_empty() {
        rows.push(vec![
            tr(lang, "Signing date", "Fecha de firma").into(),
            day(&sig.signed_at, lang),
        ]);
    }
    if !sig.valid_from.is_empty() && !sig.valid_until.is_empty() {
        let mut window = format!(
            "{} — {}",
            day(&sig.valid_from, lang),
            day(&sig.valid_until, lang)
        );
        if sig.cert_valid_on_date == Some(false) {
            window.push_str(tr(
                lang,
                " (outside validity window)",
                " (fuera del periodo de validez)",
            ));
        }
        rows.push(vec![
            tr(lang, "Certificate validity", "Validez del certificado").into(),
            window,
        ]);
    }
    if !rows.is_empty() {
        blocks.push(PreviewBlock::Table {
            title: None,
            headers: vec![tr(lang, "Certificate", "Certificado").into(), String::new()],
            rows,
        });
    }
    blocks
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
            api: 4,
            capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            language: "es".into(),
        }
    }

    /// Minimal self-signed X.509 v3 DER certificate carrying a P-256 public key (65 bytes).
    fn test_p256_cert_der(pubkey_uncompressed: &[u8]) -> Vec<u8> {
        fn der_len(len: usize) -> Vec<u8> {
            if len < 128 {
                vec![len as u8]
            } else if len < 256 {
                vec![0x81, len as u8]
            } else {
                vec![0x82, (len >> 8) as u8, (len & 0xff) as u8]
            }
        }
        fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
            let mut out = vec![tag];
            out.extend(der_len(body.len()));
            out.extend_from_slice(body);
            out
        }
        // ecdsa-with-SHA256 OID: 1.2.840.10045.4.3.2
        let sig_alg = tlv(
            0x30,
            &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02],
        );
        // CN=Talleres Nunez
        let cn_oid = [0x06, 0x03, 0x55, 0x04, 0x03];
        let cn_val = tlv(0x0c, b"Talleres Nunez");
        let mut atv = Vec::from(cn_oid);
        atv.extend(cn_val);
        let name = tlv(0x30, &tlv(0x31, &tlv(0x30, &atv)));
        // Validity: 20250101000000Z .. 20301231235959Z
        let mut validity_body = tlv(0x17, b"250101000000Z");
        validity_body.extend(tlv(0x17, b"301231235959Z"));
        let validity = tlv(0x30, &validity_body);
        // SPKI for id-ecPublicKey (1.2.840.10045.2.1) + prime256v1 (1.2.840.10045.3.1.7)
        let ec_alg = tlv(
            0x30,
            &[
                0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
                0xce, 0x3d, 0x03, 0x01, 0x07,
            ],
        );
        let mut bit_str = vec![0x00];
        bit_str.extend_from_slice(pubkey_uncompressed);
        let mut spki_body = ec_alg;
        spki_body.extend(tlv(0x03, &bit_str));
        let spki = tlv(0x30, &spki_body);

        let mut tbs = Vec::new();
        tbs.extend(tlv(0xa0, &[0x02, 0x01, 0x02])); // v3
        tbs.extend([0x02, 0x01, 0x01]); // serial 1
        tbs.extend(&sig_alg);
        tbs.extend(&name);
        tbs.extend(&validity);
        tbs.extend(&name);
        tbs.extend(&spki);
        let tbs_seq = tlv(0x30, &tbs);

        let mut cert = tbs_seq;
        cert.extend(&sig_alg);
        cert.extend(tlv(0x03, &[0x00, 0x30, 0x00]));
        tlv(0x30, &cert)
    }

    #[test]
    fn verifies_xmldsig_offline_and_detects_tampering_and_peppol() {
        use base64::Engine as _;
        use ring::rand::SystemRandom;
        use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let cert_der = test_p256_cert_der(pair.public_key().as_ref());
        let cert_b64 = base64::engine::general_purpose::STANDARD.encode(&cert_der);

        let unsigned_peppol = r#"<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2" xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2" xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2"><cbc:CustomizationID>urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0</cbc:CustomizationID><cbc:ProfileID>urn:fdc:peppol.eu:2017:poacc:billing:01:1.0</cbc:ProfileID><cbc:ID>PEP-2026-42</cbc:ID><cbc:IssueDate>2026-04-10</cbc:IssueDate><cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode><cbc:BuyerReference>CC-990</cbc:BuyerReference><cac:OrderReference><cbc:ID>PO-77</cbc:ID></cac:OrderReference><cac:AccountingSupplierParty><cac:Party><cbc:EndpointID schemeID="9920">ESB12345678</cbc:EndpointID><cac:PartyLegalEntity><cbc:RegistrationName>Norte Digital SL</cbc:RegistrationName></cac:PartyLegalEntity></cac:Party></cac:AccountingSupplierParty><cac:AccountingCustomerParty><cac:Party><cbc:EndpointID schemeID="0088">7300010000001</cbc:EndpointID><cac:PartyLegalEntity><cbc:RegistrationName>Nordic Buyer AB</cbc:RegistrationName></cac:PartyLegalEntity></cac:Party></cac:AccountingCustomerParty><cac:LegalMonetaryTotal><cbc:TaxExclusiveAmount>200.00</cbc:TaxExclusiveAmount><cbc:TaxInclusiveAmount>242.00</cbc:TaxInclusiveAmount><cbc:PayableAmount>242.00</cbc:PayableAmount></cac:LegalMonetaryTotal></Invoice>"#;

        let doc0 = roxmltree::Document::parse(unsigned_peppol).unwrap();
        let c14n_doc = sign::canonicalize_subtree(doc0.root_element(), None, true, &[]);
        let digest_b64 = base64::engine::general_purpose::STANDARD
            .encode(ring::digest::digest(&ring::digest::SHA256, c14n_doc.as_bytes()).as_ref());

        let signed_info_xml = format!(
            r#"<ds:SignedInfo xmlns:ds="http://www.w3.org/2000/09/xmldsig#"><ds:CanonicalizationMethod Algorithm="http://www.w3.org/2001/10/xml-exc-c14n#"></ds:CanonicalizationMethod><ds:SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#ecdsa-sha256"></ds:SignatureMethod><ds:Reference URI=""><ds:Transforms><ds:Transform Algorithm="http://www.w3.org/2000/09/xmldsig#enveloped-signature"></ds:Transform><ds:Transform Algorithm="http://www.w3.org/2001/10/xml-exc-c14n#"></ds:Transform></ds:Transforms><ds:DigestMethod Algorithm="http://www.w3.org/2001/04/xmlenc#sha256"></ds:DigestMethod><ds:DigestValue>{digest_b64}</ds:DigestValue></ds:Reference></ds:SignedInfo>"#
        );
        let si_doc = roxmltree::Document::parse(&signed_info_xml).unwrap();
        let c14n_si = sign::canonicalize_subtree(si_doc.root_element(), None, true, &[]);
        let sig_bytes = pair.sign(&rng, c14n_si.as_bytes()).unwrap();
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig_bytes.as_ref());

        let signed_xml = unsigned_peppol.replace(
            "</Invoice>",
            &format!(
                r#"<ds:Signature xmlns:ds="http://www.w3.org/2000/09/xmldsig#">{signed_info_xml}<ds:SignatureValue>{sig_b64}</ds:SignatureValue><ds:KeyInfo><ds:X509Data><ds:X509Certificate>{cert_b64}</ds:X509Certificate></ds:X509Data></ds:KeyInfo></ds:Signature></Invoice>"#
            ),
        );

        let bills = bill::read(&signed_xml);
        assert_eq!(bills.len(), 1);
        let b = &bills[0];
        assert_eq!(b.format, "Peppol BIS 3.0");
        assert_eq!(b.seller.endpoint, "9920:ESB12345678");
        assert_eq!(b.buyer.endpoint, "0088:7300010000001");
        assert_eq!(b.buyer_ref, "CC-990");
        assert_eq!(b.order_ref, "PO-77");
        let sig = b.signature.as_ref().unwrap();
        assert_eq!(sig.state, SignatureState::Verified);
        assert_eq!(sig.signer, "Talleres Nunez");
        assert_eq!(sig.cert_valid_on_date, Some(true));

        // Tamper with the invoice total by 1 EUR -> must be flagged Invalid!
        let tampered_xml = signed_xml.replace("242.00", "243.00");
        let tampered = &bill::read(&tampered_xml)[0];
        let tsig = tampered.signature.as_ref().unwrap();
        assert_eq!(tsig.state, SignatureState::Invalid);
        assert_eq!(tsig.reason, Some("digest-mismatch"));
    }

    /// Signed by other programs: `tests/sign.py`.
    #[test]
    fn signatures_made_by_other_programs_are_checked() {
        let state = |xml: &str| {
            let sig = bill::read(xml)[0].signature.clone().unwrap();
            (sig.state, sig.reason)
        };
        let good = (SignatureState::Verified, None);
        let changed = (SignatureState::Invalid, Some("digest-mismatch"));
        let spanish = include_str!("../tests/signed-facturae.xsig");
        let italian = include_str!("../tests/signed-fattura.xml");
        let ubl = include_str!("../tests/signed-ubl.xml");
        assert_eq!(state(spanish), good);
        assert_eq!(state(italian), good);
        assert_eq!(state(ubl), good);
        let sig = bill::read(spanish)[0].signature.clone().unwrap();
        assert_eq!(
            (sig.signer.as_str(), sig.signer_id.as_str()),
            ("Talleres Núñez SL", "B12345674")
        );
        assert_eq!(sig.signed_at, "2026-03-02");

        // One character, an instruction or the date of the signature.
        let swap = |xml: &str, a: &str, b: &str| {
            assert!(xml.contains(a), "{a}");
            state(&xml.replace(a, b))
        };
        assert_eq!(swap(spanish, "Calle Mayor 5", "Calle Mayor 6"), changed);
        assert_eq!(swap(spanish, "10:00:00", "10:00:01"), changed);
        assert_eq!(swap(italian, "122.00", "922.00"), changed);
        assert_eq!(swap(italian, "fatturapa.xsl", "other.xsl"), changed);
        assert_eq!(swap(ubl, "242.00", "243.00"), changed);
        assert_eq!(
            swap(ubl, "<ds:SignatureValue>", "<ds:SignatureValue>AA"),
            (SignatureState::Invalid, Some("bad-signature"))
        );
    }

    #[test]
    fn a_signature_that_cannot_be_checked_is_not_called_good_or_bad() {
        let unchecked = |xml: &str, why| {
            let bills = bill::read(xml);
            let sig = bills[0].signature.as_ref().unwrap();
            assert_eq!(
                (sig.state, sig.reason),
                (SignatureState::Unchecked, Some(why))
            );
            let shown = format!("{:?}", blocks(&bills[0], "en"));
            assert!(shown.contains("not checked"), "{shown}");
        };
        // It is of another part of the file.
        unchecked(include_str!("../tests/signed-other.xsig"), "not-covered");
        // It is of a kind that is not known here.
        let ubl = include_str!("../tests/signed-ubl.xml");
        unchecked(
            &ubl.replace("#rsa-sha256", "#sha256-rsa-MGF1"),
            "unsupported",
        );
    }

    #[test]
    fn a_sealed_cfdi_is_not_called_unsigned() {
        let xml = r#"<cfdi:Comprobante xmlns:cfdi="http://www.sat.gob.mx/cfd/4" Version="4.0" Folio="1" Fecha="2026-03-01T10:00:00" Moneda="MXN" Total="116.00"/>"#;
        let mut bill = bill::read(xml).remove(0);
        assert!(format!("{:?}", blocks(&bill, "en")).contains("Unsigned file"));
        let signed = include_str!("../tests/signed-ubl.xml");
        let mut sig = bill::read(signed)[0].signature.clone().unwrap();
        sig.state = SignatureState::Sealed;
        bill.signature = Some(sig);
        let shown = format!("{:?}", blocks(&bill, "en"));
        assert!(shown.contains("not checked") && !shown.contains("Unsigned"));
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
