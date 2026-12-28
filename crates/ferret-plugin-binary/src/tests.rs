use std::path::{Path, PathBuf};

use super::*;

fn sample(ext: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e/fixtures");
    folder.join(format!("sample.{ext}"))
}

fn shown(ext: &str, lang: &str) -> String {
    format!("{:?}", render(&sample(ext), lang).unwrap())
}

#[test]
fn says_what_each_file_is_and_what_it_offers() {
    for (ext, what, also) in [
        ("exe", "Program for the Windows terminal", "KERNEL32"),
        ("dll", "Library for Windows", "\"kiwi\""),
        ("elf", "Program for Linux", "libc.so.6"),
        ("so", "Library for Linux", "\"melon\""),
        ("o", "Piece of a program", "\"kiwi\""),
        ("a", "Library to build programs", "\"kiwi\""),
        ("lib", "Library to build programs", "kiwi"),
        ("rlib", "Library to build programs", "lib.rmeta"),
        ("wasm", "WebAssembly module", "\"kiwi\""),
    ] {
        let out = shown(ext, "en").to_lowercase();
        assert!(out.contains(&what.to_lowercase()), "{ext}: {out}");
        assert!(out.contains(&also.to_lowercase()), "{ext}: {out}");
    }
    assert!(shown("so", "es").contains("Biblioteca para Linux"));
}

#[test]
fn a_file_cut_anywhere_does_not_stop_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cut");
    for ext in ["exe", "dll", "elf", "so", "a", "rlib", "wasm"] {
        let whole = std::fs::read(sample(ext)).unwrap();
        for part in 0..60 {
            std::fs::write(&path, &whole[..whole.len() * part / 60]).unwrap();
            let _ = render(&path, "en");
        }
        // And with wrong numbers in it.
        for at in (0..whole.len().min(1200)).step_by(5) {
            let mut wrong = whole.clone();
            wrong[at] = 0xff;
            std::fs::write(&path, wrong).unwrap();
            let _ = render(&path, "en");
        }
    }
    std::fs::write(&path, "just a text").unwrap();
    assert!(render(&path, "en").is_err());
}

#[test]
fn reads_what_a_windows_program_says_of_itself() {
    fn node(name: &str, kind: u16, value: &[u8], words: usize, inside: &[u8]) -> Vec<u8> {
        let mut out = vec![0; 2];
        out.extend((words as u16).to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(value);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(inside);
        let len = out.len() as u16;
        out[..2].copy_from_slice(&len.to_le_bytes());
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }
    let leaf = |name: &str, value: &str| {
        let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
        let bytes: Vec<u8> = wide.iter().flat_map(|c| c.to_le_bytes()).collect();
        node(name, 1, &bytes, wide.len(), &[])
    };
    let both = [
        leaf("CompanyName", "Señor Kiwi"),
        leaf("FileVersion", "1.2"),
    ]
    .concat();
    let table = node("040904b0", 1, &[], 0, &both);
    let info = node("StringFileInfo", 1, &[], 0, &table);
    let all = node("VS_VERSION_INFO", 0, &[7; 52], 52, &info);
    let read = pe::strings(&all);
    assert!(
        read.contains(&("CompanyName".into(), "Señor Kiwi".into())),
        "{read:?}"
    );
    assert!(
        read.contains(&("FileVersion".into(), "1.2".into())),
        "{read:?}"
    );
    for end in 0..all.len() {
        let _ = pe::strings(&all[..end]);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_missing_library_is_said() {
    let look = libraries::linux(Path::new("/tmp/x"), &[]).unwrap();
    assert_eq!(look.find("libc.so.6"), libraries::Found::System);
    assert_eq!(look.find("libkiwi.so.9"), libraries::Found::No);
}
