use std::collections::BTreeMap;
use std::path::PathBuf;

use ferret_plugin_sdk::Host;

use super::*;

fn sample(name: &str) -> PathBuf {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = if name.starts_with("sample") {
        "../../e2e/fixtures"
    } else {
        "tests"
    };
    own.join(folder).join(name)
}

/// The files that come out, by their path.
fn taken(name: &str) -> (BTreeMap<String, Vec<u8>>, extract::Out) {
    fn go(dir: &Path, from: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                go(&path, from, out);
            } else {
                let name = path
                    .strip_prefix(from)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(name, std::fs::read(path).unwrap());
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join(name);
    std::fs::copy(sample(name), &image).unwrap();
    let (to, done) = extract::extract(&image, &Host::default()).unwrap();
    let mut out = BTreeMap::new();
    go(&to, &to, &mut out);
    (out, done)
}

const LONG: &str = "Carpeta ñ/dentro/Un nombre bastante largo para un archivo.txt";

#[test]
fn a_disc_gives_its_files_with_their_whole_names() {
    for name in ["sample.iso", "plain.iso", "sample.img", "fixed.vhd"] {
        let (files, done) = taken(name);
        assert_eq!(files["kiwi.txt"], b"The kiwi is green\n", "{name}");
        assert_eq!(
            files.get(LONG).map(Vec::as_slice),
            Some(&b"melon"[..]),
            "{name}: {:?}",
            files.keys()
        );
        assert_eq!(files["large.bin"].len(), 30_000, "{name}");
        assert_eq!((done.failed, done.files), (0, files.len()), "{name}");
    }
}

#[test]
fn every_kind_of_disk_gives_the_same_files() {
    let (first, done) = taken("sample.qcow2");
    assert_eq!(done.failed, 0);
    let names: Vec<_> = first.keys().map(String::as_str).collect();
    assert_eq!(first["1 START/kiwi.txt"], b"The kiwi is green\n");
    assert_eq!(first["3 DATA/kiwi.txt"], b"The kiwi is green\n");
    assert_eq!(first[&format!("2 ROOT/{LONG}")], b"melon", "{names:?}");
    assert_eq!(first["2 ROOT/large.bin"], first["3 DATA/largo ñ.bin"]);
    assert_eq!(done.others, 1, "the link");
    for name in [
        "plain.qcow2",
        "sample.vhd",
        "sample.vhdx",
        "sample.vmdk",
        "plain.vmdk",
    ] {
        assert!(taken(name).0 == first, "{name}");
    }
}

#[test]
fn says_what_the_disk_is() {
    let shown = |name: &str| format!("{:?}", show(&sample(name), "en").unwrap());
    let disc = shown("sample.iso");
    assert!(
        disc.contains("new (UEFI) and old (BIOS)") && disc.contains("UDF"),
        "{disc}"
    );
    assert!(disc.contains("kiwi.txt") && disc.contains("Carpeta ñ/") && disc.contains("KIWI"));
    assert!(shown("plain.iso").contains("It does not say so"));
    let disk = shown("sample.vhdx");
    for what in [
        "VHDX",
        "GPT",
        "START",
        "ROOT",
        "DATA",
        "NTFS",
        "ext",
        "Yes, new ones (UEFI)",
    ] {
        assert!(disk.contains(what), "{what}: {disk}");
    }
    assert!(shown("sample.wim").contains("Kiwi 11"));
    let alone = show(&sample("changes.qcow2"), "es").unwrap_err();
    assert!(alone.contains("hace falta también el otro"), "{alone}");
}

#[test]
fn an_img_that_is_not_a_disk_leaves_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.img");
    std::fs::write(&path, vec![7; 5000]).unwrap();
    assert!(show(&path, "en").unwrap().is_empty());
    assert!(show(&dir.path().join("a.iso"), "en").is_err());
}

#[test]
fn a_damaged_image_does_not_stop_it() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "sample.iso",
        "sample.img",
        "sample.qcow2",
        "sample.vmdk",
        "sample.wim",
        "plain.qcow2",
    ] {
        let whole = std::fs::read(sample(name)).unwrap();
        let path = dir.path().join(name);
        for part in 1..12 {
            std::fs::write(&path, &whole[..whole.len() * part / 12]).unwrap();
            let _ = show(&path, "en");
            if let Ok((to, _)) = extract::extract(&path, &Host::default()) {
                std::fs::remove_dir_all(to).unwrap();
            }
        }
        // Wrong numbers where the tables are.
        let mut seed = 7u32;
        for _ in 0..60 {
            let mut wrong = whole.clone();
            for _ in 0..40 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let at = (seed >> 8) as usize % wrong.len();
                let near = if seed & 1 == 0 { at } else { at % 4096 };
                wrong[near] = (seed >> 3) as u8;
            }
            std::fs::write(&path, wrong).unwrap();
            let _ = show(&path, "en");
            if let Ok((to, _)) = extract::extract(&path, &Host::default()) {
                std::fs::remove_dir_all(to).unwrap();
            }
        }
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "{name}: something is left"
        );
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn a_name_never_leaves_its_folder() {
    assert_eq!(extract::safe("../../x"), ".._.._x");
    assert_eq!(extract::safe(".."), "_");
    assert_eq!(extract::safe("a\\b:c"), "a_b_c");
    assert_eq!(extract::safe("CON.txt"), "_CON.txt");
    assert_eq!(extract::safe("ñ .txt"), "ñ .txt");
}
