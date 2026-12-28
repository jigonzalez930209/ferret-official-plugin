#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! What changes between two files: text, code, Word, PDF, Excel and LibreOffice.
mod look;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ferret_plugin_sdk::{
    Host, PreviewBlock, Response, StyledSpan, human_size, run_plugin, tr, trn,
};
use ferret_plugin_text::{self as text, Content};
use similar::{ChangeTag, DiffOp, TextDiff};

const MAX_BYTES: u64 = 100 << 20;
/// Over this there is no way to read it.
const MAX_SHOWN: usize = 1500;
const CONTEXT: usize = 2;
/// They are read well over light and over dark.
const GONE: &str = "#e5534b";
const NEW: &str = "#2da44e";

fn main() {
    run_plugin(&["action/run"], |_, params| {
        if params.action != "compare" {
            return Err(format!("Unknown action: {}", params.action));
        }
        compare(&params.paths, &params.ferret)
    });
}

struct Side {
    path: PathBuf,
    bytes: Vec<u8>,
    time: Option<SystemTime>,
}

fn side(path: &Path, lang: &str) -> Result<Side, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", name(path));
    let meta = std::fs::metadata(path).map_err(fail)?;
    if meta.len() > MAX_BYTES {
        let why = tr(
            lang,
            "it is too large to compare",
            "es demasiado grande para compararlo",
        );
        return Err(format!("{}: {why}", name(path)));
    }
    Ok(Side {
        path: path.to_owned(),
        bytes: std::fs::read(path).map_err(fail)?,
        time: meta.modified().ok(),
    })
}

fn compare(paths: &[PathBuf], host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let [a, b] = paths else {
        return Err(tr(lang, "Select two files", "Selecciona dos archivos").into());
    };
    let (mut old, mut new) = (side(a, lang)?, side(b, lang)?);
    if old.time > new.time {
        std::mem::swap(&mut old, &mut new);
    }
    let mut out = Response {
        blocks: vec![header(&old, &new, lang)],
        ..Default::default()
    };
    if old.bytes == new.bytes {
        let same = tr(lang, "They are identical.", "Son idénticos.");
        out.blocks.push(PreviewBlock::note(same));
    } else if let Some(pictures) = look::pictures(&old.bytes, &new.bytes) {
        look::compare(&pictures?, host, &mut out)?;
    } else {
        out.blocks.extend(by_text(&old, &new, lang)?);
        look::pages(&old.bytes, &new.bytes, host, &mut out)?;
    }
    Ok(out)
}

fn by_text(old: &Side, new: &Side, lang: &str) -> Result<Vec<PreviewBlock>, String> {
    let mut blocks = Vec::new();
    let say = |en, es| PreviewBlock::note(tr(lang, en, es));
    let read = |s: &Side| {
        text::read(&s.path, &s.bytes).map_err(|e| {
            let why = match e.as_str() {
                "password" => tr(
                    lang,
                    "it is protected with a password",
                    "está protegido con contraseña",
                ),
                other => other,
            };
            format!("{}: {why}", name(&s.path))
        })
    };
    let (prose, one, two) = match (read(old)?, read(new)?) {
        (Content::Prose(a), Content::Prose(b) | Content::Lines(b))
        | (Content::Lines(a), Content::Prose(b)) => (true, a, b),
        (Content::Lines(a), Content::Lines(b)) => (false, a, b),
        _ => {
            let place = old.bytes.iter().zip(&new.bytes).position(|(a, b)| a != b);
            let place = place.unwrap_or(old.bytes.len().min(new.bytes.len()));
            blocks.push(say(
                "They are different, and they are not text: what changes cannot be shown.",
                "Son distintos, y no son texto: no se puede mostrar qué cambia.",
            ));
            blocks.push(PreviewBlock::field(
                tr(lang, "First different byte", "Primer byte distinto"),
                (place + 1).to_string(),
            ));
            return Ok(blocks);
        }
    };
    if prose && one.trim().is_empty() && two.trim().is_empty() {
        blocks.push(say(
            "They are different files, but neither has text: they may be scans.",
            "Son archivos distintos, pero ninguno tiene texto: puede que sean escaneos.",
        ));
        return Ok(blocks);
    }
    // How each system ends its lines is not a change to read about.
    let (one, two) = (tidy(&one, prose), tidy(&two, prose));
    if one == two {
        blocks.push(if prose {
            say(
                "Their text is the same. They may change in format or pictures.",
                "Su texto es el mismo. Puede que cambien en formato o imágenes.",
            )
        } else {
            say(
                "Their content is the same. Only the format, the encoding or the line endings change.",
                "Su contenido es el mismo. Solo cambia el formato, la codificación o los finales de línea.",
            )
        });
        return Ok(blocks);
    }
    differences(&one, &two, prose, lang, &mut blocks);
    Ok(blocks)
}

