//! A file of any size in parts of some lines, without having it all in the memory.
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

/// Lines of each part.
pub const LINES: usize = 2000;
/// Lines read before a part, to know whether it begins inside a comment or a text.
const BEFORE: usize = 200;
/// Bytes of a part that are shown.
const MAX_BYTES: u64 = 512 * 1024;
/// Parts in the list.
const MAX_PARTS: usize = 1000;

#[derive(Clone, Copy)]
pub struct Start {
    /// Lines before it.
    pub line: usize,
    at: u64,
    /// Where to begin to read, and how many lines before.
    lead: (u64, usize),
}

pub struct Parts {
    pub starts: Vec<Start>,
    pub lines: usize,
}

pub struct Part {
    pub text: String,
    /// Lines of `text` that are not of the part.
    pub before: usize,
    pub first: usize,
    pub count: usize,
    /// There was more in it.
    pub cut: bool,
}

impl Parts {
    pub fn of(file: &mut File) -> io::Result<Self> {
        file.seek(SeekFrom::Start(0))?;
        let mut starts = vec![Start {
            line: 0,
            at: 0,
            lead: (0, 0),
        }];
        let mut buffer = vec![0; 256 * 1024];
        let (mut lines, mut at, mut last) = (0, 0u64, b'\n');
        let mut lead = (0, 0);
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            let read = &buffer[..n];
            for (i, _) in read.iter().enumerate().filter(|(_, b)| **b == b'\n') {
                lines += 1;
                let next = at + i as u64 + 1;
                if lines % LINES == LINES - BEFORE {
                    lead = (next, BEFORE);
                } else if lines % LINES == 0 {
                    starts.push(Start {
                        line: lines,
                        at: next,
                        lead,
                    });
                }
            }
            last = read[n - 1];
            at += n as u64;
            if starts.len() > MAX_PARTS {
                starts.truncate(MAX_PARTS);
                lines = MAX_PARTS * LINES;
                last = b'\n';
                break;
            }
        }
        if last != b'\n' {
            lines += 1;
        }
        // The last line had an end, and nothing after it.
        if starts.len() > 1 && starts.last().is_some_and(|s| s.at == at) {
            starts.pop();
        }
        Ok(Self { starts, lines })
    }

    pub fn read(&self, file: &mut File, part: usize) -> Result<Part, String> {
        let start = self.starts.get(part).ok_or("There is no such part")?;
        let next = self.starts.get(part + 1);
        let count = next.map_or(self.lines, |s| s.line) - start.line;
        // Lines before that are very long would leave no room for the part.
        let (from, before) = if start.at - start.lead.0 > MAX_BYTES / 4 {
            (start.at, 0)
        } else {
            start.lead
        };
        let end = next.map_or(u64::MAX, |s| s.at);
        let most = (end - from).min(MAX_BYTES);
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(from))
            .and_then(|_| file.take(most).read_to_end(&mut bytes))
            .map_err(|e| format!("Cannot read it: {e}"))?;
        let cut = bytes.len() as u64 == MAX_BYTES && from + MAX_BYTES < end;
        let text = String::from_utf8_lossy(&bytes);
        // Past the last part of the list there can be more lines.
        let lines = text.split_inclusive('\n').take(before + count);
        Ok(Part {
            text: lines.collect(),
            before,
            first: start.line,
            count,
            cut,
        })
    }
}
