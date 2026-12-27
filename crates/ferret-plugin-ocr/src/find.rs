//! Where the lines of text are: the probability map of the model as turned rectangles.

/// A rectangle around a line of text, turned as the line is. `angle` is that of its long
/// side with the horizontal, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub cx: f32,
    pub cy: f32,
    pub width: f32,
    pub height: f32,
    pub angle: f32,
}

impl Line {
    /// The middle of the other is inside this one.
    fn covers(&self, other: &Line) -> bool {
        let (x, y) = (other.cx - self.cx, other.cy - self.cy);
        let (sin, cos) = self.angle.sin_cos();
        (x * cos + y * sin).abs() < self.width / 2.0
            && (y * cos - x * sin).abs() < self.height / 2.0
    }

    /// Both as one, when the other goes on where this one ends.
    fn with(&self, other: &Line) -> Option<Line> {
        let (low, high) = (self.height.min(other.height), self.height.max(other.height));
        if (self.angle - other.angle).abs() > 0.1 || low < high * 0.6 {
            return None;
        }
        // Where the other is along this one, and across it.
        let (x, y) = (other.cx - self.cx, other.cy - self.cy);
        let (sin, cos) = self.angle.sin_cos();
        let (u, v) = (x * cos + y * sin, y * cos - x * sin);
        if v.abs() > low * 0.3 || u.abs() >= (self.width + other.width) / 2.0 {
            return None;
        }
        let start = (-self.width / 2.0).min(u - other.width / 2.0);
        let end = (self.width / 2.0).max(u + other.width / 2.0);
        let top = (-self.height / 2.0).min(v - other.height / 2.0);
        let bottom = (self.height / 2.0).max(v + other.height / 2.0);
        let (u, v) = ((start + end) / 2.0, (top + bottom) / 2.0);
        Some(Line {
            cx: self.cx + u * cos - v * sin,
            cy: self.cy + u * sin + v * cos,
            width: end - start,
            height: bottom - top,
            angle: self.angle,
        })
    }
}

/// Over this the model says text.
const TEXT: f32 = 0.3;
/// A whole line has to be at least this likely.
const LIKELY: f32 = 0.6;
/// The model marks the core of a line; this gives it back its size.
const GROW: f32 = 1.5;
const MAX_LINES: usize = 1000;

/// The lines in a `width` × `height` map of probabilities.
pub fn lines(map: &[f32], width: usize, height: usize) -> Vec<Line> {
    let mut seen = vec![false; map.len()];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..map.len().min(width * height) {
        if seen[start] || map[start] <= TEXT {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut sum, mut count) = (0.0, 0);
        // The ends of each row are enough for the hull.
        let mut rows: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
        while let Some(i) = stack.pop() {
            let (x, y) = (i % width, i / width);
            sum += map[i];
            count += 1;
            let row = rows.entry(y).or_insert((x, x));
            *row = (row.0.min(x), row.1.max(x));
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let n = ny * width + nx;
                    if !seen[n] && map[n] > TEXT {
                        seen[n] = true;
                        stack.push(n);
                    }
                }
            }
        }
        if count < 10 || sum / (count as f32) < LIKELY {
            continue;
        }
        // The corners of the pixels, not their centres.
        let points: Vec<(f32, f32)> = rows
            .iter()
            .flat_map(|(&y, &(a, b))| {
                let (y, a, b) = (y as f32, a as f32, b as f32 + 1.0);
                [(a, y), (b, y), (a, y + 1.0), (b, y + 1.0)]
            })
            .collect();
        if let Some(line) = around(points) {
            out.push(line);
        }
        if out.len() == MAX_LINES {
            break;
        }
    }
    out
}

/// The lines of a picture seen from afar and from nearer. Those that are `clear` high, or
/// more, are best from afar, where large letters are not taken for several things. The rest
/// are best from nearer.
pub fn merge(far: Vec<Line>, near: Vec<Line>, clear: f32) -> Vec<Line> {
    let (mut out, small): (Vec<Line>, Vec<Line>) = far.into_iter().partition(|l| l.height >= clear);
    // One from afar that is not clear may be several lines taken for one.
    out.retain(|l| {
        near.iter()
            .filter(|n| n.height < clear && l.covers(n))
            .count()
            < 2
    });
    let near: Vec<Line> = near
        .into_iter()
        .filter(|n| !out.iter().any(|l| l.covers(n) || n.covers(l)))
        .collect();
    let lost = |l: &Line| !near.iter().chain(&out).any(|n| n.covers(l) || l.covers(n));
    let small: Vec<Line> = small.into_iter().filter(lost).collect();
    out.extend(near);
    out.extend(small);
    out
}