fn tidy(text: &str, prose: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.trim_end();
        // Where each paragraph is cut is up to the program.
        if prose && line.trim().is_empty() {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn header(old: &Side, new: &Side, lang: &str) -> PreviewBlock {
    let row = |mark: &str, s: &Side| {
        vec![
            format!("{mark} {}", name(&s.path)),
            human_size(s.bytes.len() as u64),
        ]
    };
    PreviewBlock::Table {
        title: None,
        headers: vec![
            tr(
                lang,
                "From the older to the newer",
                "Del más antiguo al más nuevo",
            )
            .into(),
            tr(lang, "Size", "Tamaño").into(),
        ],
        rows: vec![row("−", old), row("+", new)],
    }
}

fn differences(one: &str, two: &str, prose: bool, lang: &str, blocks: &mut Vec<PreviewBlock>) {
    let diff = TextDiff::configure()
        .timeout(Duration::from_secs(8))
        .diff_lines(one, two);
    let (mut gone, mut added) = (0, 0);
    for op in diff.ops() {
        if !matches!(op, DiffOp::Equal { .. }) {
            gone += op.old_range().len();
            added += op.new_range().len();
        }
    }
    let lines = |n, en, es| trn(lang, n, en, es);
    blocks.push(PreviewBlock::Paragraph {
        spans: vec![
            colored(
                lines(
                    added,
                    ("line added", "lines added"),
                    ("línea añadida", "líneas añadidas"),
                ),
                NEW,
            ),
            StyledSpan::plain(" · "),
            colored(
                lines(
                    gone,
                    ("line removed", "lines removed"),
                    ("línea quitada", "líneas quitadas"),
                ),
                GONE,
            ),
        ],
    });
    let mut left = MAX_SHOWN;
    for group in diff.grouped_ops(CONTEXT) {
        let mut code = Vec::new();
        let first = group.first().map_or(0, |op| op.new_range().start + 1);
        for op in &group {
            for change in diff.iter_inline_changes(op) {
                if left == 0 {
                    break;
                }
                left -= 1;
                let (mark, color) = match change.tag() {
                    ChangeTag::Delete => ("− ", Some(GONE)),
                    ChangeTag::Insert => ("+ ", Some(NEW)),
                    ChangeTag::Equal => ("  ", None),
                };
                let mut spans = vec![span(mark, color, false)];
                for (strong, piece) in change.iter_strings_lossy() {
                    let piece = piece.trim_end_matches('\n');
                    if !piece.is_empty() {
                        spans.push(span(piece, color, strong));
                    }
                }
                code.push(spans);
            }
        }
        if code.is_empty() {
            break;
        }
        blocks.push(PreviewBlock::heading(
            4,
            format!(
                "{} {first}",
                if prose {
                    tr(lang, "Paragraph", "Párrafo")
                } else {
                    tr(lang, "Line", "Línea")
                }
            ),
        ));
        if prose {
            blocks.extend(
                code.into_iter()
                    .map(|spans| PreviewBlock::Paragraph { spans }),
            );
        } else {
            blocks.push(PreviewBlock::Code {
                language: None,
                lines: code,
            });
        }
    }
    if left == 0 {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "There are more changes: only the first ones are shown.",
            "Hay más cambios: solo se muestran los primeros.",
        )));
    }
}

fn colored(text: String, color: &str) -> StyledSpan {
    StyledSpan {
        text,
        color: Some(color.into()),
        bold: true,
        ..Default::default()
    }
}

