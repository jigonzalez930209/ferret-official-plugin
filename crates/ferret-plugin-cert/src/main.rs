#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{PreviewBlock, Response, read_limited, run_preview_plugin};
use sha2::{Digest, Sha256};
use x509_parser::certification_request::X509CertificationRequest;
use x509_parser::pem::Pem;
use x509_parser::prelude::*;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// A system bundle holds hundreds: enough to see what it is.
const MAX_CERTS: usize = 20;

fn main() {
    run_preview_plugin(render);
}

fn render(path: &Path, _dark: bool) -> Result<Response, String> {
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = read_limited(file, MAX_BYTES, "This file")?;
    let mut blocks = Vec::new();
    let is_pem = bytes.windows(11).any(|w| w == b"-----BEGIN ");
    if is_pem {
        let mut certs = 0usize;
        for pem in Pem::iter_from_buffer(&bytes) {
            let pem = pem.map_err(|e| format!("Cannot parse PEM: {e}"))?;
            match pem.label.as_str() {
                "CERTIFICATE" | "TRUSTED CERTIFICATE" | "X509 CERTIFICATE" => {
                    certs += 1;
                    if certs <= MAX_CERTS {
                        if certs > 1 {
                            blocks.push(PreviewBlock::Rule);
                        }
                        certificate(&pem.contents, &mut blocks)?;
                    }
                }
                "CERTIFICATE REQUEST" | "NEW CERTIFICATE REQUEST" => {
                    request(&pem.contents, &mut blocks)?;
                }
                label if label.ends_with("PRIVATE KEY") => {
                    blocks.push(PreviewBlock::heading(1, "Private key"));
                    blocks.push(PreviewBlock::note(
                        "This file contains a private key. Ferret does not display its contents.",
                    ));
                }
                label => blocks.push(PreviewBlock::heading(1, title_case(label))),
            }
        }
        if certs > MAX_CERTS {
            blocks.push(PreviewBlock::note(format!(
                "Only the first {MAX_CERTS} of {certs} certificates are shown."
            )));
        }
        if blocks.is_empty() {
            return Err("No certificate found in this file".into());
        }
    } else {
        certificate(&bytes, &mut blocks)?;
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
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

fn certificate(der: &[u8], blocks: &mut Vec<PreviewBlock>) -> Result<(), String> {
    let (_, cert) =
        X509Certificate::from_der(der).map_err(|e| format!("Cannot parse certificate: {e}"))?;
    let validity = cert.validity();
    let now = ASN1Time::now();
    let state = if now > validity.not_after {
        "Expired"
    } else if now < validity.not_before {
        "Not valid yet"
    } else {
        "Valid now"
    };
    let title = match common_name(cert.subject()) {
        name if name.is_empty() => "Certificate".into(),
        name => name,
    };
    blocks.push(PreviewBlock::heading(1, title));
    blocks.push(PreviewBlock::field("Subject", cert.subject().to_string()));
    blocks.push(PreviewBlock::field(
        "Issuer",
        if cert.subject() == cert.issuer() {
            format!("{} (self-signed)", cert.issuer())
        } else {
            cert.issuer().to_string()
        },
    ));
    blocks.push(PreviewBlock::field("Status", state));
    blocks.push(PreviewBlock::field(
        "Valid from",
        validity.not_before.to_string(),
    ));
    blocks.push(PreviewBlock::field(
        "Valid until",
        validity.not_after.to_string(),
    ));
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        let names: Vec<String> = san
            .value
            .general_names
            .iter()
            .filter_map(|n| match n {
                GeneralName::DNSName(d) => Some((*d).to_owned()),
                GeneralName::RFC822Name(m) => Some((*m).to_owned()),
                GeneralName::IPAddress([a, b, c, d]) => Some(format!("{a}.{b}.{c}.{d}")),
                _ => None,
            })
            .take(20)
            .collect();
        if !names.is_empty() {
            blocks.push(PreviewBlock::field("Names", names.join(", ")));
        }
    }
    blocks.push(PreviewBlock::field("Serial", cert.raw_serial_as_string()));
    let digest = Sha256::digest(der);
    let hex: Vec<String> = digest.iter().map(|b| format!("{b:02X}")).collect();
    blocks.push(PreviewBlock::field("SHA-256", hex.join(":")));
    Ok(())
}

fn request(der: &[u8], blocks: &mut Vec<PreviewBlock>) -> Result<(), String> {
    let (_, csr) = X509CertificationRequest::from_der(der)
        .map_err(|e| format!("Cannot parse certificate request: {e}"))?;
    let subject = &csr.certification_request_info.subject;
    blocks.push(PreviewBlock::heading(1, "Certificate request"));
    blocks.push(PreviewBlock::field("Subject", subject.to_string()));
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
        format!("{:?}", render(&path, false).unwrap().blocks)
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
}
