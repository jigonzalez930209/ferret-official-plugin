//! Offline cryptographic verification of XMLDSig / XAdES and CFDI invoice signatures.
//!
//! Checks:
//! - XMLDSig / XAdES (`Facturae`, `.xsig`, `UBL` / `Peppol`, `FatturaPA`, `KSeF`):
//!   1. Extracts and parses the embedded X.509 certificate (`subject`, `issuer`, validity dates).
//!   2. Canonicalizes `<SignedInfo>` (W3C C14N / Exclusive C14N) and verifies `<SignatureValue>`
//!      against the certificate's RSA or ECDSA public key via `ring`.
//!   3. Canonicalizes each referenced XML element or whole enveloped document (excluding
//!      `<Signature>`) and verifies its SHA-256 / SHA-384 / SHA-512 / SHA-1 `<DigestValue>`.
//! - CFDI (`Comprobante`):
//!   1. Parses `Certificado` (SAT X.509 certificate) and `TimbreFiscalDigital`.
//!   2. Checks seal consistency (`Sello` vs `SelloCFD`), certificate validity on `Fecha`, and
//!      RSA seal byte length against the certificate public key.
//!   3. Verifies the RSA seal over the original string (3.3 and 4.0 with their complements).

use std::collections::BTreeMap;

use base64::Engine as _;
use ring::digest;
use ring::signature::{self, UnparsedPublicKey, VerificationAlgorithm};
use roxmltree::{Document, Node};
use x509_parser::der_parser::oid::Oid;
use x509_parser::oid_registry::{OID_X509_COMMON_NAME, OID_X509_ORGANIZATION_NAME};
use x509_parser::prelude::*;

/// OID 2.5.4.5 (`serialNumber`) and 2.5.4.97 (`organizationIdentifier`), where European and
/// Latin American tax certificates store the NIF / VAT / RFC of the signer.
const OID_SERIAL_NUMBER: &[u64] = &[2, 5, 4, 5];
const OID_ORG_IDENTIFIER: &[u64] = &[2, 5, 4, 97];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureState {
    /// Cryptographic signature and document digest verified against the embedded certificate.
    Verified,
    /// CFDI seal and stamp that agree, of a version or with a complement whose original string
    /// is not known here.
    Sealed,
    /// Signature or digest did not match, or the certificate/seal is malformed.
    Invalid,
    /// Signed in a way this plugin cannot check: it says nothing about the invoice.
    Unchecked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureReport {
    pub state: SignatureState,
    pub signer: String,
    pub signer_id: String,
    pub issuer: String,
    pub valid_from: String,
    pub valid_until: String,
    pub signed_at: String,
    pub cert_valid_on_date: Option<bool>,
    pub algorithm: &'static str,
    pub reason: Option<&'static str>,
}

impl SignatureReport {
    pub fn short_label(&self, lang: &str) -> &'static str {
        match (self.state, lang) {
            (SignatureState::Verified, "es") => "Verificada (offline)",
            (SignatureState::Verified, _) => "Verified (offline)",
            (SignatureState::Sealed, "es") => "Sellada (CFDI)",
            (SignatureState::Sealed, _) => "Sealed (CFDI)",
            (SignatureState::Invalid, "es") => "No válida / alterada",
            (SignatureState::Invalid, _) => "Invalid / tampered",
            (SignatureState::Unchecked, "es") => "Firmada, sin comprobar",
            (SignatureState::Unchecked, _) => "Signed, not checked",
        }
    }

    pub fn reason_text(&self, lang: &str) -> Option<&'static str> {
        match (self.reason?, lang) {
            ("digest-mismatch", "es") => {
                Some("El contenido de la factura cambió después de firmarse.")
            }
            ("digest-mismatch", _) => Some("The invoice content was modified after it was signed."),
            ("bad-signature", "es") => {
                Some("El valor criptográfico de la firma no corresponde al certificado.")
            }
            ("bad-signature", _) => {
                Some("The cryptographic signature value does not match the certificate.")
            }
            ("missing-certificate", "es") => {
                Some("La firma no incluye un certificado X.509 legible.")
            }
            ("missing-certificate", _) => {
                Some("The signature does not include a readable X.509 certificate.")
            }
            ("seal-mismatch", "es") => {
                Some("El sello del comprobante CFDI no coincide con el timbre o certificado.")
            }
            ("seal-mismatch", _) => Some("The CFDI seal does not match the stamp or certificate."),
            ("not-covered", "es") => {
                Some("La firma no cubre toda la factura: lo que se ve puede no ser lo firmado.")
            }
            ("not-covered", _) => Some(
                "The signature does not cover the whole invoice: what you see may not be what was signed.",
            ),
            (_, "es") => Some("Este complemento no sabe comprobar este tipo de firma."),
            (_, _) => Some("This plugin cannot check this kind of signature."),
        }
    }
}

