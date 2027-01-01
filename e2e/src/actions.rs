//! Every action of every plugin, in the order a person would use them.
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use ferret_plugins::PreviewBlock;

use crate::bench::{Bench, said};

const IMAGES: [&str; 8] = ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "gif"];
const PDF: &[u8] = b"%PDF-";

pub fn run(b: &mut Bench) {
    match b.id() {
        "official-assistant" => crate::talker::run(b),
        "official-bills" => bills(b),
        "official-compare" => compare(b),
        "official-diagram" => diagram(b),
        "official-docker" => docker(b),
        "official-docs" => docs(b),
        "official-geo" => geo(b),
        "official-office" => {
            for ext in ["xlsx", "xlsm", "xls", "ods", "pptx", "ppt", "odp"] {
                let file = b.sample(&format!("sample.{ext}"), &format!("Cuentas ñ {ext}.{ext}"));
                b.makes("pdf", &[&file], "", PDF);
            }
        }
        "official-cad" => cad(b),
        "official-notebook" => {
            let file = b.sample("sample.ipynb", "Cuaderno ñ.ipynb");
            b.makes("html", &[&file], "", b"<!doctype html>");
            b.makes("md", &[&file], "", b"");
            b.makes("code", &[&file], "", b"");
        }
        "official-svg" => {
            for ext in ["svg", "svgz"] {
                let file = b.sample(&format!("sample.{ext}"), &format!("Dibujo ñ {ext}.{ext}"));
                b.makes("png", &[&file], "", b"\x89PNG");
                b.makes("pdf", &[&file], "", b"%PDF");
            }
        }
        "official-psd" => {
            for ext in ["psd", "psb", "xcf", "kra", "ora"] {
                let file = b.sample(&format!("sample.{ext}"), &format!("Capas ñ {ext}.{ext}"));
                b.makes("png", &[&file], "", b"\x89PNG");
                let layers = b.try_act("layers", &[&file], "", "");
                // The other samples are only the whole picture.
                let good = layers.is_ok() == matches!(ext, "xcf" | "ora");
                b.check(good, format!("the layers of .{ext}: {layers:?}"));
            }
        }
        "official-texture" => {
            for ext in ["dds", "ktx2", "tga", "hdr", "exr", "aseprite"] {
                let file = b.sample(&format!("sample.{ext}"), &format!("Textura ñ {ext}.{ext}"));
                b.makes("png", &[&file], "", b"\x89PNG");
                if ext == "aseprite" {
                    let folder = b.makes("frames", &[&file], "", b"");
                    b.check(folder.join("0002.png").is_file(), "the frames".to_owned());
                }
            }
        }
        "official-csv" => data(b, &["csv", "tsv", "jsonl"]),
        "official-sqlite" => data(b, &["sqlite", "sqlite3", "db"]),
        "official-parquet" => data(b, &["parquet", "arrow", "feather", "avro"]),
        "official-model" => model(b),
        "official-audio" => audio(b),
        "official-encrypt" => encrypt(b),
        "official-diskimg" => disks(b),
        "official-git" => git(b),
        "official-media" => media(b),
        "official-nearby" => crate::nearby::run(b),
        "official-ocr" => ocr(b),
        "official-origin" => origin(b),
        "official-pdf" => pdf(b),
        "official-pim" => pim(b),
        "official-qr" => qr(b),
        "official-redact" => private(b),
        "official-torrent" => torrent(b),
        "official-html" => pages(b),
        "official-code" => ordered(b),
        "official-raw" => {
            for ext in ["cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf"] {
                let file = b.sample(&format!("sample.{ext}"), &format!("Foto ñ {ext}.{ext}"));
                b.makes("jpeg", &[&file], "", b"\xFF\xD8\xFF");
            }
        }
        "official-cert" => {
            for (ext, password) in [("p12", "kiwi"), ("pfx", "")] {
                let file = b.sample(&format!("sample.{ext}"), &format!("Clave ñ.{ext}"));
                let bad = b.try_act("open", &[&file], "", "kiwo");
                b.check(bad.is_err(), "it opens with another password");
                if ext == "p12" {
                    let shown = b.act("open", &[&file], password);
                    b.says("the store", &shown, "ferret-test");
                }
            }
        }
        "official-transcribe" => transcribe(b),
        // The others only have previews. A new action without its case is told at the end.
        _ => {}
    }
}

fn pim(b: &mut Bench) {
    let mut cal_files = Vec::new();
    for ext in ["ics", "ical", "vcs"] {
        cal_files.push(b.sample("sample.ics", &format!("Agenda ñ.{ext}")));
    }
    let mut vcf_files = Vec::new();
    for ext in ["vcf", "vcard"] {
        vcf_files.push(b.sample("sample.vcf", &format!("Contacto ñ.{ext}")));
    }
    let all: Vec<&Path> = cal_files
        .iter()
        .chain(&vcf_files)
        .map(PathBuf::as_path)
        .collect();
    b.makes("export-xlsx", &all, "", b"PK");
    let cal_refs: Vec<&Path> = cal_files.iter().map(PathBuf::as_path).collect();
    b.makes("export-csv", &cal_refs, "", b"Event");
    let vcf_refs: Vec<&Path> = vcf_files.iter().map(PathBuf::as_path).collect();
    b.makes("export-csv", &vcf_refs, "", b"Name");
}

fn qr(b: &mut Bench) {
    let folder = b.work.clone();
    b.act("make", &[&folder], "https://ferret.example/kiwi");
    let png = b.work.join("QR.png");
    b.check(png.is_file(), "make did not write QR.png");

    b.act("make-svg", &[&folder], "WIFI:T:WPA;S:KiwiNet;P:secret123;;");
    let svg = b.work.join("QR.svg");
    b.check(svg.is_file(), "make-svg did not write QR.svg");

    let shown = b.act("read", &[&png, &svg], "");
    b.says("read PNG + SVG QR", &shown, "https://ferret.example/kiwi");
    b.says("read Wi-Fi SVG QR", &shown, "KiwiNet");

    #[cfg(feature = "forms")]
    {
        let fields = [
            ("ssid", "Casa; ñ"),
            ("password", "se;creto"),
            ("security", "WPA"),
            ("format", "png"),
        ];
        b.act_form("make-wifi", &folder, &fields);
        let made = b.work.join("WiFi-Casa- -.png");
        let shown = b.act("read", &[&made], "");
        b.says("read the Wi-Fi of the form", &shown, "se;creto");
    }

    for ext in IMAGES {
        let copy = b.work.join(format!("code.{ext}"));
        let img = image::open(&png).expect("QR.png").into_rgb8();
        img.save(&copy).expect("re-encoded QR image");
        let shown = b.act("read", &[&copy], "");
        b.says(&format!("read .{ext}"), &shown, "kiwi");
    }
    let pdf = b.sample("sample.pdf", "doc.pdf");
    let shown = b.act("read", &[&pdf], "");
    b.check(!shown.blocks.is_empty(), "read on a PDF answered nothing");
}

