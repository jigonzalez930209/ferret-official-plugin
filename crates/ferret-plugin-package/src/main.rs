#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! What a package is and what it brings, without installing it.
mod apk;
mod more;
mod rpm;
mod squash;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use ferret_plugin_sdk::{
    Host, PreviewBlock, Response, human_size, image_frame, read_limited, run_plugin, tr, trn,
};
use zip::ZipArchive;

const MAX_LIST: usize = 100;
const MAX_META: u64 = 8 * 1024 * 1024;

fn main() {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        render(path, &params.ferret)
    });
}

fn render(path: &Path, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let (mut blocks, icon) = match ext.as_str() {
        "deb" => (deb(file, lang)?, None),
        "rpm" => (rpm::blocks(file, lang)?, None),
        "appimage" => more::appimage(file, lang)?,
        "snap" => more::snap(file, lang)?,
        "flatpak" => more::flatpak(file, lang)?,
        "msi" => more::msi(file, lang)?,
        "crate" => more::rust(file, lang)?,
        _ => zipped(file, &ext, lang)?,
    };
    let mut frames = Vec::new();
    // Without an icon it is as good.
    if let Some(icon) = icon.and_then(|i| image::load_from_memory(&i).ok()) {
        frames.push(image_frame("package", 0, icon.thumbnail(128, 128), None)?);
        // An older one shows it above.
        if host.can("picture") {
            let text = tr(lang, "Its icon", "Su icono").into();
            blocks.insert(1, PreviewBlock::Picture { frame: 0, text });
        }
    }
    Ok(Response {
        blocks,
        frames,
        ..Default::default()
    })
}

/// The labels in Spanish.
fn word<'a>(lang: &str, english: &'a str) -> &'a str {
    if lang != "es" {
        return english;
    }
    match english {
        "Android app" => "Aplicación de Android",
        "Python wheel" => "Paquete de Python",
        "VS Code extension" => "Extensión de VS Code",
        "Java archive" => "Archivo de Java",
        "Debian package" => "Paquete de Debian",
        "RPM package" => "Paquete RPM",
        "Windows installer" => "Instalador de Windows",
        ".NET package" => "Paquete de .NET",
        "Rust crate" => "Paquete de Rust",
        "Type" => "Tipo",
        "Version code" => "Código de versión",
        "Minimum Android API" => "API mínima de Android",
        "Target Android API" => "API de Android para la que se hizo",
        "Permissions" => "Permisos",
        "Summary" => "Resumen",
        "Description" => "Descripción",
        "Author" => "Autor",
        "License" => "Licencia",
        "Requires Python" => "Necesita Python",
        "Needs VS Code" => "Necesita VS Code",
        "Needs Rust" => "Necesita Rust",
        "Home page" => "Página web",
        "Publisher" => "Editor",
        "Vendor" => "Fabricante",
        "Main class" => "Clase principal",
        "Built with" => "Compilado con",
        "Created by" => "Creado con",
        "Architecture" => "Arquitectura",
        "Installed size" => "Tamaño instalado",
        "Installed for" => "Se instala para",
        "Section" => "Sección",
        "Maintainer" => "Responsable",
        "Depends on" => "Depende de",
        "Categories" => "Categorías",
        "Opens" => "Abre",
        "Reaches the network" => "Usa la red",
        "Files it sees" => "Archivos que ve",
        "Devices" => "Dispositivos",
        "Services" => "Servicios",
        "Own steps" => "Pasos propios al instalar",
        "Signed" => "Firmado",
        other => other,
    }
}

/// Title (`name version`) and one line per known field that has a value.
fn summary(
    lang: &str,
    kind: &str,
    name: &str,
    version: &str,
    fields: &[(&str, String)],
) -> Vec<PreviewBlock> {
    let kind = word(lang, kind);
    let title = format!("{name} {version}").trim().to_owned();
    let mut blocks = vec![PreviewBlock::heading(
        1,
        if title.is_empty() { kind } else { &title },
    )];
    if !title.is_empty() {
        blocks.push(PreviewBlock::field(word(lang, "Type"), kind));
    }
    blocks.extend(
        fields
            .iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(k, v)| PreviewBlock::field(word(lang, k), v.trim())),
    );
    blocks
}