struct CertMeta {
    signer: String,
    signer_id: String,
    issuer: String,
    valid_from: String,
    valid_until: String,
    public_key: Vec<u8>,
}

/// Checks an XML document for an XMLDSig / XAdES `<Signature>` or CFDI `Sello`.
pub fn inspect(doc: &Document<'_>, bill_date: &str) -> Option<SignatureReport> {
    let root = doc.root_element();
    if root.tag_name().name() == "Comprobante" {
        return inspect_cfdi(root, bill_date);
    }
    let sig_node = doc.descendants().find(|n| {
        n.is_element()
            && n.tag_name().name() == "Signature"
            && n.tag_name()
                .namespace()
                .is_none_or(|ns| ns.contains("xmldsig"))
    })?;
    Some(verify_xmldsig(doc, sig_node, bill_date))
}

fn inspect_cfdi(root: Node<'_, '_>, bill_date: &str) -> Option<SignatureReport> {
    let get = |node: Node<'_, '_>, name: &str| {
        node.attributes()
            .find(|a| a.name().eq_ignore_ascii_case(name))
            .map(|a| a.value().trim().to_owned())
            .unwrap_or_default()
    };
    let sello = get(root, "Sello");
    let cert_b64 = get(root, "Certificado");
    let stamp = root
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "TimbreFiscalDigital");
    if sello.is_empty() && cert_b64.is_empty() && stamp.is_none() {
        return None;
    }

    let signed_at = stamp
        .map(|s| short_date(&get(s, "FechaTimbrado")))
        .unwrap_or_default();
    let Some(cert_der) = decode_b64(&cert_b64) else {
        return Some(invalid_report(signed_at, "CFDI RSA", "missing-certificate"));
    };
    let Some(cert) = parse_cert(&cert_der) else {
        return Some(invalid_report(signed_at, "CFDI RSA", "missing-certificate"));
    };
    let Some(seal_bytes) = decode_b64(&sello) else {
        return Some(cert_invalid(cert, signed_at, "CFDI RSA", "seal-mismatch"));
    };
    if seal_bytes.len() < 128 {
        return Some(cert_invalid(cert, signed_at, "CFDI RSA", "seal-mismatch"));
    }
    if let Some(st) = stamp {
        let sello_cfd = get(st, "SelloCFD");
        if !sello_cfd.is_empty() && sello_cfd != sello {
            return Some(cert_invalid(cert, signed_at, "CFDI RSA", "seal-mismatch"));
        }
    }
    let ref_date = if signed_at.is_empty() {
        bill_date
    } else {
        &signed_at
    };
    let cert_valid_on_date = check_date_window(ref_date, &cert.valid_from, &cert.valid_until);
    // The seal signs the data of the invoice in the order of the SAT.
    let state = match crate::original::string(root) {
        Some(text) => {
            let how = &signature::RSA_PKCS1_1024_8192_SHA256_FOR_LEGACY_USE_ONLY;
            let key = UnparsedPublicKey::new(how, &cert.public_key);
            if key.verify(text.as_bytes(), &seal_bytes).is_err() {
                return Some(cert_invalid(
                    cert,
                    signed_at,
                    "RSA-SHA256 (CFDI)",
                    "digest-mismatch",
                ));
            }
            SignatureState::Verified
        }
        None => SignatureState::Sealed,
    };
    Some(SignatureReport {
        state,
        signer: cert.signer,
        signer_id: cert.signer_id,
        issuer: cert.issuer,
        valid_from: cert.valid_from,
        valid_until: cert.valid_until,
        signed_at,
        cert_valid_on_date,
        algorithm: "RSA-SHA256 (CFDI)",
        reason: None,
    })
}

