//! An invoice, whatever its country, read from its XML.
use roxmltree::{Document, Node};

use crate::sign::{self, SignatureReport};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Party {
    pub name: String,
    pub tax_id: String,
    pub address: String,
    /// Peppol / electronic routing endpoint (e.g. `0088:7300010000001`).
    pub endpoint: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub what: String,
    pub quantity: Option<f64>,
    pub price: Option<f64>,
    pub total: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bill {
    /// `Facturae`, `CFDI`…
    pub format: &'static str,
    pub credit: bool,
    pub number: String,
    /// As `2026-03-31`.
    pub date: String,
    pub due: String,
    pub currency: String,
    pub seller: Party,
    pub buyer: Party,
    pub lines: Vec<Line>,
    /// Before taxes.
    pub base: Option<f64>,
    /// `VAT 21 %` and its amount.
    pub taxes: Vec<(String, f64)>,
    pub withheld: Vec<(String, f64)>,
    pub total: Option<f64>,
    /// What is left to pay, when it is not the total.
    pub payable: Option<f64>,
    pub account: String,
    /// Buyer reference (`BT-10` in Peppol / XRechnung) or purchase order reference (`BT-13`).
    pub buyer_ref: String,
    pub order_ref: String,
    pub payment_ref: String,
    pub notes: Vec<String>,
    /// The one the tax office gives (UUID, CUFE).
    pub id: String,
    /// Offline cryptographic signature / seal check, when the XML carries one.
    pub signature: Option<SignatureReport>,
}

/// The child reached by these names, whatever their namespace.
fn at<'a, 'i>(node: Node<'a, 'i>, path: &str) -> Option<Node<'a, 'i>> {
    path.split('/').try_fold(node, |n, name| {
        n.children()
            .find(|c| c.is_element() && c.tag_name().name() == name)
    })
}

fn all<'a, 'i: 'a>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// The text of the first of these places that has one.
fn text(node: Node, paths: &[&str]) -> String {
    let found = paths.iter().filter_map(|p| at(node, p)).find_map(|n| {
        let t = n.text()?.split_whitespace().collect::<Vec<_>>().join(" ");
        (!t.is_empty()).then_some(t)
    });
    found.unwrap_or_default()
}

fn number(node: Node, paths: &[&str]) -> Option<f64> {
    parse(&text(node, paths))
}

fn parse(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Those that are not empty, one after the other.
fn join(parts: &[String], with: &str) -> String {
    let parts: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|p| !p.is_empty())
        .collect();
    parts.join(with)
}

/// `20260331`, `2026-03-31T10:00:00` → `2026-03-31`.
fn date(s: &str) -> String {
    let digits: String = s.chars().take(10).filter(char::is_ascii_digit).collect();
    if digits.len() == 8 {
        format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..])
    } else {
        s.to_owned()
    }
}

/// `VAT 21 %`, without the zeros a rate may have at the end.
fn rate(name: &str, percent: Option<f64>) -> String {
    match percent {
        Some(p) => format!("{name} {} %", (p * 1000.0).round() / 1000.0)
            .trim()
            .to_owned(),
        None => name.to_owned(),
    }
}

/// The invoices in an XML file; none when it is about something else.
pub fn read(xml: &str) -> Vec<Bill> {
    read_nested(xml, 0)
}

fn read_nested(xml: &str, depth: u8) -> Vec<Bill> {
    let Ok(doc) = Document::parse(xml) else {
        return Vec::new();
    };
    let root = doc.root_element();
    let space = root.tag_name().namespace().unwrap_or("");
    let mut bills = match root.tag_name().name() {
        "Invoice" | "CreditNote" | "DebitNote" if space.contains(":ubl:") => vec![ubl(root)],
        // Colombia sends the invoice inside another document, as text.
        "AttachedDocument" if depth < 2 => {
            let inside = text_raw(root, "Attachment/ExternalReference/Description");
            let mut inner = read_nested(inside.trim(), depth + 1);
            if inner.iter().all(|b| b.signature.is_none()) {
                let outer_sig = sign::inspect(&doc, inner.first().map_or("", |b| &b.date));
                if outer_sig.is_some() {
                    for b in &mut inner {
                        b.signature = outer_sig.clone();
                    }
                }
            }
            return inner;
        }
        "CrossIndustryInvoice" => cii(root).into_iter().collect(),
        "Comprobante" => vec![cfdi(root)],
        "Facturae" => facturae(root),
        "FatturaElettronica" => fattura(root),
        "Faktura" if space.contains("crd.gov.pl") => ksef(root).into_iter().collect(),
        _ => Vec::new(),
    };
    if !bills.is_empty() {
        let first_date = bills[0].date.clone();
        if let Some(sig) = sign::inspect(&doc, &first_date) {
            for b in &mut bills {
                b.signature = Some(sig.clone());
            }
        }
    }
    bills
}