fn bills(b: &mut Bench) {
    let xml = b.sample("invoice.xml", "Factura 1.xml");
    let signed = b.sample("invoice.xml", "Factura 2.xsig");
    let pdf = b.sample("invoice.pdf", "Factura 3.pdf");
    for file in [&xml, &signed, &pdf] {
        let shown = b.act("show", &[file], "");
        b.says("show", &shown, "Total");
    }
    let shown = b.act("show", &[&xml, &signed, &pdf], "");
    b.check(
        shown.actions.iter().any(|a| a == "table"),
        "three invoices do not offer the table",
    );
    b.makes("table", &[&xml, &signed, &pdf], "", b"PK");

    // Signed with other programs, as it came and with one figure changed.
    let good = b.sample("signed.xsig", "Firmada ñ.xsig");
    let shown = b.act("show", &[&good], "");
    b.says("show a signed one", &shown, "Verified offline");
    let text = std::fs::read_to_string(&good).expect("a signed invoice");
    let bad = b.write(
        "Cambiada.xsig",
        text.replace("Calle Mayor 5", "Calle Mayor 6"),
    );
    let shown = b.act("show", &[&bad], "");
    b.says("show a changed one", &shown, "modified");
}

fn compare(b: &mut Bench) {
    let one = b.write("one.txt", "apple\nkiwi\n");
    let two = b.write("two.txt", "apple\nkiwi and pear\n");
    let shown = b.act("compare", &[&one, &two], "");
    b.says("compare", &shown, "pear");
    let word = b.sample("sample.docx", "a.docx");
    let open = b.sample("sample.odt", "a.odt");
    let shown = b.act("compare", &[&word, &open], "");
    b.says("a .docx with its .odt", &shown, "text is the same");
    let sheet = b.sample("sample.xlsx", "a.xlsx");
    let shown = b.act("compare", &[&sheet, &word], "");
    b.says("a sheet with a document", &shown, "Kiwi report");
    let pdf = b.sample("sample.pdf", "a.pdf");
    let shown = b.act("compare", &[&pdf, &word], "");
    b.check(
        !shown.blocks.is_empty(),
        "a PDF with a document shows nothing",
    );
    let other = b.sample("changed.pdf", "b.pdf");
    let shown = b.act("compare", &[&pdf, &other], "");
    b.says("two PDFs", &shown, "How the pages look");
    let (one, two) = (
        b.sample("sample.png", "a.png"),
        b.sample("ticket.png", "b.png"),
    );
    let shown = b.act("compare", &[&one, &two], "");
    b.says("two pictures", &shown, "It changes in");
}

fn diagram(b: &mut Bench) {
    for ext in [
        "drawio",
        "dio",
        "excalidraw",
        "mmd",
        "mermaid",
        "dot",
        "gv",
        "xmind",
        "mm",
        "opml",
    ] {
        // Each sheet is a picture: they are tried in a folder of their own.
        let inside = format!("{ext}/Plano ñ.{ext}");
        let file = b.write(&inside, "");
        let sample = b.sample(&format!("sample.{ext}"), &format!("de {ext}"));
        std::fs::rename(sample, &file).expect("a sample");
        let folder = file.parent().expect("a folder").to_owned();
        let sheets = if matches!(ext, "drawio" | "dio" | "xmind") {
            2
        } else {
            1
        };
        for (action, start) in [("png", &b"\x89PNG"[..]), ("svg", &b"<"[..])] {
            let before = crate::bench::names(&folder);
            b.act(action, &[&file], "");
            let after = crate::bench::names(&folder);
            let new: Vec<_> = after.difference(&before).collect();
            let good = |n: &&String| {
                std::fs::read(folder.join(n)).is_ok_and(|f| f.starts_with(start) && f.len() > 200)
            };
            let ok = new.len() == sheets && new.iter().all(good);
            b.check(ok, format!("{action} of .{ext} made {new:?}"));
        }
        // All its sheets are in one.
        b.makes("pdf", &[&file], "", b"%PDF");
    }
}

fn audio(b: &mut Bench) {
    for ext in [
        "mp3", "flac", "ogg", "oga", "opus", "m4a", "aac", "wav", "aiff",
    ] {
        let kind = if ext == "oga" { "ogg" } else { ext };
        let name = format!("Canción ñ {ext}.{ext}");
        let song = b.sample(&format!("song.{kind}"), &name);
        b.makes("clean", &[&song], "", b"");
        if matches!(ext, "mp3" | "flac" | "m4a") {
            b.makes("cover", &[&song], "", b"\x89PNG");
        } else {
            let answer = b.try_act("cover", &[&song], "", "");
            b.check(answer.is_err(), format!("cover: .{ext} has none"));
        }
        let named = |b: &mut Bench, name: &str| {
            let answer = format!("{:?}", b.act("names", &[&song], ""));
            let right = answer.contains(&format!("{name}.{ext}"));
            b.check(right, format!("names: .{ext} is not {name}: {answer}"));
        };
        // The raw AAC comes without tags.
        if ext != "aac" {
            named(b, "03 - Ana - kiwi song");
        }
        #[cfg(feature = "forms")]
        {
            let new = [("title", "Lima ñ"), ("artist", "Ana"), ("track", "7")];
            b.act_form("tags", &song, &new);
            named(b, "07 - Ana - Lima ñ");
            let shown = b.preview(&song).unwrap_or_default();
            b.says("the new title", &shown, "Lima ñ");
        }
    }
}

