//! Public keys of SSH and OpenPGP.
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use ferret_plugin_sdk::{PreviewBlock, tr};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::{colons, day, state};

/// A number of up to 8 bytes, the first one the largest.
fn number(bytes: &[u8]) -> u64 {
    bytes.iter().take(8).fold(0, |n, b| n << 8 | u64::from(*b))
}

fn bits(bytes: &[u8]) -> usize {
    match bytes.iter().position(|b| *b != 0) {
        Some(at) => (bytes.len() - at) * 8 - bytes[at].leading_zeros() as usize,
        None => 0,
    }
}

/// `ssh-ed25519 AAAA… ana@kiwi`, one on each line.
pub fn ssh(text: &str, lang: &str) -> Vec<PreviewBlock> {
    let mut out = Vec::new();
    for line in text.lines().take(200) {
        let mut words = line.split_whitespace();
        let Some(kind) = words.find(|w| ["ssh-", "ecdsa-", "sk-"].iter().any(|s| w.starts_with(s)))
        else {
            continue;
        };
        let raw = words.next().and_then(|w| STANDARD.decode(w).ok());
        let Some(raw) = raw else { continue };
        let mut rest = raw.as_slice();
        let mut parts = Vec::new();
        while let Some((len, after)) = rest.split_at_checked(4) {
            let Some((part, after)) = after.split_at_checked(number(len) as usize) else {
                break;
            };
            parts.push(part);
            rest = after;
        }
        if parts.first() != Some(&kind.as_bytes()) {
            continue;
        }
        let whose = words.collect::<Vec<_>>().join(" ");
        let title = if whose.is_empty() {
            tr(lang, "SSH key", "Clave SSH").into()
        } else {
            whose
        };
        if !out.is_empty() {
            out.push(PreviewBlock::Rule);
        }
        out.push(PreviewBlock::heading(1, title));
        let size = parts.get(2).map_or(0, |n| bits(n));
        let name = match kind {
            "ssh-rsa" => format!("RSA, {size} bits"),
            "ssh-dss" => "DSA".into(),
            "ssh-ed25519" => "Ed25519".into(),
            other if other.starts_with("sk-") => format!(
                "{other} ({})",
                tr(lang, "in a security key", "en una llave de seguridad")
            ),
            other => other.into(),
        };
        out.push(PreviewBlock::field(
            tr(lang, "Public SSH key", "Clave pública SSH"),
            name,
        ));
        out.push(PreviewBlock::field(
            tr(lang, "Fingerprint", "Huella"),
            format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(&raw))),
        ));
        if kind == "ssh-dss" || kind == "ssh-rsa" && size < 2048 {
            out.push(weak(lang));
        }
    }
    out
}

pub fn weak(lang: &str) -> PreviewBlock {
    PreviewBlock::note(tr(
        lang,
        "This key is too weak for today: make a new one.",
        "Esta clave ya es demasiado débil: crea una nueva.",
    ))
}

/// The bytes between `-----BEGIN PGP …-----` and its end.
fn armor(text: &str) -> Option<(String, Vec<u8>)> {
    let (_, rest) = text.split_once("-----BEGIN PGP ")?;
    let (label, rest) = rest.split_once("-----")?;
    let (body, _) = rest.split_once("-----END PGP ")?;
    // First its notes, then an empty line. The last one, with `=`, is a sum.
    let lines = body
        .trim_start_matches(['\r', '\n', ' '])
        .lines()
        .map(str::trim);
    let lines: String = lines
        .filter(|l| !l.contains(':') && !(l.starts_with('=') && l.len() == 5))
        .collect();
    Some((label.to_owned(), STANDARD.decode(lines).ok()?))
}

