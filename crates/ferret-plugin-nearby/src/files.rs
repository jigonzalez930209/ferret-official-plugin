//! What is sent: the chosen files, and all that is inside the folders.
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// More than this is better sent in a ZIP.
pub const MOST: usize = 5000;

#[derive(Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    /// With its folders, always with `/`.
    pub name: String,
    pub size: u64,
    /// As `2026-01-02T03:04:05Z`.
    pub modified: Option<String>,
}

/// Links are left out: what they lead to was not chosen.
pub fn all(paths: &[PathBuf]) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    for path in paths {
        add(path, "", &mut out)?;
    }
    Ok(out)
}

fn add(path: &Path, folder: &str, out: &mut Vec<Item>) -> Result<(), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let fail = |e: std::io::Error| format!("{name}: {e}");
    let meta = path.symlink_metadata().map_err(fail)?;
    let name = format!("{folder}{name}");
    if meta.is_dir() {
        let mut inside: Vec<_> = std::fs::read_dir(path)
            .map_err(fail)?
            .filter_map(|f| Some(f.ok()?.path()))
            .collect();
        inside.sort();
        for one in inside {
            add(&one, &format!("{name}/"), out)?;
        }
    } else if meta.is_file() {
        if out.len() == MOST {
            return Err(format!("> {MOST}"));
        }
        out.push(Item {
            path: path.to_owned(),
            name,
            size: meta.len(),
            modified: meta.modified().ok().and_then(date),
        });
    }
    Ok(())
}

fn date(time: SystemTime) -> Option<String> {
    let seconds = time.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    let (days, rest) = (seconds / 86400, seconds % 86400);
    // The civil calendar, counted from the first of March of the year 0.
    let z = days + 719_468;
    let (era, day) = (z / 146_097, z % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let m = (5 * of_year + 2) / 153;
    let d = of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    Some(format!(
        "{year:04}-{month:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    ))
}

/// Phones look at it to choose the gallery or the files.
pub fn kind(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    match ext.as_deref().unwrap_or_default() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "apk" => "application/vnd.android.package-archive",
        "txt" | "md" => "text/plain",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn folders_go_with_what_they_have() {
        let dir = tempfile::tempdir().unwrap();
        let trip = dir.path().join("viaje");
        std::fs::create_dir_all(trip.join("día 1")).unwrap();
        std::fs::write(trip.join("día 1/a.jpg"), "123").unwrap();
        std::fs::write(trip.join("b.txt"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", trip.join("c")).unwrap();
        let items = all(&[trip.join("b.txt"), trip]).unwrap();
        let names: Vec<_> = items.iter().map(|i| (i.name.as_str(), i.size)).collect();
        assert_eq!(
            names,
            [("b.txt", 0), ("viaje/b.txt", 0), ("viaje/día 1/a.jpg", 3)]
        );
        assert!(all(&["/nothing".into()]).is_err());
    }

    #[test]
    fn dates() {
        let at = |s| date(SystemTime::UNIX_EPOCH + Duration::from_secs(s)).unwrap();
        assert_eq!(at(0), "1970-01-01T00:00:00Z");
        assert_eq!(at(951_827_696), "2000-02-29T12:34:56Z");
        assert_eq!(at(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
