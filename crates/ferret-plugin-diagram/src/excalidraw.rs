//! Drawings of Excalidraw, with their look of having been made by hand.
use std::collections::HashSet;
use std::fmt::Write;

use serde_json::Value;

use crate::Page;
use crate::canvas::{Canvas, Letters, Point, Rect, escape, smooth, straight};

/// The same drawing always trembles in the same way.
struct Hand(u32);

impl Hand {
    /// From -1 to 1.
    fn shake(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(48271).wrapping_add(11);
        ((self.0 >> 8) & 0xffff) as f32 / 32768.0 - 1.0
    }

    /// A line as a hand draws it: twice, and not quite straight.
    fn line(&mut self, d: &mut String, a: Point, b: Point, rough: f32) {
        let long = (b[0] - a[0]).hypot(b[1] - a[1]);
        let off = (long * 0.01 * rough).clamp(0.0, 2.0 * rough);
        for _ in 0..if rough > 0.0 { 2 } else { 1 } {
            let mut near = |p: Point, by: f32| [p[0] + self.shake() * by, p[1] + self.shake() * by];
            let mid = |t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            let (p, q) = (near(a, off), near(b, off));
            let (c1, c2) = (near(mid(0.35), off * 1.4), near(mid(0.7), off * 1.4));
            let _ = write!(
                d,
                "M{:.2} {:.2}C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                p[0], p[1], c1[0], c1[1], c2[0], c2[1], q[0], q[1]
            );
        }
    }
}

fn number(e: &Value, key: &str) -> f32 {
    let n = e[key].as_f64().unwrap_or(0.0) as f32;
    if n.is_finite() { n } else { 0.0 }
}

struct Look<'a> {
    stroke: &'a str,
    fill: Option<&'a str>,
    width: f32,
    dashes: String,
    rough: f32,
}

fn color<'a>(e: &'a Value, key: &str) -> Option<&'a str> {
    e[key]
        .as_str()
        .filter(|c| !c.is_empty() && *c != "transparent")
}