fn text_raw(node: Node, path: &str) -> String {
    // A CDATA may come in several pieces.
    at(node, path).map_or(String::new(), |n| {
        n.children().filter_map(|c| c.text()).collect()
    })
}

/// UBL 2.1: Peppol BIS Billing 3.0, XRechnung, Colombia, Peru and most of Europe.
fn ubl(root: Node) -> Bill {
    let currency = text(root, &["DocumentCurrencyCode"]);
    let customization = text(root, &["CustomizationID"]).to_ascii_lowercase();
    let profile = text(root, &["ProfileID"]).to_ascii_lowercase();
    let format = if customization.contains("peppol.eu") || profile.contains("peppol.eu") {
        "Peppol BIS 3.0"
    } else if customization.contains("xrechnung") {
        "XRechnung"
    } else {
        "UBL"
    };
    let party = |path: &str| {
        let Some(p) = at(root, path).and_then(|p| at(p, "Party")) else {
            return Party::default();
        };
        let where_is = at(p, "PostalAddress").or_else(|| at(p, "PhysicalLocation/Address"));
        let endpoint = at(p, "EndpointID").map_or(String::new(), |ep| {
            let val = text_of(ep);
            match ep
                .attribute("schemeID")
                .filter(|s| !s.is_empty() && !val.is_empty())
            {
                Some(scheme) => format!("{scheme}:{val}"),
                None => val,
            }
        });
        Party {
            name: text(
                p,
                &[
                    "PartyLegalEntity/RegistrationName",
                    "PartyTaxScheme/RegistrationName",
                    "PartyName/Name",
                ],
            ),
            tax_id: text(
                p,
                &[
                    "PartyTaxScheme/CompanyID",
                    "PartyLegalEntity/CompanyID",
                    "PartyIdentification/ID",
                ],
            ),
            address: where_is.map_or(String::new(), |a| {
                let town = join(&[text(a, &["PostalZone"]), text(a, &["CityName"])], " ");
                let country = text(a, &["Country/IdentificationCode"]);
                join(
                    &[text(a, &["StreetName", "AddressLine/Line"]), town, country],
                    ", ",
                )
            }),
            endpoint,
        }
    };
    let taxes = |name: &'static str| {
        let mut out = Vec::new();
        for total in all(root, name) {
            // The same tax may be repeated in the currency of the tax office.
            let own = at(total, "TaxAmount").and_then(|a| a.attribute("currencyID"));
            if own.is_some_and(|c| !currency.is_empty() && c != currency) {
                continue;
            }
            let before = out.len();
            for part in all(total, "TaxSubtotal") {
                let Some(amount) = number(part, &["TaxAmount"]) else {
                    continue;
                };
                let name = text(
                    part,
                    &["TaxCategory/TaxScheme/Name", "TaxCategory/TaxScheme/ID"],
                );
                let percent = number(part, &["TaxCategory/Percent", "Percent"]);
                out.push((rate(&name, percent), amount));
            }
            if out.len() == before
                && let Some(amount) = number(total, &["TaxAmount"])
            {
                out.push((String::new(), amount));
            }
        }
        out
    };
    let lines = root
        .children()
        .filter(|c| {
            matches!(
                c.tag_name().name(),
                "InvoiceLine" | "CreditNoteLine" | "DebitNoteLine"
            )
        })
        .map(|l| {
            let per = number(l, &["Price/BaseQuantity"])
                .filter(|q| *q != 0.0)
                .unwrap_or(1.0);
            Line {
                what: text(l, &["Item/Name", "Item/Description"]),
                quantity: number(
                    l,
                    &["InvoicedQuantity", "CreditedQuantity", "DebitedQuantity"],
                ),
                price: number(l, &["Price/PriceAmount"]).map(|p| p / per),
                total: number(l, &["LineExtensionAmount"]),
            }
        })
        .collect();
    let sums = at(root, "LegalMonetaryTotal").or_else(|| at(root, "RequestedMonetaryTotal"));
    let sum = |name: &str| sums.and_then(|s| number(s, &[name]));
    let payable = sum("PayableAmount");
    Bill {
        format,
        credit: root.tag_name().name() == "CreditNote" || text(root, &["InvoiceTypeCode"]) == "381",
        number: text(root, &["ID"]),
        date: date(&text(root, &["IssueDate"])),
        due: date(&text(root, &["DueDate", "PaymentMeans/PaymentDueDate"])),
        seller: party("AccountingSupplierParty"),
        buyer: party("AccountingCustomerParty"),
        lines,
        base: sum("TaxExclusiveAmount").or(sum("LineExtensionAmount")),
        taxes: taxes("TaxTotal"),
        withheld: taxes("WithholdingTaxTotal"),
        total: sum("TaxInclusiveAmount").or(payable),
        payable,
        account: text(root, &["PaymentMeans/PayeeFinancialAccount/ID"]),
        buyer_ref: text(root, &["BuyerReference"]),
        order_ref: text(root, &["OrderReference/ID"]),
        payment_ref: text(root, &["PaymentMeans/PaymentID"]),
        notes: all(root, "Note").map(text_of).collect(),
        id: text(root, &["UUID"]),
        currency,
        signature: None,
    }
}

