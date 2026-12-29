use super::*;
use exif::experimental::Writer;
use exif::{Context, Field, In, Rational, Tag, Value};

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    RgbImage::from_fn(w, h, |x, y| Rgb([x as u8, y as u8, 7]))
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
        .unwrap();
    out
}

fn host() -> Host {
    Host {
        capabilities: vec!["picture".into()],
        ..Default::default()
    }
}

fn show(name: &str, content: &[u8]) -> Result<Response, String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, content).unwrap();
    render(&path, &host())
}

fn preview(name: &str, content: &[u8]) -> Result<(u32, u32), String> {
    let r = show(name, content)?;
    Ok((r.frames[0].width, r.frames[0].height))
}

#[test]
fn thumbnail_inside_the_preview_does_not_cut_it() {
    let thumb = jpeg(16, 12);
    let big = jpeg(64, 48);
    // SOI, an APP1 segment holding a whole thumbnail, the rest of the big one.
    let mut nested = vec![0xFF, 0xD8, 0xFF, 0xE1];
    nested.extend_from_slice(&(thumb.len() as u16 + 2).to_be_bytes());
    nested.extend_from_slice(&thumb);
    nested.extend_from_slice(&big[2..]);
    let raw = [b"RAWDATA", &thumb[..], b"..", &nested, b"\xFF\xD8\xFFjunk"].concat();
    assert_eq!(preview("a.nef", &raw).unwrap(), (64, 48));
    assert!(preview("b.nef", b"no pictures \xFF\xD8\xFF\xC0").is_err());
}

#[test]
fn portrait_photos_stand_up() {
    // A TIFF with one entry: orientation 6 (rotate 90 degrees).
    let mut raw = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0".to_vec();
    raw.extend_from_slice(&jpeg(64, 48));
    assert_eq!(preview("a.dng", &raw).unwrap(), (48, 64));
    raw[2..4].copy_from_slice(b"RO");
    assert_eq!(preview("a.orf", &raw).unwrap(), (48, 64));
}

fn tiff(fields: &[(Tag, Value)]) -> Vec<u8> {
    let fields: Vec<Field> = fields
        .iter()
        .map(|(tag, value)| Field {
            tag: *tag,
            ifd_num: In::PRIMARY,
            value: value.clone(),
        })
        .collect();
    let mut writer = Writer::new();
    fields.iter().for_each(|f| writer.push_field(f));
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out, true).unwrap();
    out.into_inner()
}

fn ascii(text: &str) -> Value {
    Value::Ascii(vec![text.as_bytes().to_vec()])
}

fn ratio(num: u32, denom: u32) -> Value {
    Value::Rational(vec![Rational { num, denom }])
}

fn about_file() -> Vec<(Tag, Value)> {
    vec![
        (Tag::Make, ascii("KIWI Corporation")),
        (Tag::Model, ascii("Kiwi K-1")),
        (Tag::Orientation, Value::Short(vec![6])),
    ]
}

fn about_photo() -> Vec<(Tag, Value)> {
    vec![
        (Tag::ExposureTime, ratio(10, 2500)),
        (Tag::FNumber, ratio(28, 10)),
        (Tag::PhotographicSensitivity, Value::Short(vec![400])),
        (Tag::FocalLength, ratio(35, 1)),
        (Tag::FocalLengthIn35mmFilm, Value::Short(vec![52])),
        (Tag::DateTimeOriginal, ascii("2026:12:28 10:20:30")),
        (Tag::LensModel, ascii("35mm F2")),
    ]
}

const SAID: [&str; 6] = [
    "Kiwi K-1",
    "35mm F2",
    "1/250 s · f/2.8 · ISO 400",
    "35 mm (as one of 52 mm)",
    "2026-12-28 10:20:30",
    "64 px",
];

/// As Canon does it: a TIFF for the file and another one for the photo.
fn cr3() -> Vec<u8> {
    let small = |name: &[u8], body: Vec<u8>| {
        let len = (body.len() as u32 + 8).to_be_bytes();
        [&len[..], name, &body].concat()
    };
    // There, the tags of the photo are in the first place of their TIFF.
    let moved: Vec<_> = about_photo()
        .into_iter()
        .map(|(tag, value)| (Tag(Context::Tiff, tag.number()), value))
        .collect();
    [
        b"\0\0\0\x18ftypcrx \0\0\0\0crx isom".to_vec(),
        small(b"CMT1", tiff(&about_file())),
        small(b"CMT2", tiff(&moved)),
        jpeg(64, 48),
    ]
    .concat()
}

fn nef() -> Vec<u8> {
    let all = [about_file(), about_photo()].concat();
    [tiff(&all), jpeg(64, 48)].concat()
}

#[test]
fn says_how_it_was_taken() {
    for (name, raw) in [("a.nef", nef()), ("a.cr3", cr3())] {
        let r = show(name, &raw).unwrap();
        let said = format!("{:?}", r.blocks);
        for word in SAID {
            assert!(said.contains(word), "{name}, {word}: {said}");
        }
        assert!(!said.contains("Corporation"));
        assert_eq!((r.frames[0].width, r.frames[0].height), (48, 64));
        assert_eq!(r.frames.len(), 2);
    }
}