fn model(b: &mut Bench) {
    for ext in ["stl", "step", "stp", "3mf", "obj", "glb", "gltf", "ply"] {
        let solid = b.sample(&format!("sample.{ext}"), &format!("Pieza ñ {ext}.{ext}"));
        for (kind, start) in [("stl", &b"\0"[..]), ("glb", b"glTF")] {
            if ext == kind {
                continue;
            }
            let same = b.makes(kind, &[&solid], "", start);
            let shown = b.preview(&same).unwrap_or_default();
            let seen = shown.scene.is_some() || !shown.frames.is_empty();
            b.check(seen, format!("the {kind} of the {ext} is not seen"));
            let _ = shown.scene.map(std::fs::remove_file);
        }
    }
}

/// Each file of data as those it can be saved as.
fn data(b: &mut Bench, from: &[&str]) {
    let kinds: Vec<(String, Vec<String>)> = b
        .plugin
        .manifest
        .actions
        .iter()
        .map(|a| (a.id.clone(), a.extensions.clone()))
        .collect();
    for ext in from {
        let file = b.sample(&format!("sample.{ext}"), &format!("Datos ñ {ext}.{ext}"));
        for (kind, extensions) in &kinds {
            if !extensions.iter().any(|e| e == ext) {
                continue;
            }
            if kind == "query" {
                let shown = b.act(kind, &[&file], "SELECT 'ki' || 'wi' AS fruit");
                #[cfg(feature = "forms")]
                {
                    let shown = crate::previews::table(b, &file, ext, shown);
                    b.says("query", &shown, "kiwi");
                }
                #[cfg(not(feature = "forms"))]
                b.says("query", &shown, "fruit");
                let no = b.try_act(kind, &[&file], "", "CREATE TABLE x (y)");
                b.check(no.is_err(), "a query changes the database");
                continue;
            }
            let start: &[u8] = match kind.as_str() {
                "xlsx" => b"PK",
                "json" => b"[",
                _ => b"",
            };
            let made = b.makes(kind, &[&file], "", start);
            if kind != "xlsx" && *ext != "parquet" {
                let text = std::fs::read_to_string(&made).unwrap_or_default();
                b.check(text.contains("kiwi"), format!("{kind} of .{ext}: {text}"));
            }
        }
    }
}

fn cad(b: &mut Bench) {
    for ext in ["dxf", "dwg"] {
        let plan = b.sample(&format!("sample.{ext}"), &format!("Plano ñ {ext}.{ext}"));
        b.makes("pdf", &[&plan], "", b"%PDF");
        b.makes("svg", &[&plan], "", b"<");
        if ext == "dwg" {
            let same = b.makes("dxf", &[&plan], "", b"");
            let shown = b.preview(&same).unwrap_or_default();
            b.check(!shown.frames.is_empty(), "the DXF of the DWG is not seen");
        }
    }
}

fn geo(b: &mut Bench) {
    let kinds = ["gpx", "kml", "kmz", "geojson", "tcx", "fit"];
    let all: [(&str, &[&str], &[u8]); 4] = [
        ("gpx", &["kml", "kmz", "geojson", "tcx", "fit"], b"<?xml"),
        ("kml", &["gpx", "geojson", "tcx", "fit"], b"<?xml"),
        ("geojson", &["gpx", "kml", "kmz", "tcx", "fit"], b"{"),
        ("private", &["gpx", "kml", "kmz", "tcx", "fit"], b"<?xml"),
    ];
    for ext in kinds {
        let file = b.sample(&format!("sample.{ext}"), &format!("Paseo ñ {ext}.{ext}"));
        for (action, from, start) in all {
            if from.contains(&ext) {
                b.makes(action, &[&file], "", start);
            }
        }
    }
}

fn docs(b: &mut Bench) {
    for ext in ["docx", "doc", "odt", "fodt", "rtf", "md", "markdown"] {
        let file = b.sample(&format!("sample.{ext}"), &format!("Carta {ext}.{ext}"));
        b.makes("pdf", &[&file], "", PDF);
    }
}

fn encrypt(b: &mut Bench) {
    let password = "una contraseña larga";
    let file = b.write("carta.txt", "a secret about the kiwi");
    let locked = b.makes("encrypt", &[&file], password, b"age-encryption.org/v1");
    let bad = b.try_act("decrypt", &[&locked], "", "another password");
    b.check(bad.is_err(), "it opens with another password");
    let open = b.makes("decrypt", &[&locked], password, b"a secret");
    let same = std::fs::read(open).ok() == std::fs::read(&file).ok();
    b.check(same, "what comes back is not the same");
    let inside = b.write("carpeta/dentro/a.txt", "x");
    let folder = inside
        .parent()
        .and_then(Path::parent)
        .expect("the folder")
        .to_owned();
    let locked = b.makes("encrypt", &[&folder], password, b"age-encryption.org/v1");
    b.makes("decrypt", &[&locked], password, b"PK");
    let shown = b.act("look", &[&locked], password);
    b.says("what is inside", &shown, "dentro/a.txt");
    let public = std::fs::read_to_string(b.sample("ssh.key.pub", "clave.pub")).unwrap_or_default();
    let file = b.write("para ti.txt", "a secret");
    let locked = b.makes(
        "encrypt-for",
        &[&file],
        public.trim(),
        b"age-encryption.org/v1",
    );
    #[cfg(feature = "forms")]
    {
        let key = b.sample("ssh.key", "clave").display().to_string();
        b.act_form(
            "decrypt-key",
            &locked,
            &[("key", &key), ("password", "kiwi")],
        );
        let open = std::fs::read(b.work.join("para ti (2).txt")).ok();
        b.check(
            open == std::fs::read(&file).ok(),
            "the key does not open it",
        );
    }
    #[cfg(not(feature = "forms"))]
    let _ = locked;
}

fn disks(b: &mut Bench) {
    for (ext, inside) in [
        ("iso", ""),
        ("img", ""),
        ("vhd", "1 START"),
        ("vhdx", "2 ROOT"),
        ("qcow2", "3 DATA"),
        ("vmdk", "2 ROOT"),
    ] {
        let image = b.sample(&format!("sample.{ext}"), &format!("Disco {ext}.{ext}"));
        b.act("extract", &[&image], "");
        let file = image.with_extension("").join(inside).join("kiwi.txt");
        let good = std::fs::read(&file).is_ok_and(|t| t.starts_with(b"The kiwi is green"));
        b.check(good, format!(".{ext}: the file is not taken out"));
    }
}