fn text_of(node: Node) -> String {
    node.text()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// UN/CEFACT: Factur-X, ZUGFeRD and XRechnung.
fn cii(root: Node) -> Option<Bill> {
    let head = at(root, "ExchangedDocument")?;
    let deal = at(root, "SupplyChainTradeTransaction")?;
    let agreement = at(deal, "ApplicableHeaderTradeAgreement")?;
    let paid = at(deal, "ApplicableHeaderTradeSettlement")?;
    let guideline = text(
        root,
        &["ExchangedDocumentContext/GuidelineSpecifiedDocumentContextParameter/ID"],
    )
    .to_ascii_lowercase();
    let format = if guideline.contains("factur-x") || guideline.contains("zugferd") {
        "Factur-X"
    } else if guideline.contains("xrechnung") {
        "XRechnung"
    } else if guideline.contains("peppol") {
        "Peppol BIS 3.0"
    } else {
        "CII"
    };
    let party = |name: &str| {
        at(agreement, name).map_or(Party::default(), |p| {
            let vat = all(p, "SpecifiedTaxRegistration")
                .filter_map(|r| at(r, "ID"))
                .find(|id| id.attribute("schemeID") == Some("VA"));
            let a = |n: &str| text(p, &[&format!("PostalTradeAddress/{n}")]);
            let endpoint = at(p, "URIUniversalCommunication/URIID").map_or(String::new(), |ep| {
                let val = text_of(ep);
                match ep
                    .attribute("schemeID")
                    .filter(|s| !s.is_empty() && !val.is_empty())
                {
                    Some(scheme) => format!("{scheme}:{val}"),
                    None => val,
                }
            });
            Party {
                name: text(p, &["Name"]),
                tax_id: vat.map_or_else(
                    || {
                        text(
                            p,
                            &[
                                "SpecifiedTaxRegistration/ID",
                                "SpecifiedLegalOrganization/ID",
                            ],
                        )
                    },
                    text_of,
                ),
                address: join(
                    &[
                        a("LineOne"),
                        join(&[a("PostcodeCode"), a("CityName")], " "),
                        a("CountryID"),
                    ],
                    ", ",
                ),
                endpoint,
            }
        })
    };
    let sums = at(paid, "SpecifiedTradeSettlementHeaderMonetarySummation")?;
    let taxes = all(paid, "ApplicableTradeTax").filter_map(|t| {
        let name = rate(
            &text(t, &["TypeCode"]),
            number(t, &["RateApplicablePercent"]),
        );
        Some((name, number(t, &["CalculatedAmount"])?))
    });
    let lines = all(deal, "IncludedSupplyChainTradeLineItem").map(|l| {
        let price = at(l, "SpecifiedLineTradeAgreement/NetPriceProductTradePrice");
        let per = price.and_then(|p| number(p, &["BasisQuantity"])).filter(|q| *q != 0.0).unwrap_or(1.0);
        Line {
            what: text(l, &["SpecifiedTradeProduct/Name"]),
            quantity: number(l, &["SpecifiedLineTradeDelivery/BilledQuantity"]),
            price: price.and_then(|p| number(p, &["ChargeAmount"])).map(|p| p / per),
            total: number(
                l,
                &["SpecifiedLineTradeSettlement/SpecifiedTradeSettlementLineMonetarySummation/LineTotalAmount"],
            ),
        }
    });
    let total = number(sums, &["GrandTotalAmount"]);
    Some(Bill {
        format,
        credit: text(head, &["TypeCode"]) == "381",
        number: text(head, &["ID"]),
        date: date(&text(head, &["IssueDateTime/DateTimeString"])),
        due: date(&text(
            paid,
            &["SpecifiedTradePaymentTerms/DueDateDateTime/DateTimeString"],
        )),
        currency: text(paid, &["InvoiceCurrencyCode"]),
        seller: party("SellerTradeParty"),
        buyer: party("BuyerTradeParty"),
        lines: lines.collect(),
        base: number(sums, &["TaxBasisTotalAmount"]),
        taxes: taxes.collect(),
        withheld: Vec::new(),
        payable: number(sums, &["DuePayableAmount"]),
        total,
        account: text(
            paid,
            &["SpecifiedTradeSettlementPaymentMeans/PayeePartyCreditorFinancialAccount/IBANID"],
        ),
        buyer_ref: text(agreement, &["BuyerReference"]),
        order_ref: text(
            agreement,
            &["BuyerOrderReferencedDocument/IssuerAssignedID"],
        ),
        payment_ref: text(paid, &["PaymentReference"]),
        notes: all(head, "IncludedNote")
            .map(|n| text(n, &["Content"]))
            .collect(),
        id: String::new(),
        signature: None,
    })
}

/// Mexico.
fn cfdi(root: Node) -> Bill {
    // Version 3.2 wrote them in lower case.
    let get = |n: Node, name: &str| {
        let found = n.attributes().find(|a| a.name().eq_ignore_ascii_case(name));
        found.map_or(String::new(), |a| a.value().trim().to_owned())
    };
    let party = |name: &str| {
        at(root, name).map_or(Party::default(), |p| Party {
            name: get(p, "Nombre"),
            tax_id: get(p, "Rfc"),
            address: get(p, "DomicilioFiscalReceptor"),
            endpoint: String::new(),
        })
    };
    let taxes = |list: &str, item: &'static str| -> Vec<(String, f64)> {
        let Some(list) = at(root, list) else {
            return Vec::new();
        };
        let taxes = all(list, item).filter_map(|t| {
            let code = get(t, "Impuesto");
            let name = match code.as_str() {
                "001" => "ISR",
                "002" => "IVA",
                "003" => "IEPS",
                other => other,
            };
            let percent = parse(&get(t, "TasaOCuota")).map(|r| r * 100.0);
            Some((
                rate(name, percent.or(parse(&get(t, "tasa")))),
                parse(&get(t, "Importe"))?,
            ))
        });
        taxes.collect()
    };
    let lines = at(root, "Conceptos")
        .into_iter()
        .flat_map(|c| all(c, "Concepto"))
        .map(|c| Line {
            what: get(c, "Descripcion"),
            quantity: parse(&get(c, "Cantidad")),
            price: parse(&get(c, "ValorUnitario")),
            total: parse(&get(c, "Importe")),
        });
    let discount = parse(&get(root, "Descuento")).unwrap_or(0.0);
    let stamp = at(root, "Complemento/TimbreFiscalDigital");
    let kind = get(root, "TipoDeComprobante").to_lowercase();
    Bill {
        format: "CFDI",
        credit: kind == "e" || kind == "egreso",
        number: join(&[get(root, "Serie"), get(root, "Folio")], " "),
        date: date(&get(root, "Fecha")),
        currency: get(root, "Moneda"),
        seller: party("Emisor"),
        buyer: party("Receptor"),
        lines: lines.collect(),
        base: parse(&get(root, "SubTotal")).map(|s| s - discount),
        taxes: taxes("Impuestos/Traslados", "Traslado"),
        withheld: taxes("Impuestos/Retenciones", "Retencion"),
        total: parse(&get(root, "Total")),
        id: stamp.map_or(String::new(), |s| get(s, "UUID")),
        ..Default::default()
    }
}