/// The parts of a file of OpenPGP: what each one is, and its body.
fn packets(mut data: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    while let Some((head, rest)) = data.split_first() {
        if head & 0x80 == 0 || out.len() > 5000 {
            break;
        }
        let new = head & 0x40 != 0;
        let tag = if new { head & 0x3f } else { head >> 2 & 15 };
        let first = usize::from(rest.first().copied().unwrap_or_default());
        let (skip, len) = match (new, head & 3) {
            (true, _) => match first {
                0..192 => (1, first),
                192..224 => (
                    2,
                    (first - 192) * 256 + 192 + rest.get(1).map_or(0, |b| usize::from(*b)),
                ),
                255 => (5, number(rest.get(1..5).unwrap_or_default()) as usize),
                // In parts, only for messages.
                _ => (rest.len(), 0),
            },
            (false, 3) => (0, rest.len()),
            (false, n) => {
                let size = 1 << n;
                (size, number(rest.get(..size).unwrap_or_default()) as usize)
            }
        };
        let Some(body) = rest.get(skip..).and_then(|r| r.get(..len)) else {
            out.push((tag, &[][..]));
            break;
        };
        out.push((tag, body));
        data = &rest[skip + len..];
    }
    out
}

struct Key {
    print: Vec<u8>,
    made: i64,
    kind: String,
    weak: bool,
}

fn key(body: &[u8]) -> Option<Key> {
    let (version, made) = (*body.first()?, number(body.get(1..5)?) as i64);
    let (algorithm, print, from) = match version {
        4 => {
            let head = [&[0x99][..], &(body.len() as u16).to_be_bytes()].concat();
            let print = Sha1::new().chain_update(head).chain_update(body).finalize();
            (*body.get(5)?, print.to_vec(), 6)
        }
        6 => {
            let head = [&[0x9b][..], &(body.len() as u32).to_be_bytes()].concat();
            let print = Sha256::new()
                .chain_update(head)
                .chain_update(body)
                .finalize();
            (*body.get(5)?, print.to_vec(), 10)
        }
        _ => return None,
    };
    let size = body.get(from..from + 2).map_or(0, |b| number(b) as usize);
    let (kind, weak) = match algorithm {
        1..=3 => (format!("RSA, {size} bits"), size < 2048),
        16 | 17 => ("DSA".into(), true),
        18 | 19 => ("ECDSA / ECDH".into(), false),
        22 | 27 => ("Ed25519".into(), false),
        25 => ("X25519".into(), false),
        28 => ("Ed448".into(), false),
        n => (format!("#{n}"), false),
    };
    Some(Key {
        print,
        made,
        kind,
        weak,
    })
}

/// For how long the key is good, and whether it was taken back, by a signature of its owner.
fn signature(body: &[u8]) -> (Option<i64>, bool) {
    let (Some(4 | 6), Some(kind)) = (body.first(), body.get(1)) else {
        return (None, false);
    };
    let wide = if body[0] == 6 { 4 } else { 2 };
    let len = number(body.get(4..4 + wide).unwrap_or_default()) as usize;
    let mut rest = body
        .get(4 + wide..)
        .and_then(|r| r.get(..len))
        .unwrap_or_default();
    let mut lasts = None;
    while let Some(first) = rest.first().map(|b| usize::from(*b)) {
        let (skip, len) = match first {
            0..192 => (1, first),
            192..255 => (
                2,
                (first - 192) * 256 + 192 + rest.get(1).map_or(0, |b| usize::from(*b)),
            ),
            _ => (5, number(rest.get(1..5).unwrap_or_default()) as usize),
        };
        let Some(one) = rest.get(skip..).and_then(|r| r.get(..len)) else {
            break;
        };
        // 9: how many seconds after it was made it stops being good.
        if let [9 | 0x89, seconds @ ..] = one {
            lasts = Some(number(seconds) as i64);
        }
        rest = &rest[skip + len..];
    }
    (lasts, *kind == 0x20)
}

