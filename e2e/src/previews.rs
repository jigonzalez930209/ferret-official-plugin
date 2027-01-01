//! Every format of every plugin: a good file, half of it, and nothing.
use std::path::Path;
use std::time::{Duration, Instant};

use ferret_plugins::{PluginError, Response};

use crate::bench::{Bench, numbered, said};

pub fn run(b: &mut Bench) {
    let extensions: Vec<String> = b
        .plugin
        .manifest
        .previewers
        .iter()
        .flat_map(|p| p.extensions.clone())
        .collect();
    let id = b.id().to_owned();
    for ext in extensions.into_iter().filter(|e| !numbered(e)) {
        let whole = matches!(ext.as_str(), "dockerfile" | "makefile");
        let name = if whole {
            ext.clone()
        } else {
            format!("Muestra ñ.{ext}")
        };
        let path = match (id.as_str(), ext.as_str()) {
            ("official-code", _) => b.write(&name, code(&ext)),
            ("official-bills", _) => b.sample("invoice.xml", &name),
            ("official-pim", "ics" | "ical" | "vcs") => b.sample("sample.ics", &name),
            ("official-pim", "vcf" | "vcard") => b.sample("sample.vcf", &name),
            ("official-micro", "tif" | "tiff") => b.sample("stack.tif", &name),
            ("official-audio", "oga") => b.sample("song.ogg", &name),
            ("official-audio", _) => b.sample(&format!("song.{ext}"), &name),
            _ => b.sample(&format!("sample.{ext}"), &name),
        };
        let answer = b.preview(&path);
        match answer {
            Ok(answer) => {
                #[cfg(feature = "forms")]
                let answer = table(b, &path, &ext, answer);
                good(b, &id, &ext, &answer);
            }
            Err(e) => b.check(false, format!(".{ext}: {e}")),
        }
        in_time(b, &id, &ext, &path);
        damaged(b, &path, &ext);
    }
    if matches!(id.as_str(), "official-code" | "official-markdown") {
        long(b, &id);
    }
    if id == "official-epub" {
        for ext in ["epub", "fb2"] {
            let book = b.sample(&format!("sample.{ext}"), &format!("Capítulos.{ext}"));
            let chosen = options("chapter", "1");
            match b.preview_with(&book, &chosen) {
                Ok(r) => {
                    let (shown, list) = (said(&r), format!("{:?}", r.controls));
                    let only = shown.contains("green") && !shown.contains("purple");
                    b.check(only, format!(".{ext}: the second chapter is {shown}"));
                    b.check(
                        list.contains("Plums"),
                        format!(".{ext}: the list is {list}"),
                    );
                }
                Err(e) => b.check(false, format!(".{ext}, a chapter: {e}")),
            }
        }
    }
    if id == "official-pdf" {
        let pdf = b.sample("sample.pdf", "Páginas.pdf");
        let page = b.page(&pdf, &ferret_plugins::Options::new(), 1);
        let ok = page.is_some_and(|(w, _)| w == 300);
        b.check(ok, format!("the first page is {page:?}"));
    }
    if id == "official-diagram" {
        let two = b.sample("sample.drawio", "Hojas.drawio");
        let page = b.page(&two, &ferret_plugins::Options::new(), 2);
        let ok = page.is_some_and(|(w, _)| w == 300);
        b.check(ok, format!("the second sheet is {page:?}"));
        let wrong = b.write("mal.mmd", "flowchart TD\n  A[kiwi");
        match b.preview(&wrong) {
            Ok(answer) => b.says("a diagram with a mistake", &answer, "A[kiwi"),
            Err(e) => b.check(false, format!("a diagram with a mistake: {e}")),
        }
    }
    if id == "official-docs" {
        let word = b.sample("sample.docx", "Páginas.docx");
        let page = b.page(&word, &ferret_plugins::Options::new(), 1);
        let ok = page.is_some_and(|(w, _)| w == 300);
        b.check(ok, format!("the first page is {page:?}"));
    }
    if id == "official-comic" {
        for (ext, layout) in [("cbz", "single"), ("cb7", "spread")] {
            let comic = b.sample(&format!("sample.{ext}"), &format!("Páginas.{ext}"));
            let pages = b.page(&comic, &options("layout", layout), 2);
            let ok = pages.is_some_and(|(w, _)| w == 300);
            b.check(ok, format!(".{ext}: the second page is {pages:?}"));
        }
    }
    if id == "official-micro" {
        // The first part of a split archive has the name of a scan.
        let other = b.write("backup.7z.001", "7z and more");
        let empty = b
            .preview(&other)
            .is_ok_and(|r| r.blocks.is_empty() && r.frames.is_empty());
        b.check(empty, "it shows a part of an archive");
    }
    if id == "official-bills" {
        // An `.xml` that is not one leaves its place to another plugin.
        let other = b.write("other.xml", "<config><port>80</port></config>");
        let empty = b
            .preview(&other)
            .is_ok_and(|r| r.blocks.is_empty() && r.text.is_none() && r.frames.is_empty());
        b.check(empty, "it shows an .xml that is not an invoice");
    }
}