fn verify_xmldsig(doc: &Document<'_>, sig_node: Node<'_, '_>, bill_date: &str) -> SignatureReport {
    let signed_at = sig_node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "SigningTime")
        .and_then(|n| n.text())
        .map(short_date)
        .unwrap_or_default();

    let cert_b64 = sig_node
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "X509Certificate")
        .and_then(|n| n.text())
        .unwrap_or("");
    let Some(cert_der) = decode_b64(cert_b64) else {
        return invalid_report(signed_at, "XMLDSig", "missing-certificate");
    };
    let Some(cert) = parse_cert(&cert_der) else {
        return invalid_report(signed_at, "XMLDSig", "missing-certificate");
    };

    let Some(signed_info) = sig_node
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "SignedInfo")
    else {
        return cert_invalid(cert, signed_at, "XMLDSig", "bad-signature");
    };
    let sig_method = child_attr(signed_info, "SignatureMethod", "Algorithm").unwrap_or_default();
    let alg_label = sig_alg_label(&sig_method);
    let c14n_method =
        child_attr(signed_info, "CanonicalizationMethod", "Algorithm").unwrap_or_default();
    let exclusive_si = c14n_method.contains("xml-exc-c14n");
    let inclusive_prefixes_si = inclusive_prefixes_of(signed_info, "CanonicalizationMethod");

    let sig_val_b64 = sig_node
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "SignatureValue")
        .and_then(|n| n.text())
        .unwrap_or("");
    let Some(sig_bytes) = decode_b64(sig_val_b64) else {
        return cert_invalid(cert, signed_at, alg_label, "bad-signature");
    };

    // 1. The signature itself, over the canonical `<SignedInfo>`.
    let Some(algorithms) = algorithms_of(&sig_method, &cert) else {
        return cert_unchecked(cert, signed_at, alg_label, "unsupported");
    };
    let signed = |text: &str| {
        algorithms.iter().any(|a| {
            UnparsedPublicKey::new(*a, &cert.public_key)
                .verify(text.as_bytes(), &sig_bytes)
                .is_ok()
        })
    };
    // Some signers declare one canonical form and write the other.
    if !signed(&canonicalize_subtree(
        signed_info,
        None,
        exclusive_si,
        &inclusive_prefixes_si,
    )) && !signed(&canonicalize_subtree(signed_info, None, !exclusive_si, &[]))
    {
        return cert_invalid(cert, signed_at, alg_label, "bad-signature");
    }

    // 2. The digest of each `<Reference>`. One of them has to cover the invoice: a signature
    // of something else in the file says nothing about it.
    let mut covered = false;
    let mut unsupported = false;
    for reference in signed_info
        .children()
        .filter(|c| c.is_element() && c.tag_name().name() == "Reference")
    {
        let target = match target_of(doc, reference.attribute("URI").unwrap_or("")) {
            Target::Node(node) => node,
            // Such as a policy on the web: there is no network here.
            Target::Outside => continue,
            Target::Missing => return cert_invalid(cert, signed_at, alg_label, "digest-mismatch"),
            Target::Unknown => {
                unsupported = true;
                continue;
            }
        };
        let digest_b64 = reference
            .children()
            .find(|c| c.is_element() && c.tag_name().name() == "DigestValue")
            .and_then(|n| n.text())
            .unwrap_or("");
        let Some(expected) = decode_b64(digest_b64) else {
            return cert_invalid(cert, signed_at, alg_label, "digest-mismatch");
        };
        let digest_alg = child_attr(reference, "DigestMethod", "Algorithm").unwrap_or_default();
        let (Some(digest_alg), Some(transforms)) =
            (digest_of(&digest_alg), reference_transforms(reference))
        else {
            unsupported = true;
            continue;
        };
        let skip = transforms.enveloped.then_some(sig_node);
        let matches = |exclusive: bool, prefixes: &[String]| {
            let text = canonicalize_target(doc, target, skip, exclusive, prefixes);
            digest::digest(digest_alg, text.as_bytes()).as_ref() == expected
        };
        if !matches(transforms.exclusive, &transforms.prefixes)
            && !matches(!transforms.exclusive, &[])
        {
            return cert_invalid(cert, signed_at, alg_label, "digest-mismatch");
        }
        covered |= target == doc.root() || target == doc.root_element();
    }
    if !covered {
        let why = if unsupported {
            "unsupported"
        } else {
            "not-covered"
        };
        return cert_unchecked(cert, signed_at, alg_label, why);
    }

    let ref_date = if signed_at.is_empty() {
        bill_date
    } else {
        &signed_at
    };
    let cert_valid_on_date = check_date_window(ref_date, &cert.valid_from, &cert.valid_until);
    SignatureReport {
        state: SignatureState::Verified,
        signer: cert.signer,
        signer_id: cert.signer_id,
        issuer: cert.issuer,
        valid_from: cert.valid_from,
        valid_until: cert.valid_until,
        signed_at,
        cert_valid_on_date,
        algorithm: alg_label,
        reason: None,
    }
}

