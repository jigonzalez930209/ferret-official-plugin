use super::*;
use std::io::Cursor;

fn host() -> Host {
    Host {
        capabilities: vec!["picture".into()],
        ..Default::default()
    }
}

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbImage::from_pixel(40, 30, image::Rgb([90, 140, 40]))
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn shown_of(html: impl AsRef<[u8]>) -> Response {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.html");
    std::fs::create_dir(dir.path().join("p files")).unwrap();
    std::fs::write(dir.path().join("p files/kiwi.png"), png()).unwrap();
    std::fs::write(&path, html).unwrap();
    render(&path, &host()).unwrap()
}

#[test]
fn renders_a_page_and_an_empty_one() {
    let blocks = shown_of("<h1>Hi</h1><p>there</p>").blocks;
    assert_eq!(
        blocks,
        vec![PreviewBlock::heading(1, "Hi"), PreviewBlock::text("there")]
    );
    assert_eq!(shown_of("<script>x()</script>").blocks.len(), 1);
}

#[test]
fn says_who_wrote_the_page() {
    let r = shown_of(
        "<!-- saved from url=(0023)https://kiwi.example/a -->\
         <head><title>Kiwis &amp; limes</title>\
         <meta name=description content='All of them'>\
         <meta property=\"og:site_name\" content=\"Fruit > all\"/></head><p>text</p>",
    );
    let said = format!("{:?}", r.blocks);
    for word in [
        "Kiwis & limes",
        "All of them",
        "Fruit > all",
        "Some(\"https://kiwi.example/a\")",
    ] {
        assert!(said.contains(word), "{word}: {said}");
    }
    // The title is not said twice.
    let r = shown_of("<title>Kiwi - Fruit</title><h1>Kiwi</h1>");
    assert_eq!(r.blocks, vec![PreviewBlock::heading(1, "Kiwi")]);
}

#[test]
fn pictures_beside_the_page_are_in_their_place() {
    let packed = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(png())
    };
    let r = shown_of(format!(
        "<p>one <img src='p%20files/kiwi.png?v=2' alt='A kiwi'> two</p>\
         <img src=\"data:image/png;base64,{packed}\"><p>three</p>"
    ));
    let kinds: Vec<_> = r
        .blocks
        .iter()
        .map(|b| match b {
            PreviewBlock::Picture { frame, text } => format!("{frame}{text}"),
            other => text_of(other).unwrap().to_owned(),
        })
        .collect();
    assert_eq!(kinds, ["one", "0A kiwi", "two", "1", "three"]);
    assert_eq!(r.frames.len(), 2);
}

#[test]
fn pictures_of_other_places_are_not_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("kiwi.png"), png()).unwrap();
    std::fs::create_dir(dir.path().join("in")).unwrap();
    let page = dir.path().join("in/p.html");
    let whole = dir.path().join("kiwi.png");
    for src in [
        "../kiwi.png",
        "%2e%2e/kiwi.png",
        whole.to_str().unwrap(),
        "\\\\host\\share\\kiwi.png",
        "//host/share/kiwi.png",
        "https://host/kiwi.png",
        "file:///kiwi.png",
        "é%",
    ] {
        assert!(picture::read(&page, src).is_none(), "{src}");
    }
    assert!(picture::read(&dir.path().join("p.html"), "./kiwi.png").is_some());
}

const TABLES: &str = "<table><caption>Fruit</caption><tr><th>Name<th>Units<th>Color</tr>\
    <tr><td rowspan=2>Kiwi, <b>green</b></td><td>3</td><td>a</td></tr><tr><td>4</td><td>b</td></tr>\
    <tr><td colspan=\"2\">All</td><td>7</td></tr></table>\
    <table><tr><td><table><tr><td>a</td><td>1</td></tr><tr><td>b</td><td>2</td></tr></table></td>\
    <td>beside</td></tr><tr><td>x</td><td>y</td></tr></table>\
    <table><tr><td>only looks</td></tr></table>";

#[test]
fn tables_are_tables() {
    let r = shown_of(TABLES);
    let PreviewBlock::Table {
        title,
        headers,
        rows,
    } = &r.blocks[0]
    else {
        panic!("{:?}", r.blocks);
    };
    assert_eq!(title.as_deref(), Some("Fruit"));
    assert_eq!(headers, &["Name", "Units", "Color"]);
    assert_eq!(rows[0], ["Kiwi, green", "3", "a"]);
    assert_eq!(rows[1], ["Kiwi, green", "4", "b"]);
    assert_eq!(rows[2], ["All", "", "7"]);
    // The one inside another is one too, and what is only for the looks is text.
    let count = |b: &&PreviewBlock| matches!(b, PreviewBlock::Table { .. });
    assert_eq!(r.blocks.iter().filter(count).count(), 2);
    assert!(format!("{:?}", r.blocks).contains("only looks"));
}

#[test]
fn tables_are_saved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.html");
    std::fs::write(&path, TABLES).unwrap();
    save_tables(&path, "csv", "es").unwrap();
    save_tables(&path, "xlsx", "es").unwrap();
    let one = std::fs::read_to_string(dir.path().join("p - tabla 1.csv")).unwrap();
    assert!(
        one.starts_with("Name,Units,Color\n\"Kiwi, green\",3,a\n"),
        "{one}"
    );
    assert!(dir.path().join("p - tabla 2.csv").is_file());
    assert!(dir.path().join("p.xlsx").is_file());
    std::fs::write(&path, "<p>none</p>").unwrap();
    assert!(save_tables(&path, "csv", "en").is_err());
}

#[test]
fn old_pages_keep_their_letters() {
    for page in [
        &b"<meta charset=iso-8859-1><p>pi\xF1a</p>"[..],
        b"<p>pi\xF1a</p>",
        "<meta charset=iso-8859-1><p>piña</p>".as_bytes(),
    ] {
        assert_eq!(shown_of(page).blocks, vec![PreviewBlock::text("piña")]);
    }
}

#[test]
fn broken_pages_do_not_break_it() {
    for page in [
        "ñ<",
        "<",
        "<table",
        "<table><tr><td",
        "<img src=",
        "<img src='ñ",
        "<!--",
        "é<é",
        "<title>é",
        "<a =\"é",
        "<table><tr><td rowspan=999999999 colspan=99999999>a<tr><td>b</table>",
        "</",
        "<td>x",
        "\u{e000}t9\u{e000}",
    ] {
        shown_of(page);
    }
}