fn pages(b: &mut Bench) {
    for ext in ["html", "htm", "xhtml"] {
        let table = "<table><tr><th>Fruit<th>Units<tr><td>Kiwi ñ<td>3</table>";
        let page = b.write(&format!("Página ñ {ext}.{ext}"), table);
        let saved = b.makes("csv", &[&page], "", b"Fruit,Units");
        let text = std::fs::read_to_string(saved).unwrap_or_default();
        b.check(text.contains("Kiwi ñ,3"), format!("the table is {text}"));
        b.makes("xlsx", &[&page], "", b"PK");
    }
    let none = b.write("nada.html", "<p>kiwi</p>");
    let answer = b.try_act("csv", &[&none], "", "");
    b.check(
        answer.is_err(),
        "it saves the tables of a page without them",
    );
    // What is beside the page is seen, also in the sandbox.
    b.sample("sample.png", "kiwi.png");
    let page = b.write("foto.html", "<p>kiwi</p><img src='kiwi.png'>");
    let pictures = b.preview(&page).map(|r| r.frames.len());
    b.check(
        matches!(pictures, Ok(1)),
        format!("the picture beside the page: {pictures:?}"),
    );
}

fn ordered(b: &mut Bench) {
    for (ext, body, start) in [
        (
            "json",
            "{\"kiwi\":[1.10,{}]}",
            "{\n  \"kiwi\": [\n    1.10,",
        ),
        ("xml", "<a><kiwi/><b>c</b></a>", "<a>\n  <kiwi/>\n"),
    ] {
        let file = b.write(&format!("Datos ñ.{ext}"), body);
        let copy = b.makes("format", &[&file], "", start.as_bytes());
        let small = b.makes("minify", &[&copy], "", b"");
        let same = std::fs::read(small).is_ok_and(|t| t == body.as_bytes());
        b.check(same, format!(".{ext} is not the same again"));
    }
    let bad = b.write("mal.json", "{\n  \"kiwi\" 1\n}");
    let answer = b.try_act("format", &[&bad], "", "");
    b.check(answer.is_err(), "it puts a wrong file in order");
    match b.preview(&bad) {
        Ok(answer) => b.says("a wrong file", &answer, "Line 2, column 10"),
        Err(e) => b.check(false, format!("a wrong file: {e}")),
    }
}

fn torrent(b: &mut Bench) {
    let file = b.sample("sample.torrent", "Kiwi ñ.torrent");
    let shown = b.act("magnet", &[&file], "");
    let link = shown.text.unwrap_or_default();
    b.check(
        link.starts_with("magnet:?xt=urn:btih:"),
        format!("the link is {link}"),
    );
    let none = b.try_act("check", &[&file], "", "");
    b.check(none.is_err(), "it checks what is not there");
    b.write("kiwi.txt", "The kiwi is green, and the lime is as well");
    let shown = b.act("check", &[&file], "");
    b.says("the whole file", &shown, "Everything is right");
    b.write("kiwi.txt", "The kiwi is green, and the lime is as hell");
    let shown = b.act("check", &[&file], "");
    b.says("the damaged file", &shown, "Damaged");
}

fn private(b: &mut Bench) {
    for ext in ["docx", "odt", "xlsx", "pdf", "jpg", "png", "webp"] {
        let file = b.sample(&format!("private.{ext}"), &format!("Privado ñ {ext}.{ext}"));
        let photo = matches!(ext, "jpg" | "png" | "webp");
        let shown = b.act("check", &[&file], "");
        b.says(ext, &shown, if photo { "K-1" } else { "an•••m" });
        let copy = b.makes("clean-copy", &[&file], "", b"");
        let shown = b.act("check", &[&copy], "");
        b.says(&format!("the copy of .{ext}"), &shown, "Nothing private");
    }
    // The same inside, with another name.
    for (ext, own) in [("docm", "docx"), ("xlsm", "xlsx"), ("jpeg", "jpg")] {
        let file = b.sample(&format!("private.{own}"), &format!("Otro ñ.{ext}"));
        b.act("check", &[&file], "");
        b.makes("clean-copy", &[&file], "", b"");
    }
    for ext in ["pptx", "ods", "odp"] {
        let file = b.sample(&format!("sample.{ext}"), &format!("Privado ñ {ext}.{ext}"));
        b.act("check", &[&file], "");
        let copy = b.makes("clean-copy", &[&file], "", b"PK");
        let shown = b.act("check", &[&copy], "");
        b.says(&format!("the copy of .{ext}"), &shown, "Nothing private");
    }
    for ext in [
        "txt", "log", "md", "csv", "tsv", "json", "jsonl", "xml", "yaml", "yml", "ini", "conf",
        "env", "sql",
    ] {
        let file = b.write(&format!("notas ñ {ext}.{ext}"), "Kiwi: ana.p@example.com");
        let shown = b.act("check", &[&file], "");
        b.says(ext, &shown, "an•••m");
        let copy = b.makes("clean-copy", &[&file], "", b"Kiwi: REMOVED-EMAIL");
        let same = std::fs::read_to_string(&file).is_ok_and(|t| t.contains("ana.p@"));
        b.check(
            copy != file && same,
            format!(".{ext}: the text itself was changed"),
        );
    }
}