#[test]
fn an_older_ferret_only_gets_the_photo() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.nef");
    std::fs::write(&path, nef()).unwrap();
    assert_eq!(render(&path, &Host::default()).unwrap().frames.len(), 1);
}

#[test]
fn the_histogram_has_each_color_in_its_place() {
    let red = DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([200, 0, 0])));
    let drawn = histogram(&red).to_rgb8();
    assert_eq!(drawn.get_pixel(401, 10).0, [225, 24, 24]);
    assert_eq!(drawn.get_pixel(300, 139).0, [24, 24, 24]);
}

#[test]
fn copies_keep_their_date_and_stand_up() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    for (name, raw) in [
        ("a.nef", nef()),
        ("b.cr3", cr3()),
        ("bad.nef", b"none".to_vec()),
    ] {
        paths.push(dir.path().join(name));
        std::fs::write(paths.last().unwrap(), raw).unwrap();
    }
    let r = save(&paths, &host()).unwrap();
    assert_eq!(r.message.as_deref(), Some("2 photos saved as JPEG"));
    assert!(r.text.unwrap().starts_with("bad.nef: "));
    for name in ["a.jpg", "b.jpg"] {
        let copy = std::fs::read(dir.path().join(name)).unwrap();
        let (image, orientation, _) = decode(&copy).unwrap();
        assert_eq!((image.width(), image.height()), (64, 48));
        assert_eq!(orientation, Some(Orientation::Rotate90));
        let exif = exif::Reader::new()
            .read_from_container(&mut Cursor::new(&copy))
            .unwrap();
        let date = exif.get_field(Tag::DateTimeOriginal, In::PRIMARY).unwrap();
        assert_eq!(date.display_value().to_string(), "2026-12-28 10:20:30");
        // The picture itself is the same, byte by byte.
        assert!(copy.ends_with(&jpeg(64, 48)[2..]));
    }
    assert!(save(&paths[2..], &host()).is_err());
}

/// What a sensor of 400 x 240 sees of a grey wall with a red square on its left, under a
/// warm light, held on its side.
fn sensor() -> Vec<u8> {
    let (w, h) = (400, 240);
    let raw = craft_raw::RawImage {
        format: craft_raw::RawFormat::Dng,
        width: w,
        height: h,
        cpp: 1,
        data: craft_raw::RawData::U16(
            (0..w * h)
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let color = (x % 2) + (y % 2);
                    // The light is warm: grey gives twice as much red as blue.
                    let grey = [2400, 3000, 1200][color];
                    let red = [2400, 300, 120][color];
                    512 + if x < 100 { red } else { grey }
                })
                .collect(),
        ),
        cfa: craft_raw::Cfa::bayer("RGGB"),
        bits: 14,
        black: craft_raw::BlackLevel {
            values: vec![512.0],
            ..Default::default()
        },
        white: vec![16383.0],
        active_area: craft_raw::Rect::new(0, 0, w, h),
        crop: craft_raw::Rect::new(0, 0, w, h),
        orientation: craft_raw::Orientation::Rotate90,
        color: craft_raw::ColorData {
            as_shot_neutral: Some([0.8, 1.0, 0.4]),
            ..Default::default()
        },
        wb_multipliers: None,
        linearized: true,
        linearization_table: None,
        pixel_aspect: 1.0,
        opcodes: Default::default(),
        camera: Default::default(),
        cinema: Default::default(),
        lens_metadata: Default::default(),
        level_sources: Default::default(),
        notices: Default::default(),
    };
    craft_raw::write_dng(&raw, &Default::default()).unwrap()
}

fn grey_and_red(image: &RgbImage, grey: (u32, u32), red: (u32, u32)) {
    let [r, g, b] = image.get_pixel(grey.0, grey.1).0;
    assert!(r.abs_diff(g) < 6 && g.abs_diff(b) < 6 && (60..230).contains(&g));
    let [r, g, b] = image.get_pixel(red.0, red.1).0;
    assert!(
        r > g.saturating_add(50) && r > b.saturating_add(50),
        "{r} {g} {b}"
    );
}

#[test]
fn without_a_picture_the_photo_is_developed() {
    let r = show("a.dng", &sensor()).unwrap();
    assert_eq!((r.frames[0].width, r.frames[0].height), (240, 400));
    assert!(format!("{:?}", r.blocks).contains("Developed from the sensor"));

    let (image, turned) = develop::develop(&sensor(), true).unwrap();
    assert_eq!(turned, Orientation::Rotate90);
    grey_and_red(&image.to_rgb8(), (300, 120), (50, 120));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.dng");
    std::fs::write(&path, sensor()).unwrap();
    save(&[path], &host()).unwrap();
    let copy = std::fs::read(dir.path().join("a.jpg")).unwrap();
    let (image, turned, _) = decode(&copy).unwrap();
    assert_eq!((image.width(), image.height()), (400, 240));
    assert_eq!(turned, Some(Orientation::Rotate90));
    grey_and_red(&image.to_rgb8(), (300, 120), (50, 120));
}

#[test]
fn a_picture_too_small_is_not_enough() {
    // At the end, as some cameras do.
    let with = |w, h| [sensor(), jpeg(w, h)].concat();
    let long = |raw: &[u8]| preview("a.dng", raw).unwrap().1;
    assert_eq!(long(&with(64, 48)), 400);
    assert_eq!(long(&with(320, 192)), 320);
}
