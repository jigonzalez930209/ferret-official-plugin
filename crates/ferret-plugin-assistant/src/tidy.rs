//! From what the model says to names and places that can be: it can say anything.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::Change;

const MOST_FILES: usize = 150;

/// The loose files of a folder, and its folders. The hidden ones are not touched.
pub fn inside(folder: &Path) -> Result<(Vec<PathBuf>, Vec<String>, bool), String> {
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    for item in std::fs::read_dir(folder)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        let name = item.file_name().to_string_lossy().into_owned();
        let Ok(kind) = item.file_type() else { continue };
        if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        if kind.is_dir() {
            folders.push(name);
        } else if kind.is_file() {
            files.push(item.path());
        }
    }
    files.sort();
    folders.sort();
    folders.truncate(40);
    let more = files.len() > MOST_FILES;
    files.truncate(MOST_FILES);
    Ok((files, folders, more))
}

/// A name that every system takes, or none.
fn clean(name: &str) -> Option<String> {
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    let name: String = name.chars().map(|c| if bad(c) { ' ' } else { c }).collect();
    let words: Vec<_> = name.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(100).collect();
    let name = name.trim_matches(|c: char| c == '.' || c == ' ').to_owned();
    let first = name.split('.').next().unwrap_or_default().to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str())
        || (first.len() == 4 && (first.starts_with("COM") || first.starts_with("LPT")));
    (name.chars().any(char::is_alphanumeric) && !device).then_some(name)
}

/// The new name of a file, always with its extension.
pub fn file_name(said: &str, path: &Path) -> Option<String> {
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    let mut name = clean(said)?;
    if let Some(ext) = ext {
        let end = format!(".{}", ext.to_lowercase());
        if name.to_lowercase().ends_with(&end) {
            name.truncate(name.len() - end.len());
        }
        name = format!("{}.{ext}", clean(&name)?);
    }
    Some(name)
}

/// `path`, or with a number when it is taken, there or by another proposal.
pub fn free(path: &Path, others: &[Change]) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()));
    let ext = ext.unwrap_or_default();
    let taken = |p: &Path| p.symlink_metadata().is_ok() || others.iter().any(|c| c.to == p);
    let mut free = path.to_path_buf();
    let mut n = 2;
    while taken(&free) {
        free.set_file_name(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    free
}

/// The moves of `{"folders": [{"name", "files": [1, 2]}]}`.
pub fn moves(
    said: &serde_json::Value,
    folder: &Path,
    files: &[PathBuf],
    folders: &[String],
) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    let mut done = BTreeSet::new();
    for one in said["folders"].as_array().into_iter().flatten().take(20) {
        let Some(name) = one["name"].as_str().and_then(clean) else {
            continue;
        };
        // One that is there already, whatever its capitals.
        let same = folders
            .iter()
            .find(|f| f.to_lowercase() == name.to_lowercase());
        let into = folder.join(same.unwrap_or(&name));
        // A file with that name is in the way.
        if into.is_file() {
            continue;
        }
        for number in one["files"].as_array().into_iter().flatten() {
            let index = number.as_u64().and_then(|n| usize::try_from(n).ok());
            let Some(file) = index.and_then(|n| files.get(n.checked_sub(1)?)) else {
                continue;
            };
            let name = file.file_name().unwrap_or_default();
            if done.insert(file) {
                out.push(Change {
                    from: file.clone(),
                    to: free(&into.join(name), &out),
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_answer_becomes_a_good_name() {
        let path = Path::new("/x/scan 1.PDF");
        for (said, name) in [
            (
                "2026-01-02 Factura: luz/gas",
                Some("2026-01-02 Factura luz gas.PDF"),
            ),
            ("Contrato.pdf", Some("Contrato.PDF")),
            ("  ../../etc/passwd ", Some("etc passwd.PDF")),
            ("a\nb", Some("a b.PDF")),
            ("CON", None),
            ("...", None),
            ("", None),
        ] {
            assert_eq!(file_name(said, path).as_deref(), name, "{said:?}");
        }
        assert_eq!(
            file_name("Leeme", Path::new("/x/README")).as_deref(),
            Some("Leeme")
        );
    }

    #[test]
    fn files_go_where_the_model_says_once() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["a.txt", "b.txt", "c.txt", ".hidden"] {
            std::fs::write(dir.path().join(f), "").unwrap();
        }
        std::fs::create_dir(dir.path().join("Fotos")).unwrap();
        std::fs::write(dir.path().join("Fotos/a.txt"), "").unwrap();
        let (files, folders, more) = inside(dir.path()).unwrap();
        assert_eq!(
            (files.len(), folders.as_slice(), more),
            (3, &["Fotos".to_owned()][..], false)
        );
        let said = serde_json::json!({"folders": [
            {"name": "fotos", "files": [1, 1, 9, 0, -3, "x"]},
            {"name": "../fuera", "files": [2, 1]},
            {"name": "c.txt", "files": [3]},
            {"name": "", "files": [3]},
        ]});
        let moves = moves(&said, dir.path(), &files, &folders);
        let shown: Vec<_> = moves
            .iter()
            .map(|c| c.to.strip_prefix(dir.path()).unwrap().to_owned())
            .collect();
        assert_eq!(
            shown,
            [Path::new("Fotos/a (2).txt"), Path::new("fuera/b.txt")]
        );
    }
}
