//! Logs: each line with the color of its level, and only the lines of a level.
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

use ferret_plugin_sdk::StyledSpan;

/// Lines of a level that are shown.
const MOST: usize = 2000;
/// Bytes of a line that are looked at.
const LONGEST: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
}

pub fn is_log(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("log"))
}

/// The level of a line: the first word that says one, near its beginning.
pub fn level(line: &str) -> Option<Level> {
    let start = &line[..line.floor_char_boundary(160)];
    start
        .split(|c: char| !c.is_ascii_alphabetic())
        .find_map(|word| {
            // `error` in the middle of a sentence counts, `terror` does not.
            Some(match word.to_ascii_lowercase().as_str() {
                "error" | "err" | "fatal" | "critical" | "crit" | "panic" | "panicked"
                | "severe" | "emerg" | "alert" => Level::Error,
                "warning" | "warn" => Level::Warning,
                "info" | "notice" => Level::Info,
                "debug" | "trace" | "verbose" => Level::Debug,
                _ => return None,
            })
        })
}

pub fn paint(line: &str, level: Option<Level>, dark: bool) -> StyledSpan {
    let color = level.map(|l| match (l, dark) {
        (Level::Error, true) => "#ff7b72",
        (Level::Error, false) => "#b42318",
        (Level::Warning, true) => "#e3b341",
        (Level::Warning, false) => "#8a5a00",
        (Level::Info, true) => "#79c0ff",
        (Level::Info, false) => "#0550ae",
        (Level::Debug, true) => "#8b949e",
        (Level::Debug, false) => "#656d76",
    });
    StyledSpan {
        color: color.map(str::to_owned),
        bold: level == Some(Level::Error),
        ..StyledSpan::plain(line)
    }
}

pub struct Found {
    /// The number of each line, from 1, and the line.
    pub lines: Vec<(usize, String, Level)>,
    pub all: usize,
}

/// The last lines of a level or above, of the whole file. The last ones are what is looked for.
pub fn only(file: &mut File, least: Level) -> std::io::Result<Found> {
    file.seek(SeekFrom::Start(0))?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut found = std::collections::VecDeque::new();
    let (mut number, mut all, mut line) = (0, 0, Vec::new());
    loop {
        line.clear();
        // A line without an end does not fill the memory.
        let mut whole = false;
        while !whole {
            let some = reader.fill_buf()?;
            if some.is_empty() {
                break;
            }
            let end = some.iter().position(|b| *b == b'\n');
            let part = &some[..end.unwrap_or(some.len())];
            let room = LONGEST.saturating_sub(line.len()).min(part.len());
            line.extend_from_slice(&part[..room]);
            let used = part.len() + usize::from(end.is_some());
            whole = end.is_some();
            reader.consume(used);
        }
        if !whole && line.is_empty() {
            break;
        }
        number += 1;
        let text = String::from_utf8_lossy(&line);
        let Some(level) = level(&text).filter(|l| *l >= least) else {
            continue;
        };
        all += 1;
        if found.len() == MOST {
            found.pop_front();
        }
        found.push_back((number, text.trim_end().to_owned(), level));
    }
    Ok(Found {
        lines: found.into(),
        all,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_level_of_a_line() {
        for (line, is) in [
            ("2026-01-02T03:04:05Z ERROR db: gone", Some(Level::Error)),
            ("[warn] low disk", Some(Level::Warning)),
            ("Jan 2 host app[1]: INFO no error at all", Some(Level::Info)),
            ("terror in the night", None),
            ("", None),
        ] {
            assert_eq!(level(line), is, "{line}");
        }
    }

    #[test]
    fn only_the_last_errors() {
        let mut file = tempfile::tempfile().unwrap();
        for i in 0..5000 {
            writeln!(file, "INFO {i}\nERROR {i}\nWARN {i}").unwrap();
        }
        write!(file, "ERROR no end").unwrap();
        let found = only(&mut file, Level::Error).unwrap();
        assert_eq!((found.all, found.lines.len()), (5001, MOST));
        assert_eq!(found.lines[MOST - 1].0, 15_001);
        assert_eq!(found.lines[MOST - 1].1, "ERROR no end");
        assert_eq!(only(&mut file, Level::Warning).unwrap().all, 10_001);
    }
}
