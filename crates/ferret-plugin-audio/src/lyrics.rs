//! The words of a song, with the moment of each line.

#[derive(Debug, Default, PartialEq)]
pub struct Lyrics {
    /// `ar`, `ti`, `al` and others, as they are.
    pub about: Vec<(String, String)>,
    /// Seconds, when the line has them, and its words.
    pub lines: Vec<(Option<f64>, String)>,
}

fn moment(text: &str) -> Option<f64> {
    let (minutes, seconds) = text.split_once(':')?;
    let minutes: u32 = minutes.trim().parse().ok()?;
    // Some write the hundredths after another `:`.
    let seconds: f64 = seconds.trim().replace(':', ".").parse().ok()?;
    (seconds >= 0.0).then(|| f64::from(minutes) * 60.0 + seconds)
}

pub fn read(text: &str) -> Lyrics {
    let mut out = Lyrics::default();
    let mut later = 0.0;
    for line in text.lines() {
        let mut rest = line.trim().trim_start_matches('\u{feff}');
        let mut times = Vec::new();
        while let Some((inside, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            if let Some(at) = moment(inside) {
                times.push(at);
            } else if let Some((key, value)) = inside.split_once(':') {
                let (key, value) = (key.trim().to_lowercase(), value.trim());
                if key == "offset" {
                    // A larger number is sooner.
                    later = value.parse::<f64>().unwrap_or(0.0) / -1000.0;
                } else if !value.is_empty() {
                    out.about.push((key, value.to_owned()));
                }
            } else {
                // `[Chorus]` is part of the words.
                break;
            }
            rest = after.trim_start();
        }
        // The moment of each word is not shown.
        let mut words = String::new();
        let mut left = rest;
        while let Some((before, (inside, after))) = left
            .split_once('<')
            .and_then(|(b, r)| Some((b, r.split_once('>')?)))
        {
            words.push_str(before);
            if moment(inside).is_none() {
                words.push_str(&format!("<{inside}>"));
            }
            left = after;
        }
        words.push_str(left);
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        if times.is_empty() {
            if !words.is_empty() {
                out.lines.push((None, words));
            }
            continue;
        }
        // A chorus has all of its moments in one line.
        for at in times {
            out.lines.push((Some(at), words.clone()));
        }
    }
    for (at, _) in &mut out.lines {
        *at = at.map(|a| (a + later).max(0.0));
    }
    if out.lines.iter().all(|(at, _)| at.is_some()) {
        out.lines
            .sort_by(|a, b| a.0.unwrap_or(0.0).total_cmp(&b.0.unwrap_or(0.0)));
    }
    out
}