fn file_table(lang: &str, rows: Vec<Vec<String>>, total: usize) -> PreviewBlock {
    let files = tr(lang, "files", "archivos");
    PreviewBlock::Table {
        title: Some(if total > rows.len() {
            format!(
                "{} {} {} {total} {files}",
                tr(lang, "First", "Primeros"),
                rows.len(),
                tr(lang, "of", "de")
            )
        } else {
            trn(lang, total, ("file", "files"), ("archivo", "archivos"))
        }),
        headers: vec![
            tr(lang, "Path", "Ruta").into(),
            tr(lang, "Size", "Tamaño").into(),
        ],
        rows,
    }
}

/// `Key: value` text (JAR manifests, wheel metadata, Debian control files). Lines
/// starting with a space continue the one before.
struct Fields(Vec<(String, String)>);

impl Fields {
    fn parse(text: &str, keep_lines: bool) -> Self {
        let mut out: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            if let Some(more) = line.strip_prefix([' ', '\t']) {
                if let Some((_, value)) = out.last_mut() {
                    if keep_lines {
                        value.push('\n');
                    }
                    value.push_str(more);
                }
            } else if let Some((key, value)) = line.split_once(':') {
                out.push((key.to_owned(), value.trim().to_owned()));
            } else if line.trim().is_empty() && !out.is_empty() {
                // The first section describes the package itself.
                break;
            }
        }
        Self(out)
    }

    fn get(&self, key: &str) -> String {
        self.0
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    fn first(&self, keys: &[&str]) -> String {
        keys.iter()
            .map(|k| self.get(k))
            .find(|v| !v.is_empty())
            .unwrap_or_default()
    }
}

fn zipped(file: File, ext: &str, lang: &str) -> Result<more::Shown, String> {
    let mut zip = ZipArchive::new(file).map_err(|e| format!("Package is not a valid ZIP: {e}"))?;
    let mut icon = None;
    let mut blocks = match ext {
        "nupkg" => {
            let (blocks, own) = more::nuspec(&mut zip, lang)?;
            icon = own;
            blocks
        }
        "apk" => {
            let manifest = read_zip(&mut zip, "AndroidManifest.xml")?;
            let app = apk::parse(&manifest).unwrap_or_default();
            summary(
                lang,
                "Android app",
                &app.package,
                &app.version_name,
                &[
                    ("Version code", app.version_code),
                    ("Minimum Android API", app.min_sdk),
                    ("Target Android API", app.target_sdk),
                    ("Permissions", app.permissions.join(", ")),
                ],
            )
        }
        "whl" => {
            let name = zip
                .file_names()
                .filter_map(Result::ok)
                .find(|n| n.ends_with(".dist-info/METADATA"))
                .map(std::borrow::Cow::into_owned);
            let text = match name {
                Some(name) => read_zip(&mut zip, &name)?,
                None => Vec::new(),
            };
            let meta = Fields::parse(&String::from_utf8_lossy(&text), true);
            summary(
                lang,
                "Python wheel",
                &meta.get("Name"),
                &meta.get("Version"),
                &[
                    ("Summary", meta.get("Summary")),
                    ("Author", meta.first(&["Author", "Author-email"])),
                    ("License", meta.first(&["License-Expression", "License"])),
                    ("Requires Python", meta.get("Requires-Python")),
                    ("Home page", meta.get("Home-page")),
                ],
            )
        }
        "vsix" => {
            let text = read_zip(&mut zip, "extension/package.json").unwrap_or_default();
            let json: serde_json::Value = serde_json::from_slice(&text).unwrap_or_default();
            let get = |key: &str| json.get(key).and_then(|v| v.as_str()).unwrap_or("");
            let engine = json.pointer("/engines/vscode").and_then(|v| v.as_str());
            // `%key%` texts live in a translation file.
            let plain = |s: &str| {
                if s.starts_with('%') {
                    String::new()
                } else {
                    s.to_owned()
                }
            };
            let title = plain(get("displayName"));
            summary(
                lang,
                "VS Code extension",
                if title.is_empty() {
                    get("name")
                } else {
                    &title
                },
                get("version"),
                &[
                    ("Publisher", get("publisher").to_owned()),
                    ("Description", plain(get("description"))),
                    ("Needs VS Code", engine.unwrap_or("").to_owned()),
                    ("License", get("license").to_owned()),
                ],
            )
        }
        _ => {
            let text = read_zip(&mut zip, "META-INF/MANIFEST.MF").unwrap_or_default();
            let meta = Fields::parse(&String::from_utf8_lossy(&text), false);
            summary(
                lang,
                "Java archive",
                &meta.first(&["Implementation-Title", "Bundle-Name", "Specification-Title"]),
                &meta.first(&["Implementation-Version", "Bundle-Version"]),
                &[
                    (
                        "Vendor",
                        meta.first(&["Implementation-Vendor", "Bundle-Vendor"]),
                    ),
                    ("Main class", meta.get("Main-Class")),
                    ("Built with", meta.first(&["Build-Jdk-Spec", "Build-Jdk"])),
                    ("Created by", meta.get("Created-By")),
                ],
            )
        }
    };
    let mut rows = Vec::new();
    let mut total = 0;
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index_raw(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        total += 1;
        if rows.len() < MAX_LIST {
            let name = entry
                .name()
                .map(std::borrow::Cow::into_owned)
                .unwrap_or_default();
            rows.push(vec![name, human_size(entry.size())]);
        }
    }
    blocks.push(file_table(lang, rows, total));
    Ok((blocks, icon))
}

