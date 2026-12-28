#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! Certificates and public keys: whose they are and whether they are still good.
mod other;

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, read_limited, run_plugin, tr, trn};
use p12_keystore::Pkcs12Archive;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use x509_parser::certification_request::X509CertificationRequest;
use x509_parser::pem::Pem;
use x509_parser::prelude::*;
use x509_parser::public_key::PublicKey;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// A system bundle holds hundreds: enough to see what it is.
const MAX_CERTS: usize = 20;
const MAX_ROWS: usize = 200;
/// 30 days, in seconds: time enough to ask for another one.
const SOON: i64 = 30 * 86_400;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        let lang = params.ferret.language.as_str();
        if method == "preview/render" {
            return render(params.path.as_deref().ok_or("Missing params.path")?, lang);
        }
        let [path] = params.paths.as_slice() else {
            return Err(tr(lang, "Select only one file", "Selecciona un solo archivo").into());
        };
        match params.action.as_str() {
            "open" => {
                let password = params.input.as_deref().unwrap_or_default();
                let blocks = store(&read(path)?, password, lang)?;
                Ok(Response {
                    blocks: blocks.ok_or_else(|| {
                        tr(lang, "That is not its password", "Esa no es su contraseña")
                    })?,
                    ..Default::default()
                })
            }
            other => Err(format!("Unknown action: {other}")),
        }
    });
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    read_limited(file, MAX_BYTES, "This file")
}

fn render(path: &Path, lang: &str) -> Result<Response, String> {
    let bytes = read(path)?;
    let text = String::from_utf8_lossy(&bytes);
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let none = || {
        tr(
            lang,
            "No certificate or key found in this file",
            "En este archivo no hay ningún certificado ni clave",
        )
        .to_owned()
    };
    let blocks = if text.contains("-----BEGIN PGP ")
        || matches!(ext.as_str(), "asc" | "gpg" | "pgp")
    {
        other::pgp(&bytes, lang).ok_or_else(none)?
    } else if text.contains("-----BEGIN ") {
        pem(&bytes, lang)?
    } else if matches!(ext.as_str(), "p12" | "pfx") {
        // Many have no password.
        store(&bytes, "", lang)?.unwrap_or_else(|| {
            vec![
                PreviewBlock::heading(1, tr(lang, "Certificate with its key", "Certificado con su clave")),
                PreviewBlock::note(tr(
                    lang,
                    "It has a password. Right-click it and choose «Open with Its Password…» to see who it is for.",
                    "Tiene contraseña. Haz clic derecho y elige «Abrir con su contraseña…» para ver de quién es.",
                )),
            ]
        })
    } else if ext == "pub" {
        other::ssh(&text, lang)
    } else {
        let mut blocks = Vec::new();
        // They may be any of these, whatever they are called.
        if certificate(&bytes, &mut blocks, lang).is_err()
            && request(&bytes, &mut blocks, lang).is_err()
            && revoked(&bytes, &mut blocks, lang).is_err()
        {
            return Err(none());
        }
        blocks
    };
    if blocks.is_empty() {
        return Err(none());
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

fn pem(bytes: &[u8], lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let mut blocks = Vec::new();
    let mut certs = 0usize;
    for pem in Pem::iter_from_buffer(bytes) {
        let pem = pem.map_err(|e| format!("Cannot parse PEM: {e}"))?;
        if !blocks.is_empty() && certs < MAX_CERTS {
            blocks.push(PreviewBlock::Rule);
        }
        match pem.label.as_str() {
            "CERTIFICATE" | "TRUSTED CERTIFICATE" | "X509 CERTIFICATE" => {
                certs += 1;
                if certs <= MAX_CERTS {
                    certificate(&pem.contents, &mut blocks, lang)?;
                }
            }
            "CERTIFICATE REQUEST" | "NEW CERTIFICATE REQUEST" => {
                request(&pem.contents, &mut blocks, lang)?;
            }
            "X509 CRL" => revoked(&pem.contents, &mut blocks, lang)?,
            label if label.ends_with("PRIVATE KEY") => blocks.extend(private(lang)),
            label => blocks.push(PreviewBlock::heading(1, title_case(label))),
        }
    }
    if certs > MAX_CERTS {
        blocks.push(PreviewBlock::note(format!(
            "{} {MAX_CERTS} / {certs}",
            tr(
                lang,
                "Only the first certificates are shown:",
                "Solo se muestran los primeros certificados:"
            )
        )));
    }
    Ok(blocks)
}

fn private(lang: &str) -> [PreviewBlock; 2] {
    [
        PreviewBlock::heading(1, tr(lang, "Private key", "Clave privada")),
        PreviewBlock::note(tr(
            lang,
            "This file contains a private key. Ferret does not display its contents.",
            "Este archivo contiene una clave privada. Ferret no muestra su contenido.",
        )),
    ]
}

/// A `.p12`: certificates with their key. None with another password.
fn store(bytes: &[u8], password: &str, lang: &str) -> Result<Option<Vec<PreviewBlock>>, String> {
    use p12_keystore::error::Error;
    let all = match Pkcs12Archive::from_pkcs12(bytes, password) {
        Ok(all) => all,
        Err(Error::MacError(_) | Error::Pkcs5Error(_) | Error::UnpadError) => return Ok(None),
        Err(e) => {
            return Err(format!(
                "{}: {e}",
                tr(lang, "It cannot be read", "No se puede leer")
            ));
        }
    };
    let mut blocks = Vec::new();
    for one in all.certs.iter().take(MAX_CERTS) {
        if !blocks.is_empty() {
            blocks.push(PreviewBlock::Rule);
        }
        certificate(one.cert.as_der(), &mut blocks, lang)?;
    }
    if !all.keys.is_empty() {
        blocks.push(PreviewBlock::Rule);
        blocks.extend(private(lang));
    }
    Ok(Some(blocks))
}

fn colons(bytes: &[u8]) -> String {
    let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    hex.join(":")
}

fn day(time: i64) -> String {
    ASN1Time::from_timestamp(time).map_or_else(
        |_| "?".into(),
        |t| {
            let t = t.to_datetime();
            format!("{}-{:02}-{:02}", t.year(), u8::from(t.month()), t.day())
        },
    )
}

/// Whether it is good now, and for how long.
fn state(from: i64, until: Option<i64>, lang: &str) -> String {
    let now = ASN1Time::now().timestamp();
    let days = |n: i64| {
        let n = usize::try_from(n / 86_400).unwrap_or_default();
        trn(lang, n, ("day", "days"), ("día", "días"))
    };
    match until {
        Some(end) if now > end => format!(
            "{} ({})",
            tr(lang, "Expired", "Caducado"),
            if lang == "es" {
                format!("hace {}", days(now - end))
            } else {
                format!("{} ago", days(now - end))
            }
        ),
        _ if now < from => tr(lang, "Not valid yet", "Todavía no es válido").into(),
        Some(end) if end - now < SOON => format!(
            "{}: {}",
            tr(
                lang,
                "Valid now, but it ends soon",
                "Válido, pero caduca pronto"
            ),
            days(end - now)
        ),
        _ => tr(lang, "Valid now", "Válido").into(),
    }
}

fn title_case(label: &str) -> String {
    let lower = label.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(chars).collect::<String>()
    })
}

