use super::*;
use lopdf::Document;

fn ticket() -> RgbImage {
    image::load_from_memory(include_bytes!("../tests/ticket.png"))
        .unwrap()
        .into_rgb8()
}

fn act(action: &str, paths: &[PathBuf]) -> Result<Response, String> {
    run(&Params {
        action: action.into(),
        paths: paths.to_vec(),
        ..Default::default()
    })
}

/// What another program finds in it, and where the word is on the page.
fn words(pdf: &Path) -> Option<String> {
    let out = std::process::Command::new("pdftotext")
        .args(["-bbox"])
        .arg(pdf)
        .arg("-")
        .output();
    let out = out.ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn pictures_become_a_document_that_can_be_searched() {
    let dir = tempfile::tempdir().unwrap();
    let (one, two) = (dir.path().join("one.png"), dir.path().join("two.jpg"));
    ticket().save(&one).unwrap();
    ticket().save(&two).unwrap();
    act("pdf", &[one, two.clone()]).unwrap();
    let pdf = dir.path().join("one.pdf");
    let doc = Document::load(&pdf).unwrap();
    assert_eq!(doc.get_pages().len(), 2);
    // The photo is inside as it was.
    let photo = std::fs::read(&two).unwrap();
    let whole = std::fs::read(&pdf).unwrap();
    assert!(whole.windows(photo.len()).any(|w| w == photo));
    let Some(words) = words(&pdf) else {
        eprintln!("skipped: there is no pdftotext");
        return;
    };
    assert_eq!(words.matches(">PANADERÍA<").count(), 2, "{words}");
    assert_eq!(words.matches(">14,65<").count(), 2, "{words}");
}

#[test]
fn the_words_are_over_their_picture_however_the_page_is_turned() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("a.png");
    ticket().save(&picture).unwrap();
    let mut sheets = searchable::Sheets::default();
    sheets.push(&picture, &ticket()).unwrap();
    let plain = sheets.document();
    for turned in [0, 90, 180, 270] {
        let mut doc = plain.clone();
        let page = doc.get_pages()[&1];
        doc.get_dictionary_mut(page).unwrap().set("Rotate", turned);
        let path = dir.path().join(format!("{turned}.pdf"));
        doc.save(&path).unwrap();
        act("pdf", std::slice::from_ref(&path)).unwrap();
        let new = dir.path().join(format!("{turned} (with text).pdf"));
        assert!(searchable::has_text(&Document::load(&new).unwrap(), 1));
        // One that has it already is left alone.
        assert!(act("pdf", std::slice::from_ref(&new)).is_err());
        let Some(words) = words(&new) else { return };
        let line = words.lines().find(|l| l.contains(">TOTAL<")).unwrap();
        let number = |key: &str| -> f32 {
            let from = line.split(&format!("{key}=\"")).nth(1).unwrap();
            from.split('"').next().unwrap().parse().unwrap()
        };
        // The line on the paper, as it is seen once turned.
        let (x, y) = match turned {
            90 => (390.0..412.0, 36.0..170.0),
            180 => (599.0..733.0, 390.0..412.0),
            270 => (430.0..452.0, 599.0..733.0),
            _ => (36.0..170.0, 430.0..452.0),
        };
        let near = |range: std::ops::Range<f32>, n: f32| {
            (range.start - 20.0..range.end + 20.0).contains(&n)
        };
        let good = near(x, number("xMin")) && near(y, number("yMin"));
        assert!(good, "{turned}: {line}");
    }
}

#[test]
fn the_receipt_is_a_table_with_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.png");
    ticket().save(&path).unwrap();
    let shown = act("show", std::slice::from_ref(&path)).unwrap();
    assert_eq!(shown.actions, ["save", "pdf", "table"]);
    act("table", std::slice::from_ref(&path)).unwrap();
    assert!(dir.path().join("a.xlsx").is_file());
    let told = Reader::new(&[(Alphabet::latin(), None)])
        .unwrap()
        .text(&ticket())
        .unwrap();
    let table = cells::of(&told).unwrap();
    assert_eq!(table.headers.len(), 2);
    let rows = 0..table.rows();
    let total = rows.map(|r| (table.cell(r, 0), table.cell(r, 1)));
    let total: Vec<_> = total.filter(|r| r.1 == Some("14,65")).collect();
    assert_eq!(total, [(Some("TOTAL €"), Some("14,65"))]);
    assert!(table.comma);
}

/// Each letter is where it has to be, also with more of them than fit in a font, and what is
/// read from the right comes back in its order.
#[test]
fn other_alphabets_can_be_searched_too() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("a.png");
    RgbImage::from_pixel(600, 800, image::Rgb([255; 3]))
        .save(&picture)
        .unwrap();
    let mut sheets = searchable::Sheets::default();
    sheets.push(&picture, &picture_of(&picture)).unwrap();
    // More than five hundred different ones.
    let many: Vec<char> = ('\u{4e00}'..='\u{5000}').collect();
    let mut lines: Vec<String> = many.chunks(30).map(|c| c.iter().collect()).collect();
    lines.push("Привет, мир".into());
    lines.push("السعر 12,50 ريال".into());
    let step = 1.0 / (lines.len() + 1) as f32;
    let places = lines.iter().enumerate();
    let places = places.map(|(i, l)| ([0.1, step * i as f32, 0.8, step * 0.7], l.clone()));
    let told = Told {
        text: String::new(),
        places: places.collect(),
    };
    let pdf = searchable::write_in(&mut sheets.document(), &BTreeMap::from([(1, told)])).unwrap();
    let path = dir.path().join("a.pdf");
    std::fs::write(&path, pdf).unwrap();
    // The one that Git brings to Windows is another, that writes only Latin letters.
    let version = std::process::Command::new("pdftotext").arg("-v").output();
    if !version.is_ok_and(|v| String::from_utf8_lossy(&v.stderr).contains("Poppler")) {
        eprintln!("skipped: there is no pdftotext of Poppler");
        return;
    }
    let out = std::process::Command::new("pdftotext")
        .arg(&path)
        .arg("-")
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        eprintln!("skipped: there is no pdftotext");
        return;
    };
    // The marks that say which way each part goes are not letters.
    let mark = |c: &char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}');
    let text: String = String::from_utf8_lossy(&out.stdout)
        .chars()
        .filter(|c| !mark(c))
        .collect();
    for line in &lines {
        for word in line.split(' ') {
            assert!(text.contains(word), "{word}: {text}");
        }
    }
}

fn picture_of(path: &Path) -> RgbImage {
    image::open(path).unwrap().into_rgb8()
}