fn read_zip(zip: &mut ZipArchive<File>, name: &str) -> Result<Vec<u8>, String> {
    let entry = zip
        .by_name(name)
        .map_err(|_| format!("Package has no {name}"))?;
    read_limited(entry, MAX_META, name)
}

fn deb(mut file: File, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let bad = |_| "Damaged Debian package".to_owned();
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic).map_err(bad)?;
    if &magic != b"!<arch>\n" {
        return Err("Not a Debian package".into());
    }
    // An `ar` archive: control.tar.* is a small member at the front.
    let (name, control) = loop {
        let mut header = [0u8; 60];
        file.read_exact(&mut header)
            .map_err(|_| "Debian package has no control file")?;
        let field = |range: std::ops::Range<usize>| {
            String::from_utf8_lossy(&header[range]).trim().to_owned()
        };
        let name = field(0..16).trim_end_matches('/').to_owned();
        let size: u64 = field(48..58)
            .parse()
            .map_err(|_| "Damaged Debian package")?;
        if name.starts_with("control.tar") {
            break (
                name,
                read_limited((&mut file).take(size), MAX_META, "control")?,
            );
        }
        let skip = i64::try_from(size + size % 2).map_err(|_| "Damaged Debian package")?;
        file.seek(SeekFrom::Current(skip)).map_err(bad)?;
    };
    let tar = unpack(&name, &control)?;
    let mut text = String::new();
    let mut archive = tar::Archive::new(tar.as_slice());
    for entry in archive.entries().map_err(bad)? {
        let entry = entry.map_err(bad)?;
        if entry
            .path()
            .is_ok_and(|p| p.file_name().is_some_and(|n| n == "control"))
        {
            let raw = read_limited(entry, MAX_META, "control")?;
            text = String::from_utf8_lossy(&raw).into_owned();
            break;
        }
    }
    let meta = Fields::parse(&text, true);
    let description = meta.get("Description");
    let (short, long) = description
        .split_once('\n')
        .unwrap_or((description.as_str(), ""));
    let installed = meta.get("Installed-Size").parse::<u64>();
    let mut blocks = summary(
        lang,
        "Debian package",
        &meta.get("Package"),
        &meta.get("Version"),
        &[
            ("Summary", short.to_owned()),
            ("Architecture", meta.get("Architecture")),
            (
                "Installed size",
                installed
                    .map(|kb| human_size(kb.saturating_mul(1024)))
                    .unwrap_or_default(),
            ),
            ("Section", meta.get("Section")),
            ("Maintainer", meta.get("Maintainer")),
            ("Home page", meta.get("Homepage")),
            ("Depends on", meta.get("Depends")),
        ],
    );
    // A lone dot stands for an empty line.
    for paragraph in long.split("\n.\n").filter(|p| !p.trim().is_empty()) {
        blocks.push(PreviewBlock::text(paragraph.replace('\n', " ")));
    }
    Ok(blocks)
}

