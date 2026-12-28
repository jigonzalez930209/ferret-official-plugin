//! How a disk is divided, what is in each part, and whether a computer starts with it.
use std::io;

use crate::disk::{Volume, be, le};

/// Linux makes many inside one of the old kind; nobody has more.
const MAX_PARTS: usize = 128;

pub struct Part {
    pub name: String,
    pub volume: Volume,
    pub system: Option<&'static str>,
}

#[derive(Default)]
pub struct Boot {
    pub bios: bool,
    pub uefi: bool,
}

pub struct Layout {
    /// How it is divided: `GPT`, `MBR`, or nothing when it is only one.
    pub kind: &'static str,
    pub parts: Vec<Part>,
    pub boot: Boot,
}

/// The file system of a part, by the marks each one leaves.
pub fn system(v: &Volume) -> Option<&'static str> {
    let marks: [(u64, &[u8], &str); 19] = [
        (3, b"NTFS    ", "NTFS"),
        (3, b"EXFAT   ", "exFAT"),
        (3, b"-FVE-FS-", "BitLocker"),
        (0, b"LUKS\xba\xbe", "LUKS"),
        (54, b"FAT12", "FAT12"),
        (54, b"FAT16", "FAT16"),
        (82, b"FAT32", "FAT32"),
        (1080, b"\x53\xef", "ext"),
        (0, b"XFSB", "XFS"),
        (65600, b"_BHRfS_M", "Btrfs"),
        (0, b"hsqs", "SquashFS"),
        (4086, b"SWAPSPACE2", "Swap"),
        (512, b"LABELONE", "LVM"),
        (32, b"NXSB", "APFS"),
        (1024, b"H+", "HFS+"),
        (1024, b"HX", "HFS+"),
        (1024, b"\x10\x20\xf5\xf2", "F2FS"),
        (1024, b"\xe2\xe1\xf5\xe0", "EROFS"),
        (32769, b"CD001", "ISO 9660"),
    ];
    // Those of a disc with both have more in the newer one.
    let udf = |s: &u64| v.has(s * 2048 + 1, b"NSR02") || v.has(s * 2048 + 1, b"NSR03");
    if (16..32).any(|s| udf(&s)) {
        return Some("UDF");
    }
    let found = marks.iter().find(|(at, mark, _)| v.has(*at, mark));
    found.map(|(_, _, name)| *name)
}

pub fn read(whole: &Volume) -> io::Result<Layout> {
    let first = whole.bytes(0, 512)?;
    let marked = first[510..] == [0x55, 0xaa];
    let code = first[..440].iter().any(|b| *b != 0);
    let own = system(whole);
    if let Some(name) = own {
        let boot = if matches!(name, "ISO 9660" | "UDF") {
            disc(whole)
        } else {
            Boot::default()
        };
        return Ok(Layout {
            kind: "",
            parts: vec![Part {
                name: String::new(),
                volume: whole.clone(),
                system: own,
            }],
            boot,
        });
    }
    for sector in [512, 4096] {
        if whole.has(sector, b"EFI PART") {
            return gpt(whole, sector, code);
        }
    }
    let mut out = Layout {
        kind: "",
        parts: Vec::new(),
        boot: Boot::default(),
    };
    if !marked {
        return Ok(out);
    }
    let mut extended = None;
    let mut active = false;
    for entry in first[446..510].as_chunks::<16>().0 {
        let (kind, start, len) = (entry[4], le(entry, 8, 4) * 512, le(entry, 12, 4) * 512);
        active |= entry[0] == 0x80;
        match kind {
            0 => {}
            0x05 | 0x0f | 0x85 => extended = Some(start),
            _ => push(&mut out.parts, whole, String::new(), start, len),
        }
        out.boot.uefi |= kind == 0xef;
    }
    // Each one inside says where the next is.
    let mut next = extended;
    while let (Some(at), Some(base), true) = (next, extended, out.parts.len() < MAX_PARTS) {
        let Ok(table) = whole.bytes(at, 512) else {
            break;
        };
        let (one, two) = (&table[446..462], &table[462..478]);
        push(
            &mut out.parts,
            whole,
            String::new(),
            at.saturating_add(le(one, 8, 4) * 512),
            le(one, 12, 4) * 512,
        );
        let further = base.saturating_add(le(two, 8, 4) * 512);
        next = (two[4] != 0 && further > at).then_some(further);
    }
    if !out.parts.is_empty() {
        out.kind = "MBR";
        out.boot.bios = active && code;
    }
    Ok(out)
}

fn push(parts: &mut Vec<Part>, whole: &Volume, name: String, start: u64, len: u64) {
    if let Some(volume) = whole.part(start, len) {
        let system = system(&volume);
        parts.push(Part {
            name,
            volume,
            system,
        });
    }
}

fn gpt(whole: &Volume, sector: u64, code: bool) -> io::Result<Layout> {
    let head = whole.bytes(sector, 92)?;
    let (at, count, size) = (le(&head, 72, 8), le(&head, 80, 4), le(&head, 84, 4));
    let mut out = Layout {
        kind: "GPT",
        parts: Vec::new(),
        boot: Boot::default(),
    };
    if !(128..=4096).contains(&size) {
        return Ok(out);
    }
    for i in 0..count.min(MAX_PARTS as u64) {
        let entry = whole.bytes(at.saturating_mul(sector).saturating_add(i * size), 128)?;
        let kind = &entry[..16];
        if kind.iter().all(|b| *b == 0) {
            continue;
        }
        let (first, last) = (le(&entry, 32, 8), le(&entry, 40, 8));
        let letters = entry[56..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c));
        let name: Vec<u16> = letters.take_while(|c| *c != 0).collect();
        // The one that new computers start with, and the one that old ones need.
        out.boot.uefi |=
            kind == *b"\x28\x73\x2a\xc1\x1f\xf8\xd2\x11\xba\x4b\x00\xa0\xc9\x3e\xc9\x3b";
        out.boot.bios |= code && kind == *b"Hah!IdontNeedEFI";
        push(
            &mut out.parts,
            whole,
            String::from_utf16_lossy(&name),
            first.saturating_mul(sector),
            (last.saturating_add(1))
                .saturating_sub(first)
                .saturating_mul(sector),
        );
    }
    Ok(out)
}

/// What a disc says that computers can start with (El Torito).
fn disc(whole: &Volume) -> Boot {
    let mut boot = Boot::default();
    let catalog = (17..32u64).find_map(|s| {
        let sector = whole.bytes(s * 2048, 75).ok()?;
        (sector.starts_with(b"\0CD001") && sector[7..].starts_with(b"EL TORITO"))
            .then(|| le(&sector, 71, 4))
    });
    let Some(list) = catalog.and_then(|at| whole.bytes(at * 2048, 2048).ok()) else {
        return boot;
    };
    let mut platform = list[1];
    for entry in list.as_chunks::<32>().0.iter().skip(1) {
        match entry[0] {
            0x90 | 0x91 => platform = entry[1],
            0x88 if platform == 0xef => boot.uefi = true,
            0x88 => boot.bios |= be(entry, 0, 1) == 0x88,
            _ => {}
        }
    }
    boot
}