fn invalid_report(
    signed_at: String,
    algorithm: &'static str,
    reason: &'static str,
) -> SignatureReport {
    SignatureReport {
        state: SignatureState::Invalid,
        signer: String::new(),
        signer_id: String::new(),
        issuer: String::new(),
        valid_from: String::new(),
        valid_until: String::new(),
        signed_at,
        cert_valid_on_date: None,
        algorithm,
        reason: Some(reason),
    }
}

fn cert_invalid(
    cert: CertMeta,
    signed_at: String,
    algorithm: &'static str,
    reason: &'static str,
) -> SignatureReport {
    SignatureReport {
        state: SignatureState::Invalid,
        signer: cert.signer,
        signer_id: cert.signer_id,
        issuer: cert.issuer,
        valid_from: cert.valid_from,
        valid_until: cert.valid_until,
        signed_at,
        cert_valid_on_date: None,
        algorithm,
        reason: Some(reason),
    }
}

fn cert_unchecked(
    cert: CertMeta,
    signed_at: String,
    algorithm: &'static str,
    reason: &'static str,
) -> SignatureReport {
    SignatureReport {
        state: SignatureState::Unchecked,
        ..cert_invalid(cert, signed_at, algorithm, reason)
    }
}

fn decode_b64(raw: &str) -> Option<Vec<u8>> {
    let cleaned: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return None;
    }
    base64::engine::general_purpose::STANDARD
        .decode(&cleaned)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&cleaned))
        .ok()
}

fn parse_cert(der: &[u8]) -> Option<CertMeta> {
    let (_, cert) = X509Certificate::from_der(der).ok()?;
    let subject = cert.subject();
    let cn = first_attr(subject, &OID_X509_COMMON_NAME);
    let org = first_attr(subject, &OID_X509_ORGANIZATION_NAME);
    let signer = match (cn.is_empty(), org.is_empty()) {
        (false, false) if cn != org => format!("{cn} ({org})"),
        (false, _) => cn,
        (_, false) => org,
        _ => subject.to_string(),
    };
    let signer_id = first_oid_bytes(subject, OID_ORG_IDENTIFIER)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| first_oid_bytes(subject, OID_SERIAL_NUMBER).unwrap_or_default());

    let issuer_name = cert.issuer();
    let icn = first_attr(issuer_name, &OID_X509_COMMON_NAME);
    let iorg = first_attr(issuer_name, &OID_X509_ORGANIZATION_NAME);
    let issuer = if !icn.is_empty() {
        icn
    } else if !iorg.is_empty() {
        iorg
    } else {
        issuer_name.to_string()
    };

    let validity = cert.validity();
    let valid_from = asn1_time_ymd(validity.not_before);
    let valid_until = asn1_time_ymd(validity.not_after);
    let spki = cert.public_key();
    Some(CertMeta {
        signer,
        signer_id,
        issuer,
        valid_from,
        valid_until,
        public_key: spki.subject_public_key.data.to_vec(),
    })
}

