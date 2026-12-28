//! The images that install Windows: what each one is.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use ferret_plugin_sdk::{PreviewBlock, human_size, tr};

use crate::disk::le;

const MAX_XML: u64 = 16 * 1024 * 1024;

pub fn show(file: &mut File, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let bad = || tr(lang, "It is damaged", "Está dañado").to_owned();
    let mut head = [0; 208];
    file.read_exact(&mut head).map_err(|_| bad())?;
    let (len, at) = (le(&head, 72, 7), le(&head, 80, 8));
    if len > MAX_XML {
        return Err(bad());
    }
    let mut bytes = vec![0; len as usize];
    file.seek(SeekFrom::Start(at))
        .and_then(|_| file.read_exact(&mut bytes))
        .map_err(|_| bad())?;
    let letters = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c));
    let xml = String::from_utf16_lossy(&letters.collect::<Vec<_>>());
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).map_err(|_| bad())?;
    let mut rows = Vec::new();
    for image in doc
        .descendants()
        .filter(|n| n.has_tag_name("IMAGE"))
        .take(200)
    {
        let said = |name: &str| {
            let found = image.descendants().find(|n| n.has_tag_name(name));
            found
                .and_then(|n| n.text())
                .unwrap_or_default()
                .trim()
                .to_owned()
        };
        let version = ["MAJOR", "MINOR", "BUILD"].map(said);
        let version = if version[0].is_empty() {
            String::new()
        } else {
            version.join(".")
        };
        let arch = match said("ARCH").as_str() {
            "0" => "x86 (32 bits)",
            "9" => "x86-64",
            "12" => "ARM (64 bits)",
            _ => "",
        };
        let name = [said("DISPLAYNAME"), said("NAME")];
        let name = name.into_iter().find(|n| !n.is_empty()).unwrap_or_default();
        let size = said("TOTALBYTES")
            .parse()
            .map(human_size)
            .unwrap_or_default();
        rows.push(vec![
            image.attribute("INDEX").unwrap_or_default().to_owned(),
            name,
            version,
            arch.to_owned(),
            size,
        ]);
    }
    let headers = [
        "N.º",
        tr(lang, "Name", "Nombre"),
        tr(lang, "Version", "Versión"),
        tr(lang, "Processor", "Procesador"),
        tr(lang, "Size", "Tamaño"),
    ];
    Ok(vec![
        PreviewBlock::heading(1, tr(lang, "Windows image", "Imagen de Windows")),
        PreviewBlock::Table {
            title: Some(tr(lang, "What it installs", "Lo que instala").into()),
            headers: headers.iter().map(|h| (*h).to_owned()).collect(),
            rows,
        },
        PreviewBlock::note(tr(
            lang,
            "Its files cannot be taken out here.",
            "Aquí no se pueden sacar sus archivos.",
        )),
    ])
}
