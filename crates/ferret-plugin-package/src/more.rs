//! Programs in one file (AppImage, snap, Flatpak), those of Windows (MSI) and the packages
//! of .NET and Rust.
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use ferret_plugin_sdk::{PreviewBlock, human_size, read_limited, tr};
use zip::ZipArchive;

use crate::squash::{Disk, MAX_FILES};
use crate::{MAX_LIST, MAX_META, file_table, read_zip, summary};

/// What is shown, and its icon.
pub type Shown = (Vec<PreviewBlock>, Option<Vec<u8>>);

const MAX_ICON: u64 = 4 * 1024 * 1024;

fn listed(disk: &Disk, lang: &str) -> [PreviewBlock; 2] {
    let files = disk.files();
    let total = files.iter().fold(0u64, |n, f| n.saturating_add(f.1));
    let mut size = human_size(total);
    if files.len() >= MAX_FILES {
        size.insert_str(0, "> ");
    }
    let rows = files
        .iter()
        .take(MAX_LIST)
        .map(|(p, s)| vec![p.clone(), human_size(*s)]);
    [
        PreviewBlock::field(tr(lang, "Unpacked", "Descomprimido"), size),
        file_table(lang, rows.collect(), files.len()),
    ]
}

/// The keys of a part of a `.desktop` file or of a Flatpak, in the language of the user.
fn section<'a>(text: &'a str, name: &str) -> HashMap<&'a str, &'a str> {
    let lines = text.lines().skip_while(|l| l.trim() != name).skip(1);
    let lines = lines.take_while(|l| !l.starts_with('['));
    lines
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect()
}

pub fn appimage(mut file: File, lang: &str) -> Result<Shown, String> {
    let bad = || tr(lang, "Damaged AppImage", "AppImage dañado").to_owned();
    let mut head = [0; 64];
    file.read_exact(&mut head).map_err(|_| bad())?;
    if &head[..4] != b"\x7fELF" {
        return Err(bad());
    }
    if &head[8..11] == b"AI\x01" {
        return Err(tr(
            lang,
            "It is an AppImage of the first kind, which is no longer made",
            "Es un AppImage del primer tipo, que ya no se hace",
        )
        .into());
    }
    // The disk goes after the program that opens it.
    let number = |at: usize, len: usize| {
        head[at..at + len]
            .iter()
            .rev()
            .fold(0u64, |n, b| n << 8 | u64::from(*b))
    };
    let end = if head[4] == 2 {
        number(40, 8).saturating_add(number(58, 2) * number(60, 2))
    } else {
        number(32, 4) + number(46, 2) * number(48, 2)
    };
    let arch = match number(18, 2) {
        3 => "x86",
        40 => "ARM",
        62 => "x86-64",
        183 => "ARM64",
        _ => "",
    };
    let disk = Disk::open(file, end).ok_or_else(bad)?;
    let root = disk.root().and_then(|r| disk.list(&r)).ok_or_else(bad)?;
    let desktop = root.iter().find(|(n, _)| n.ends_with(".desktop"));
    let text = desktop
        .and_then(|(n, _)| disk.read(n, MAX_META))
        .unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let keys = section(&text, "[Desktop Entry]");
    let own = |key: &str| {
        let mine = keys.get(format!("{key}[{lang}]").as_str());
        mine.or(keys.get(key))
            .copied()
            .unwrap_or_default()
            .to_owned()
    };
    let mut blocks = summary(
        lang,
        "AppImage",
        &own("Name"),
        &own("X-AppImage-Version"),
        &[
            ("Description", own("Comment")),
            ("Architecture", arch.into()),
            (
                "Categories",
                own("Categories").trim_matches(';').replace(';', ", "),
            ),
            (
                "Opens",
                own("MimeType").trim_matches(';').replace(';', ", "),
            ),
        ],
    );
    blocks.extend(listed(&disk, lang));
    let icon = disk
        .read(".DirIcon", MAX_ICON)
        .or_else(|| disk.read(&format!("{}.png", own("Icon")), MAX_ICON));
    Ok((blocks, icon))
}

