//! Whether the libraries a program needs are in this computer.
use std::path::{Path, PathBuf};

use ferret_plugin_sdk::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    Beside,
    System,
    No,
}

impl Found {
    pub fn text(self, lang: &str) -> &'static str {
        match self {
            Self::Beside => tr(lang, "Next to it", "Junto a él"),
            Self::System => tr(lang, "Yes", "Sí"),
            Self::No => tr(lang, "Missing", "Falta"),
        }
    }
}

/// Where they are looked for.
pub struct Look {
    own: Vec<PathBuf>,
    system: Vec<PathBuf>,
    windows: bool,
}

impl Look {
    pub fn find(&self, name: &str) -> Found {
        let is_in = |dirs: &[PathBuf]| dirs.iter().any(|d| d.join(name).is_file());
        // These have no file: Windows puts another in their place.
        let virtual_one = self.windows && {
            let low = name.to_lowercase();
            low.starts_with("api-ms-win-") || low.starts_with("ext-ms-")
        };
        // A name with a folder is not one of the system.
        if name.contains(['/', '\\']) {
            return if Path::new(name).is_file() {
                Found::System
            } else {
                Found::No
            };
        }
        if is_in(&self.own) {
            Found::Beside
        } else if virtual_one || is_in(&self.system) {
            Found::System
        } else {
            Found::No
        }
    }
}

/// None when those of the system cannot be seen from here, as then all would be missing.
pub fn linux(program: &Path, places: &[String]) -> Option<Look> {
    let home = program.parent().unwrap_or(Path::new("."));
    let from = home.to_string_lossy();
    let own = places
        .iter()
        .filter(|p| !p.is_empty())
        .map(|p| PathBuf::from(p.replace("${ORIGIN}", &from).replace("$ORIGIN", &from)))
        .collect();
    let arch = std::env::consts::ARCH;
    let mut system: Vec<PathBuf> = ["/lib", "/usr/lib", "/lib64", "/usr/lib64", "/usr/local/lib"]
        .iter()
        .map(PathBuf::from)
        .collect();
    for base in ["/lib", "/usr/lib", "/usr/local/lib"] {
        system.push(format!("{base}/{arch}-linux-gnu").into());
    }
    // Those that the system adds, one in each line.
    for file in std::fs::read_dir("/etc/ld.so.conf.d")
        .into_iter()
        .flatten()
        .flatten()
    {
        let text = std::fs::read_to_string(file.path()).unwrap_or_default();
        let lines = text.lines().map(str::trim).filter(|l| l.starts_with('/'));
        system.extend(lines.map(PathBuf::from));
    }
    let look = Look {
        own,
        system,
        windows: false,
    };
    (look.find("libc.so.6") == Found::System).then_some(look)
}

/// The same in Windows, which also looks next to the program.
pub fn windows(program: &Path, bits_64: bool) -> Option<Look> {
    let root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()));
    let folder = if bits_64 { "System32" } else { "SysWOW64" };
    let look = Look {
        own: program
            .parent()
            .map(Path::to_path_buf)
            .into_iter()
            .collect(),
        system: vec![root.join(folder), root.join(folder).join("drivers"), root],
        windows: true,
    };
    (look.find("kernel32.dll") == Found::System).then_some(look)
}
