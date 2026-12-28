//! What is in the image of a disk, and its files, without mounting it or being an administrator.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod disc;
mod disk;
mod extract;
mod files;
mod parts;
mod wim;

use std::fs::File;
use std::io;
use std::path::Path;

use disk::{Disk, Volume};
use ferret_plugin_sdk::{PreviewBlock, Response, human_size, run_plugin, tr};
use parts::Part;

/// Of a folder with too many.
const MAX_ROWS: usize = 300;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        let lang = &params.ferret.language;
        if method == "action/run" {
            return extract::run(params);
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        let blocks = show(path, lang)?;
        // An image of another kind (a picture, a phone) leaves its place.
        let actions = if blocks.is_empty() {
            vec![]
        } else {
            vec!["extract".into()]
        };
        Ok(Response {
            blocks,
            actions,
            ..Default::default()
        })
    });
}

fn problem(e: &io::Error, lang: &str) -> String {
    let own = e.to_string();
    let told = match own.as_str() {
        "it only has what changed from another disk" => {
            "Solo tiene lo que cambió de otro disco: hace falta también el otro"
        }
        "it is encrypted" => "Está cifrado",
        "it only says where the disk is: the disk is in the other .vmdk files next to it" => {
            "Solo dice dónde está el disco: está en los otros archivos .vmdk que lo acompañan"
        }
        "its header is damaged" | "it is damaged" | "a piece is damaged" => "Está dañado",
        "it is not whole" => "No está entero",
        _ if e.kind() == io::ErrorKind::UnexpectedEof => {
            return tr(lang, "It is not whole", "No está entero").into();
        }
        _ => {
            return format!(
                "{}: {own}",
                tr(lang, "It cannot be read", "No se puede leer")
            );
        }
    };
    let mut english = own.clone();
    if let Some(first) = english.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    tr(lang, &english, told).to_owned()
}

/// The first folder of a part.
#[derive(Default)]
struct Top {
    rows: Vec<Vec<String>>,
    more: bool,
}

impl files::Visitor for Top {
    fn folder(&mut self, path: &[String]) -> io::Result<bool> {
        self.add(format!("{}/", path.join("/")), String::new());
        Ok(false)
    }
    fn file(&mut self, path: &[String], size: u64, _: files::Copy<'_>) -> io::Result<()> {
        self.add(path.join("/"), human_size(size));
        Ok(())
    }
    fn other(&mut self) {}
    fn failed(&mut self) {}
}

impl Top {
    fn add(&mut self, name: String, size: String) {
        if self.rows.len() < MAX_ROWS {
            self.rows.push(vec![name, size]);
        } else {
            self.more = true;
        }
    }
}

fn title(part: &Part, number: usize) -> String {
    let label = part.system.map(|s| files::label(s, &part.volume));
    let names = [label.unwrap_or_default(), part.name.clone()];
    let name = names
        .into_iter()
        .find(|n| !n.is_empty())
        .unwrap_or_default();
    format!("{number} {name}").trim_end().to_owned()
}

