//! A drawing that is being made, as SVG. It grows to what is put in it.
use std::fmt::Write;

pub type Point = [f32; 2];

#[derive(Clone, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn center(&self) -> Point {
        [self.x + self.w / 2.0, self.y + self.h / 2.0]
    }
}

pub struct Canvas {
    pub body: String,
    low: Point,
    high: Point,
}

/// How the letters of a text are.
#[derive(Clone, Debug)]
pub struct Letters {
    pub size: f32,
    pub family: String,
    pub color: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// -1 to the left, 0 in the middle, 1 to the right.
    pub align: i8,
}

/// Safe inside the page. What XML does not allow is left out.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push(' '),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

/// About how wide a text is, in the usual letters.
pub fn wide(text: &str, size: f32, bold: bool) -> f32 {
    let one = |c: char| match c {
        'i' | 'j' | 'l' | '\'' | '|' | '.' | ',' | ':' | ';' | '!' | 'í' | 'I' => 0.27,
        'f' | 't' | 'r' | ' ' | '(' | ')' | '[' | ']' | '-' | '/' | '\\' => 0.32,
        'm' | 'M' | 'W' | '@' | '%' => 0.86,
        'w' | 'G' | 'O' | 'Q' | 'C' | 'D' | 'H' | 'N' | 'R' | 'U' => 0.74,
        c if c.is_uppercase() => 0.67,
        c if c < '\u{2e80}' => 0.55,
        // Chinese, Japanese, Korean and the like.
        _ => 1.0,
    };
    text.chars().map(one).sum::<f32>() * size * if bold { 1.07 } else { 1.0 }
}

/// The lines of a text that has to fit in a width.
pub fn wrap(text: &str, room: f32, size: f32, bold: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut now = String::new();
        for word in line.split(' ') {
            let with = if now.is_empty() {
                word.to_owned()
            } else {
                format!("{now} {word}")
            };
            if !now.is_empty() && wide(&with, size, bold) > room {
                lines.push(std::mem::replace(&mut now, word.to_owned()));
            } else {
                now = with;
            }
        }
        lines.push(now);
    }
    lines
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            body: String::new(),
            low: [f32::MAX; 2],
            high: [f32::MIN; 2],
        }
    }

    pub fn is_empty(&self) -> bool {
        self.low[0] > self.high[0]
    }

    pub fn grow(&mut self, [x, y]: Point) {
        if x.is_finite() && y.is_finite() {
            self.low = [self.low[0].min(x), self.low[1].min(y)];
            self.high = [self.high[0].max(x), self.high[1].max(y)];
        }
    }

    /// Room for something that is turned about its middle, by an angle in degrees.
    pub fn grow_turned(&mut self, r: &Rect, degrees: f32) {
        let [cx, cy] = r.center();
        let (sin, cos) = degrees.to_radians().sin_cos();
        for (x, y) in [
            (r.x, r.y),
            (r.x + r.w, r.y),
            (r.x, r.y + r.h),
            (r.x + r.w, r.y + r.h),
        ] {
            let (dx, dy) = (x - cx, y - cy);
            self.grow([cx + dx * cos - dy * sin, cy + dx * sin + dy * cos]);
        }
    }

    pub fn put(&mut self, element: std::fmt::Arguments<'_>) {
        let _ = self.body.write_fmt(element);
        self.body.push('\n');
    }

    /// Lines of text. The first one begins at `top`; `width`, when it is known, is what the
    /// longest one takes.
    pub fn text(
        &mut self,
        lines: &[String],
        x: f32,
        top: f32,
        step: f32,
        letters: &Letters,
        width: Option<f32>,
    ) {
        let anchor = match letters.align {
            -1 => "start",
            0 => "middle",
            _ => "end",
        };
        let guess = |l: &String| wide(l, letters.size, letters.bold);
        let longest = lines.iter().map(guess).fold(0.0, f32::max);
        for (i, line) in lines.iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let base = top + step * i as f32 + step / 2.0 + letters.size * 0.35;
            let mut more = String::new();
            for (on, what) in [
                (letters.bold, " font-weight=\"bold\""),
                (letters.italic, " font-style=\"italic\""),
                (letters.underline, " text-decoration=\"underline\""),
            ] {
                if on {
                    more.push_str(what);
                }
            }
            // Other letters than those it was made with must not go out of their box.
            if let Some(width) = width.filter(|w| *w > 1.0 && longest > 0.0) {
                let share = width * guess(line) / longest;
                let _ = write!(
                    more,
                    " textLength=\"{share:.1}\" lengthAdjust=\"spacingAndGlyphs\""
                );
            }
            self.put(format_args!(
                "<text x=\"{x:.2}\" y=\"{base:.2}\" font-size=\"{:.2}\" font-family=\"{}\" fill=\"{}\" text-anchor=\"{anchor}\" xml:space=\"preserve\"{more}>{}</text>",
                letters.size,
                escape(&letters.family),
                escape(&letters.color),
                escape(line)
            ));
        }
        let left = match letters.align {
            -1 => x,
            0 => x - longest / 2.0,
            _ => x - longest,
        };
        self.grow([left, top]);
        self.grow([left + longest, top + step * lines.len() as f32]);
    }

    pub fn finish(self, paper: &str, margin: f32) -> String {
        let (low, high) = if self.is_empty() {
            ([0.0; 2], [320.0, 200.0])
        } else {
            (self.low, self.high)
        };
        let (x, y) = (low[0] - margin, low[1] - margin);
        let w = (high[0] - low[0] + margin * 2.0).max(1.0);
        let h = (high[1] - low[1] + margin * 2.0).max(1.0);
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{w:.1}\" height=\"{h:.1}\" viewBox=\"{x:.1} {y:.1} {w:.1} {h:.1}\">\n<rect x=\"{x:.1}\" y=\"{y:.1}\" width=\"{w:.1}\" height=\"{h:.1}\" fill=\"{}\"/>\n{}</svg>\n",
            escape(paper),
            self.body
        )
    }
}