fn common_name(name: &X509Name<'_>) -> String {
    name.iter_common_name()
        .next()
        .and_then(|cn| cn.as_str().ok())
        .map_or_else(|| name.to_string(), ToOwned::to_owned)
}

/// Its kind, and whether it is too weak.
fn key_kind(key: &SubjectPublicKeyInfo<'_>) -> (String, bool) {
    match key.parsed() {
        Ok(PublicKey::RSA(rsa)) => (
            format!("RSA, {} bits", rsa.key_size()),
            rsa.key_size() < 2048,
        ),
        Ok(PublicKey::EC(point)) => (
            format!("ECDSA, {} bits", point.key_size()),
            point.key_size() < 224,
        ),
        Ok(PublicKey::DSA(_)) => ("DSA".into(), true),
        _ => match key.algorithm.algorithm.to_id_string().as_str() {
            "1.3.101.112" => ("Ed25519".into(), false),
            "1.3.101.113" => ("Ed448".into(), false),
            other => (other.to_owned(), false),
        },
    }
}

fn names<'a>(all: impl IntoIterator<Item = &'a GeneralName<'a>>) -> String {
    let one = |n: &GeneralName<'_>| match n {
        GeneralName::DNSName(d) => Some((*d).to_owned()),
        GeneralName::RFC822Name(m) => Some((*m).to_owned()),
        GeneralName::URI(u) => Some((*u).to_owned()),
        GeneralName::IPAddress([a, b, c, d]) => Some(format!("{a}.{b}.{c}.{d}")),
        _ => None,
    };
    let all: Vec<String> = all.into_iter().filter_map(one).take(20).collect();
    all.join(", ")
}

