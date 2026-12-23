//! The labels that cameras, editors and generators leave without a signature.
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use ferret_plugin_sdk::tr;

/// They are at the beginning or at the end.
const PIECE: u64 = 2 << 20;

/// What the kinds of the IPTC mean, by the end of their address.
pub fn source(address: &str, lang: &str) -> Option<String> {
    let kind = address.rsplit('/').next()?;
    let (en, es) = match kind {
        "trainedAlgorithmicMedia" => (
            "Made by artificial intelligence",
            "Hecho por inteligencia artificial",
        ),
        "compositeWithTrainedAlgorithmicMedia" => (
            "Partly made by artificial intelligence",
            "Hecho en parte por inteligencia artificial",
        ),
        "algorithmicMedia" => (
            "Made by a program, without artificial intelligence",
            "Hecho por un programa, sin inteligencia artificial",
        ),
        "algorithmicallyEnhanced" => ("Improved by a program", "Mejorado por un programa"),
        "digitalCapture" => ("Taken with a camera", "Tomado con una cámara"),
        "computationalCapture" => (
            "Taken with a camera that joins several shots",
            "Tomado con una cámara que junta varias tomas",
        ),
        "negativeFilm" | "positiveFilm" | "print" => (
            "Scanned from film or paper",
            "Escaneado de película o papel",
        ),
        "digitalCreation" | "digitalArt" => (
            "Drawn by a person on a computer",
            "Dibujado por una persona en un ordenador",
        ),
        "humanEdits" => ("Edited by a person", "Editado por una persona"),
        "screenCapture" => ("A picture of a screen", "Una captura de pantalla"),
        "composite" | "compositeCapture" | "compositeSynthetic" => {
            ("Made with several pictures", "Hecho con varias imágenes")
        }
        _ => return None,
    };
    Some(tr(lang, en, es).into())
}

pub fn find(path: &Path, lang: &str) -> io::Result<Vec<String>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut bytes = Vec::new();
    file.by_ref().take(PIECE).read_to_end(&mut bytes)?;
    if len > PIECE {
        file.seek(SeekFrom::Start(len.saturating_sub(PIECE).max(PIECE)))?;
        file.take(PIECE).read_to_end(&mut bytes)?;
    }
    let mut found = Vec::new();
    let mut add = |text: String| {
        if !found.contains(&text) {
            found.push(text);
        }
    };
    // The XMP of the IPTC: an address, as an element or as an attribute.
    const MARK: &[u8] = b"DigitalSourceType";
    for at in all(&bytes, MARK) {
        let after = &bytes[at + MARK.len()..];
        let after = &after[..after.len().min(200)];
        if let Some(kind) = all(after, b"digitalsourcetype/").next() {
            let kind: String = after[kind + 18..]
                .iter()
                .take_while(|b| b.is_ascii_alphanumeric())
                .map(|b| char::from(*b))
                .collect();
            if let Some(text) = source(&kind, lang) {
                add(text);
            }
        }
    }
    // What the free generators write in a PNG: how to make the same picture again.
    if bytes.starts_with(b"\x89PNG") {
        for key in [
            "parameters",
            "prompt",
            "workflow",
            "invokeai_metadata",
            "sd-metadata",
        ] {
            let chunks = [&b"tEXt"[..], b"iTXt", b"zTXt"];
            let has = chunks.iter().any(|kind| {
                let mark = [kind, key.as_bytes(), b"\0"].concat();
                all(&bytes, &mark).next().is_some()
            });
            if has {
                let text = tr(
                    lang,
                    "It keeps the instructions given to an image generator",
                    "Guarda las instrucciones que se dieron a un generador de imágenes",
                );
                add(format!("{text} ({key})"));
            }
        }
    }
    Ok(found)
}

fn all<'a>(bytes: &'a [u8], mark: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    let first = mark.first().copied();
    bytes
        .iter()
        .enumerate()
        .filter(move |(i, b)| Some(**b) == first && bytes[*i..].starts_with(mark))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(body: &[u8]) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        std::fs::write(&file, body).unwrap();
        find(&file, "en").unwrap()
    }

    #[test]
    fn the_label_of_the_iptc_is_found_wherever_it_is() {
        let xmp = br#"<Iptc4xmpExt:DigitalSourceType>http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia</Iptc4xmpExt:DigitalSourceType>"#;
        assert_eq!(labels(xmp), ["Made by artificial intelligence"]);
        let mut big = vec![b'x'; 5 << 20];
        big.extend(xmp);
        assert_eq!(labels(&big).len(), 1);
        assert!(labels(b"DigitalSourceType and nothing else").is_empty());
    }

    #[test]
    fn a_picture_of_a_generator_is_told() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x20tEXtparameters\0a cat, Steps: 20".to_vec();
        assert_eq!(labels(&png).len(), 1);
        png[20..30].copy_from_slice(b"Parameters");
        assert!(labels(&png).is_empty());
    }
}