/// The pieces of a line that touch each other, as one: with each on its own, the letter at the
/// edge is read twice. What is only a speck inside a line goes away.
pub fn joined(mut lines: Vec<Line>) -> Vec<Line> {
    lines.sort_by(|a, b| a.cx.total_cmp(&b.cx));
    let mut out: Vec<Line> = Vec::new();
    for mut line in lines {
        while let Some((i, whole)) = out
            .iter()
            .enumerate()
            .find_map(|(i, l)| Some((i, l.with(&line)?)))
        {
            out.swap_remove(i);
            line = whole;
        }
        out.push(line);
    }
    let speck = |l: &Line| {
        out.iter()
            .any(|big| big.covers(l) && l.width.max(l.height) < big.height * 0.6)
    };
    out.iter().filter(|l| !speck(l)).copied().collect()
}

/// The smallest rectangle around some points, grown to the size of the text.
fn around(points: Vec<(f32, f32)>) -> Option<Line> {
    let hull = hull(points);
    let mut best: Option<Line> = None;
    for (i, a) in hull.iter().enumerate() {
        let b = hull[(i + 1) % hull.len()];
        let angle = (b.1 - a.1).atan2(b.0 - a.0);
        let (sin, cos) = angle.sin_cos();
        let (mut u0, mut u1, mut v0, mut v1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in &hull {
            let (u, v) = (p.0 * cos + p.1 * sin, p.1 * cos - p.0 * sin);
            (u0, u1, v0, v1) = (u0.min(u), u1.max(u), v0.min(v), v1.max(v));
        }
        let (width, height) = (u1 - u0, v1 - v0);
        if best.is_none_or(|l| width * height < l.width * l.height) {
            let (u, v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            best = Some(Line {
                cx: u * cos - v * sin,
                cy: u * sin + v * cos,
                width,
                height,
                angle,
            });
        }
    }
    let mut line = best?;
    let edge = line.width * line.height * GROW / (line.width + line.height).max(1.0) / 2.0;
    line.width += 2.0 * edge;
    line.height += 2.0 * edge;
    // Written from left to right, or from top to bottom when it is clearly tall.
    let quarter = std::f32::consts::FRAC_PI_2;
    while line.angle > quarter / 2.0 {
        line.angle -= quarter;
        (line.width, line.height) = (line.height, line.width);
    }
    while line.angle <= -quarter / 2.0 {
        line.angle += quarter;
        (line.width, line.height) = (line.height, line.width);
    }
    if line.height > line.width * 1.5 {
        line.angle += quarter;
        (line.width, line.height) = (line.height, line.width);
    }
    (line.height >= 3.0).then_some(line)
}

fn hull(mut p: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    p.dedup();
    let turns = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0) > 0.0
    };
    let half = |points: &mut dyn Iterator<Item = (f32, f32)>| {
        let mut out: Vec<(f32, f32)> = Vec::new();
        for q in points {
            while out.len() >= 2 && !turns(out[out.len() - 2], out[out.len() - 1], q) {
                out.pop();
            }
            out.push(q);
        }
        out.pop();
        out
    };
    let mut lower = half(&mut p.iter().copied());
    lower.extend(half(&mut p.iter().rev().copied()));
    lower
}

/// A line that was read, to put it in its place on the page.
#[derive(Clone, Debug)]
pub struct Read {
    pub line: Line,
    pub text: String,
    /// Left, top, width and height in the picture, as parts of it.
    pub place: [f32; 4],
}

/// The text of a picture, and each line of it with its place, in the same order.
#[derive(Debug, Default)]
pub struct Told {
    pub text: String,
    pub places: Vec<([f32; 4], String)>,
}

impl Read {
    /// `size` is that of the picture it was read in.
    pub fn new(line: Line, text: String, size: (u32, u32)) -> Self {
        let mut read = Self {
            line,
            text,
            place: [0.0; 4],
        };
        let (left, right, top, bottom) = read.edges();
        let part = |n: f32, all: u32| (n / all.max(1) as f32).clamp(0.0, 1.0);
        let (x, y) = (part(left, size.0), part(top, size.1));
        read.place = [x, y, part(right, size.0) - x, part(bottom, size.1) - y];
        read
    }

    /// Left, right, top and bottom.
    fn edges(&self) -> (f32, f32, f32, f32) {
        let l = &self.line;
        let (sin, cos) = l.angle.sin_cos();
        let w = (l.width * cos.abs() + l.height * sin.abs()) / 2.0;
        let h = (l.width * sin.abs() + l.height * cos.abs()) / 2.0;
        (l.cx - w, l.cx + w, l.cy - h, l.cy + h)
    }
}

