//! From the published package to an installed plugin.
use std::fs::File;
use std::path::Path;

use ferret_plugins::{Plugin, sandbox};

/// Ferret does not install larger ones.
const MOST: u64 = 64 << 20;

pub fn all(packages: &Path, into: &Path) -> Vec<Result<Plugin, String>> {
    let Ok(files) = std::fs::read_dir(packages) else {
        return Vec::new();
    };
    let mut files: Vec<_> = files
        .filter_map(|f| Some(f.ok()?.path()))
        .filter(|p| {
            p.to_string_lossy().ends_with(".tar.gz") || p.extension().is_some_and(|e| e == "zip")
        })
        .collect();
    files.sort();
    files
        .iter()
        .map(|f| one(f, into).map_err(|e| format!("{}: {e}", f.display())))
        .collect()
}

fn one(package: &Path, into: &Path) -> Result<Plugin, String> {
    let text = |e: &dyn std::fmt::Display| e.to_string();
    let file = File::open(package).map_err(|e| text(&e))?;
    let size = file.metadata().map_err(|e| text(&e))?.len();
    if size > MOST {
        return Err(format!("{size} bytes: Ferret does not install over 64 MB"));
    }
    let name = package
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    // `official-pdf-0.6.0-linux-x86_64.tar.gz`
    let digits = |(i, _): &(usize, &str)| name[i + 1..].starts_with(|c: char| c.is_ascii_digit());
    let cut = name
        .match_indices('-')
        .find(digits)
        .ok_or("a name without version")?
        .0;
    let (id, rest) = (&name[..cut], &name[cut + 1..]);
    let version = rest
        .split_once("-linux")
        .or(rest.split_once("-windows"))
        .ok_or("a name without system")?
        .0;
    let dir = into.join(id);
    std::fs::create_dir_all(&dir).map_err(|e| text(&e))?;
    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(file).map_err(|e| text(&e))?;
        zip.extract(&dir).map_err(|e| text(&e))?;
    } else {
        tar::Archive::new(flate2::read::GzDecoder::new(file))
            .unpack(&dir)
            .map_err(|e| text(&e))?;
    }
    let mut plugin = Plugin::load(&dir).map_err(|e| text(&e))?;
    let m = &plugin.manifest;
    if m.id != id || m.version != version {
        return Err(format!("its manifest says {} {}", m.id, m.version));
    }
    // An older Ferret reads this one.
    let old = std::fs::read_to_string(dir.join("plugin.toml")).map_err(|e| text(&e))?;
    if !old.contains(&format!("version = \"{version}\"")) {
        return Err("plugin.toml has another version".into());
    }
    let program = &m.command[0];
    if !dir.join(program).is_file() {
        return Err(format!("it has no {program}"));
    }
    for (language, title) in [("en", "# "), ("es", "# ")] {
        if !plugin
            .help(language)
            .is_some_and(|h| h.starts_with(title) && h.len() > 200)
        {
            return Err(format!("it has no help in {language}"));
        }
    }
    if ["en", "es"]
        .iter()
        .any(|l| plugin.help(l).is_some_and(|h| crate::bench::has_emoji(&h)))
    {
        return Err("its help has emoji, which Ferret cannot draw".into());
    }
    if plugin.help("en") == plugin.help("es") {
        return Err("its help is not translated".into());
    }
    plugin.policy.sandbox = sandbox::available();
    // What a person accepts the first time.
    plugin.policy.granted = plugin.manifest.permissions.iter().copied().collect();
    Ok(plugin)
}