/// Spain. A file may have several invoices.
fn facturae(root: Node) -> Vec<Bill> {
    let party = |name: &str| {
        let Some(p) = at(root, "Parties").and_then(|p| at(p, name)) else {
            return Party::default();
        };
        let Some(who) = at(p, "LegalEntity").or_else(|| at(p, "Individual")) else {
            return Party::default();
        };
        let person = join(
            &["Name", "FirstSurname", "SecondSurname"].map(|n| text(who, &[n])),
            " ",
        );
        let company = text(who, &["CorporateName"]);
        let a = at(who, "AddressInSpain").or_else(|| at(who, "OverseasAddress"));
        Party {
            name: if company.is_empty() { person } else { company },
            tax_id: text(p, &["TaxIdentification/TaxIdentificationNumber"]),
            address: a.map_or(String::new(), |a| {
                let town = join(
                    &[
                        text(a, &["PostCode"]),
                        text(a, &["Town", "PostCodeAndTown"]),
                    ],
                    " ",
                );
                join(&[text(a, &["Address"]), town, text(a, &["Province"])], ", ")
            }),
            endpoint: String::new(),
        }
    };
    let taxes = |bill: Node, list: &str| -> Vec<(String, f64)> {
        let Some(list) = at(bill, list) else {
            return Vec::new();
        };
        let taxes = all(list, "Tax").filter_map(|t| {
            let code = text(t, &["TaxTypeCode"]);
            let name = match code.as_str() {
                "01" => "IVA",
                "02" => "IPSI",
                "03" => "IGIC",
                "04" => "IRPF",
                other => other,
            };
            Some((
                rate(name, number(t, &["TaxRate"])),
                number(t, &["TaxAmount/TotalAmount"])?,
            ))
        });
        taxes.collect()
    };
    let bills = at(root, "Invoices")
        .into_iter()
        .flat_map(|i| all(i, "Invoice"));
    let bills = bills.map(|b| {
        let lines = at(b, "Items")
            .into_iter()
            .flat_map(|i| all(i, "InvoiceLine"))
            .map(|l| Line {
                what: text(l, &["ItemDescription"]),
                quantity: number(l, &["Quantity"]),
                price: number(l, &["UnitPriceWithoutTax"]),
                total: number(l, &["GrossAmount", "TotalCost"]),
            });
        let series = text(b, &["InvoiceHeader/InvoiceSeriesCode"]);
        let class = text(b, &["InvoiceHeader/InvoiceClass"]);
        Bill {
            format: "Facturae",
            credit: matches!(class.as_str(), "OR" | "CR"),
            number: join(&[series, text(b, &["InvoiceHeader/InvoiceNumber"])], " "),
            date: date(&text(b, &["InvoiceIssueData/IssueDate"])),
            due: date(&text(b, &["PaymentDetails/Installment/InstallmentDueDate"])),
            currency: text(b, &["InvoiceIssueData/InvoiceCurrencyCode"]),
            seller: party("SellerParty"),
            buyer: party("BuyerParty"),
            lines: lines.collect(),
            base: number(b, &["InvoiceTotals/TotalGrossAmountBeforeTaxes"]),
            taxes: taxes(b, "TaxesOutputs"),
            withheld: taxes(b, "TaxesWithheld"),
            total: number(b, &["InvoiceTotals/InvoiceTotal"]),
            payable: number(b, &["InvoiceTotals/TotalExecutableAmount"]),
            account: text(b, &["PaymentDetails/Installment/AccountToBeCredited/IBAN"]),
            order_ref: text(b, &["Items/InvoiceLine/ReceiverTransactionReference"]),
            notes: vec![text(b, &["AdditionalData/InvoiceAdditionalInformation"])],
            ..Default::default()
        }
    });
    bills.collect()
}