fn ocr(b: &mut Bench) {
    for ext in IMAGES {
        let name = format!("ticket.{ext}");
        // The same pixels: here it is about what each format is called.
        let path = b.sample("ticket.png", &name);
        let shown = b.act("show", &[&path], "");
        b.says(&name, &shown, "TOTAL");
        #[cfg(feature = "marks")]
        {
            let boxes = shown.overlay.map(|o| o.boxes).unwrap_or_default();
            let total = boxes.iter().find(|t| t.text.contains("TOTAL"));
            // At the left, halfway down.
            let there = total.is_some_and(|t| t.area[0] < 0.1 && (0.45..0.55).contains(&t.area[1]));
            b.check(there, format!("{name}: the total is marked at {total:?}"));
        }
    }
    let page = b.sample("sample.pdf", "page.pdf");
    let shown = b.act("show", &[&page], "");
    b.says("a PDF", &shown, "kiwi");
    let path = b.work.join("ticket.png");
    b.makes("save", &[&path], "", b"");
    b.makes("table", &[&path], "", b"PK");
    let photo = b.work.join("ticket.jpg");
    let pdf = b.makes("pdf", &[&path, &photo], "", b"%PDF");
    // Its letters are there, and it is not done twice.
    let again = b.try_act("pdf", &[&pdf], "", "");
    b.check(again.is_err(), "the new PDF has no text");
    // The others are downloaded, and only when they are chosen.
    let shown = b.act("alphabets", &[&path], "");
    b.says("alphabets", &shown, "Korean");
    for (id, word) in [
        ("cyrillic", "Булочная"),
        ("arabic", "الكيوي"),
        ("korean", "가격"),
        ("chinese", "猕猴桃"),
    ] {
        let picture = b.sample(&format!("ocr-{id}.png"), &format!("{id}.png"));
        let shown = b.act_on("show-with", &[&picture], id, "");
        b.says(id, &shown, word);
    }
    // The last one chosen does not spoil those with Latin letters.
    let shown = b.act("show", &[&path], "");
    b.says("Latin letters again", &shown, "PANADERÍA");
}

fn origin(b: &mut Bench) {
    let signed = b.sample("signed.jpg", "signed.jpg");
    let shown = b.act("origin", &[&signed], "");
    b.says("a signed picture", &shown, "C2PA Test Signing Cert");
    let def = b.plugin.manifest.actions[0].clone();
    for ext in &def.extensions {
        let from = match ext.as_str() {
            "heic" => "heif",
            other => other,
        };
        let path = b.sample(&format!("sample.{from}"), &format!("a.{ext}"));
        let shown = b.act("origin", &[&path], "");
        b.check(!shown.blocks.is_empty(), format!("nothing about a .{ext}"));
    }
    let folder = signed.parent().expect("a folder").to_owned();
    let shown = b.act("folder", &[&folder], "");
    b.says("the folder", &shown, "By someone unknown");
}

fn pdf(b: &mut Bench) {
    let one = b.sample("sample.pdf", "uno.pdf");
    let two = b.sample("invoice.pdf", "dos.pdf");
    let shown = b.act("tools", &[&one, &two], "");
    b.check(
        shown.actions.iter().any(|a| a == "merge"),
        "two PDFs do not offer to merge them",
    );
    let shown = b.act("tools", &[&one], "");
    b.check(
        shown.actions.len() >= 7,
        format!("one PDF only offers {:?}", shown.actions),
    );
    let all = b.makes("merge", &[&one, &two], "", PDF);
    let shown = b.act("tools", &[&all], "");
    b.says("the merged PDF", &shown, "3");
    b.makes("extract", &[&all], "1, 3", PDF);
    b.makes("remove", &[&all], "2", PDF);
    let ordered = b.makes("arrange", &[&all], "3,1@90", PDF);
    let shown = b.act("tools", &[&ordered], "");
    b.says("the PDF in another order", &shown, "2");
    b.makes("split", &[&all], "", b"");
    let noted = b.makes("comment", &[&one], "1: kiwi note", PDF);
    let shown = b.act("comments", &[&noted], "");
    b.says("the comments", &shown, "kiwi note");
    let marked = b.makes("highlight", &[&one], "kiwi", PDF);
    let shown = b.act("comments", &[&marked], "");
    b.says("the highlighted words", &shown, "Highlighted");
    b.makes("rotate-right", &[&one], "", PDF);
    b.makes("rotate-left", &[&one], "", PDF);
    let photo = b.sample("sample.bmp", "foto.bmp");
    let scan = b.makes("from-images", &[&photo], "", PDF);
    // It may have nothing to gain, and then it says so.
    let small = b.act("compress", &[&scan], "");
    b.check(
        small.message.is_some() || !small.blocks.is_empty(),
        "compress says nothing",
    );
    let locked = b.makes("protect", &[&one], "a password", PDF);
    b.check(
        b.plugin
            .render_preview(&locked, false, std::time::Duration::from_secs(15))
            .is_err(),
        "it shows a PDF with a password",
    );
    b.makes("unlock", &[&locked], "a password", PDF);
    #[cfg(feature = "forms")]
    pdf_forms(b);
    for ext in IMAGES {
        let path = b.sample(&format!("sample.{ext}"), &format!("imagen {ext}.{ext}"));
        b.makes("from-images", &[&path], "", PDF);
    }
}

#[cfg(feature = "forms")]
fn pdf_forms(b: &mut Bench) {
    let folder = b.work.clone();
    let new = |b: &mut Bench, action: &str, path: &Path, fields: &[(&str, &str)]| {
        let before = crate::bench::names(&folder);
        b.act_form(action, path, fields);
        let after = crate::bench::names(&folder);
        let new: Vec<_> = after.difference(&before).cloned().collect();
        b.check(new.len() == 1, format!("{action} made {new:?}"));
        folder.join(new.first().map_or("nothing", |n| n.as_str()))
    };
    let form = b.sample("form.pdf", "Solicitud ñ.pdf");
    // The field is the object 5 of the document.
    let filled = new(b, "fill", &form, &[("5-0", "Kiwi Peña")]);
    let written = std::fs::read(&filled).unwrap_or_default();
    b.check(
        written.starts_with(PDF),
        "the form that is filled in is not a PDF",
    );
    let mut look = |path: &Path| {
        let frame = b.preview(path).ok()?.frames.into_iter().next()?;
        let picture = std::fs::read(&frame.path).ok();
        let _ = std::fs::remove_file(&frame.path);
        picture
    };
    let (before, after) = (look(&form), look(&filled));
    let ok = after.is_some() && before != after;
    b.check(ok, "what was written in the form is not seen");
    let many = b.sample("sample.pdf", "Láminas.pdf");
    let pictures = new(
        b,
        "pictures",
        &many,
        &[("pages", "1"), ("format", "png"), ("size", "150")],
    );
    b.check(pictures.exists(), "there are no pictures of the pages");
    for (sample, good) in [("signed.pdf", true), ("changed.pdf", false)] {
        let file = b.sample(sample, &format!("Firmado {sample}"));
        let shown = b.act("signatures", &[&file], "");
        let says = said(&shown).to_lowercase();
        b.check(
            !says.is_empty(),
            format!("{sample}: it says nothing of its signature"),
        );
        let valid = !says.contains("not valid");
        b.check(valid == good, format!("{sample}: {says}"));
    }
}