fn first_attr(name: &X509Name<'_>, oid: &Oid<'_>) -> String {
    name.iter_by_oid(oid)
        .find_map(|a| a.as_str().ok())
        .unwrap_or("")
        .trim()
        .to_owned()
}

fn first_oid_bytes(name: &X509Name<'_>, arc: &[u64]) -> Option<String> {
    let oid = Oid::from(arc).ok()?;
    Some(first_attr(name, &oid))
}

fn asn1_time_ymd(t: ASN1Time) -> String {
    let dt = t.to_datetime();
    format!("{:04}-{:02}-{:02}", dt.year(), dt.month() as u8, dt.day())
}

fn short_date(s: &str) -> String {
    let digits: String = s.chars().take(10).filter(char::is_ascii_digit).collect();
    if digits.len() == 8 {
        format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..])
    } else {
        String::new()
    }
}

fn check_date_window(date: &str, from: &str, until: &str) -> Option<bool> {
    if date.len() != 10 || from.len() != 10 || until.len() != 10 {
        return None;
    }
    Some(date >= from && date <= until)
}

fn sig_alg_label(uri: &str) -> &'static str {
    let lower = uri.to_ascii_lowercase();
    if lower.contains("rsa-sha256") || lower.contains("sha256withrsa") {
        "RSA-SHA256"
    } else if lower.contains("rsa-sha384") {
        "RSA-SHA384"
    } else if lower.contains("rsa-sha512") {
        "RSA-SHA512"
    } else if lower.contains("rsa-sha1") {
        "RSA-SHA1"
    } else if lower.contains("ecdsa-sha256") {
        "ECDSA-SHA256"
    } else if lower.contains("ecdsa-sha384") {
        "ECDSA-SHA384"
    } else {
        "XMLDSig"
    }
}

/// How to check this kind of signature with the key of `cert`; `None` when it is not known.
fn algorithms_of(
    sig_uri: &str,
    cert: &CertMeta,
) -> Option<Vec<&'static dyn VerificationAlgorithm>> {
    let lower = sig_uri.to_ascii_lowercase();
    // Old certificates have keys of 1024 bits.
    if lower.contains("rsa-sha256") || lower.contains("sha256withrsa") {
        return Some(vec![
            &signature::RSA_PKCS1_1024_8192_SHA256_FOR_LEGACY_USE_ONLY,
        ]);
    }
    if lower.contains("rsa-sha384") {
        return Some(vec![&signature::RSA_PKCS1_2048_8192_SHA384]);
    }
    if lower.contains("rsa-sha512") {
        return Some(vec![
            &signature::RSA_PKCS1_1024_8192_SHA512_FOR_LEGACY_USE_ONLY,
        ]);
    }
    if lower.contains("rsa-sha1") {
        return Some(vec![
            &signature::RSA_PKCS1_1024_8192_SHA1_FOR_LEGACY_USE_ONLY,
        ]);
    }
    // The length of the point tells the curve: 65 bytes in P-256 and 97 in P-384.
    match cert.public_key.len() {
        65 if lower.contains("ecdsa-sha256") => Some(vec![
            &signature::ECDSA_P256_SHA256_FIXED,
            &signature::ECDSA_P256_SHA256_ASN1,
        ]),
        97 if lower.contains("ecdsa-sha384") => Some(vec![
            &signature::ECDSA_P384_SHA384_FIXED,
            &signature::ECDSA_P384_SHA384_ASN1,
        ]),
        _ => None,
    }
}