/// Italy. A file may have several invoices.
fn fattura(root: Node) -> Vec<Bill> {
    let party = |name: &str| {
        let Some(p) = at(root, "FatturaElettronicaHeader").and_then(|h| at(h, name)) else {
            return Party::default();
        };
        let who = |n: &str| text(p, &[&format!("DatiAnagrafici/{n}")]);
        let company = who("Anagrafica/Denominazione");
        let vat = format!(
            "{}{}",
            who("IdFiscaleIVA/IdPaese"),
            who("IdFiscaleIVA/IdCodice")
        );
        let a = |n: &str| text(p, &[&format!("Sede/{n}")]);
        Party {
            name: if company.is_empty() {
                join(&[who("Anagrafica/Nome"), who("Anagrafica/Cognome")], " ")
            } else {
                company
            },
            tax_id: if vat.is_empty() {
                who("CodiceFiscale")
            } else {
                vat
            },
            address: join(
                &[
                    join(&[a("Indirizzo"), a("NumeroCivico")], " "),
                    join(&[a("CAP"), a("Comune")], " "),
                    a("Nazione"),
                ],
                ", ",
            ),
            endpoint: String::new(),
        }
    };
    let bills = all(root, "FatturaElettronicaBody").map(|b| {
        let goods = at(b, "DatiBeniServizi");
        let lines = goods
            .into_iter()
            .flat_map(|g| all(g, "DettaglioLinee"))
            .map(|l| Line {
                what: text(l, &["Descrizione"]),
                quantity: number(l, &["Quantita"]),
                price: number(l, &["PrezzoUnitario"]),
                total: number(l, &["PrezzoTotale"]),
            });
        let sums: Vec<Node> = goods
            .into_iter()
            .flat_map(|g| all(g, "DatiRiepilogo"))
            .collect();
        let taxes: Vec<_> = sums
            .iter()
            .filter_map(|s| {
                Some((
                    rate("IVA", number(*s, &["AliquotaIVA"])),
                    number(*s, &["Imposta"])?,
                ))
            })
            .collect();
        let base: f64 = sums
            .iter()
            .filter_map(|s| number(*s, &["ImponibileImporto"]))
            .sum();
        let head = "DatiGenerali/DatiGeneraliDocumento";
        let get = |n: &str| text(b, &[&format!("{head}/{n}")]);
        let withheld = parse(&get("DatiRitenuta/ImportoRitenuta"));
        let sum = base + taxes.iter().map(|t| t.1).sum::<f64>();
        Bill {
            format: "FatturaPA",
            credit: get("TipoDocumento") == "TD04",
            number: get("Numero"),
            date: date(&get("Data")),
            due: date(&text(
                b,
                &["DatiPagamento/DettaglioPagamento/DataScadenzaPagamento"],
            )),
            currency: get("Divisa"),
            seller: party("CedentePrestatore"),
            buyer: party("CessionarioCommittente"),
            lines: lines.collect(),
            base: (!sums.is_empty()).then_some(base),
            taxes,
            withheld: withheld
                .map(|w| ("Ritenuta".to_owned(), w))
                .into_iter()
                .collect(),
            total: parse(&get("ImportoTotaleDocumento")).or((!sums.is_empty()).then_some(sum)),
            payable: number(b, &["DatiPagamento/DettaglioPagamento/ImportoPagamento"]),
            account: text(b, &["DatiPagamento/DettaglioPagamento/IBAN"]),
            notes: vec![get("Causale")],
            ..Default::default()
        }
    });
    bills.collect()
}