/// A smooth line through some points.
pub fn smooth(points: &[Point]) -> String {
    let Some(first) = points.first() else {
        return String::new();
    };
    let mut d = format!("M{:.2} {:.2}", first[0], first[1]);
    for i in 1..points.len() {
        let at = |i: usize| points[i.min(points.len() - 1)];
        let (before, a, b, after) = (at(i.saturating_sub(2)), at(i - 1), at(i), at(i + 1));
        let _ = write!(
            d,
            "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
            a[0] + (b[0] - before[0]) / 6.0,
            a[1] + (b[1] - before[1]) / 6.0,
            b[0] - (after[0] - a[0]) / 6.0,
            b[1] - (after[1] - a[1]) / 6.0,
            b[0],
            b[1]
        );
    }
    d
}

pub fn straight(points: &[Point]) -> String {
    let mut d = String::new();
    for (i, [x, y]) in points.iter().enumerate() {
        let _ = write!(d, "{}{x:.2} {y:.2}", if i == 0 { 'M' } else { 'L' });
    }
    d
}

/// A line with its corners rounded.
pub fn soft(points: &[Point], radius: f32) -> String {
    let mut d = String::new();
    let toward = |a: Point, b: Point, most: f32| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx.hypot(dy).max(0.001);
        let t = (most / long).min(0.5);
        [a[0] + dx * t, a[1] + dy * t]
    };
    for (i, p) in points.iter().enumerate() {
        if i == 0 {
            let _ = write!(d, "M{:.2} {:.2}", p[0], p[1]);
        } else if i + 1 == points.len() {
            let _ = write!(d, "L{:.2} {:.2}", p[0], p[1]);
        } else {
            let (a, b) = (
                toward(*p, points[i - 1], radius),
                toward(*p, points[i + 1], radius),
            );
            let _ = write!(
                d,
                "L{:.2} {:.2}Q{:.2} {:.2} {:.2} {:.2}",
                a[0], a[1], p[0], p[1], b[0], b[1]
            );
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_takes_the_lines_it_needs() {
        assert_eq!(
            wrap("one two\nthree", 1000.0, 12.0, false),
            ["one two", "three"]
        );
        assert_eq!(wrap("one two", 20.0, 12.0, false), ["one", "two"]);
        assert_eq!(wrap("a\n\nb", 20.0, 12.0, false), ["a", "", "b"]);
    }

    #[test]
    fn what_is_turned_takes_more_room() {
        let mut c = Canvas::new();
        let long = Rect {
            x: 0.0,
            y: 40.0,
            w: 100.0,
            h: 20.0,
        };
        c.grow_turned(&long, 90.0);
        assert!((c.high[1] - 100.0).abs() < 0.01 && (c.low[0] - 40.0).abs() < 0.01);
    }
}