fn digest_of(alg_uri: &str) -> Option<&'static digest::Algorithm> {
    match alg_uri.rsplit('#').next()?.to_ascii_lowercase().as_str() {
        "sha256" => Some(&digest::SHA256),
        "sha384" => Some(&digest::SHA384),
        "sha512" => Some(&digest::SHA512),
        "sha1" => Some(&digest::SHA1_FOR_LEGACY_USE_ONLY),
        _ => None,
    }
}

enum Target<'a, 'i> {
    Node(Node<'a, 'i>),
    /// Another file or a web address.
    Outside,
    /// An id that is not there, or is there twice.
    Missing,
    /// A way of pointing that is not known here.
    Unknown,
}

fn target_of<'a, 'i>(doc: &'a Document<'i>, uri: &str) -> Target<'a, 'i> {
    let Some(id) = uri.strip_prefix('#') else {
        return if uri.is_empty() {
            Target::Node(doc.root())
        } else {
            Target::Outside
        };
    };
    let id = match id.strip_prefix("xpointer(") {
        None => id,
        Some("/)") => return Target::Node(doc.root()),
        Some(rest) => {
            let inner = rest.strip_prefix("id(").and_then(|r| r.strip_suffix("))"));
            match inner {
                Some(quoted) => quoted.trim_matches(['\'', '"']),
                None => return Target::Unknown,
            }
        }
    };
    let mut found = doc.descendants().filter(|n| {
        n.attributes()
            .any(|a| matches!(a.name(), "Id" | "ID" | "id") && a.value() == id)
    });
    match (found.next(), found.next()) {
        (Some(node), None) => Target::Node(node),
        // With two of them, the signed one may not be the one that is read.
        _ => Target::Missing,
    }
}

fn child_attr(parent: Node<'_, '_>, tag: &str, attr_name: &str) -> Option<String> {
    parent
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == tag)
        .and_then(|c| c.attribute(attr_name))
        .map(ToOwned::to_owned)
}

fn inclusive_prefixes_of(parent: Node<'_, '_>, child_tag: &str) -> Vec<String> {
    let Some(node) = parent
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == child_tag)
    else {
        return Vec::new();
    };
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == "InclusiveNamespaces")
        .and_then(|c| c.attribute("PrefixList"))
        .map(|s| s.split_whitespace().map(ToOwned::to_owned).collect())
        .unwrap_or_default()
}

#[derive(Default)]
struct Transforms {
    enveloped: bool,
    exclusive: bool,
    prefixes: Vec<String>,
}

/// `None` when there is one that is not known: the digest would be of another text.
fn reference_transforms(reference: Node<'_, '_>) -> Option<Transforms> {
    let mut out = Transforms::default();
    let list = reference
        .children()
        .filter(|c| c.tag_name().name() == "Transforms")
        .flat_map(|t| t.children())
        .filter(|c| c.is_element());
    for t in list {
        let alg = t.attribute("Algorithm").unwrap_or("");
        if alg.contains("enveloped-signature") {
            out.enveloped = true;
        } else if alg.contains("xml-exc-c14n") {
            out.exclusive = true;
            let named = t
                .children()
                .filter_map(|c| c.attribute("PrefixList"))
                .flat_map(str::split_whitespace);
            out.prefixes.extend(named.map(ToOwned::to_owned));
        } else if alg.contains("REC-xpath-19991116") && without_signature(t) {
            out.enveloped = true;
        } else if !alg.contains("xml-c14n") {
            return None;
        }
    }
    Some(out)
}

/// The XPath of UBL invoices, which says the same as `enveloped-signature`.
fn without_signature(transform: Node<'_, '_>) -> bool {
    let path: String = transform
        .descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .flat_map(str::chars)
        .filter(|c| !c.is_whitespace())
        .collect();
    let inner = path
        .strip_prefix("not(")
        .and_then(|p| p.strip_suffix(')'))
        .map(|p| p.trim_start_matches('/'));
    inner
        .and_then(|p| p.strip_prefix("ancestor-or-self::"))
        .is_some_and(|name| name.rsplit(':').next() == Some("Signature"))
}