fn points(e: &Value) -> Vec<Point> {
    let (x, y) = (number(e, "x"), number(e, "y"));
    let list = e["points"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let one = |p: &Value| Some([x + p[0].as_f64()? as f32, y + p[1].as_f64()? as f32]);
    list.iter().filter_map(one).collect()
}

pub fn read(bytes: &[u8]) -> Result<Vec<Page>, String> {
    let scene: Value =
        serde_json::from_slice(bytes).map_err(|_| "It is not a drawing of Excalidraw")?;
    let Some(elements) = scene["elements"].as_array() else {
        return Err("It is not a drawing of Excalidraw".into());
    };
    let paper = scene["appState"]["viewBackgroundColor"].as_str();
    let paper = paper.filter(|p| *p != "transparent").unwrap_or("#ffffff");
    let line = |e: &Value| matches!(e["type"].as_str(), Some("arrow" | "line"));
    let lines: HashSet<&str> = elements
        .iter()
        .filter(|e| line(e))
        .filter_map(|e| e["id"].as_str())
        .collect();
    let mut c = Canvas::new();
    for (i, e) in elements.iter().enumerate() {
        if e["isDeleted"].as_bool() != Some(true) {
            // The line does not go through its own text.
            if e["containerId"]
                .as_str()
                .is_some_and(|id| lines.contains(id))
            {
                c.put(format_args!(
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"{}\"/>",
                    number(e, "x") - 4.0,
                    number(e, "y"),
                    number(e, "width").max(0.0) + 8.0,
                    number(e, "height").max(0.0),
                    escape(paper)
                ));
            }
            element(&mut c, e, i, &scene["files"]);
        }
    }
    Ok(vec![Page {
        title: String::new(),
        svg: c.finish(paper, 16.0),
    }])
}

fn element(c: &mut Canvas, e: &Value, index: usize, files: &Value) {
    let r = Rect {
        x: number(e, "x"),
        y: number(e, "y"),
        w: number(e, "width"),
        h: number(e, "height"),
    };
    let width = number(e, "strokeWidth").clamp(0.5, 50.0);
    let look = Look {
        stroke: color(e, "strokeColor").unwrap_or("none"),
        fill: color(e, "backgroundColor"),
        width,
        dashes: match e["strokeStyle"].as_str() {
            Some("dashed") => format!(" stroke-dasharray=\"{:.1} {:.1}\"", 8.0, 8.0 + width),
            Some("dotted") => format!(" stroke-dasharray=\"{:.1} {:.1}\"", 1.5, 6.0 + width),
            _ => String::new(),
        },
        rough: number(e, "roughness").clamp(0.0, 3.0),
    };
    let mut hand = Hand(e["seed"].as_u64().unwrap_or(index as u64 + 7) as u32);
    let degrees = number(e, "angle").to_degrees();
    let opacity = e["opacity"].as_f64().unwrap_or(100.0).clamp(0.0, 100.0) / 100.0;
    let kind = e["type"].as_str().unwrap_or("");
    let line = points(e);
    let mut around = r.clone();
    if let Some(first) = line.first() {
        // What a line takes is where its points are.
        let fold =
            |f: fn(f32, f32) -> f32, axis: usize| line.iter().map(|p| p[axis]).fold(first[axis], f);
        let (x, y) = (fold(f32::min, 0), fold(f32::min, 1));
        around = Rect {
            x,
            y,
            w: fold(f32::max, 0) - x,
            h: fold(f32::max, 1) - y,
        };
    }
    let [cx, cy] = around.center();
    c.put(format_args!(
        "<g opacity=\"{opacity:.2}\" transform=\"rotate({degrees:.2} {cx:.2} {cy:.2})\">"
    ));
    match kind {
        "rectangle" | "embeddable" | "iframe" | "diamond" | "ellipse" => {
            shape(c, kind, &r, &look, e, index, &mut hand);
        }
        "line" | "arrow" => path(c, e, &line, &look, index, &mut hand),
        "freedraw" => {
            let d = if line.len() < 2 {
                straight(&[around.center(), around.center()])
            } else {
                smooth(&line)
            };
            c.put(format_args!(
                "<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
                escape(look.stroke),
                width * 2.4
            ));
        }
        "text" => {
            let size = number(e, "fontSize").clamp(1.0, 2000.0);
            let family = match e["fontFamily"].as_u64() {
                Some(2 | 9) => "Helvetica, Arial, Liberation Sans, sans-serif",
                Some(3) => "Cascadia Code, Consolas, DejaVu Sans Mono, monospace",
                Some(6) => "Nunito, sans-serif",
                Some(7) => "Lilita One, Impact, sans-serif",
                Some(8) => "Comic Shanns, Consolas, monospace",
                _ => "Excalifont, Virgil, Comic Neue, Segoe Print, Comic Sans MS, sans-serif",
            };
            let align = match e["textAlign"].as_str() {
                Some("center") => 0,
                Some("right") => 1,
                _ => -1,
            };
            let step = size
                * e["lineHeight"]
                    .as_f64()
                    .map_or(1.25, |h| h.clamp(0.5, 5.0) as f32);
            let lines: Vec<String> = e["text"]
                .as_str()
                .unwrap_or("")
                .lines()
                .map(str::to_owned)
                .collect();
            let letters = Letters {
                size,
                family: family.into(),
                color: look.stroke.into(),
                bold: false,
                italic: false,
                underline: false,
                align,
            };
            let x = r.x + r.w * f32::from(align + 1) / 2.0;
            c.text(&lines, x, r.y, step, &letters, Some(r.w));
        }
        "image" => {
            let file = e["fileId"]
                .as_str()
                .and_then(|id| files[id]["dataURL"].as_str());
            match file.filter(|f| f.starts_with("data:image/")) {
                Some(data) => {
                    let side = |i: usize| if e["scale"][i].as_f64() == Some(-1.0) { -1.0 } else { 1.0 };
                    let (sx, sy) = (side(0), side(1));
                    c.put(format_args!(
                        "<image transform=\"translate({cx:.2} {cy:.2}) scale({sx} {sy})\" x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" preserveAspectRatio=\"none\" xlink:href=\"{}\"/>",
                        -r.w / 2.0,
                        -r.h / 2.0,
                        r.w,
                        r.h,
                        escape(data)
                    ));
                }
                None => c.put(format_args!(
                    "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" fill=\"#e9ecef\"/>",
                    r.x, r.y, r.w.max(0.0), r.h.max(0.0)
                )),
            }
        }
        "frame" | "magicframe" => {
            c.put(format_args!(
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" rx=\"8\" fill=\"none\" stroke=\"#bbbbbb\" stroke-width=\"2\"/>",
                r.x, r.y, r.w.max(0.0), r.h.max(0.0)
            ));
            let letters = Letters {
                size: 14.0,
                family: "Helvetica, Arial, Liberation Sans, sans-serif".into(),
                color: "#999999".into(),
                bold: false,
                italic: false,
                underline: false,
                align: -1,
            };
            let name = e["name"].as_str().unwrap_or("Frame").to_owned();
            c.text(&[name], r.x, r.y - 22.0, 18.0, &letters, None);
        }
        _ => {}
    }
    c.put(format_args!("</g>"));
    if kind != "selection" {
        c.grow_turned(&around, degrees);
    }
}

/// The inside of a shape: plain, or with the lines of a pencil.
fn fill(c: &mut Canvas, d: &str, look: &Look<'_>, e: &Value, index: usize) {
    let Some(color) = look.fill else {
        return;
    };
    let color = escape(color);
    let style = e["fillStyle"].as_str().unwrap_or("solid");
    if style == "solid" {
        c.put(format_args!(
            "<path d=\"{d}\" fill=\"{color}\" stroke=\"none\"/>"
        ));
        return;
    }
    let gap = look.width * 4.0;
    let thin = (look.width / 2.0).max(0.6);
    let across = if style == "cross-hatch" {
        format!(
            "<path d=\"M0 0V{gap:.2}\" stroke=\"{color}\" stroke-width=\"{:.2}\"/>",
            thin * 2.0
        )
    } else {
        String::new()
    };
    c.put(format_args!(
        "<pattern id=\"h{index}\" width=\"{gap:.2}\" height=\"{gap:.2}\" patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate(-41)\"><path d=\"M0 0H{gap:.2}\" stroke=\"{color}\" stroke-width=\"{:.2}\"/>{across}</pattern><path d=\"{d}\" fill=\"url(#h{index})\" stroke=\"none\"/>",
        thin * 2.0
    ));
}

fn stroke(c: &mut Canvas, d: &str, look: &Look<'_>) {
    c.put(format_args!(
        "<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"{}/>",
        escape(look.stroke),
        look.width,
        look.dashes
    ));
}

fn shape(
    c: &mut Canvas,
    kind: &str,
    r: &Rect,
    look: &Look<'_>,
    e: &Value,
    index: usize,
    hand: &mut Hand,
) {
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    let [cx, cy] = r.center();
    // Dashes drawn twice would fill their own gaps.
    let rough = if look.dashes.is_empty() {
        look.rough
    } else {
        0.0
    };
    if kind == "ellipse" {
        let ring = |hand: &mut Hand, by: f32| {
            let points: Vec<Point> = (0..=24)
                .map(|i| {
                    let (sin, cos) = (i as f32 * 15.0).to_radians().sin_cos();
                    [
                        cx + cos * w / 2.0 + hand.shake() * by,
                        cy + sin * h / 2.0 + hand.shake() * by,
                    ]
                })
                .collect();
            smooth(&points)
        };
        fill(c, &ring(hand, 0.0), look, e, index);
        let by = rough * (w.min(h).abs() * 0.008).min(1.2);
        let mut d = ring(hand, by);
        if rough > 0.0 {
            d.push_str(&ring(hand, by));
        }
        stroke(c, &d, look);
        return;
    }
    let corners: Vec<Point> = if kind == "diamond" {
        vec![[cx, y], [x + w, cy], [cx, y + h], [x, cy]]
    } else {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    };
    let round = !e["roundness"].is_null();
    let radius = if !round {
        0.0
    } else if kind == "diamond" {
        w.min(h).abs() * 0.12
    } else {
        (w.min(h).abs() * 0.25).min(32.0)
    };
    // Each side without its corners, and the corners between them.
    let mut inside = String::new();
    let mut edge = String::new();
    for i in 0..4 {
        let (a, b, after) = (corners[i], corners[(i + 1) % 4], corners[(i + 2) % 4]);
        let near = |from: Point, to: Point| {
            let long = (to[0] - from[0]).hypot(to[1] - from[1]).max(0.001);
            let t = (radius / long).min(0.5);
            [
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t,
            ]
        };
        let (p, q, next) = (near(a, b), near(b, a), near(b, after));
        let _ = write!(
            inside,
            "{}{:.2} {:.2}L{:.2} {:.2}Q{:.2} {:.2} {:.2} {:.2}",
            if i == 0 { 'M' } else { 'L' },
            p[0],
            p[1],
            q[0],
            q[1],
            b[0],
            b[1],
            next[0],
            next[1]
        );
        hand.line(&mut edge, p, q, rough);
        if radius > 0.0 {
            let _ = write!(
                edge,
                "M{:.2} {:.2}Q{:.2} {:.2} {:.2} {:.2}",
                q[0], q[1], b[0], b[1], next[0], next[1]
            );
        }
    }
    inside.push('Z');
    fill(c, &inside, look, e, index);
    if !look.dashes.is_empty() {
        edge = inside;
    }
    stroke(c, &edge, look);
}

fn path(
    c: &mut Canvas,
    e: &Value,
    points: &[Point],
    look: &Look<'_>,
    index: usize,
    hand: &mut Hand,
) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    let curved =
        !e["roundness"].is_null() && points.len() > 2 && e["elbowed"].as_bool() != Some(true);
    let whole = if curved {
        smooth(points)
    } else {
        straight(points)
    };
    let closed = points.len() > 2 && (first[0] - last[0]).hypot(first[1] - last[1]) < 1.0;
    if closed {
        fill(c, &whole, look, e, index);
    }
    let rough = if look.dashes.is_empty() {
        look.rough
    } else {
        0.0
    };
    let d = if curved || rough == 0.0 {
        whole
    } else {
        let mut d = String::new();
        for pair in points.windows(2) {
            hand.line(&mut d, pair[0], pair[1], rough);
        }
        d
    };
    stroke(c, &d, look);
    let ends = [
        (e["startArrowhead"].as_str(), points.get(1), first),
        (
            e["endArrowhead"].as_str(),
            points.len().checked_sub(2).and_then(|i| points.get(i)),
            last,
        ),
    ];
    for (head, from, tip) in ends {
        if let (Some(head), Some(from)) = (head, from) {
            arrowhead(c, head, *from, *tip, look);
        }
    }
}

