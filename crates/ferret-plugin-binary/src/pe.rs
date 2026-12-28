//! Programs and libraries of Windows.
use std::path::Path;

use ferret_plugin_sdk::tr;
use object::pe as p;
use object::read::pe::{ImageNtHeaders, ImageOptionalHeader, PeFile, ResourceDirectoryTable};
use object::{Architecture, LittleEndian as LE, Object, Result};

use crate::{About, Read, by_library, is_ours, libraries, processor, text, yes};

pub fn read<H: ImageNtHeaders>(data: Read<'_>, path: &Path, lang: &str) -> Result<About> {
    let file = PeFile::<H, _>::parse(data)?;
    let head = file.nt_headers();
    let (options, flags) = (
        head.optional_header(),
        head.file_header().characteristics.get(LE),
    );
    let library = flags & p::IMAGE_FILE_DLL != 0;
    let arch = file.architecture();
    let has = |entry| {
        file.data_directory(entry)
            .is_some_and(|d| d.size.get(LE) != 0)
    };
    let net = has(p::IMAGE_DIRECTORY_ENTRY_COM_DESCRIPTOR);
    let version = version(&file).unwrap_or_default();
    let kind = match options.subsystem() {
        p::IMAGE_SUBSYSTEM_NATIVE => tr(lang, "Driver for Windows", "Controlador para Windows"),
        p::IMAGE_SUBSYSTEM_EFI_APPLICATION
        | p::IMAGE_SUBSYSTEM_EFI_BOOT_SERVICE_DRIVER
        | p::IMAGE_SUBSYSTEM_EFI_RUNTIME_DRIVER => tr(
            lang,
            "Program that starts before the system (UEFI)",
            "Programa que se abre antes que el sistema (UEFI)",
        ),
        _ if library => tr(lang, "Library for Windows", "Biblioteca para Windows"),
        p::IMAGE_SUBSYSTEM_WINDOWS_CUI => tr(
            lang,
            "Program for the Windows terminal",
            "Programa para la terminal de Windows",
        ),
        _ => tr(lang, "Program for Windows", "Programa para Windows"),
    };
    let said = |name: &str| {
        let found = version.iter().find(|(key, _)| key == name);
        found.map(|(_, v)| v.clone()).unwrap_or_default()
    };
    let mut about = About {
        title: kind.into(),
        ..Default::default()
    };
    about.fields = vec![
        (tr(lang, "Name", "Nombre"), said("ProductName")),
        (tr(lang, "What it is", "Qué es"), said("FileDescription")),
        (tr(lang, "Version", "Versión"), {
            let own = said("FileVersion");
            if own.is_empty() {
                said("ProductVersion")
            } else {
                own
            }
        }),
        (
            tr(lang, "Says it is from", "Dice ser de"),
            said("CompanyName"),
        ),
        (
            tr(lang, "Original name", "Nombre original"),
            said("OriginalFilename"),
        ),
        (tr(lang, "Processor", "Procesador"), processor(arch)),
        (
            tr(lang, "Needs Windows", "Necesita Windows"),
            format!(
                "{}.{}",
                options.major_subsystem_version(),
                options.minor_subsystem_version()
            ),
        ),
        (
            tr(lang, "Digital signature", "Firma digital"),
            if has(p::IMAGE_DIRECTORY_ENTRY_SECURITY) {
                tr(lang, "Yes, not checked here", "Sí, sin comprobar aquí").into()
            } else {
                yes(lang, false)
            },
        ),
    ];
    if net {
        about.notes.push(
            tr(
                lang,
                "It is made with .NET, so most of what it needs is not in the list.",
                "Está hecho con .NET, así que casi todo lo que necesita no sale en la lista.",
            )
            .into(),
        );
    }
    let guards = options.dll_characteristics();
    let flag = |bit: u16| guards & bit != 0;
    about.protections = vec![
        (
            tr(
                lang,
                "It is put in a different place each time (ASLR)",
                "Se coloca en un sitio distinto cada vez (ASLR)",
            ),
            // Without what it needs to be moved, it is not.
            yes(
                lang,
                flag(p::IMAGE_DLLCHARACTERISTICS_DYNAMIC_BASE)
                    && flags & p::IMAGE_FILE_RELOCS_STRIPPED == 0,
            ),
        ),
        (
            tr(
                lang,
                "Its data cannot run as a program (DEP)",
                "Sus datos no se pueden ejecutar (DEP)",
            ),
            // Those of 64 bits always have it.
            yes(
                lang,
                head.is_type_64() || flag(p::IMAGE_DLLCHARACTERISTICS_NX_COMPAT),
            ),
        ),
        (
            tr(
                lang,
                "It only jumps where it should (CFG)",
                "Solo salta a donde debe (CFG)",
            ),
            yes(lang, flag(p::IMAGE_DLLCHARACTERISTICS_GUARD_CF)),
        ),
    ];
    let mut needs = by_library(&file.imports()?);
    if let Some(late) = file
        .data_directories()
        .delay_load_import_table(data, &file.section_table())?
    {
        let mut each = late.descriptors()?;
        while let Some(one) = each.next()? {
            let name = text(late.name(one.dll_name_rva.get(LE))?);
            let mut thunks = late.thunks(one.import_name_table_rva.get(LE))?;
            let mut count = 0;
            while thunks.next::<H>()?.is_some() {
                count += 1;
            }
            *needs.entry(name).or_default() += count;
        }
    }
    let here = cfg!(windows) && (is_ours(arch) || arch == Architecture::I386);
    let look = here
        .then(|| libraries::windows(path, head.is_type_64()))
        .flatten();
    about.needs = needs
        .into_iter()
        .map(|(name, count)| {
            let found = look.as_ref().map(|l| l.find(&name));
            (name, Some(count), found)
        })
        .collect();
    about.exports = file.exports()?.iter().map(|x| text(x.name())).collect();
    Ok(about)
}