/// The canonical text of a target. That of the whole document has the instructions around the
/// invoice too, such as the style sheet of many Italian ones.
fn canonicalize_target(
    doc: &Document<'_>,
    target: Node<'_, '_>,
    skip: Option<Node<'_, '_>>,
    exclusive: bool,
    prefixes: &[String],
) -> String {
    if target != doc.root() {
        return canonicalize_subtree(target, skip, exclusive, prefixes);
    }
    let mut out = String::new();
    let mut after = false;
    for child in target.children() {
        if child.is_element() {
            out.push_str(&canonicalize_subtree(child, skip, exclusive, prefixes));
            after = true;
        } else if child.is_pi() {
            if after {
                out.push('\n');
            }
            write_instruction(child, &mut out);
            if !after {
                out.push('\n');
            }
        }
    }
    out
}

fn write_instruction(node: Node<'_, '_>, out: &mut String) {
    let Some(pi) = node.pi() else { return };
    out.push_str("<?");
    out.push_str(pi.target);
    if let Some(value) = pi.value.filter(|v| !v.is_empty()) {
        out.push(' ');
        out.push_str(value);
    }
    out.push_str("?>");
}

/// W3C Canonical XML 1.0 / Exclusive XML Canonicalization 1.0 serializer over a `roxmltree` subtree.
pub(crate) fn canonicalize_subtree(
    root: Node<'_, '_>,
    skip: Option<Node<'_, '_>>,
    exclusive: bool,
    inclusive_prefixes: &[String],
) -> String {
    let mut out = String::new();
    let rendered = BTreeMap::new();
    c14n_write(
        root,
        skip,
        exclusive,
        inclusive_prefixes,
        true,
        &rendered,
        &mut out,
    );
    out
}