fn arrowhead(c: &mut Canvas, head: &str, from: Point, tip: Point, look: &Look<'_>) {
    let long = (tip[0] - from[0]).hypot(tip[1] - from[1]);
    if long < 0.01 {
        return;
    }
    let size = match head {
        "arrow" => 30.0_f32,
        "diamond" | "diamond_outline" => 12.0,
        _ => 15.0,
    };
    let size = size.min(long / 2.0);
    let (ux, uy) = ((tip[0] - from[0]) / long, (tip[1] - from[1]) / long);
    let at = |back: f32, side: f32| {
        [
            tip[0] - ux * back - uy * side,
            tip[1] - uy * back + ux * side,
        ]
    };
    let hollow = head.ends_with("_outline");
    let inside = if hollow { "#ffffff" } else { look.stroke };
    let closed = |c: &mut Canvas, points: &[Point]| {
        let d = straight(points);
        c.put(format_args!(
            "<path d=\"{d}Z\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linejoin=\"round\"/>",
            escape(inside),
            escape(look.stroke),
            look.width
        ));
    };
    match head {
        "bar" => stroke_plain(
            c,
            &straight(&[at(0.0, size / 2.0), at(0.0, -size / 2.0)]),
            look,
        ),
        "dot" | "circle" | "circle_outline" => {
            let r = size / 2.5;
            let [x, y] = at(r, 0.0);
            c.put(format_args!(
                "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{r:.2}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{:.2}\"/>",
                escape(inside),
                escape(look.stroke),
                look.width
            ));
        }
        "triangle" | "triangle_outline" => {
            closed(
                c,
                &[at(0.0, 0.0), at(size, size * 0.47), at(size, -size * 0.47)],
            );
        }
        "diamond" | "diamond_outline" => {
            closed(
                c,
                &[
                    at(0.0, 0.0),
                    at(size, size * 0.6),
                    at(size * 2.0, 0.0),
                    at(size, -size * 0.6),
                ],
            );
        }
        _ => {
            let (back, side) = (size * 0.94, size * 0.34);
            stroke_plain(c, &straight(&[at(back, side), tip, at(back, -side)]), look);
        }
    }
}

/// Without dashes, whatever the line has.
fn stroke_plain(c: &mut Canvas, d: &str, look: &Look<'_>) {
    c.put(format_args!(
        "<path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>",
        escape(look.stroke),
        look.width
    ));
}