/// Poland.
fn ksef(root: Node) -> Option<Bill> {
    let fa = at(root, "Fa")?;
    let party = |name: &str| {
        at(root, name).map_or(Party::default(), |p| Party {
            name: text(p, &["DaneIdentyfikacyjne/Nazwa"]),
            tax_id: text(
                p,
                &["DaneIdentyfikacyjne/NIP", "DaneIdentyfikacyjne/NrVatUE"],
            ),
            address: join(
                &[text(p, &["Adres/AdresL1"]), text(p, &["Adres/AdresL2"])],
                ", ",
            ),
            endpoint: String::new(),
        })
    };
    // The net and the tax of each rate have a number at the end of their name.
    let of = |start: &str| -> Vec<(String, f64)> {
        let found = fa.children().filter(|c| c.is_element()).filter_map(|c| {
            let n = c.tag_name().name().strip_prefix(start)?;
            // `P_14_1W` is the same in another currency.
            n.bytes()
                .all(|b| b.is_ascii_digit() || b == b'_')
                .then_some(())?;
            Some((n.to_owned(), parse(c.text()?)?))
        });
        found.collect()
    };
    let nets = of("P_13_");
    let taxes = of("P_14_")
        .into_iter()
        .filter(|t| t.1 != 0.0)
        .map(|(n, amount)| {
            let percent = match n.as_str() {
                "1" => Some(23.0),
                "2" => Some(8.0),
                "3" => Some(5.0),
                _ => None,
            };
            (rate("VAT", percent), amount)
        });
    let lines = all(fa, "FaWiersz").map(|l| Line {
        what: text(l, &["P_7"]),
        quantity: number(l, &["P_8B"]),
        price: number(l, &["P_9A", "P_9B"]),
        total: number(l, &["P_11", "P_11A"]),
    });
    Some(Bill {
        format: "KSeF",
        credit: text(fa, &["RodzajFaktury"]).starts_with("KOR"),
        number: text(fa, &["P_2"]),
        date: date(&text(fa, &["P_1"])),
        due: date(&text(fa, &["Platnosc/TerminPlatnosci/Termin"])),
        currency: text(fa, &["KodWaluty"]),
        seller: party("Podmiot1"),
        buyer: party("Podmiot2"),
        lines: lines.collect(),
        base: (!nets.is_empty()).then(|| nets.iter().map(|n| n.1).sum()),
        taxes: taxes.collect(),
        total: number(fa, &["P_15"]),
        account: text(fa, &["Platnosc/RachunekBankowy/NrRB"]),
        ..Default::default()
    })
}