fn certificate(der: &[u8], blocks: &mut Vec<PreviewBlock>, lang: &str) -> Result<(), String> {
    let (_, cert) =
        X509Certificate::from_der(der).map_err(|e| format!("Cannot parse certificate: {e}"))?;
    let validity = cert.validity();
    let title = match common_name(cert.subject()) {
        name if name.is_empty() => tr(lang, "Certificate", "Certificado").into(),
        name => name,
    };
    blocks.push(PreviewBlock::heading(1, title));
    let (from, until) = (
        validity.not_before.timestamp(),
        validity.not_after.timestamp(),
    );
    let (kind, weak) = key_kind(cert.public_key());
    let old = [
        "1.2.840.113549.1.1.5",
        "1.2.840.113549.1.1.4",
        "1.2.840.10045.4.1",
    ]
    .contains(&cert.signature_algorithm.algorithm.to_id_string().as_str());
    let own = cert.subject() == cert.issuer();
    let mut rows: Vec<(&str, String)> = vec![
        (tr(lang, "Subject", "Para"), cert.subject().to_string()),
        (
            tr(lang, "Issuer", "Emisor"),
            if own {
                format!(
                    "{} ({})",
                    cert.issuer(),
                    tr(lang, "self-signed", "firmado por sí mismo")
                )
            } else {
                cert.issuer().to_string()
            },
        ),
        (tr(lang, "Status", "Estado"), state(from, Some(until), lang)),
        (tr(lang, "Valid from", "Válido desde"), day(from)),
        (tr(lang, "Valid until", "Válido hasta"), day(until)),
    ];
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        rows.push((
            tr(lang, "Names", "Nombres"),
            names(&san.value.general_names),
        ));
    }
    if let Ok(Some(uses)) = cert.extended_key_usage() {
        let uses = uses.value;
        let all = [
            (uses.server_auth, tr(lang, "websites", "sitios web")),
            (
                uses.client_auth,
                tr(
                    lang,
                    "to identify who connects",
                    "identificar a quien se conecta",
                ),
            ),
            (
                uses.code_signing,
                tr(lang, "to sign programs", "firmar programas"),
            ),
            (uses.email_protection, tr(lang, "email", "correo")),
            (
                uses.time_stamping,
                tr(
                    lang,
                    "to put the time on signatures",
                    "poner la hora a las firmas",
                ),
            ),
        ];
        let all: Vec<&str> = all.into_iter().filter(|u| u.0).map(|u| u.1).collect();
        rows.push((tr(lang, "It is for", "Sirve para"), all.join(", ")));
    }
    if cert.is_ca() {
        rows.push((
            tr(lang, "Authority", "Autoridad"),
            tr(
                lang,
                "It can sign other certificates",
                "Puede firmar otros certificados",
            )
            .into(),
        ));
    }
    rows.push((tr(lang, "Key", "Clave"), kind));
    rows.push((
        tr(lang, "Serial", "Número de serie"),
        cert.raw_serial_as_string(),
    ));
    rows.push(("SHA-256", colons(&Sha256::digest(der))));
    rows.push(("SHA-1", colons(&Sha1::digest(der))));
    let rows = rows.into_iter().filter(|r| !r.1.is_empty());
    blocks.extend(rows.map(|(name, value)| PreviewBlock::field(name, value)));
    if weak {
        blocks.push(other::weak(lang));
    }
    // Nobody checks the signature of one that is its own.
    if old && !own {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "It is signed in an old way (SHA-1 or MD5) that programs no longer accept.",
            "Está firmado de una forma antigua (SHA-1 o MD5) que los programas ya no aceptan.",
        )));
    }
    Ok(())
}

fn request(der: &[u8], blocks: &mut Vec<PreviewBlock>, lang: &str) -> Result<(), String> {
    let (_, csr) = X509CertificationRequest::from_der(der)
        .map_err(|e| format!("Cannot parse certificate request: {e}"))?;
    let info = &csr.certification_request_info;
    let (kind, weak) = key_kind(&info.subject_pki);
    blocks.push(PreviewBlock::heading(
        1,
        tr(lang, "Certificate request", "Solicitud de certificado"),
    ));
    blocks.push(PreviewBlock::field(
        tr(lang, "Subject", "Para"),
        info.subject.to_string(),
    ));
    for one in csr.requested_extensions().into_iter().flatten() {
        if let ParsedExtension::SubjectAlternativeName(san) = one {
            let all = names(&san.general_names);
            blocks.push(PreviewBlock::field(tr(lang, "Names", "Nombres"), all));
        }
    }
    blocks.push(PreviewBlock::field(tr(lang, "Key", "Clave"), kind));
    if weak {
        blocks.push(other::weak(lang));
    }
    Ok(())
}

