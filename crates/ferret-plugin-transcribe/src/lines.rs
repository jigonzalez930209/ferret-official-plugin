//! What is said, with its times, as subtitles or as text.

pub struct Line {
    /// Seconds.
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// A silence longer than this begins a paragraph.
const PAUSE: f64 = 2.0;
/// A paragraph longer than this ends with the sentence.
const LONG: usize = 500;

fn parts(seconds: f64) -> (u64, u64, u64, u64) {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// `1:02:03`, or `2:03`.
pub fn clock(seconds: f64) -> String {
    match parts(seconds) {
        (0, m, s, _) => format!("{m}:{s:02}"),
        (h, m, s, _) => format!("{h}:{m:02}:{s:02}"),
    }
}

pub fn srt(lines: &[Line]) -> String {
    let time = |seconds| {
        let (h, m, s, ms) = parts(seconds);
        format!("{h:02}:{m:02}:{s:02},{ms:03}")
    };
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        out += &format!(
            "{}\n{} --> {}\n{}\n\n",
            i + 1,
            time(line.from),
            time(line.to),
            fold(&line.text)
        );
    }
    out
}

/// Two lines of this many letters are read at a glance.
const WIDE: usize = 42;

/// A long sentence as several subtitles of a similar length, cut at a comma if there is
/// one near. The time is shared out by their letters.
pub fn split(line: Line) -> Vec<Line> {
    let mut out = Vec::new();
    let (mut from, mut rest) = (line.from, line.text.as_str());
    loop {
        let count = rest.chars().count();
        let parts = count.div_ceil(WIDE * 2);
        let ideal = count / parts.max(1);
        let spaces = rest.char_indices().enumerate();
        let spaces = spaces.filter(|(_, (_, c))| *c == ' ');
        let cost = |n: usize, at: usize| {
            let pause = rest[..at].ends_with([',', '.', ';', ':', '?', '!', '…']);
            n.abs_diff(ideal) + if pause { 0 } else { 15 }
        };
        let best = spaces.min_by_key(|(n, (at, _))| cost(*n, *at));
        let Some((n, (at, _))) = best.filter(|_| parts > 1) else {
            out.push(Line {
                from,
                to: line.to,
                text: rest.to_owned(),
            });
            return out;
        };
        let to = from + (line.to - from) * n as f64 / count as f64;
        out.push(Line {
            from,
            to,
            text: rest[..at].to_owned(),
        });
        (from, rest) = (to, &rest[at + 1..]);
    }
}

/// Two lines when one would be too wide to read.
fn fold(text: &str) -> String {
    let count = text.chars().count();
    if count <= WIDE {
        return text.to_owned();
    }
    let spaces = text
        .char_indices()
        .enumerate()
        .filter(|(_, (_, c))| *c == ' ');
    let middle = spaces.min_by_key(|(n, _)| n.abs_diff(count / 2));
    match middle {
        Some((_, (at, _))) => format!("{}\n{}", &text[..at], &text[at + 1..]),
        None => text.to_owned(),
    }
}

pub fn text(lines: &[Line]) -> String {
    let mut out = String::new();
    let (mut end, mut length) = (0.0, 0);
    for line in lines {
        if !out.is_empty() {
            let whole = out.ends_with(['.', '?', '!', '…', '。']);
            if line.from - end > PAUSE || (whole && length > LONG) {
                out += "\n\n";
                length = 0;
            } else {
                out.push(' ');
            }
        }
        out += &line.text;
        length += line.text.len();
        end = line.to;
    }
    out.push('\n');
    out
}

/// With who says each thing, and when they begin.
pub fn talk(lines: &[Line], people: &[usize], person: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    while from < lines.len() {
        let who = people[from];
        let same = people[from..].iter().take_while(|p| **p == who).count();
        let own = &lines[from..from + same];
        if !out.is_empty() {
            out.push('\n');
        }
        out += &format!(
            "{person} {} [{}]\n{}",
            who + 1,
            clock(own[0].from),
            text(own)
        );
        from += same;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: f64, to: f64, text: &str) -> Line {
        Line {
            from,
            to,
            text: text.into(),
        }
    }

    #[test]
    fn subtitles_and_paragraphs() {
        let lines = [
            line(0.0, 1.5, "Hola."),
            line(1.5, 3.0, "¿Qué tal?"),
            line(
                3725.042,
                3728.0,
                "Esta frase es bastante más larga que lo que cabe en una línea",
            ),
        ];
        let subtitles = srt(&lines);
        assert!(subtitles.starts_with("1\n00:00:00,000 --> 00:00:01,500\nHola.\n\n2\n"));
        assert!(
            subtitles.contains(
                "3\n01:02:05,042 --> 01:02:08,000\nEsta frase es bastante más larga\nque lo"
            ),
            "{subtitles}"
        );
        assert_eq!(text(&lines[..2]), "Hola. ¿Qué tal?\n",);
        assert!(text(&lines).contains("¿Qué tal?\n\nEsta frase"));
        assert_eq!(
            (clock(65.0), clock(3725.0)),
            ("1:05".into(), "1:02:05".into())
        );
        assert_eq!(
            talk(&lines, &[0, 0, 1], "Persona"),
            "Persona 1 [0:00]\nHola. ¿Qué tal?\n\nPersona 2 [1:02:05]\nEsta frase es bastante más larga que lo que cabe en una línea\n"
        );
        let long = "Niña Laurita, con reservada tristeza, sale a buscarlos y acude, brincante, la muchachada, sin atender a la madre, que asombra el gesto con un dedo en los labios.";
        let parts = split(line(10.0, 26.0, long));
        let words: Vec<_> = parts.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(words.join(" "), long);
        assert_eq!(
            words[0],
            "Niña Laurita, con reservada tristeza, sale a buscarlos y acude, brincante,"
        );
        assert!(
            words.iter().all(|w| (30..=84).contains(&w.chars().count())),
            "{words:?}"
        );
        assert!(
            parts
                .windows(2)
                .all(|p| p[0].to == p[1].from && p[0].from < p[0].to)
        );
        assert!((parts[0].from, parts[parts.len() - 1].to) == (10.0, 26.0));
        assert_eq!(split(line(0.0, 1.0, &"ñ".repeat(200))).len(), 1);
        assert_eq!(fold(&"ñ".repeat(60)), "ñ".repeat(60));
    }
}