/// The text as it is read: columns one after the other, and what is on the same row
/// together.
pub fn in_order(mut lines: Vec<Read>) -> Told {
    if lines.is_empty() {
        return Told::default();
    }
    // A page in a photo is seldom straight: its rows are, once turned back.
    let mut angles: Vec<f32> = lines
        .iter()
        .filter(|r| r.line.width > r.line.height * 3.0)
        .map(|r| r.line.angle)
        .collect();
    angles.sort_by(f32::total_cmp);
    let tilt = angles.get(angles.len() / 2).copied().unwrap_or(0.0);
    let (sin, cos) = (-tilt).sin_cos();
    for r in &mut lines {
        let (x, y) = (r.line.cx, r.line.cy);
        r.line.cx = x * cos - y * sin;
        r.line.cy = x * sin + y * cos;
        r.line.angle -= tilt;
    }
    let mut out = Told::default();
    bands(lines, &mut out);
    out.text = out.text.trim().to_owned();
    out
}

/// What goes from side to side (a title) parts the columns over it from those under it.
fn bands(mut lines: Vec<Read>, out: &mut Told) {
    lines.sort_by(|a, b| a.line.cy.total_cmp(&b.line.cy));
    let left = lines.iter().map(|r| r.edges().0).fold(f32::MAX, f32::min);
    let right = lines.iter().map(|r| r.edges().1).fold(f32::MIN, f32::max);
    // `band` may be columns; `page` is what goes as it comes.
    let (mut page, mut band) = (Vec::new(), Vec::new());
    for r in lines {
        let (a, b, ..) = r.edges();
        if b - a > (right - left) * 0.6 {
            end_band(&mut page, &mut band, out);
            page.push(r);
        } else {
            band.push(r);
        }
    }
    end_band(&mut page, &mut band, out);
    rows(page, out);
}

fn end_band(page: &mut Vec<Read>, band: &mut Vec<Read>, out: &mut Told) {
    if columns(band).is_some() {
        rows(std::mem::take(page), out);
        columns_or_rows(std::mem::take(band), out);
    } else {
        page.append(band);
    }
}

fn columns_or_rows(lines: Vec<Read>, out: &mut Told) {
    match columns(&lines) {
        Some(x) => {
            let (left, right): (Vec<_>, Vec<_>) = lines.into_iter().partition(|r| r.line.cx < x);
            rows(left, out);
            columns_or_rows(right, out);
        }
        None => rows(lines, out),
    }
}

/// Where the first of several columns of prose ends. The columns of a table or a receipt
/// are short: their rows stay together.
fn columns(lines: &[Read]) -> Option<f32> {
    let mut by_left: Vec<(f32, f32)> = lines.iter().map(|r| (r.edges().0, r.edges().1)).collect();
    by_left.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = f32::MIN;
    for (i, &(a, b)) in by_left.iter().enumerate() {
        if i > 0 && a > end {
            let x = (a + end) / 2.0;
            let prose = |left: bool| {
                let side: Vec<&Read> = lines.iter().filter(|r| (r.line.cx < x) == left).collect();
                let long = side.iter().filter(|r| r.line.width > r.line.height * 7.0);
                side.len() >= 3 && long.count() * 2 > side.len()
            };
            if prose(true) && prose(false) {
                return Some(x);
            }
        }
        end = end.max(b);
    }
    None
}