/// A list of the certificates that are no longer good.
fn revoked(der: &[u8], blocks: &mut Vec<PreviewBlock>, lang: &str) -> Result<(), String> {
    let (_, list) = CertificateRevocationList::from_der(der)
        .map_err(|e| format!("Cannot parse the list: {e}"))?;
    let count = list.iter_revoked_certificates().count();
    blocks.push(PreviewBlock::heading(
        1,
        tr(lang, "Revoked certificates", "Certificados anulados"),
    ));
    blocks.push(PreviewBlock::field(
        tr(lang, "Issuer", "Emisor"),
        list.issuer().to_string(),
    ));
    blocks.push(PreviewBlock::field(
        tr(lang, "Date", "Fecha"),
        day(list.last_update().timestamp()),
    ));
    if let Some(next) = list.next_update() {
        let late = next < ASN1Time::now();
        blocks.push(PreviewBlock::field(
            tr(lang, "Next one", "La siguiente"),
            day(next.timestamp()),
        ));
        if late {
            blocks.push(PreviewBlock::note(tr(
                lang,
                "There is already a newer list.",
                "Ya hay una lista más reciente.",
            )));
        }
    }
    let rows = list.iter_revoked_certificates().take(MAX_ROWS);
    let rows: Vec<_> = rows
        .map(|r| vec![r.raw_serial_as_string(), day(r.revocation_date.timestamp())])
        .collect();
    blocks.push(PreviewBlock::field(
        tr(lang, "Certificates", "Certificados"),
        count.to_string(),
    ));
    if !rows.is_empty() {
        blocks.push(PreviewBlock::Table {
            title: None,
            headers: vec![
                tr(lang, "Serial", "Número de serie").into(),
                tr(lang, "Revoked", "Anulado").into(),
            ],
            rows,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// `openssl req -x509 -newkey ec ... -subj /CN=ferret-test`, valid for 100 years.
    const CERT: &str = include_str!("../tests/cert.pem");
    const SHA256: &str = include_str!("../tests/cert.sha256");

    fn blocks(content: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("k.pem");
        fs::write(&path, content).unwrap();
        format!("{:?}", render(&path, "en").unwrap().blocks)
    }

    #[test]
    fn hides_private_keys() {
        let key = "-----BEGIN PRIVATE KEY-----\nc2VjcmV0\n-----END PRIVATE KEY-----\n";
        let out = blocks(key);
        assert!(out.contains("Private key") && !out.contains("c2Vj") && !out.contains("secret"));
        // A bundle still shows its certificate.
        let both = blocks(&format!("{key}{CERT}"));
        assert!(both.contains("Private key") && both.contains("ferret-test"));
    }

    #[test]
    fn reads_chains_with_text_around() {
        let out = blocks(&format!(
            "Certificate:\n    Data: x\n{CERT}\n# next\n{CERT}"
        ));
        assert_eq!(out.matches("Valid now").count(), 2, "{out}");
        assert!(out.contains(SHA256.trim()), "{out}");
        assert!(out.contains("self-signed") && out.contains("example.com"));
    }

    fn sample(ext: &str) -> String {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e/fixtures");
        format!(
            "{:?}",
            render(&folder.join(format!("sample.{ext}")), "en")
                .unwrap()
                .blocks
        )
    }

    #[test]
    fn requests_lists_and_public_keys() {
        let csr = sample("csr");
        assert!(
            csr.contains("kiwi.example") && csr.contains("too weak"),
            "{csr}"
        );
        assert!(sample("crl").contains("0a:1b:2c"));
        assert!(sample("pub").contains("Ed25519"));
        for ext in ["asc", "gpg", "pgp"] {
            let key = sample(ext);
            assert!(
                key.contains("ana@example.com") && key.contains("RSA, 2048 bits"),
                "{key}"
            );
        }
    }

    #[test]
    fn a_store_opens_only_with_its_password() {
        let bytes = include_bytes!("../../../e2e/fixtures/sample.p12");
        assert!(store(bytes, "", "en").unwrap().is_none());
        assert!(store(bytes, "kiwo", "en").unwrap().is_none());
        let open = format!("{:?}", store(bytes, "kiwi", "en").unwrap().unwrap());
        assert!(open.contains("ferret-test") && open.contains("Private key"));
        assert!(sample("p12").contains("It has a password"));
        assert!(sample("pfx").contains("ferret-test"));
        assert!(store(b"nothing", "", "en").is_err());
    }

    #[test]
    fn what_is_damaged_never_breaks_it() {
        for ext in ["asc", "gpg", "pub", "crl", "csr", "p12"] {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e/fixtures");
            let bytes = fs::read(folder.join(format!("sample.{ext}"))).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(format!("a.{ext}"));
            for at in (0..bytes.len()).step_by(37) {
                let mut bad = bytes.clone();
                bad[at] ^= 0xff;
                fs::write(&path, &bad).unwrap();
                let _ = render(&path, "en");
                fs::write(&path, &bytes[..at]).unwrap();
                let _ = render(&path, "en");
            }
        }
    }

    #[test]
    fn says_how_long_it_lasts() {
        let now = ASN1Time::now().timestamp();
        assert_eq!(
            state(0, Some(now + 5 * 86_400 + 60), "en"),
            "Valid now, but it ends soon: 5 days"
        );
        assert_eq!(
            state(0, Some(now - 86_400 - 60), "es"),
            "Caducado (hace 1 día)"
        );
        assert_eq!(state(now + 100, None, "en"), "Not valid yet");
    }
}
