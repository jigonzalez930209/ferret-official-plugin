//! How long, how high and how fast.
use crate::read::{Line, Map, Point};

/// Metres between two places, on a round Earth.
pub fn apart(a: &Point, b: &Point) -> f64 {
    let (la, lb) = (a.lat.to_radians(), b.lat.to_radians());
    let half = |v: f64| (v / 2.0).sin().powi(2);
    let h = half(lb - la) + la.cos() * lb.cos() * half((b.lon - a.lon).to_radians());
    2.0 * 6_371_008.8 * h.clamp(0.0, 1.0).sqrt().asin()
}

/// Smaller ups and downs are of the device, and not of the ground.
const STEP: f64 = 4.0;
/// Slower than this it is not moving: metres each second.
const STILL: f64 = 0.4;

#[derive(Debug, Default, PartialEq)]
pub struct About {
    pub metres: f64,
    pub up: f64,
    pub down: f64,
    /// The lowest and the highest.
    pub heights: Option<(f64, f64)>,
    pub times: Option<(f64, f64)>,
    pub moving: f64,
}

/// Of the routes. The borders of areas do not count.
pub fn about(map: &Map) -> About {
    let mut out = About::default();
    for line in map.lines.iter().filter(|l| !l.area) {
        let mut level: Option<f64> = None;
        for (i, p) in line.points.iter().enumerate() {
            if let Some(h) = p.height {
                let (low, high) = out.heights.unwrap_or((h, h));
                out.heights = Some((low.min(h), high.max(h)));
                let was = *level.get_or_insert(h);
                if (h - was).abs() >= STEP {
                    if h > was {
                        out.up += h - was;
                    } else {
                        out.down += was - h;
                    }
                    level = Some(h);
                }
            }
            if let Some(t) = p.time {
                let (first, last) = out.times.unwrap_or((t, t));
                out.times = Some((first.min(t), last.max(t)));
            }
            let Some(before) = i.checked_sub(1).map(|b| &line.points[b]) else {
                continue;
            };
            let metres = apart(before, p);
            out.metres += metres;
            if let (Some(a), Some(b)) = (before.time, p.time) {
                let took = b - a;
                if took > 0.0 && metres / took > STILL {
                    out.moving += took;
                }
            }
        }
    }
    out
}

/// The heights along the way: metres from the beginning, and height. A line for each route.
pub fn profile(lines: &[Line]) -> Vec<Vec<(f64, f64)>> {
    let mut far = 0.0;
    let one = |line: &Line| {
        let mut out = Vec::new();
        for (i, p) in line.points.iter().enumerate() {
            if i > 0 {
                far += apart(&line.points[i - 1], p);
            }
            out.extend(p.height.map(|h| (far, h)));
        }
        out
    };
    let all = lines.iter().filter(|l| !l.area).map(one);
    all.filter(|l: &Vec<_>| l.len() > 1).collect()
}