fn rows(mut lines: Vec<Read>, out: &mut Told) {
    lines.sort_by(|a, b| a.line.cy.total_cmp(&b.line.cy));
    let mut rows: Vec<Vec<Read>> = Vec::new();
    for r in lines {
        match rows.last_mut() {
            Some(row)
                if row.last().is_some_and(|l| {
                    r.line.cy - l.line.cy < r.line.height.min(l.line.height) * 0.45
                }) =>
            {
                row.push(r);
            }
            _ => rows.push(vec![r]),
        }
    }
    // A paragraph ends where there is more room than between most rows.
    let middle = |row: &[Read]| row.iter().map(|r| r.line.cy).sum::<f32>() / row.len() as f32;
    let mut steps: Vec<f32> = rows
        .windows(2)
        .map(|w| middle(&w[1]) - middle(&w[0]))
        .collect();
    steps.sort_by(f32::total_cmp);
    let usual = steps
        .get(steps.len().saturating_sub(1) / 2)
        .copied()
        .unwrap_or(0.0);
    let mut last: Option<f32> = None;
    for mut row in rows {
        row.sort_by(|a, b| a.line.cx.total_cmp(&b.line.cx));
        let here = middle(&row);
        let height = row.iter().map(|r| r.line.height).fold(0.0, f32::max);
        let new = last.is_some_and(|l| here - l > (usual * 1.35).max(height * 1.2));
        if new || last.is_none() && !out.text.is_empty() {
            out.text.push('\n');
        }
        last = Some(here);
        let mut end: Option<f32> = None;
        for r in &row {
            if let Some(end) = end {
                // Far apart, as the price in a receipt.
                let far = r.edges().0 - end > r.line.height * 1.5;
                out.text.push_str(if far { "    " } else { " " });
            }
            out.text.push_str(r.text.trim());
            out.places.push((r.place, r.text.trim().to_owned()));
            end = Some(r.edges().1);
        }
        out.text.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(x: f32, y: f32, width: f32, text: &str) -> Read {
        Read {
            line: Line {
                cx: x + width / 2.0,
                cy: y,
                width,
                height: 20.0,
                angle: 0.0,
            },
            text: text.into(),
            place: [0.0; 4],
        }
    }

    #[test]
    fn a_turned_line() {
        // A bar of 80 × 12 turned 20 degrees in a map of 120 × 80.
        let angle = 20f32.to_radians();
        let (sin, cos) = angle.sin_cos();
        let map: Vec<f32> = (0..120 * 80)
            .map(|i| {
                let (x, y) = ((i % 120) as f32 - 60.0, (i / 120) as f32 - 40.0);
                let (u, v) = (x * cos + y * sin, y * cos - x * sin);
                if u.abs() < 40.0 && v.abs() < 6.0 {
                    0.9
                } else {
                    0.0
                }
            })
            .collect();
        let found = lines(&map, 120, 80);
        assert_eq!(found.len(), 1);
        let l = found[0];
        assert!((l.angle - angle).abs() < 0.03, "{l:?}");
        assert!(
            (l.cx - 60.0).abs() < 1.5 && (l.cy - 40.0).abs() < 1.5,
            "{l:?}"
        );
        assert!(
            l.width > 85.0 && l.height > 20.0 && l.height < 32.0,
            "{l:?}"
        );
    }

    #[test]
    fn from_afar_and_from_nearer() {
        let line = |x, y, width, height| Line {
            cx: x,
            cy: y,
            width,
            height,
            angle: 0.0,
        };
        let title = line(200.0, 50.0, 400.0, 60.0);
        let far = vec![
            title,
            // Two lines of small print taken for one.
            line(200.0, 210.0, 300.0, 44.0),
            // Seen only from afar.
            line(200.0, 400.0, 300.0, 12.0),
        ];
        let small = [
            line(200.0, 200.0, 300.0, 14.0),
            line(200.0, 220.0, 300.0, 14.0),
        ];
        // From nearer, the title is in two.
        let near = vec![
            line(100.0, 50.0, 180.0, 58.0),
            line(300.0, 50.0, 180.0, 58.0),
            small[0],
            small[1],
        ];
        let all = merge(far.clone(), near, 40.0);
        assert_eq!(all, [title, small[0], small[1], far[2]]);
    }

    #[test]
    fn pieces_that_touch_are_one_line() {
        let line = |x, y, width, height| Line {
            cx: x,
            cy: y,
            width,
            height,
            angle: 0.0,
        };
        let (word, next) = (
            line(50.0, 20.0, 100.0, 40.0),
            line(190.0, 22.0, 200.0, 40.0),
        );
        // The price is on the same row, far from them; the other row only touches them.
        let price = line(500.0, 20.0, 80.0, 40.0);
        let below = line(145.0, 58.0, 290.0, 40.0);
        let speck = line(100.0, 25.0, 4.0, 13.0);
        let mut all = joined(vec![next, speck, price, below, word]);
        all.sort_by(|a, b| a.cy.total_cmp(&b.cy).then(a.cx.total_cmp(&b.cx)));
        assert_eq!(all, [price, line(145.0, 21.0, 290.0, 42.0), below]);
    }

    #[test]
    fn a_receipt_keeps_its_rows() {
        let text = in_order(vec![
            read(300.0, 52.0, 50.0, "1,20"),
            read(0.0, 50.0, 90.0, "Bread"),
            read(0.0, 75.0, 60.0, "Milk"),
            read(300.0, 75.0, 50.0, "0,95"),
            read(0.0, 140.0, 60.0, "Total"),
        ]);
        assert_eq!(text.text, "Bread    1,20\nMilk    0,95\n\nTotal");
    }

    #[test]
    fn columns_are_read_one_after_the_other() {
        let mut lines = vec![read(0.0, 0.0, 620.0, "Title")];
        for i in 0..4 {
            let y = 40.0 + 25.0 * i as f32;
            lines.push(read(320.0, y, 300.0, &format!("b{i}")));
            lines.push(read(0.0, y, 300.0, &format!("a{i}")));
        }
        lines.push(read(0.0, 180.0, 620.0, "Foot"));
        let told = in_order(lines);
        // Each line with its place goes in the same order as the text.
        let places: Vec<&str> = told.places.iter().map(|p| p.1.as_str()).collect();
        let text = told.text.replace("\n\n", "\n");
        assert_eq!(places.join("\n"), text);
        assert_eq!(text, "Title\na0\na1\na2\na3\nb0\nb1\nb2\nb3\nFoot");
    }
}