fn span(text: &str, color: Option<&str>, strong: bool) -> StyledSpan {
    StyledSpan {
        text: text.into(),
        color: color.map(ToOwned::to_owned),
        bold: strong,
        ..Default::default()
    }
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn host() -> Host {
        Host {
            language: "en".into(),
            capabilities: vec!["picture".into()],
            ..Default::default()
        }
    }

    #[test]
    fn two_pictures_by_what_is_seen() {
        let png = |w: u32, spot: u8| {
            let mut out = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_fn(w, 10, |x, y| {
                image::Rgb([if (x, y) == (3, 4) { spot } else { 200 }; 3])
            })
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
            out.into_inner()
        };
        let shown = two(("a.png", &png(20, 0)), ("b.png", &png(20, 200)));
        assert!(
            shown.contains("0.5 %") && shown.contains("Picture"),
            "{shown}"
        );
        // What nobody would see.
        let shown = two(("a.png", &png(20, 199)), ("b.png", &png(20, 200)));
        assert!(shown.contains("look the same"), "{shown}");
        let shown = two(("a.png", &png(20, 0)), ("b.png", &png(30, 0)));
        assert!(
            shown.contains("20 × 10") && shown.contains("30 × 10"),
            "{shown}"
        );
    }

    fn two(a: (&str, &[u8]), b: (&str, &[u8])) -> String {
        let dir = tempfile::tempdir().unwrap();
        let paths = [a, b].map(|(name, body)| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            path
        });
        // One written a moment before the other can have the same time.
        let hour = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&paths[0])
            .unwrap()
            .set_modified(hour)
            .unwrap();
        let [a, b] = paths;
        // The order in which they are selected does not matter.
        format!("{:?}", compare(&[b, a], &host()).unwrap().blocks)
    }

    fn package(part: &str, xml: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(part, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn the_lines_that_change_are_shown() {
        let shown = two(
            ("a.txt", b"one\ntwo\nthree\n"),
            ("b.txt", b"one\ntwo and a half\nthree\nfour\n"),
        );
        assert!(
            shown.contains("2 lines added") && shown.contains("1 line removed"),
            "{shown}"
        );
        assert!(
            shown.contains("four") && shown.contains("Line 1"),
            "{shown}"
        );
        assert!(two(("a", b"same"), ("b", b"same")).contains("identical"));
        let ends = two(("a.txt", b"one\r\ntwo\r\n"), ("b.txt", b"one\ntwo\n"));
        assert!(ends.contains("line endings"), "{ends}");
        // The same words in UTF-8 and in Windows-1252.
        assert!(two(("a.txt", "año\n".as_bytes()), ("b.txt", b"a\xf1o\n")).contains("encoding"));
        assert!(
            two(("a.bin", b"\0\x01\x02"), ("b.bin", b"\0\x01\x03"))
                .contains("First different byte")
        );
    }

    #[test]
    fn documents_are_compared_by_their_text() {
        let word = |t: &str| {
            package(
                "word/document.xml",
                &format!(
                    "<w:document><w:p><w:r><w:t>Dear Ana &amp; Co</w:t></w:r></w:p><w:p><w:r><w:t>{t}</w:t></w:r></w:p></w:document>"
                ),
            )
        };
        let shown = two(
            ("a.docx", &word("It costs 100 euros")),
            ("b.docx", &word("It costs 120 euros")),
        );
        assert!(
            shown.contains("Dear Ana & Co") && shown.contains("120"),
            "{shown}"
        );
        assert!(shown.contains("Paragraph 1"), "{shown}");
        let open = |t: &str| {
            package(
                "content.xml",
                &format!(
                    "<o><text:p>Dear Ana &amp; Co</text:p><text:p>It <text:span>costs</text:span> {t}</text:p></o>"
                ),
            )
        };
        // The same text, in the format of another program.
        let same = two(("a.docx", &word("It costs 1")), ("b.odt", &open("1")));
        assert!(same.contains("text is the same"), "{same}");
    }

    #[test]
    fn it_takes_two() {
        assert!(compare(&[], &host()).is_err());
        assert!(compare(&["/nothing".into(), "/none".into()], &host()).is_err());
    }
}
