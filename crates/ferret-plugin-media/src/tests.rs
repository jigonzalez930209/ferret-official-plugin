use super::*;
use std::process::Command;

/// A video of four seconds with sound, or `None` where there is no FFmpeg.
fn clip(dir: &Path, name: &str, size: &str, codec: &[&str]) -> Option<PathBuf> {
    ffmpeg::present("en").ok()?;
    let file = dir.join(name);
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={size}:rate=25:duration=4"))
        .args(["-f", "lavfi", "-i", "sine=duration=4"])
        .args(codec)
        .arg(&file)
        .status()
        .unwrap();
    assert!(made.success());
    Some(file)
}

fn act(action: &str, path: &Path, input: &str) -> Result<Response, String> {
    run(&Params {
        action: action.into(),
        paths: vec![path.into()],
        input: Some(input.into()),
        ..Default::default()
    })
}

#[test]
fn each_tool_makes_a_new_file_and_leaves_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let Some(file) = clip(
        dir.path(),
        "a b.mkv",
        "1920x1080",
        &["-c:v", "libx264", "-crf", "5", "-c:a", "aac"],
    ) else {
        eprintln!("skipped: there is no FFmpeg");
        return;
    };
    let before = std::fs::read(&file).unwrap();
    let shown = act("tools", &file, "").unwrap();
    assert!(shown.actions.iter().any(|a| a == "gif"));
    assert!(format!("{:?}", shown.blocks).contains("1920×1080"));

    let of = |name: &str| ffmpeg::info(&dir.path().join(name), "en").unwrap();
    act("smaller", &file, "").unwrap();
    assert_eq!(of("a b (small).mp4").video.unwrap().width, 1280);
    act("mp4", &file, "").unwrap();
    assert!(of("a b.mp4").video.unwrap().plays_everywhere());
    act("cut", &file, "0:01-0:03").unwrap();
    let secs = of("a b (cut).mp4").seconds.unwrap();
    assert!((1.8..2.3).contains(&secs), "{secs}");
    act("sound", &file, "").unwrap();
    assert_eq!(of("a b.mp3").audio.as_deref(), Some("mp3"));
    act("mute", &file, "").unwrap();
    assert!(of("a b (no sound).mkv").audio.is_none());
    act("gif", &file, "0-2").unwrap();
    assert!(
        std::fs::read(dir.path().join("a b.gif"))
            .unwrap()
            .starts_with(b"GIF89a")
    );
    act("picture", &file, "0:02").unwrap();
    assert!(
        std::fs::read(dir.path().join("a b (0.02).png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );

    assert!(
        act("cut", &file, "0:10-0:20")
            .unwrap_err()
            .contains("only lasts")
    );
    assert!(act("sound", &dir.path().join("a b.mp3"), "").is_err());
    // A second one does not take the place of the first.
    act("mute", &file, "").unwrap();
    assert!(dir.path().join("a b (no sound) (2).mkv").is_file());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let left = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok);
    assert!(
        left.into_iter()
            .all(|f| !name(&f.path()).contains(".part."))
    );
}

#[test]
fn a_standing_video_keeps_its_shape() {
    let dir = tempfile::tempdir().unwrap();
    let Some(file) = clip(
        dir.path(),
        "p.mp4",
        "1080x1920",
        &["-c:v", "mpeg4", "-q:v", "2", "-an"],
    ) else {
        return;
    };
    act("smaller", &file, "").unwrap();
    let v = ffmpeg::info(&dir.path().join("p (small).mp4"), "en")
        .unwrap()
        .video
        .unwrap();
    assert_eq!((v.width, v.height), (720, 1280));
}

#[test]
fn what_is_not_a_video_says_so() {
    if ffmpeg::present("en").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mp4");
    std::fs::write(&file, "#EXTM3U\n#EXTINF:1,\nhttp://127.0.0.1:9/x.ts\n").unwrap();
    assert!(act("smaller", &file, "").is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn the_volume_is_the_same_in_all() {
    let dir = tempfile::tempdir().unwrap();
    let quiet = ["-af", "volume=0.05", "-c:v", "libx264", "-c:a", "aac"];
    let Some(file) = clip(dir.path(), "q.mp4", "320x240", &quiet) else {
        return;
    };
    let level = |path: &Path| -> f64 {
        let host = Host::default();
        let filter = Job::new(&host).loudness(path, None).unwrap();
        let from = filter.split("measured_I=").nth(1).unwrap();
        from.split(':').next().unwrap().parse().unwrap()
    };
    assert!(level(&file) < -30.0);
    act("loud", &file, "").unwrap();
    let new = level(&dir.path().join("q (even volume).mp4"));
    assert!((-17.5..-14.5).contains(&new), "{new}");
    act("sound", &file, "").unwrap();
    act("loud", &dir.path().join("q.mp3"), "").unwrap();
    assert!(dir.path().join("q (even volume).mp3").is_file());
}

#[test]
fn different_videos_are_joined() {
    let dir = tempfile::tempdir().unwrap();
    let Some(one) = clip(dir.path(), "one.mp4", "640x360", &["-c:v", "libx264"]) else {
        return;
    };
    // Standing up, without sound and with another speed.
    let two = clip(
        dir.path(),
        "two.mkv",
        "240x426",
        &["-c:v", "mpeg4", "-r", "15", "-an"],
    )
    .unwrap();
    let many = |paths: Vec<PathBuf>| {
        run(&Params {
            action: "join".into(),
            paths,
            ..Default::default()
        })
    };
    many(vec![one.clone(), two.clone()]).unwrap();
    let info = ffmpeg::info(&dir.path().join("one (joined).mp4"), "en").unwrap();
    let video = info.video.unwrap();
    assert_eq!((video.width, video.height), (640, 360));
    assert!((7.8..8.3).contains(&info.seconds.unwrap()));
    assert!(info.audio.is_some());

    act("sound", &one, "").unwrap();
    let song = dir.path().join("one.mp3");
    assert!(many(vec![one.clone(), song.clone()]).is_err());
    assert!(many(vec![one]).is_err());
    many(vec![song.clone(), song]).unwrap();
    let info = ffmpeg::info(&dir.path().join("one (joined).mp3"), "en").unwrap();
    assert!((7.8..8.4).contains(&info.seconds.unwrap()));
}

#[test]
fn subtitles_go_with_their_video() {
    let dir = tempfile::tempdir().unwrap();
    // A name with all that means something to FFmpeg.
    let name = "it's, a [b] 50%.mp4";
    let codec = ["-c:v", "libx264", "-c:a", "aac"];
    let Some(file) = clip(dir.path(), name, "640x360", &codec) else {
        return;
    };
    assert!(act("burn", &file, "").is_err());
    let text = b"1\r\n00:00:00,000 --> 00:00:04,000\r\n\xA1Lim\xF3n!\r\n";
    std::fs::write(dir.path().join("it's, a [b] 50% 2.srt"), text).unwrap();
    assert!(subtitles::beside(&file).is_none());
    std::fs::write(dir.path().join("it's, a [b] 50%.es.srt"), text).unwrap();
    let shown = act("tools", &file, "").unwrap();
    assert!(shown.actions.iter().any(|a| a == "burn"));

    act("subtitles", &file, "").unwrap();
    let with = dir.path().join("it's, a [b] 50% (subtitles).mp4");
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(&with)
        .args(["-map", "0:s:0", "-f", "srt", "-"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("¡Limón!"));

    act("burn", &file, "").unwrap();
    let bottom = |path: &Path| {
        let out = Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-vf", "crop=iw:80:0:270"])
            .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
            .output()
            .unwrap();
        out.stdout
    };
    let burnt = dir.path().join("it's, a [b] 50% (with subtitles).mp4");
    let (before, after) = (bottom(&file), bottom(&burnt));
    assert_eq!(before.len(), after.len());
    let changed = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a.abs_diff(**b) > 60);
    assert!(changed.count() > 300);
}
