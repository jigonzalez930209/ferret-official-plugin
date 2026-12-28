//! Programs and libraries of Linux and others like it.
use std::path::Path;

use ferret_plugin_sdk::tr;
use object::elf::{self as e, FileHeader32, FileHeader64};
use object::read::elf::{ElfFile, FileHeader, ProgramHeader};
use object::{Endianness, Object, ObjectSymbol, Result};

use crate::{About, Read, is_ours, libraries, processor, text, yes};

/// The one of both sizes.
pub trait Header: FileHeader<Endian = Endianness> {}
impl Header for FileHeader32<Endianness> {}
impl Header for FileHeader64<Endianness> {}

pub fn read<H: Header>(data: Read<'_>, path: &Path, lang: &str) -> Result<About> {
    let file = ElfFile::<H, _>::parse(data)?;
    let endian = file.endian();
    let kind = file.elf_header().e_type(endian);
    let mut interpreter = None;
    let (mut stack, mut relro) = (None, false);
    for part in file.elf_program_headers() {
        if let Some(name) = part.interpreter(endian, data)? {
            interpreter = Some(text(name));
        }
        match part.p_type(endian) {
            e::PT_GNU_STACK => stack = Some(part.p_flags(endian) & e::PF_X == 0),
            e::PT_GNU_RELRO => relro = true,
            _ => {}
        }
    }
    let (mut needs, mut own, mut places) = (Vec::new(), String::new(), Vec::new());
    let (mut now, mut pie, mut dynamic) = (false, false, false);
    let table = file.elf_dynamic_table()?;
    for entry in table.iter() {
        dynamic = true;
        match entry.tag {
            e::DT_NEEDED => needs.push(text(table.string(entry)?)),
            e::DT_SONAME => own = text(table.string(entry)?),
            e::DT_RPATH | e::DT_RUNPATH => {
                places.extend(text(table.string(entry)?).split(':').map(str::to_owned));
            }
            e::DT_BIND_NOW => now = true,
            e::DT_FLAGS => now |= entry.val & u64::from(e::DF_BIND_NOW) != 0,
            e::DT_FLAGS_1 => {
                now |= entry.val & u64::from(e::DF_1_NOW) != 0;
                pie = entry.val & u64::from(e::DF_1_PIE) != 0;
            }
            _ => {}
        }
    }
    let program = kind == e::ET_EXEC || kind == e::ET_DYN && (pie || interpreter.is_some());
    let mut about = About {
        title: match kind {
            _ if program => tr(lang, "Program for Linux", "Programa para Linux"),
            e::ET_DYN => tr(lang, "Library for Linux", "Biblioteca para Linux"),
            e::ET_REL => tr(
                lang,
                "Piece of a program for Linux",
                "Pieza de un programa para Linux",
            ),
            e::ET_CORE => tr(
                lang,
                "What was left of a program that failed",
                "Lo que quedó de un programa que falló",
            ),
            _ => tr(lang, "File for Linux", "Archivo para Linux"),
        }
        .into(),
        ..Default::default()
    };
    let arch = file.architecture();
    about.fields = vec![
        (tr(lang, "Processor", "Procesador"), processor(arch)),
        (tr(lang, "Name", "Nombre"), own),
        (
            tr(lang, "Opened with", "Se abre con"),
            interpreter.clone().unwrap_or_default(),
        ),
        (
            tr(lang, "Also looks in", "También busca en"),
            places.join(", "),
        ),
    ];
    if kind != e::ET_REL && kind != e::ET_CORE {
        let tables = [
            tr(
                lang,
                "It has the names of its functions",
                "Lleva los nombres de sus funciones",
            ),
            tr(
                lang,
                "It has data to find mistakes",
                "Lleva datos para buscar errores",
            ),
        ];
        about
            .fields
            .push((tables[0], yes(lang, file.symbols().next().is_some())));
        about
            .fields
            .push((tables[1], yes(lang, file.has_debug_symbols())));
        let canary = file
            .dynamic_symbols()
            .chain(file.symbols())
            .any(|s| s.name_bytes().is_ok_and(|n| n.starts_with(b"__stack_chk_")));
        about.protections = vec![
            (
                tr(
                    lang,
                    "It is put in a different place each time (PIE)",
                    "Se coloca en un sitio distinto cada vez (PIE)",
                ),
                yes(lang, kind == e::ET_DYN),
            ),
            (
                tr(
                    lang,
                    "Its data cannot run as a program (NX)",
                    "Sus datos no se pueden ejecutar (NX)",
                ),
                yes(lang, stack.unwrap_or(false)),
            ),
            (
                tr(
                    lang,
                    "Its tables cannot be changed (RELRO)",
                    "Sus tablas no se pueden cambiar (RELRO)",
                ),
                match (relro, now || !dynamic) {
                    (true, true) => yes(lang, true),
                    (true, false) => tr(lang, "In part", "En parte").into(),
                    _ => yes(lang, false),
                },
            ),
            (
                tr(
                    lang,
                    "It sees when its memory is overrun (canary)",
                    "Nota si desbordan su memoria (canario)",
                ),
                yes(lang, canary),
            ),
        ];
    }
    if program && !dynamic {
        about.notes.push(
            tr(
                lang,
                "It needs no libraries: it has all of them inside.",
                "No necesita bibliotecas: las lleva todas dentro.",
            )
            .into(),
        );
    }
    // Those of musl and of Android look for them elsewhere.
    let here = cfg!(target_os = "linux")
        && is_ours(arch)
        && !interpreter.is_some_and(|i| i.contains("musl") || i.contains("/system/"));
    let look = here.then(|| libraries::linux(path, &places)).flatten();
    about.needs = needs
        .into_iter()
        .map(|name| {
            let found = look.as_ref().map(|l| l.find(&name));
            (name, None, found)
        })
        .collect();
    about.exports = file
        .dynamic_symbols()
        .filter(|s| s.is_definition() && s.is_global())
        .filter_map(|s| s.name_bytes().ok().map(text))
        .filter(|n| !n.is_empty())
        .collect();
    if kind == e::ET_REL {
        about.exports = file
            .symbols()
            .filter(|s| s.is_definition() && s.is_global())
            .filter_map(|s| s.name_bytes().ok().map(text))
            .collect();
    }
    about.exports.sort();
    about.exports.dedup();
    Ok(about)
}
