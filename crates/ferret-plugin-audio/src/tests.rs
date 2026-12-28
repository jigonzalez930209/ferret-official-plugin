use super::*;
use serde_json::json;

/// Two seconds: a low tone, and then a high one half as loud.
pub fn wav() -> Vec<u8> {
    let rate = 8000_u32;
    let samples: Vec<u8> = (0..rate * 2)
        .flat_map(|i| {
            let (hertz, loud) = if i < rate {
                (200.0, 0.8)
            } else {
                (3000.0, 0.4)
            };
            let turn = i as f32 / rate as f32 * hertz * std::f32::consts::TAU;
            ((turn.sin() * loud * 32767.0) as i16).to_le_bytes()
        })
        .collect();
    let mut out = b"RIFF".to_vec();
    out.extend((36 + samples.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend((samples.len() as u32).to_le_bytes());
    out.extend(samples);
    out
}

fn act(action: &str, paths: Vec<PathBuf>, form: serde_json::Value) -> Result<Response, String> {
    run(&Params {
        action: action.into(),
        paths,
        form: serde_json::from_value(form).unwrap(),
        ..Default::default()
    })
}

#[test]
fn a_sound_has_its_loudness_and_its_tones() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.wav");
    std::fs::write(&path, wav()).unwrap();
    let shape = sound::shape(&path, 2.0).unwrap();
    assert!((shape.seconds - 2.0).abs() < 0.01 && !shape.cut);
    // A wave is wider than a column.
    let near = |from: usize, up: f32| {
        let top = shape.waves[from..from + 20].iter().map(|w| w.1);
        (top.fold(0.0, f32::max) - up).abs() < 0.05
    };
    assert!(near(100, 0.8) && near(shape.waves.len() - 100, 0.4));
    let loudest = |column: usize| {
        let all = &shape.tones[column * sound::TONES..][..sound::TONES];
        (0..sound::TONES)
            .max_by(|a, b| all[*a].total_cmp(&all[*b]))
            .unwrap()
    };
    let hertz = |row: usize| 40.0 * 100_f32.powf(row as f32 / sound::TONES as f32);
    let (low, high) = (hertz(loudest(400)), hertz(loudest(1200)));
    assert!(
        (low - 200.0).abs() < 15.0 && (high - 3000.0).abs() < 90.0,
        "{low} {high}"
    );
    assert!(draw::picture(&shape).unwrap().width() > 1000);
}

#[test]
fn tags_are_changed_and_taken_away() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("a.wav");
    std::fs::write(&path, wav()).unwrap();
    let new = json!({"title": "Kiwi / one", "artist": "Ana", "track": "3", "year": "2026"});
    act("tags", vec![path.clone()], new).unwrap();
    let song = tags::open(&path).unwrap();
    assert_eq!(
        tags::says(&song, ItemKey::TrackTitle).as_deref(),
        Some("Kiwi / one")
    );
    // What was not written stays.
    act(
        "tags",
        vec![path.clone()],
        json!({"title": "Kiwi", "artist": ""}),
    )
    .unwrap();
    let song = tags::open(&path).unwrap();
    assert_eq!(
        tags::says(&song, ItemKey::TrackArtist).as_deref(),
        Some("Ana")
    );
    assert_eq!(song.properties().duration().as_secs(), 2);
    let named = act("names", vec![path.clone()], json!({})).unwrap().changes;
    assert_eq!(named[0].to.file_name().unwrap(), "03 - Ana - Kiwi.wav");
    act("clean", vec![path.clone()], json!({})).unwrap();
    let clean = tags::open(&tmp.path().join("a (without tags).wav")).unwrap();
    assert_eq!(tags::says(&clean, ItemKey::TrackTitle), None);
    assert!(tags::says(&tags::open(&path).unwrap(), ItemKey::TrackTitle).is_some());
    // Nothing of the work is left.
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 2);
}

#[test]
fn what_cannot_be_is_said() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a.wav"), tmp.path().join("b.wav"));
    std::fs::write(&a, wav()).unwrap();
    std::fs::write(&b, wav()).unwrap();
    assert!(act("tags", vec![a.clone()], json!({})).is_err());
    assert!(act("tags", vec![a.clone()], json!({"year": "26"})).is_err());
    assert!(act("tags", vec![a.clone()], json!({"track": "one"})).is_err());
    assert!(act("tags", vec![a.clone(), b], json!({"title": "x"})).is_err());
    assert!(act("cover", vec![a.clone()], json!({})).is_err());
    assert_eq!(std::fs::read(&a).unwrap(), wav());
}

#[test]
fn the_words_have_their_moments() {
    let read = lyrics::read(
        "[ti:Kiwi]\n[offset:+500]\n[00:12.50][01:00.5]Green <00:13.00>and round\n[00:01]\n[00:05:20]First",
    );
    assert_eq!(read.about, [("ti".to_owned(), "Kiwi".to_owned())]);
    let said: Vec<_> = read
        .lines
        .iter()
        .map(|(a, t)| (a.unwrap(), t.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (0.5, ""),
            (4.7, "First"),
            (12.0, "Green and round"),
            (60.0, "Green and round")
        ]
    );
    let plain = lyrics::read("[Chorus]\nLa la");
    assert_eq!(
        plain.lines,
        [(None, "[Chorus]".to_owned()), (None, "La la".to_owned())]
    );
}
