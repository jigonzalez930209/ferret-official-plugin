use std::io::{Cursor, Read, Write};

use lopdf::{Document, Object, Stream, dictionary};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

use super::*;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../e2e/fixtures")
        .join(name)
}

fn cleaned(path: &Path, words: &str) -> (Vec<u8>, Report) {
    clean(path, true, &Finder::new(words), &Host::default()).unwrap()
}

fn parts(bytes: &[u8]) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut all = String::new();
    for i in 0..zip.len() {
        let mut one = Vec::new();
        zip.by_index(i).unwrap().read_to_end(&mut one).unwrap();
        all.push_str(&String::from_utf8_lossy(&one));
    }
    all
}

#[test]
fn a_document_keeps_nothing_private_in_any_part() {
    for name in ["private.docx", "private.odt", "private.xlsx"] {
        let (bytes, report) = cleaned(&fixture(name), "Ana Pérez");
        let all = parts(&bytes);
        for word in ["ana.p", "@example", "612", "4111", "Pérez", "Secreto"] {
            assert!(!all.contains(word), "{name}: {word}");
        }
        assert!(all.contains("REMOVED-EMAIL"), "{name}");
        assert!(report.count() >= 3, "{name}");
        // What is clean already stays so.
        let dir = tempfile::tempdir().unwrap();
        let again = dir.path().join(name);
        std::fs::write(&again, bytes).unwrap();
        assert!(cleaned(&again, "Ana Pérez").1.is_clean(), "{name}");
    }
}

#[test]
fn a_photo_is_the_same_and_only_says_how_it_is_turned() {
    for name in ["private.jpg", "private.png", "private.webp"] {
        let path = fixture(name);
        let before = std::fs::read(&path).unwrap();
        let (after, report) = cleaned(&path, "");
        assert!(report.hidden.contains_key("Where it was taken"), "{name}");
        assert!(!after.windows(7).any(|w| w == b"KiwiCam"), "{name}");
        let exif = exif::Reader::new()
            .read_from_container(&mut Cursor::new(&after))
            .unwrap();
        assert_eq!(exif.fields().count(), 1, "{name}");
        if !name.ends_with("webp") {
            let pixels = |b: &[u8]| image::load_from_memory(b).unwrap().to_rgb8().into_raw();
            assert!(pixels(&before) == pixels(&after), "{name}");
        }
    }
}

#[test]
fn what_is_after_a_photo_goes_away() {
    let mut bytes = std::fs::read(fixture("private.jpg")).unwrap();
    let whole = photo::clean(&bytes, &mut Report::default(), "en").unwrap();
    bytes.extend(b"a video");
    assert!(photo::clean(&bytes, &mut Report::default(), "en").unwrap() == whole);
    for len in 0..bytes.len() - 9 {
        assert!(
            photo::clean(&bytes[..len], &mut Report::default(), "en").is_none(),
            "{len}"
        );
    }
}

#[test]
fn a_page_of_a_pdf_has_no_text_under_its_boxes() {
    let (bytes, report) = cleaned(&fixture("private.pdf"), "");
    assert_eq!(report.pictures, 1);
    let doc = Document::load_mem(&bytes).unwrap();
    assert!(doc.extract_text(&[1]).unwrap_or_default().trim().is_empty());
    // The other page has nothing private, and its text is still text.
    assert!(doc.extract_text(&[2]).unwrap().contains("green"));
    assert!(doc.trailer.get(b"Info").is_err());
}

#[test]
fn a_form_of_a_pdf_leaves_nothing_in_its_fields() {
    let mut doc = Document::with_version("1.7");
    let font = doc.add_object(
        dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
    );
    let draw = Stream::new(
        dictionary! {
            "Type" => "XObject", "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 200.into(), 20.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F" => font } },
        },
        b"BT /F 12 Tf 2 5 Td (ana.p@example.com) Tj ET".to_vec(),
    );
    let draw = doc.add_object(draw);
    let field = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Tx", "T" => Object::string_literal("mail"),
        "V" => Object::string_literal("ana.p@example.com"),
        "Rect" => vec![10.into(), 100.into(), 210.into(), 120.into()],
        "AP" => dictionary! { "N" => draw },
    });
    let pages = doc.new_object_id();
    let page = doc.add_object(dictionary! {
        "Type" => "Page", "Parent" => pages, "Annots" => vec![field.into()],
        "MediaBox" => vec![0.into(), 0.into(), 300.into(), 200.into()],
    });
    doc.objects.insert(
        pages,
        dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }.into(),
    );
    let form = dictionary! { "Fields" => vec![field.into()] };
    let root =
        doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages, "AcroForm" => form });
    doc.trailer.set("Root", root);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("form.pdf");
    doc.save(&path).unwrap();
    let (bytes, report) = cleaned(&path, "");
    assert_eq!(report.pictures, 1);
    let mut doc = Document::load_mem(&bytes).unwrap();
    doc.decompress();
    assert!(!format!("{:?}", doc.objects).contains("example"));
    for object in doc.objects.values() {
        let Object::Stream(s) = object else { continue };
        assert!(!s.content.windows(7).any(|w| w == b"example"));
    }
}

#[test]
fn texts_keep_their_letters_and_json_is_still_json() {
    let finder = Finder::new("");
    let mut report = Report::default();
    let json = br#"{"phone": 612345678, "mail": "ana.p@example.com", "n": [1, 2]}"#;
    let new = plain::clean(json, true, &finder, &mut report);
    let new: serde_json::Value = serde_json::from_slice(&new).unwrap();
    assert_eq!(new["phone"], 0);
    assert_eq!(new["mail"], "REMOVED-EMAIL");
    let latin = plain::clean(b"a\xf1o ana.p@example.com", false, &finder, &mut report);
    assert_eq!(latin, b"a\xf1o REMOVED-EMAIL");
    let wide = |t: &str| {
        [0xff, 0xfe]
            .into_iter()
            .chain(t.encode_utf16().flat_map(u16::to_le_bytes))
            .collect::<Vec<u8>>()
    };
    let new = plain::clean(&wide("año 612 345 678"), false, &finder, &mut report);
    assert_eq!(new, wide("año REMOVED-PHONE"));
}

#[test]
fn a_sheet_keeps_its_other_numbers() {
    let xml = r#"<row><c t="s"><v>12</v></c><c><v>612345678</v></c><c><v>0.612345678</v></c><c><f>A1+612345678</f></c></row>"#;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("xl/worksheets/sheet1.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(xml.as_bytes()).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let new = office::clean(&bytes, &Finder::new("12"), &mut Report::default(), "en").unwrap();
    let all = parts(&new);
    assert!(
        all.contains(r#"<c t="s"><v>12</v></c><c><v>0</v></c>"#),
        "{all}"
    );
    assert!(all.contains("<f>A1+0</f>"), "{all}");
}

#[test]
fn a_copy_goes_next_to_the_file_and_never_over_another() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.txt");
    std::fs::write(&path, "to ana.p@example.com").unwrap();
    for name in ["a (clean).txt", "a (clean) (2).txt"] {
        let said = copy(
            std::slice::from_ref(&path),
            &Finder::new(""),
            &Host::default(),
            "en",
        )
        .unwrap();
        assert!(
            said.message
                .unwrap()
                .starts_with(&format!("{name}: 1 thing removed"))
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(name)).unwrap(),
            "to REMOVED-EMAIL"
        );
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "to ana.p@example.com"
    );
}