/// The text of an XML file, in the encoding it says.
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |f: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| f(*c))
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, ..] => return utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => return utf16(u16::from_be_bytes),
        _ => {}
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_owned();
    }
    // Windows-1252, and Latin-1 with it.
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    let char_of = |b: &u8| match b {
        0x80..=0x9F => HIGH[usize::from(b - 0x80)],
        _ => char::from(*b),
    };
    bytes.iter().map(char_of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(xml: &str) -> Bill {
        let mut bills = read(xml);
        assert_eq!(bills.len(), 1);
        bills.remove(0)
    }

    fn tax(name: &str, amount: f64) -> (String, f64) {
        (name.to_owned(), amount)
    }

    #[test]
    fn spain() {
        let b = one(include_str!("../tests/facturae.xml"));
        assert_eq!(
            (b.format, b.number.as_str(), b.credit),
            ("Facturae", "A 118", false)
        );
        assert_eq!(
            (b.date.as_str(), b.due.as_str()),
            ("2026-03-31", "2026-04-30")
        );
        assert_eq!(b.seller.name, "Talleres Núñez, S.L.");
        assert_eq!(b.buyer.name, "Ana García Peña");
        assert_eq!(b.seller.address, "Calle Mayor 5, 28013 Madrid, Madrid");
        assert_eq!(b.taxes, [tax("IVA 21 %", 210.0)]);
        assert_eq!(b.withheld, [tax("IRPF 15 %", 150.0)]);
        assert_eq!(
            (b.base, b.total, b.payable),
            (Some(1000.0), Some(1060.0), Some(1060.0))
        );
        assert_eq!(b.lines.len(), 2);
        assert_eq!(
            (b.lines[0].quantity, b.lines[0].price, b.lines[0].total),
            (Some(4.0), Some(150.0), Some(600.0))
        );
    }

    #[test]
    fn ubl_also_inside_another_document() {
        let xml = r#"<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2" xmlns:a="urn:a" xmlns:b="urn:b">
            <b:ID>SETP-9</b:ID><b:UUID>cufe</b:UUID><b:IssueDate>2026-02-01</b:IssueDate><b:Note>Thanks</b:Note>
            <b:DocumentCurrencyCode>COP</b:DocumentCurrencyCode>
            <a:AccountingSupplierParty><a:Party><a:PartyTaxScheme><b:RegistrationName>Café SAS</b:RegistrationName><b:CompanyID>900</b:CompanyID></a:PartyTaxScheme></a:Party></a:AccountingSupplierParty>
            <a:TaxTotal><b:TaxAmount currencyID="COP">19</b:TaxAmount><a:TaxSubtotal><b:TaxAmount>19</b:TaxAmount><a:TaxCategory><b:Percent>19.00</b:Percent><a:TaxScheme><b:ID>01</b:ID><b:Name>IVA</b:Name></a:TaxScheme></a:TaxCategory></a:TaxSubtotal></a:TaxTotal>
            <a:TaxTotal><b:TaxAmount currencyID="USD">0.01</b:TaxAmount></a:TaxTotal>
            <a:LegalMonetaryTotal><b:TaxExclusiveAmount>100</b:TaxExclusiveAmount><b:TaxInclusiveAmount>119</b:TaxInclusiveAmount><b:PayableAmount>119</b:PayableAmount></a:LegalMonetaryTotal>
            <a:InvoiceLine><b:InvoicedQuantity>20</b:InvoicedQuantity><b:LineExtensionAmount>100</b:LineExtensionAmount><a:Item><b:Description>Coffee</b:Description></a:Item><a:Price><b:PriceAmount>50</b:PriceAmount><b:BaseQuantity>10</b:BaseQuantity></a:Price></a:InvoiceLine>
          </Invoice>"#;
        let b = one(xml);
        assert_eq!(
            (
                b.seller.name.as_str(),
                b.seller.tax_id.as_str(),
                b.id.as_str()
            ),
            ("Café SAS", "900", "cufe")
        );
        assert_eq!(b.taxes, [tax("IVA 19 %", 19.0)]);
        assert_eq!((b.lines[0].price, b.total), (Some(5.0), Some(119.0)));
        let outer = format!(
            "<AttachedDocument><Attachment><ExternalReference><Description><![CDATA[{xml}]]></Description></ExternalReference></Attachment></AttachedDocument>"
        );
        assert_eq!(one(&outer), b);
    }

    #[test]
    fn mexico() {
        let b = one(
            r#"<cfdi:Comprobante xmlns:cfdi="http://www.sat.gob.mx/cfd/4" Serie="F" Folio="7" Fecha="2026-01-15T10:00:00" SubTotal="110.00" Descuento="10.00" Moneda="MXN" Total="106.00" TipoDeComprobante="E">
            <cfdi:Emisor Rfc="AAA010101AAA" Nombre="Tienda"/><cfdi:Receptor Rfc="XAXX010101000" Nombre="Luz" DomicilioFiscalReceptor="06000"/>
            <cfdi:Conceptos><cfdi:Concepto Cantidad="2" Descripcion="Silla" ValorUnitario="55" Importe="110"/></cfdi:Conceptos>
            <cfdi:Impuestos><cfdi:Retenciones><cfdi:Retencion Impuesto="001" Importe="10.00"/></cfdi:Retenciones><cfdi:Traslados><cfdi:Traslado Impuesto="002" TasaOCuota="0.160000" Importe="16.00"/></cfdi:Traslados></cfdi:Impuestos>
            <cfdi:Complemento><t:TimbreFiscalDigital xmlns:t="urn:t" UUID="AB-1"/></cfdi:Complemento></cfdi:Comprobante>"#,
        );
        assert!(b.credit);
        assert_eq!(
            (b.number.as_str(), b.date.as_str(), b.id.as_str()),
            ("F 7", "2026-01-15", "AB-1")
        );
        assert_eq!((b.base, b.total), (Some(100.0), Some(106.0)));
        assert_eq!(
            (b.taxes, b.withheld),
            (vec![tax("IVA 16 %", 16.0)], vec![tax("ISR", 10.0)])
        );
    }

    #[test]
    fn factur_x() {
        let b = one(include_str!("../tests/factur-x.xml"));
        assert_eq!(
            (b.number.as_str(), b.date.as_str(), b.due.as_str()),
            ("R-2026-5", "2026-03-05", "2026-04-04")
        );
        assert_eq!(
            (b.seller.tax_id.as_str(), b.buyer.name.as_str()),
            ("DE123456789", "Käufer AG")
        );
        assert_eq!(b.taxes, [tax("VAT 19 %", 19.0)]);
        assert_eq!(
            (b.base, b.total, b.payable),
            (Some(100.0), Some(119.0), Some(69.0))
        );
        assert_eq!(
            (b.lines[0].quantity, b.lines[0].price),
            (Some(2.0), Some(50.0))
        );
    }

    #[test]
    fn italy_and_poland() {
        let b = one(
            r#"<p:FatturaElettronica xmlns:p="urn:x"><FatturaElettronicaHeader><CedentePrestatore><DatiAnagrafici><IdFiscaleIVA><IdPaese>IT</IdPaese><IdCodice>01</IdCodice></IdFiscaleIVA><Anagrafica><Nome>Ada</Nome><Cognome>Rossi</Cognome></Anagrafica></DatiAnagrafici></CedentePrestatore></FatturaElettronicaHeader>
            <FatturaElettronicaBody><DatiGenerali><DatiGeneraliDocumento><TipoDocumento>TD04</TipoDocumento><Divisa>EUR</Divisa><Data>2026-05-02</Data><Numero>3/A</Numero></DatiGeneraliDocumento></DatiGenerali>
            <DatiBeniServizi><DettaglioLinee><Descrizione>Vino</Descrizione><Quantita>6.00</Quantita><PrezzoUnitario>10</PrezzoUnitario><PrezzoTotale>60</PrezzoTotale></DettaglioLinee><DatiRiepilogo><AliquotaIVA>22.00</AliquotaIVA><ImponibileImporto>60</ImponibileImporto><Imposta>13.20</Imposta></DatiRiepilogo></DatiBeniServizi></FatturaElettronicaBody></p:FatturaElettronica>"#,
        );
        assert_eq!(
            (b.seller.name.as_str(), b.seller.tax_id.as_str(), b.credit),
            ("Ada Rossi", "IT01", true)
        );
        assert_eq!((b.base, b.total), (Some(60.0), Some(73.2)));
        let b = one(
            r#"<Faktura xmlns="http://crd.gov.pl/wzor/2025/06/25/13775/"><Podmiot1><DaneIdentyfikacyjne><NIP>111</NIP><Nazwa>Sklep</Nazwa></DaneIdentyfikacyjne></Podmiot1>
            <Fa><KodWaluty>PLN</KodWaluty><P_1>2026-04-01</P_1><P_2>FV/1</P_2><P_13_1>100</P_13_1><P_14_1>23</P_14_1><P_14_1W>5</P_14_1W><P_13_2>50</P_13_2><P_14_2>4</P_14_2><P_15>177</P_15><FaWiersz><P_7>Stół</P_7><P_8B>1</P_8B><P_9A>100</P_9A><P_11>100</P_11></FaWiersz></Fa></Faktura>"#,
        );
        assert_eq!((b.base, b.total), (Some(150.0), Some(177.0)));
        assert_eq!(b.taxes, [tax("VAT 23 %", 23.0), tax("VAT 8 %", 4.0)]);
    }

    #[test]
    fn what_is_not_an_invoice() {
        for xml in [
            "",
            "<a/>",
            "<Invoice xmlns='urn:other'/>",
            "<Faktura/>",
            "not xml",
            "<CrossIndustryInvoice/>",
        ] {
            assert_eq!(read(xml), [], "{xml}");
        }
    }

    #[test]
    fn encodings() {
        assert_eq!(decode(b"\xEF\xBB\xBF<a>\xC3\xB1</a>"), "<a>ñ</a>");
        assert_eq!(decode(b"<a>\xF1\x80</a>"), "<a>ñ€</a>");
        assert_eq!(decode(&[0xFF, 0xFE, b'<', 0, 0xF1, 0]), "<ñ");
    }
}