/// None when it is not of OpenPGP.
pub fn pgp(bytes: &[u8], lang: &str) -> Option<Vec<PreviewBlock>> {
    let text = String::from_utf8_lossy(bytes);
    let armored = armor(&text);
    let (label, raw) = match &armored {
        Some((label, raw)) => (label.as_str(), raw.as_slice()),
        None => ("", bytes),
    };
    let all = packets(raw);
    let note = |title: &str, text: &str| {
        Some(vec![
            PreviewBlock::heading(1, title),
            PreviewBlock::note(text),
        ])
    };
    match all.first()?.0 {
        5 | 7 => {
            return note(
                tr(lang, "Private key", "Clave privada"),
                tr(
                    lang,
                    "This file contains a private key. Ferret does not display its contents.",
                    "Este archivo contiene una clave privada. Ferret no muestra su contenido.",
                ),
            );
        }
        1 | 3 | 18 | 20 => {
            return note(
                tr(lang, "Encrypted message", "Mensaje cifrado"),
                tr(
                    lang,
                    "Only who has its key or its password can read it.",
                    "Solo puede leerlo quien tenga su clave o su contraseña.",
                ),
            );
        }
        2 => {
            return note(
                tr(lang, "Signature", "Firma"),
                tr(
                    lang,
                    "It says who made another file, and that nobody changed it.",
                    "Dice quién hizo otro archivo y que nadie lo ha cambiado.",
                ),
            );
        }
        6 => {}
        _ if label.is_empty() => return None,
        _ => return note(label, ""),
    }
    let mut out = Vec::new();
    let starts: Vec<usize> = (0..all.len()).filter(|i| all[*i].0 == 6).collect();
    for (n, start) in starts.iter().enumerate().take(crate::MAX_CERTS) {
        let own = &all[*start..starts.get(n + 1).copied().unwrap_or(all.len())];
        let Some(key) = key(own[0].1) else { continue };
        // Those of the other keys inside come after the first of them.
        let main = own.iter().take_while(|p| p.0 != 14);
        let names: Vec<String> = main
            .clone()
            .filter(|p| p.0 == 13)
            .map(|p| String::from_utf8_lossy(p.1).into_owned())
            .collect();
        let signs: Vec<_> = main.filter(|p| p.0 == 2).map(|p| signature(p.1)).collect();
        // The last one that says it is the one that counts.
        let lasts = signs.iter().rev().find_map(|s| s.0).filter(|n| *n > 0);
        if n > 0 {
            out.push(PreviewBlock::Rule);
        }
        let title = names
            .first()
            .map_or(tr(lang, "OpenPGP key", "Clave OpenPGP"), String::as_str);
        out.push(PreviewBlock::heading(1, title));
        out.push(PreviewBlock::field(
            tr(lang, "Public OpenPGP key", "Clave pública OpenPGP"),
            &key.kind,
        ));
        if names.len() > 1 {
            out.push(PreviewBlock::field(
                tr(lang, "Also", "También"),
                names[1..].join(", "),
            ));
        }
        let end = lasts.map(|n| key.made + n);
        let state = if signs.iter().any(|s| s.1) {
            tr(lang, "Revoked by its owner", "Anulada por su dueño").into()
        } else {
            state(key.made, end, lang)
        };
        out.push(PreviewBlock::field(tr(lang, "Status", "Estado"), state));
        out.push(PreviewBlock::field(
            tr(lang, "Made", "Creada"),
            day(key.made),
        ));
        if let Some(end) = end {
            out.push(PreviewBlock::field(
                tr(lang, "Valid until", "Válida hasta"),
                day(end),
            ));
        }
        out.push(PreviewBlock::field(
            tr(lang, "Fingerprint", "Huella"),
            colons(&key.print).replace(':', ""),
        ));
        if key.weak {
            out.push(weak(lang));
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_of_a_number() {
        assert_eq!(bits(&[0, 0x80, 0]), 16);
        assert_eq!(bits(&[1, 0]), 9);
        assert_eq!(bits(&[]), 0);
        assert_eq!(bits(&[0, 0]), 0);
    }
}