fn media(b: &mut Bench) {
    if !works("ffmpeg", &["-version"]) {
        return b.skip("there is no FFmpeg on this computer");
    }
    let def = b
        .plugin
        .manifest
        .actions
        .iter()
        .find(|a| a.id == "tools")
        .expect("its tools")
        .clone();
    for ext in &def.extensions {
        let path = match ext.as_str() {
            "mpg" | "mpeg" | "wmv" | "flv" | "3gp" | "aac" | "wma" => {
                let path = b.work.join(format!("a.{ext}"));
                let from = b.sample("sample.mp4", "from.mp4");
                let made = Command::new("ffmpeg")
                    .args(["-v", "error", "-y", "-nostdin", "-i"])
                    .arg(from)
                    .args(["-t", "1", "-ar", "44100"])
                    .args(if ext == "3gp" {
                        &["-c:v", "mpeg4", "-c:a", "aac"][..]
                    } else {
                        &[]
                    })
                    .arg(&path)
                    .status();
                b.check(
                    made.is_ok_and(|s| s.success()),
                    format!("this FFmpeg cannot make a .{ext}"),
                );
                path
            }
            _ => b.sample(&format!("sample.{ext}"), &format!("a.{ext}")),
        };
        let shown = b.act("tools", &[&path], "");
        b.check(
            shown.actions.len() >= 2,
            format!(".{ext} offers {:?}", shown.actions),
        );
    }
    let video = b.sample("sample.mp4", "Vídeo de prueba.mp4");
    let mp4 = b"\0\0\0";
    let small = b.makes("smaller", &[&video], "", mp4);
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    b.check(size(&small) < size(&video), "the small one is not smaller");
    let film = b.sample("sample.webm", "película.webm");
    b.makes("mp4", &[&film], "", mp4);
    b.makes("cut", &[&video], "0:01-0:02", mp4);
    b.makes("sound", &[&video], "", b"");
    b.makes("mute", &[&video], "", mp4);
    b.makes("gif", &[&video], "0:00-0:02", b"GIF89a");
    b.makes("picture", &[&video], "0:01", b"\x89PNG");
    b.makes("loud", &[&video], "", mp4);
    b.makes("join", &[&video, &film], "", mp4);
    let none = b.try_act("subtitles", &[&video], "", "");
    b.check(none.is_err(), "it puts subtitles that are not there");
    let line = "1\n00:00:00,000 --> 00:00:01,000\nkiwi ñ\n";
    b.write("Vídeo de prueba.es.srt", line);
    b.makes("subtitles", &[&video], "", mp4);
    b.makes("burn", &[&video], "", mp4);
}

/// With the smallest model, which is downloaded for real and checked.
fn transcribe(b: &mut Bench) {
    if !works("ffmpeg", &["-version"]) {
        return b.skip("there is no FFmpeg on this computer");
    }
    let speech = b.sample("speech.mp3", "Discurso é.mp3");
    let extensions = b.plugin.manifest.actions[0].extensions.clone();
    let files: Vec<PathBuf> = extensions
        .iter()
        .map(|ext| {
            let path = b.work.join(format!("{ext}.{ext}"));
            let film = [
                "mp4", "mov", "m4v", "mkv", "webm", "avi", "wmv", "flv", "mpg", "mpeg",
            ];
            let picture: &[&str] = if film.contains(&ext.as_str()) {
                &[
                    "-f",
                    "lavfi",
                    "-i",
                    "color=size=320x240:rate=25",
                    "-shortest",
                ]
            } else {
                &[]
            };
            let made = Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-nostdin", "-i"])
                .arg(&speech)
                .args(picture)
                .args([
                    "-ar",
                    if ext == "opus" || ext == "webm" {
                        "48000"
                    } else {
                        "44100"
                    },
                ])
                .args(if ext == "3gp" {
                    &["-c:a", "aac"][..]
                } else {
                    &[]
                })
                .arg(&path)
                .status();
            b.check(
                made.is_ok_and(|s| s.success()),
                format!("this FFmpeg cannot make a .{ext}"),
            );
            path
        })
        .collect();
    let all: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
    // The first time it asks for a model.
    for action in ["subtitles", "text", "people", "english"] {
        let shown = b.act(action, &all, "");
        b.says(action, &shown, "181.3 MB");
    }
    let shown = b.act("models", &all, "");
    b.says("models", &shown, "The best");
    let before = crate::bench::names(&b.work);
    let shown = b.act_on("subtitles-with", &all, "tiny", "");
    b.says("subtitles-with", &shown, "English");
    let after = crate::bench::names(&b.work);
    b.check(
        after.len() == before.len() + all.len(),
        format!(
            "subtitles for {} of {} files",
            after.len() - before.len(),
            all.len()
        ),
    );
    for ext in &extensions {
        let body = std::fs::read_to_string(b.work.join(format!("{ext}.srt"))).unwrap_or_default();
        b.check(
            body.starts_with("1\n00:00:0") && body.contains("country"),
            format!("the subtitles of the .{ext}: {body}"),
        );
    }
    // Now it knows which one.
    let new = b.makes("text", &[&speech], "", b"");
    let body = std::fs::read_to_string(new).unwrap_or_default();
    b.check(body.contains("country"), format!("the text: {body}"));
    b.makes("english", &[&speech], "", b"1\n");
    b.act_on("text-with", &[&speech], "tiny", "");
    // Only one person speaks in it.
    let shown = b.act_on("people-with", &[&speech], "tiny", "");
    b.says("people-with", &shown, "Person 1");
    b.check(
        !format!("{shown:?}").contains("Person 2"),
        "it hears two people where there is one",
    );
    b.makes("people", &[&speech], "", b"Person 1 [");
    b.act_on("english-with", &[&speech], "tiny", "");
}