/// What it says of itself: names and values.
fn version<'a, H: ImageNtHeaders>(file: &PeFile<'a, H, Read<'a>>) -> Option<Vec<(String, String)>> {
    let sections = file.section_table();
    let folder = file.data_directories();
    let all = folder.resource_directory(file.data(), &sections).ok()??;
    let of_kind = |table: ResourceDirectoryTable<'_>, id: Option<u16>| {
        let mut each = table.entries.iter();
        each.find(|e| id.is_none() || e.name_or_id().id() == id)
            .copied()
    };
    // Its kind, its name and its language.
    let names = of_kind(all.root().ok()?, Some(p::RT_VERSION))?;
    let languages = of_kind(names.data(all).ok()?.table()?, None)?;
    let entry = of_kind(languages.data(all).ok()?.table()?, None)?;
    let place = entry.data(all).ok()?.data()?;
    let bytes = sections.pe_data_at(file.data(), place.offset_to_data.get(LE))?;
    let size = (place.size.get(LE) as usize).min(bytes.len()).min(1 << 16);
    Some(strings(bytes.get(..size)?))
}

/// The texts of a `VS_VERSIONINFO`: each is its length, that of its value, 1 for a text, and
/// its name and value, all of it in UTF-16 and each at a multiple of four bytes.
pub fn strings(bytes: &[u8]) -> Vec<(String, String)> {
    let word = |at: usize| {
        let two = bytes.get(at..at + 2)?;
        Some(u16::from_le_bytes([two[0], two[1]]))
    };
    let read = |mut at: usize, end: usize| {
        let mut out = Vec::new();
        while at + 2 <= end {
            match word(at) {
                Some(0) | None => break,
                Some(c) => out.push(c),
            }
            at += 2;
        }
        (String::from_utf16_lossy(&out), at + 2)
    };
    let mut out = Vec::new();
    let mut at = 0;
    while let (Some(len), Some(value), Some(kind)) = (word(at), word(at + 2), word(at + 4)) {
        let end = (at + usize::from(len)).min(bytes.len());
        let (name, after) = read(at + 6, end);
        let after = after.next_multiple_of(4);
        let leaf = kind == 1 && value > 0;
        if leaf {
            out.push((name, read(after, end).0.trim().to_owned()));
        }
        // What holds others is entered, and its value is gone over.
        let next = if leaf {
            end
        } else {
            after + usize::from(value) * if kind == 1 { 2 } else { 1 }
        };
        at = next.max(at + 6).next_multiple_of(4);
    }
    out
}