/// One key of the start of a YAML file, and its text of many lines.
fn yaml(text: &str, key: &str) -> String {
    let mut lines = text.lines();
    let start = format!("{key}:");
    let Some(first) = lines.find_map(|l| l.strip_prefix(&start)) else {
        return String::new();
    };
    let first = first.trim();
    if !first.is_empty() && !first.starts_with(['|', '>']) {
        return first.trim_matches(['"', '\'']).to_owned();
    }
    let rest = lines.take_while(|l| l.is_empty() || l.starts_with([' ', '-']));
    rest.map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

pub fn snap(file: File, lang: &str) -> Result<Shown, String> {
    let disk =
        Disk::open(file, 0).ok_or_else(|| tr(lang, "Damaged snap", "Snap dañado").to_owned())?;
    let text = disk.read("meta/snap.yaml", MAX_META).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let how = match yaml(&text, "confinement").as_str() {
        "strict" => tr(
            lang,
            "Only sees what it is allowed to",
            "Solo ve lo que se le permite",
        )
        .into(),
        "classic" => tr(lang, "Sees the whole system", "Ve todo el sistema").into(),
        other => other.to_owned(),
    };
    let title = yaml(&text, "title");
    let mut blocks = summary(
        lang,
        "Snap",
        if title.is_empty() {
            yaml(&text, "name")
        } else {
            title
        }
        .as_str(),
        &yaml(&text, "version"),
        &[
            ("Summary", yaml(&text, "summary")),
            ("Permissions", how),
            (
                "Architecture",
                yaml(&text, "architectures")
                    .replace("- ", "")
                    .replace('\n', ", "),
            ),
            ("Depends on", yaml(&text, "base")),
            ("License", yaml(&text, "license")),
        ],
    );
    let about = yaml(&text, "description");
    if !about.is_empty() {
        blocks.push(PreviewBlock::text(about));
    }
    blocks.extend(listed(&disk, lang));
    let icon = ["meta/gui/icon.png", "meta/icon.png"]
        .iter()
        .find_map(|p| disk.read(p, MAX_ICON));
    Ok((blocks, icon))
}

pub fn flatpak(mut file: File, lang: &str) -> Result<Shown, String> {
    // It says what it is at its start, without compressing.
    let head = read_limited(Read::by_ref(&mut file).take(MAX_META), MAX_META, "it")?;
    let find = |what: &[u8], from: usize| {
        let at = head
            .get(from..)?
            .windows(what.len())
            .position(|w| w == what)?;
        Some(from + at)
    };
    if find(b"flatpak\0", 0).is_none_or(|at| at > 64) {
        return Err(tr(lang, "Damaged Flatpak", "Flatpak dañado").into());
    }
    let until_zero = |from: usize| {
        let part = head.get(from..).unwrap_or_default();
        let end = part.iter().position(|b| *b == 0).unwrap_or(part.len());
        String::from_utf8_lossy(&part[..end]).into_owned()
    };
    let app = find(b"[Application]", 0);
    let text = until_zero(
        app.or_else(|| find(b"[Runtime]", 0))
            .ok_or("Damaged Flatpak")?,
    );
    let keys = section(
        &text,
        if app.is_some() {
            "[Application]"
        } else {
            "[Runtime]"
        },
    );
    let can = section(&text, "[Context]");
    let get = |from: &HashMap<&str, &str>, key: &str| {
        let value = from.get(key).copied().unwrap_or_default();
        value.trim_matches(';').replace(';', ", ")
    };
    let name = get(&keys, "name");
    // `app/org.example.Kiwi/x86_64/stable`
    let full = find(format!("/{name}/").as_bytes(), 0).map(|at| until_zero(at + name.len() + 2));
    let full = full.unwrap_or_default();
    let (arch, branch) = full.split_once('/').unwrap_or_default();
    let icon = find(b"icon-128\0", 0).or_else(|| find(b"icon-64\0", 0));
    let icon = icon
        .and_then(|at| find(b"\x89PNG\r\n\x1a\n", at))
        .map(|at| head[at..].to_vec());
    let blocks = summary(
        lang,
        "Flatpak",
        &name,
        branch,
        &[
            ("Architecture", arch.into()),
            ("Depends on", get(&keys, "runtime")),
            (
                "Reaches the network",
                if get(&can, "shared").contains("network") {
                    tr(lang, "Yes", "Sí")
                } else {
                    "No"
                }
                .into(),
            ),
            ("Files it sees", get(&can, "filesystems")),
            ("Devices", get(&can, "devices")),
        ],
    );
    Ok((blocks, icon))
}

pub fn msi(file: File, lang: &str) -> Result<Shown, String> {
    let bad =
        |e: std::io::Error| format!("{}: {e}", tr(lang, "It cannot be read", "No se puede leer"));
    let mut package = msi::Package::open(file).map_err(bad)?;
    let mut rows = |table: &str, columns: &[&str]| -> Vec<Vec<String>> {
        if !package.has_table(table) {
            return Vec::new();
        }
        let found = package.select_rows(msi::Select::table(table).columns(columns));
        let all = found.into_iter().flatten().take(MAX_FILES);
        let text = |v: &msi::Value| match v {
            msi::Value::Str(s) => s.clone(),
            msi::Value::Int(n) => n.to_string(),
            msi::Value::Null | msi::Value::Binary => String::new(),
        };
        all.map(|r| (0..r.len()).map(|i| text(&r[i])).collect())
            .collect()
    };
    let known: HashMap<String, String> = rows("Property", &["Property", "Value"])
        .into_iter()
        .filter_map(|mut r| Some((r.first()?.clone(), r.pop()?)))
        .collect();
    let services: Vec<String> = rows("ServiceInstall", &["Name"])
        .into_iter()
        .flatten()
        .collect();
    // `KIWI~1.TXT|kiwi.txt`: a short name and the real one.
    let files = rows("File", &["FileName", "FileSize"])
        .into_iter()
        .filter_map(|r| {
            let name = r.first()?.rsplit('|').next()?.to_owned();
            Some((name, r.get(1)?.parse::<u64>().unwrap_or_default()))
        });
    let files: Vec<(String, u64)> = files.collect();
    let runs = rows("CustomAction", &["Action"]).len();
    let get = |key: &str| known.get(key).cloned().unwrap_or_default();
    let whom = if get("ALLUSERS") == "1" {
        tr(lang, "Everyone in this computer", "Todos en este equipo")
    } else {
        tr(lang, "Only you, or as you choose", "Solo tú, o como elijas")
    };
    let info = package.summary_info();
    let arch = info
        .arch()
        .unwrap_or_default()
        .replace("Intel", "x86")
        .replace("x64", "x86-64");
    let total = files.iter().fold(0u64, |n, f| n.saturating_add(f.1));
    let mut blocks = summary(
        lang,
        "Windows installer",
        &get("ProductName"),
        &get("ProductVersion"),
        &[
            ("Author", get("Manufacturer")),
            ("Summary", info.comments().unwrap_or_default().into()),
            ("Architecture", arch),
            ("Installed for", whom.into()),
            ("Installed size", human_size(total)),
            ("Services", services.join(", ")),
            (
                "Own steps",
                if runs == 0 {
                    String::new()
                } else {
                    runs.to_string()
                },
            ),
            (
                "Signed",
                if package.has_digital_signature() {
                    tr(
                        lang,
                        "Yes, but not checked here",
                        "Sí, pero aquí no se comprueba",
                    )
                } else {
                    "No"
                }
                .into(),
            ),
        ],
    );
    let shown = files
        .iter()
        .take(MAX_LIST)
        .map(|(n, s)| vec![n.clone(), human_size(*s)]);
    blocks.push(file_table(lang, shown.collect(), files.len()));
    Ok((blocks, None))
}

pub fn nuspec(zip: &mut ZipArchive<File>, lang: &str) -> Result<Shown, String> {
    let name = zip
        .file_names()
        .filter_map(Result::ok)
        .find(|n| n.ends_with(".nuspec") && !n.contains('/'));
    let name = name
        .map(std::borrow::Cow::into_owned)
        .ok_or("Package has no .nuspec")?;
    let text = read_zip(zip, &name)?;
    let text = String::from_utf8_lossy(&text);
    let xml = roxmltree::Document::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("{name}: {e}"))?;
    let meta = xml
        .root_element()
        .children()
        .find(|n| n.has_tag_name("metadata") || n.tag_name().name() == "metadata");
    let get = |key: &str| {
        let own = meta.and_then(|m| m.children().find(|n| n.tag_name().name() == key));
        own.and_then(|n| n.text())
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let mut needs: Vec<String> = Vec::new();
    for one in xml
        .descendants()
        .filter(|n| n.tag_name().name() == "dependency")
    {
        let text = format!(
            "{} {}",
            one.attribute("id").unwrap_or_default(),
            one.attribute("version").unwrap_or_default()
        );
        if !needs.contains(&text) {
            needs.push(text);
        }
    }
    let blocks = summary(
        lang,
        ".NET package",
        &get("id"),
        &get("version"),
        &[
            ("Description", get("description")),
            ("Author", get("authors")),
            ("License", get("license")),
            ("Home page", get("projectUrl")),
            ("Depends on", needs.join(", ")),
        ],
    );
    let icon = get("icon").replace('\\', "/");
    let icon = (!icon.is_empty())
        .then(|| read_zip(zip, &icon).ok())
        .flatten();
    Ok((blocks, icon))
}

pub fn rust(mut file: File, lang: &str) -> Result<Shown, String> {
    let bad =
        |e: std::io::Error| format!("{}: {e}", tr(lang, "It cannot be read", "No se puede leer"));
    file.seek(SeekFrom::Start(0)).map_err(bad)?;
    // 512 MB unpacked: a small file may hide a huge one.
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file).take(512 * 1024 * 1024));
    let (mut about, mut rows, mut total) = (toml::Table::new(), Vec::new(), 0);
    for entry in tar.entries().map_err(bad)? {
        let entry = entry.map_err(bad)?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(bad)?.to_string_lossy().into_owned();
        total += 1;
        if rows.len() < MAX_LIST {
            rows.push(vec![path.clone(), human_size(entry.size())]);
        }
        if path.ends_with("/Cargo.toml") && path.matches('/').count() == 1 {
            let text = read_limited(entry, MAX_META, "Cargo.toml")?;
            about = String::from_utf8_lossy(&text)
                .parse()
                .map_err(|e| format!("Cargo.toml: {e}"))?;
        }
    }
    let own = about
        .get("package")
        .and_then(|p| p.as_table())
        .cloned()
        .unwrap_or_default();
    let get = |key: &str| match own.get(key) {
        Some(toml::Value::String(s)) => s.trim().to_owned(),
        Some(toml::Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    };
    let needs = about.get("dependencies").and_then(|d| d.as_table());
    let needs = needs.map(|d| d.keys().cloned().collect::<Vec<_>>().join(", "));
    let mut blocks = summary(
        lang,
        "Rust crate",
        &get("name"),
        &get("version"),
        &[
            ("Description", get("description")),
            ("Author", get("authors")),
            ("License", get("license")),
            ("Needs Rust", get("rust-version")),
            (
                "Home page",
                [get("homepage"), get("repository")]
                    .into_iter()
                    .find(|t| !t.is_empty())
                    .unwrap_or_default(),
            ),
            ("Depends on", needs.unwrap_or_default()),
        ],
    );
    blocks.push(file_table(lang, rows, total));
    Ok((blocks, None))
}