fn unpack(name: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    let bad = |e: String| format!("Cannot unpack {name}: {e}");
    match name.rsplit('.').next().unwrap_or("") {
        "gz" => read_limited(flate2::read::GzDecoder::new(data), MAX_META, name),
        "xz" => read_limited(lzma_rust2::XzReader::new(data, true), MAX_META, name),
        "zst" => {
            let decoder =
                ruzstd::decoding::StreamingDecoder::new(data).map_err(|e| bad(e.to_string()))?;
            read_limited(decoder, MAX_META, name)
        }
        "tar" => Ok(data.to_vec()),
        other => Err(bad(format!("unknown compression .{other}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    fn shown(name: &str, content: &[u8]) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, content).unwrap();
        format!("{:?}", render(&path, &Host::default()).unwrap().blocks)
    }

    fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in files {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn jar_wheel_and_extension() {
        let jar = zip_of(&[(
            "META-INF/MANIFEST.MF",
            "Manifest-Version: 1.0\r\nImplementation-Title: De\r\n mo\r\nImplementation-Version: 2\r\n\r\nName: x\r\nMain-Class: no\r\n",
        )]);
        let out = shown("a.jar", &jar);
        assert!(out.contains("\"Demo 2\"") && out.contains("MANIFEST.MF"));
        assert!(!out.contains("Main class"), "{out}");
        let whl = zip_of(&[(
            "x-1.dist-info/METADATA",
            "Name: x\nVersion: 1\nSummary: Short\n\nLong: text",
        )]);
        assert!(shown("x.whl", &whl).contains("\"x 1\""));
        let vsix = zip_of(&[(
            "extension/package.json",
            r#"{"name":"ext","displayName":"%t%","version":"3","publisher":"me"}"#,
        )]);
        let out = shown("e.vsix", &vsix);
        assert!(out.contains("\"ext 3\"") && out.contains("\"me\""), "{out}");
    }

    #[test]
    fn deb_with_every_compression() {
        let control = b"Package: demo\nVersion: 1.2\nArchitecture: all\nInstalled-Size: 2048\nDescription: Short\n First line\n .\n Second\n";
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(control.len() as u64);
        tar.append_data(&mut header, "./control", &control[..])
            .unwrap();
        let tar = tar.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let zst = ruzstd::encoding::compress_to_vec(
            tar.as_slice(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        for (name, body) in [
            ("control.tar", tar.clone()),
            ("control.tar.gz", gz.finish().unwrap()),
            ("control.tar.zst", zst),
        ] {
            let mut deb = b"!<arch>\n".to_vec();
            for (name, body) in [("debian-binary", b"2.0".to_vec()), (name, body)] {
                deb.extend(
                    format!(
                        "{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n",
                        0,
                        0,
                        0,
                        0,
                        body.len()
                    )
                    .bytes(),
                );
                deb.extend(&body);
                if body.len() % 2 == 1 {
                    deb.push(b'\n');
                }
            }
            let out = shown("d.deb", &deb);
            assert!(
                out.contains("\"demo 1.2\"") && out.contains("2.0 MB"),
                "{out}"
            );
            assert!(
                out.contains("First line") && out.contains("Second"),
                "{out}"
            );
        }
    }

    fn sample(ext: &str, lang: &str) -> (String, usize) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e/fixtures");
        let host = Host {
            language: lang.into(),
            ..Host::default()
        };
        let answer = render(&path.join(format!("sample.{ext}")), &host).unwrap();
        (format!("{:?}", answer.blocks), answer.frames.len())
    }

    #[test]
    fn programs_in_one_file() {
        let (out, icons) = sample("appimage", "es");
        assert!(
            out.contains("Kiwi verde 1.2.3") && out.contains("de 304 archivos"),
            "{out}"
        );
        assert_eq!(icons, 1);
        let (out, _) = sample("snap", "en");
        for word in [
            "kiwi 1.2",
            "A green fruit",
            "It is green.\\nAnd good.",
            "Only sees",
            "core24",
        ] {
            assert!(out.contains(word), "{word}: {out}");
        }
        let (out, _) = sample("flatpak", "en");
        for word in ["org.example.Kiwi stable", "x86_64", "Platform", "home"] {
            assert!(out.contains(word), "{word}: {out}");
        }
        let (out, _) = sample("msi", "en");
        for word in ["Kiwi 1.2.3", "Ana", "kiwi.txt", "Everyone"] {
            assert!(out.contains(word), "{word}: {out}");
        }
    }

    #[test]
    fn packages_of_net_and_rust() {
        let (out, _) = sample("crate", "en");
        assert!(
            out.contains("kiwi 1.2.3") && out.contains("serde") && out.contains("src/lib.rs"),
            "{out}"
        );
        let nupkg = zip_of(&[(
            "Kiwi.nuspec",
            r#"<package xmlns="x"><metadata><id>Kiwi</id><version>2</version><authors>Ana</authors><dependencies><group targetFramework="a"><dependency id="Lime" version="1"/></group><group><dependency id="Lime" version="1"/></group></dependencies></metadata></package>"#,
        )]);
        let out = shown("a.nupkg", &nupkg);
        assert!(
            out.contains("Kiwi 2") && out.contains("\"Lime 1\""),
            "{out}"
        );
    }
}