fn docker(b: &mut Bench) {
    // An older computer has Docker without Compose.
    if !works("docker", &["compose", "version"]) || !works("docker", &["info"]) {
        return b.skip("Docker is not running on this computer");
    }
    let var = |name: &str, other: &str| std::env::var(name).unwrap_or_else(|_| other.into());
    let image = var("E2E_DOCKER_IMAGE", "busybox:latest");
    let command = var("E2E_DOCKER_COMMAND", "sh -c 'echo kiwi; sleep 600'");
    let body = format!(
        "name: ferret-e2e-{}\nservices:\n  fruit:\n    image: {image}\n    command: {command}\n    stop_grace_period: 1s\n  other:\n    image: {image}\n    command: {command}\n    stop_grace_period: 1s\n",
        std::process::id()
    );
    let names = b.plugin.manifest.actions[0].beside.clone();
    let mut folder = b.work.clone();
    for name in names {
        let file = b.write(&format!("en {name}/{name}"), &body);
        folder = file.parent().expect("its folder").to_owned();
        let shown = b.act("state-file", &[&file], "");
        b.says(&name, &shown, "fruit");
    }
    let state = b.act("state", &[&folder], "");
    b.check(
        state.actions == ["start"],
        format!("before starting it offers {:?}", state.actions),
    );
    let state = b.act("start", &[&folder], "");
    b.says("start", &state, "Running");
    let card = b
        .plugin
        .render_widget("projects", true, std::time::Duration::from_secs(15));
    match card {
        Ok(card) => b.says("the card of My PC", &card, "ferret-e2e-"),
        Err(e) => b.check(false, format!("the card of My PC: {e}")),
    }
    // What it writes takes a moment.
    let mut logs = b.act("logs", &[&folder], "");
    for _ in 0..20 {
        if said(&logs).contains("kiwi") || cfg!(windows) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        logs = b.act("logs", &[&folder], "");
    }
    b.says("logs", &logs, if cfg!(windows) { "fruit" } else { "kiwi" });
    let state = b.act("restart", &[&folder], "");
    b.says("restart", &state, "Running");
    let used = b.act("usage", &[&folder], "");
    b.says("what they use", &used, "fruit");
    // Only one of them.
    let one = b.act_on("service", &[&folder], "fruit", "");
    b.says("a service", &one, "service-stop");
    let one = b.act_on("service-stop", &[&folder], "fruit", "");
    b.says("a service that stops", &one, "Stopped");
    let state = b.act("state", &[&folder], "");
    b.says("the other goes on", &state, "Running");
    b.act_on("service-start", &[&folder], "fruit", "");
    let one = b.act_on("service-restart", &[&folder], "fruit", "");
    b.says("a service that starts again", &one, "Running");
    let logs = b.act_on("service-logs", &[&folder], "fruit", "");
    b.check(
        !said(&logs).contains("other"),
        "the logs of one have those of another",
    );
    let none = b.try_act("service-stop", &[&folder], "--all", "");
    b.check(none.is_err(), "it stops a service that is not there");
    let state = b.act("stop", &[&folder], "");
    b.says("stop", &state, "Stopped");
    // Only the project made here.
    let down = Command::new("docker")
        .args(["compose", "down", "--timeout", "1"])
        .current_dir(&folder)
        .output();
    b.check(
        down.is_ok_and(|o| o.status.success()),
        "the containers of the test were not removed",
    );
}