fn show(path: &Path, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut head = [0; 8];
    let whole = io::Read::read_exact(&mut file, &mut head).is_ok();
    if whole && &head == b"MSWIM\0\0\0" {
        io::Seek::rewind(&mut file).map_err(|e| problem(&e, lang))?;
        return wim::show(&mut file, lang);
    }
    let size = file.metadata().map_or(0, |m| m.len());
    let disk = Disk::open(path).map_err(|e| problem(&e, lang))?;
    let (kind, len, unfinished) = (disk.kind, disk.len, disk.unfinished);
    let volume = Volume::whole(disk);
    let layout = parts::read(&volume).map_err(|e| problem(&e, lang))?;
    if layout.parts.is_empty() && kind.is_empty() {
        // An `.img` is also many other things.
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("img"))
        {
            return Ok(Vec::new());
        }
        return Err(tr(
            lang,
            "There is no disk in this file, or it is not whole",
            "No hay ningún disco en este archivo, o no está entero",
        )
        .into());
    }
    let mut out = vec![PreviewBlock::heading(
        1,
        tr(lang, "Image of a disk", "Imagen de un disco"),
    )];
    let virtual_size = if kind.is_empty() {
        human_size(len)
    } else {
        format!("{} ({kind}, {})", human_size(len), {
            let used = human_size(size);
            format!("{} {used}", tr(lang, "the file has", "el archivo ocupa"))
        })
    };
    out.push(PreviewBlock::field(
        tr(lang, "Size of the disk", "Tamaño del disco"),
        virtual_size,
    ));
    let starts = match (layout.boot.uefi, layout.boot.bios) {
        (true, true) => tr(
            lang,
            "Yes, new (UEFI) and old (BIOS) ones",
            "Sí, nuevos (UEFI) y antiguos (BIOS)",
        ),
        (true, false) => tr(lang, "Yes, new ones (UEFI)", "Sí, nuevos (UEFI)"),
        (false, true) => tr(lang, "Yes, old ones (BIOS)", "Sí, antiguos (BIOS)"),
        _ => tr(lang, "It does not say so", "No lo indica"),
    };
    out.push(PreviewBlock::field(
        tr(
            lang,
            "Computers can start with it",
            "Sirve para arrancar equipos",
        ),
        starts,
    ));
    if unfinished {
        out.push(PreviewBlock::note(tr(
            lang,
            "It was in use when it was closed, so the last changes may be missing.",
            "Estaba en uso cuando se cerró, así que pueden faltar los últimos cambios.",
        )));
    }
    if layout.parts.is_empty() {
        out.push(PreviewBlock::note(tr(lang, "It is empty.", "Está vacío.")));
    }
    let titles: Vec<String> = (1..).zip(&layout.parts).map(|(i, p)| title(p, i)).collect();
    if !layout.kind.is_empty() {
        let rows = titles.iter().zip(&layout.parts).map(|(title, p)| {
            vec![
                title.clone(),
                p.system
                    .unwrap_or(tr(lang, "Unknown", "Desconocido"))
                    .to_owned(),
                human_size(p.volume.len),
            ]
        });
        out.push(PreviewBlock::Table {
            title: Some(format!(
                "{} ({})",
                tr(lang, "Partitions", "Particiones"),
                layout.kind
            )),
            headers: vec![
                tr(lang, "Name", "Nombre").into(),
                tr(lang, "System", "Sistema").into(),
                tr(lang, "Size", "Tamaño").into(),
            ],
            rows: rows.collect(),
        });
    }
    for (title, part) in titles.iter().zip(&layout.parts) {
        contents(&mut out, title, part, layout.kind.is_empty(), lang);
    }
    Ok(out)
}

/// What there is in a part.
fn contents(out: &mut Vec<PreviewBlock>, title: &str, part: &Part, only: bool, lang: &str) {
    let Some(system) = part.system else { return };
    if only {
        let label = title.trim_start_matches("1").trim();
        if !label.is_empty() {
            out.push(PreviewBlock::field(tr(lang, "Name", "Nombre"), label));
        }
        out.push(PreviewBlock::field(tr(lang, "System", "Sistema"), system));
    }
    if !files::known(system) {
        if matches!(system, "BitLocker" | "LUKS") {
            out.push(PreviewBlock::note(format!(
                "{title}: {}",
                tr(lang, "it is encrypted", "está cifrada")
            )));
        }
        return;
    }
    let mut top = Top::default();
    if let Err(e) = files::walk(system, &part.volume, &mut top) {
        out.push(PreviewBlock::note(format!(
            "{title}: {}",
            problem(&e, lang)
        )));
        return;
    }
    // Folders first, as in Ferret.
    top.rows
        .sort_by_key(|r| (!r[0].ends_with('/'), r[0].to_lowercase()));
    let name = if only {
        tr(lang, "What it has", "Lo que contiene").to_owned()
    } else {
        title.to_owned()
    };
    out.push(PreviewBlock::Table {
        title: Some(name),
        headers: vec![
            tr(lang, "Name", "Nombre").into(),
            tr(lang, "Size", "Tamaño").into(),
        ],
        rows: top.rows,
    });
    if top.more {
        out.push(PreviewBlock::note(tr(
            lang,
            "Only the first 300 are shown.",
            "Solo se muestran los 300 primeros.",
        )));
    }
}

#[cfg(test)]
mod tests;