/// What the user has chosen in a list over the preview.
fn options(control: &str, value: &str) -> ferret_plugins::Options {
    let value = ferret_plugins::OptionValue::Text(value.into());
    [(control.to_owned(), value)].into_iter().collect()
}

/// A large table is asked for its rows, sorted and searched, as when it is seen. They are left
/// in the text of the answer.
#[cfg(feature = "forms")]
pub fn table(b: &mut Bench, path: &Path, ext: &str, mut answer: Response) -> Response {
    use ferret_plugins::{GridFilter, GridQuery, GridSort, PreviewBlock};
    let grids: Vec<_> = answer
        .blocks
        .iter()
        .filter_map(|block| match block {
            PreviewBlock::Datagrid { id, rows, .. } => Some((id.clone(), *rows)),
            _ => None,
        })
        .collect();
    for (grid, rows) in grids {
        let mut ask = |sort, text: Option<&str>| {
            let query = GridQuery {
                grid: grid.clone(),
                first: 0,
                count: 50,
                sort,
                filter: text.map(|t| GridFilter {
                    text: t.to_owned(),
                    column: None,
                }),
            };
            let data = b.rows(path, &query);
            data.unwrap_or_else(|e| {
                b.check(false, format!(".{ext}: its rows: {e}"));
                Default::default()
            })
        };
        let all = ask(None, None);
        let last = ask(
            Some(GridSort {
                column: 0,
                descending: true,
            }),
            None,
        );
        let none = ask(None, Some("nothing has this"));
        let right = (all.total, last.total, none.total) == (rows, rows, 0);
        b.check(right, format!(".{ext}: it does not have {rows} rows"));
        let mut turned = all.rows.clone();
        turned.sort_by(|a, b| b[0].0.cmp(&a[0].0));
        if ext != "parquet" {
            b.check(last.rows == turned, format!(".{ext}: it is not sorted"));
        }
        let text = answer.text.get_or_insert_default();
        text.push_str(&format!("{:?}", all.rows));
    }
    answer
}