/// The server of a repository for this test, stopped at the end.
struct Server(Option<Child>);

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn git(b: &mut Bench) {
    let work = b.work.clone();
    let run = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let who = |dir: &Path| {
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "t@example.com"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            run(dir, &["config", key, value]);
        }
    };
    run(&work, &["init", "-q", "--bare", "-b", "main", "server.git"]);
    // From its sandbox a plugin cannot write in another folder, but it can go online.
    let (_server, address) = if cfg!(windows) {
        (
            Server(None),
            work.join("server.git").to_string_lossy().into_owned(),
        )
    } else {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("a free port")
            .port();
        // Itself, and not through `git`, which would leave it running when stopped.
        let child = Command::new(Path::new(&run(&work, &["--exec-path"])).join("git-daemon"))
            .args([
                "--reuseaddr",
                "--export-all",
                "--enable=receive-pack",
                "--listen=127.0.0.1",
            ])
            .arg(format!("--port={port}"))
            .arg(format!("--base-path={}", work.display()))
            .arg(&work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("git daemon");
        let server = Server(Some(child));
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        (server, format!("git://127.0.0.1:{port}/server.git"))
    };
    let (ours, theirs) = (work.join("nuestro"), work.join("suyo"));
    for dir in [&ours, &theirs] {
        std::fs::create_dir(dir).expect("a folder");
    }
    b.act("clone", &[&theirs], &address);
    let theirs = theirs.join("server");
    who(&theirs);

    b.act("init", &[&ours], "");
    run(&ours, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    who(&ours);
    let file = ours.join("fruta.txt");
    let edit = |text: &str| std::fs::write(&file, text).expect("the file");
    edit("kiwi\n");
    b.act("stage", &[&file], "");
    b.check(
        run(&ours, &["status", "--porcelain"]).starts_with("A "),
        "stage does not prepare the file",
    );
    b.act("unstage", &[&file], "");
    b.check(
        run(&ours, &["status", "--porcelain"]).starts_with("??"),
        "unstage does not take it back",
    );
    b.act("commit", &[&ours], "la primera");
    b.check(
        run(&ours, &["log", "-1", "--format=%s"]) == "la primera",
        "commit makes no commit",
    );
    edit("kiwi\npera\n");
    let shown = b.act("changes", &[&file], "");
    b.says("changes", &shown, "pera");
    b.act("commit", &[&ours], "la segunda");
    let shown = b.act("history", &[&file], "");
    b.says("history", &shown, "la segunda");
    let shown = b.act("blame", &[&file], "");
    b.says("blame", &shown, "Test");

    let graph = b.act("graph", &[&ours], "");
    let rows = graph.blocks.iter().find_map(|x| match x {
        PreviewBlock::Graph { rows, .. } => Some(rows.clone()),
        _ => None,
    });
    let rows = rows.unwrap_or_default();
    b.check(
        rows.len() == 2,
        format!("the graph has {} rows, not 2", rows.len()),
    );
    let first = run(&ours, &["rev-parse", "HEAD~1"]);
    run(&ours, &["branch", "older", &first]);
    let shown = b.act_on("compare", &[&ours], "refs/heads/older", "");
    b.says("compare", &shown, "nothing that is not here");
    let shown = b.act_on("show", &[&ours], &first, "");
    b.says("show", &shown, "fruta.txt");
    b.act("trust", &[&ours], "");

    b.act("new-branch", &[&ours], "rama");
    std::fs::write(ours.join("otra.txt"), "x").expect("a file");
    b.act("commit", &[&ours], "en la rama");
    let branch = run(&ours, &["rev-parse", "HEAD"]);
    b.act_on("switch", &[&ours], "refs/heads/main", "");
    b.check(
        !ours.join("otra.txt").exists(),
        "switch does not change the branch",
    );
    b.act_on("cherry-pick", &[&ours], &branch, "");
    b.check(ours.join("otra.txt").exists(), "cherry-pick brings nothing");
    let picked = run(&ours, &["rev-parse", "HEAD"]);
    b.act_on("revert", &[&ours], &picked, "");
    b.check(!ours.join("otra.txt").exists(), "revert undoes nothing");
    b.act_on("merge", &[&ours], "refs/heads/rama", "");
    b.act_on("delete-branch", &[&ours], "refs/heads/rama", "");
    b.check(
        !run(&ours, &["branch"]).contains("rama"),
        "delete-branch deletes nothing",
    );
    b.act_on("tag-here", &[&ours], &first, "v1");
    b.act_on("branch-here", &[&ours], &first, "vieja");
    b.check(
        run(&ours, &["rev-parse", "v1", "vieja"])
            .lines()
            .all(|l| l == first),
        "the tag and the branch are not there",
    );
    b.act_on("checkout-here", &[&ours], &first, "");
    b.act_on("switch", &[&ours], "refs/heads/main", "");

    edit("kiwi\npera\nuva\n");
    b.act("stash", &[&ours], "");
    b.check(
        run(&ours, &["status", "--porcelain"]).is_empty(),
        "stash leaves changes",
    );
    b.act("stash-pop", &[&ours], "");
    b.check(
        std::fs::read_to_string(&file).is_ok_and(|t| t.contains("uva")),
        "stash-pop brings nothing",
    );
    b.act("commit", &[&ours], "con uva");
    // Two things put aside, and the first of them back.
    let (one, two) = (ours.join("uno.txt"), ours.join("dos.txt"));
    for new in [&one, &two] {
        std::fs::write(new, "x").expect("a new file");
        b.act("stash", &[&ours], "");
    }
    let shown = b.act("stashes", &[&ours], "");
    let first = shown.blocks.iter().find_map(|block| match block {
        PreviewBlock::Choices { items } => items.iter().find(|i| i.detail.contains("uno.txt")),
        _ => None,
    });
    let first = first.map(|i| i.id.clone()).unwrap_or_default();
    b.act_on("stash-take", &[&ours], &first, "");
    b.check(
        one.is_file() && !two.exists(),
        "another stash came back, not the chosen one",
    );
    b.act("stash-pop", &[&ours], "");
    b.act("commit-these", &[&one], "solo uno");
    b.check(
        run(&ours, &["status", "--porcelain"]).trim() == "?? dos.txt",
        "it commits more than what is selected",
    );
    std::fs::remove_file(&two).expect("the other file");

    run(&ours, &["remote", "add", "origin", &address]);
    b.act("push", &[&ours], "");
    b.act("fetch", &[&theirs], "");
    b.act("pull", &[&theirs], "");
    b.check(theirs.join("fruta.txt").is_file(), "pull brings nothing");

    // Two changes to the same line: the merge stops and is left.
    b.act_on("switch", &[&ours], "refs/heads/vieja", "");
    edit("otro kiwi\n");
    b.act("commit", &[&ours], "conflicto");
    b.act_on("switch", &[&ours], "refs/heads/main", "");
    edit("mi kiwi\n");
    b.act("commit", &[&ours], "conflicto mío");
    let _ = b.try_act("merge", &[&ours], "refs/heads/vieja", "");
    b.check(
        ours.join(".git/MERGE_HEAD").exists(),
        "there is no conflict to leave",
    );
    let shown = b.act("conflicts", &[&ours], "");
    b.says("conflicts", &shown, "fruta.txt");
    let shown = b.act_on("conflict", &[&ours], "fruta.txt", "");
    b.says("conflict", &shown, "otro kiwi");
    let early = b.try_act("solved", &[&ours], "fruta.txt", "");
    b.check(early.is_err(), "a file with its marks is taken as solved");
    b.act("abort", &[&ours], "");
    b.check(
        !ours.join(".git/MERGE_HEAD").exists(),
        "abort leaves the merge there",
    );

    // Again, and now to the end.
    let _ = b.try_act("merge", &[&ours], "refs/heads/vieja", "");
    b.act_on("keep-theirs", &[&ours], "fruta.txt", "");
    b.check(
        std::fs::read_to_string(&file).is_ok_and(|t| t.trim() == "otro kiwi"),
        "keep-theirs leaves another text",
    );
    b.act("continue", &[&ours], "");
    b.check(
        run(&ours, &["log", "-1", "--format=%p"]).contains(' '),
        "continue makes no merge",
    );
    let _ = run(&ours, &["reset", "-q", "--hard", "HEAD~1"]);
    let _ = b.try_act("merge", &[&ours], "refs/heads/vieja", "");
    b.act_on("keep-mine", &[&ours], "fruta.txt", "");
    b.act("continue", &[&ours], "");
    let _ = run(&ours, &["reset", "-q", "--hard", "HEAD~1"]);
    let _ = b.try_act("merge", &[&ours], "refs/heads/vieja", "");
    edit("los dos kiwis\n");
    b.act_on("solved", &[&ours], "fruta.txt", "");
    b.act("continue", &[&ours], "");

    let folder: PathBuf = ours.clone();
    let shown = b
        .plugin
        .render_preview(&folder, true, std::time::Duration::from_secs(15));
    b.previewed_folder();
    match shown {
        Ok(shown) => b.says("the preview of a repository", &shown, "main"),
        Err(e) => b.check(false, format!("the preview of a repository: {e}")),
    }
    edit("cambiado\n");
    let marks = b
        .plugin
        .folder_marks(&ours, std::time::Duration::from_secs(15));
    b.check(
        marks.is_ok_and(|m| m.contains_key("fruta.txt")),
        "a changed file has no mark",
    );
}

fn works(program: &str, args: &[&str]) -> bool {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output();
    out.is_ok_and(|o| o.status.success())
}