fn c14n_write(
    node: Node<'_, '_>,
    skip: Option<Node<'_, '_>>,
    exclusive: bool,
    inclusive_prefixes: &[String],
    is_root: bool,
    parent_ns: &BTreeMap<String, String>,
    out: &mut String,
) {
    if skip.is_some_and(|s| s == node) {
        return;
    }
    if node.is_text() {
        if let Some(t) = node.text() {
            escape_text(t, out);
        }
        return;
    }
    if node.is_pi() {
        write_instruction(node, out);
        return;
    }
    if !node.is_element() {
        return;
    }

    let raw_xml = node.document().input_text();
    let elem_qname = element_qname(node, raw_xml);
    let elem_prefix = elem_qname.split_once(':').map_or("", |(p, _)| p).to_owned();
    let elem_ns = node.tag_name().namespace().unwrap_or("").to_owned();

    // Determine in-scope namespaces at this node.
    let in_scope = collect_in_scope_ns(node);
    let mut next_ns = parent_ns.clone();
    let mut to_emit: BTreeMap<String, String> = BTreeMap::new();

    if exclusive {
        let mut needed: Vec<String> = vec![elem_prefix.clone()];
        for attr in node.attributes() {
            let aq = attr_qname(node, attr, raw_xml);
            if let Some((p, _)) = aq.split_once(':')
                && p != "xml"
            {
                needed.push(p.to_owned());
            }
        }
        if is_root {
            for p in inclusive_prefixes {
                needed.push(if p == "#default" {
                    String::new()
                } else {
                    p.clone()
                });
            }
        }
        for prefix in needed {
            let uri = if prefix == elem_prefix {
                elem_ns.clone()
            } else {
                in_scope.get(&prefix).cloned().unwrap_or_default()
            };
            let cur = parent_ns.get(&prefix).map(String::as_str).unwrap_or("");
            if uri != cur {
                to_emit.insert(prefix.clone(), uri.clone());
                next_ns.insert(prefix, uri);
            }
        }
    } else {
        for (prefix, uri) in &in_scope {
            if prefix == "xml" {
                continue;
            }
            let cur = parent_ns.get(prefix).map(String::as_str).unwrap_or("");
            if uri != cur {
                to_emit.insert(prefix.clone(), uri.clone());
                next_ns.insert(prefix.clone(), uri.clone());
            }
        }
        // Default namespace undeclaration (`xmlns=""`) if parent had a non-empty default namespace.
        if !in_scope.contains_key("") && parent_ns.get("").is_some_and(|u| !u.is_empty()) {
            to_emit.insert(String::new(), String::new());
            next_ns.insert(String::new(), String::new());
        }
    }

    out.push('<');
    out.push_str(&elem_qname);

    // 1. Namespace declarations: default `xmlns` first, then `xmlns:prefix` sorted by prefix.
    for (prefix, uri) in &to_emit {
        if prefix.is_empty() {
            out.push_str(" xmlns=\"");
        } else {
            out.push_str(" xmlns:");
            out.push_str(prefix);
            out.push_str("=\"");
        }
        escape_attr(uri, out);
        out.push('"');
    }

    // 2. Attributes sorted by (namespace_uri, local_name).
    let mut attrs: Vec<(String, String, String, &str)> = node
        .attributes()
        .map(|a| {
            let ns = a.namespace().unwrap_or("").to_owned();
            let local = a.name().to_owned();
            let qname = attr_qname(node, a, raw_xml);
            (ns, local, qname, a.value())
        })
        .collect();
    attrs.sort_by(|a, b| (a.0.as_str(), a.1.as_str()).cmp(&(b.0.as_str(), b.1.as_str())));
    for (_, _, qname, val) in attrs {
        out.push(' ');
        out.push_str(&qname);
        out.push_str("=\"");
        escape_attr(val, out);
        out.push('"');
    }
    out.push('>');

    for child in node.children() {
        c14n_write(
            child,
            skip,
            exclusive,
            inclusive_prefixes,
            false,
            &next_ns,
            out,
        );
    }

    out.push_str("</");
    out.push_str(&elem_qname);
    out.push('>');
}

fn collect_in_scope_ns(node: Node<'_, '_>) -> BTreeMap<String, String> {
    let mut chain: Vec<Node<'_, '_>> = node.ancestors().filter(|n| n.is_element()).collect();
    chain.reverse();
    let mut scope = BTreeMap::new();
    for anc in chain {
        for ns in anc.namespaces() {
            let prefix = ns.name().unwrap_or("").to_owned();
            scope.insert(prefix, ns.uri().to_owned());
        }
    }
    scope
}

fn element_qname(node: Node<'_, '_>, raw_xml: &str) -> String {
    let range = node.range();
    if let Some(slice) = raw_xml.get(range.start..range.end)
        && let Some(rest) = slice.strip_prefix('<')
    {
        let name: String = rest
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
            .collect();
        if !name.is_empty() {
            return name;
        }
    }
    node.tag_name().name().to_owned()
}

fn attr_qname(node: Node<'_, '_>, attr: roxmltree::Attribute<'_, '_>, raw_xml: &str) -> String {
    let range = attr.range();
    if let Some(slice) = raw_xml.get(range.start..range.end)
        && let Some((name, _)) = slice.split_once('=')
    {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if let Some(ns_uri) = attr.namespace()
        && let Some(ns) = node
            .ancestors()
            .flat_map(|n| n.namespaces())
            .find(|n| n.uri() == ns_uri && n.name().is_some())
        && let Some(prefix) = ns.name()
    {
        return format!("{prefix}:{}", attr.name());
    }
    attr.name().to_owned()
}

fn escape_text(text: &str, out: &mut String) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                    out.push('\n');
                } else {
                    out.push_str("&#xD;");
                }
            }
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
}

fn escape_attr(val: &str, out: &mut String) {
    for c in val.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#x9;"),
            '\n' => out.push_str("&#xA;"),
            '\r' => out.push_str("&#xD;"),
            other => out.push(other),
        }
    }
}