fn good(b: &mut Bench, id: &str, ext: &str, answer: &Response) {
    let word = match id {
        // They are drawn.
        "official-svg" | "official-font" | "official-comic" | "official-raw" | "official-psd"
        | "official-model" | "official-pdf" => None,
        "official-code" => None,
        // Those of the watches have no names.
        "official-geo" if ext == "fit" => None,
        "official-audio" if ext == "aac" => None,
        "official-micro" => match ext {
            "003" | "spm" | "fits" | "fts" => Some("kiwi"),
            "lsm" => Some("Kiwi green"),
            _ => None,
        },
        "official-texture" if ext != "aseprite" => None,
        "official-design" if ext == "ai" => None,
        "official-design" if ext == "eps" => Some("Encapsulated"),
        "official-design" if ext == "indd" => Some("InDesign"),
        "official-design" if ext == "sketch" => Some("Sketch"),
        "official-design" if ext == "fig" => Some("Figma"),
        "official-parquet" if ext == "parquet" => Some("bool_col"),
        "official-cert" if ext == "p12" => Some("password"),
        "official-cert" => Some("ferret-test"),
        "official-diskimg" if ext == "wim" => Some("Kiwi 11"),
        "official-binary" if ext == "exe" => Some("KERNEL32"),
        "official-bills" => Some("Total"),
        "official-office" if matches!(ext, "ppt" | "pptx") => Some("first slide"),
        "official-office" if ext == "xls" => Some("Test spreadsheet"),
        _ => Some("kiwi"),
    };
    if let Some(word) = word {
        b.says(&format!(".{ext}"), answer, word);
    }
    let drawn = match id {
        "official-svg" | "official-font" | "official-raw" | "official-psd" | "official-pdf"
        | "official-docs" | "official-cad" | "official-diagram" => 1,
        "official-comic" | "official-geo" => 2,
        "official-texture" if ext == "aseprite" => 2,
        "official-texture" => 1,
        "official-design" => 1,
        "official-audio" if ext == "mp3" => 2,
        // The words have no picture, and nothing free reads the Opus sound.
        "official-audio" if !matches!(ext, "lrc" | "opus") => 1,
        "official-micro" if ext.starts_with("tif") => 3,
        "official-micro" if matches!(ext, "fits" | "fts") => 1,
        "official-micro" => 2,
        // A Ferret that draws the model itself does not ask for the pictures of a turn.
        "official-model" if solid(b, ext, answer) => 0,
        "official-model" => 48,
        "official-office" if matches!(ext, "ppt" | "pptx" | "odp") => 2,
        "official-office" if matches!(ext, "xlsx" | "xlsm" | "xls" | "ods") => 1,
        _ => 0,
    };
    b.check(
        answer.frames.len() >= drawn,
        format!(".{ext}: {} pictures, not {drawn}", answer.frames.len()),
    );
    if id == "official-code" {
        let shown = said(answer);
        b.check(
            shown.contains("kiwi") && shown.contains("color: Some"),
            format!(".{ext} has no colors"),
        );
    }
    // The pages of the `.cbr` and the `.cb7` are of one color.
    if let Some(first) = answer
        .frames
        .first()
        .filter(|_| !matches!(ext, "cbr" | "cb7"))
    {
        b.check(
            painted(&first.path),
            format!(".{ext}: the picture is empty"),
        );
    }
    for frame in &answer.frames {
        let _ = std::fs::remove_file(&frame.path);
    }
}

/// Whether the answer is a model to turn by hand, and a good one.
fn solid(b: &mut Bench, ext: &str, answer: &Response) -> bool {
    let Some(path) = &answer.scene else {
        return false;
    };
    let bytes = std::fs::read(path).unwrap_or_default();
    b.check(
        bytes.starts_with(b"FERRET3D") && bytes.len() > 16,
        format!(".{ext}: the model is empty"),
    );
    // For a Ferret that knows them, its parts go after the triangles.
    #[cfg(feature = "marks")]
    {
        let count = bytes.get(8..12).and_then(|b| b.try_into().ok());
        let end = 16 + count.map_or(0, u32::from_le_bytes) as usize * 82;
        let tail = bytes.get(end..).unwrap_or_default();
        b.check(
            tail.starts_with(b"PARTS-V2"),
            format!(".{ext}: the parts are missing"),
        );
        let named = |what: &[u8]| tail.windows(what.len()).any(|w| w == what);
        b.check(
            ext != "obj" || named(b"Left") && named(b"Right"),
            format!(".{ext}: the names of the parts are missing"),
        );
    }
    let _ = std::fs::remove_file(path);
    true
}

/// Whether a picture has something besides its background.
fn painted(path: &Path) -> bool {
    let Ok(picture) = image::open(path) else {
        return false;
    };
    let picture = picture.into_rgba8();
    let first = picture.get_pixel(0, 0);
    picture.pixels().any(|p| p != first)
}

/// Of the plugins that are used the most, the first page of a usual file.
const FIRST_PAGE: Duration = Duration::from_millis(300);

/// The best of three: a busy computer is not a slow plugin.
fn in_time(b: &mut Bench, id: &str, ext: &str, path: &Path) {
    let most_used = matches!(
        id,
        "official-pdf"
            | "official-docs"
            | "official-office"
            | "official-markdown"
            | "official-code"
            | "official-svg"
    );
    if !most_used {
        return;
    }
    let mut best = Duration::MAX;
    for _ in 0..3 {
        let start = Instant::now();
        let answer = b.preview(path);
        best = best.min(start.elapsed());
        for frame in answer.iter().flat_map(|r| &r.frames) {
            let _ = std::fs::remove_file(&frame.path);
        }
        if best <= FIRST_PAGE {
            break;
        }
    }
    b.check(
        best <= FIRST_PAGE,
        format!(".{ext}: the first page takes {best:?}"),
    );
}

/// The samples are tiny: text is also tried with a file of thousands of lines.
fn long(b: &mut Bench, id: &str) {
    let (ext, part) = if id == "official-code" {
        ("rs", "// note\nfn kiwi() -> u32 {\n    42\n}\n")
    } else {
        (
            "md",
            "## Kiwi\n\nA **paragraph** with a [link](https://example.com).\n\n- one\n- two\n\n",
        )
    };
    let path = b.write(&format!("Largo ñ.{ext}"), part.repeat(2000));
    in_time(b, id, ext, &path);
}

/// Half a file and an empty one: any answer will do, except none.
fn damaged(b: &mut Bench, path: &Path, ext: &str) {
    let bytes = std::fs::read(path).expect("the sample");
    for (what, body) in [("half", &bytes[..bytes.len() / 2]), ("an empty", &[])] {
        std::fs::write(path, body).expect("the damaged sample");
        let answer = b.preview(path);
        if let Ok(r) = &answer {
            for frame in &r.frames {
                let _ = std::fs::remove_file(&frame.path);
            }
        }
        let ok = matches!(answer, Ok(_) | Err(PluginError::Remote(_)));
        let why = answer.err().map(|e| e.to_string()).unwrap_or_default();
        // What a program writes when it breaks is not an answer.
        let ok = ok && !why.contains("panicked at") && !why.contains("overflowed its stack");
        b.check(ok, format!("{what} .{ext}: {why}"));
    }
}

/// Some lines with a comment, a text and a number: each language paints some of them.
fn code(ext: &str) -> String {
    match ext {
        "log" => {
            "2026-01-01 10:00:00 INFO kiwi started\n2026-01-01 10:00:01 ERROR kiwi fell\n".into()
        }
        "json" | "jsonc" => "{\n  \"kiwi\": 1,\n  \"b\": [true, null]\n}\n".into(),
        "toml" | "ini" | "cfg" | "conf" => "[kiwi]\n# note\nname = \"x\"\nn = 1\n".into(),
        "yaml" | "yml" => "# note\nkiwi:\n  - \"a\"\n  - 1\n".into(),
        "xml" | "vue" | "svelte" => "<!-- note -->\n<kiwi a=\"1\">text</kiwi>\n".into(),
        "css" | "scss" | "sass" | "less" => ".kiwi {\n  color: #fff;\n  width: 10px;\n}\n".into(),
        "sql" => "-- note\nSELECT kiwi, 1 FROM fruit WHERE a = 'x';\n".into(),
        "diff" | "patch" => "--- a/kiwi\n+++ b/kiwi\n@@ -1 +1 @@\n-old\n+new\n".into(),
        "dockerfile" => "# note\nFROM alpine:3\nRUN echo \"kiwi\"\n".into(),
        "makefile" => "# note\nkiwi: a.c\n\tcc -o $@ $<\n".into(),
        "cmake" => "# note\nset(KIWI \"kiwi\")\nif(KIWI)\nendif()\n".into(),
        "py" | "rb" | "sh" | "bash" | "zsh" | "fish" | "r" | "ex" | "exs" | "tf" | "nix"
        | "graphql" => "# note\nkiwi = \"a text\"\nif kiwi\n  return 1\nend\n".into(),
        "lua" | "hs" => "-- note\nkiwi = \"a text\"\nn = 1\n".into(),
        "ml" | "mli" => "(* note *)\nlet kiwi = \"a text\"\nlet n = 1\n".into(),
        "php" => "<?php\n// note\n$kiwi = \"a text\";\nreturn 1;\n".into(),
        _ => "// note\nint kiwi = 1;\nreturn \"a text\";\n".into(),
    }
}
