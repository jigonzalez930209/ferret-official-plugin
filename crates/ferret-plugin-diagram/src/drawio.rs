//! Diagrams of draw.io (diagrams.net): each sheet, with its shapes and its lines.
use std::collections::HashMap;
use std::io::Read;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use roxmltree::{Document, Node};

use crate::Page;
use crate::canvas::{Canvas, Letters, Point, Rect, escape, smooth, soft, straight, wrap};

/// Of a sheet, once unpacked.
const MOST: u64 = 64 * 1024 * 1024;
const DEEPEST: usize = 40;

pub fn read(source: &str) -> Result<Vec<Page>, String> {
    let not = "It is not a diagram of draw.io";
    let xml = Document::parse(source).map_err(|_| not)?;
    let root = xml.root_element();
    if root.has_tag_name("mxGraphModel") {
        return Ok(vec![sheet(root, String::new())]);
    }
    let mut pages = Vec::new();
    for (i, diagram) in root
        .children()
        .filter(|n| n.has_tag_name("diagram"))
        .enumerate()
    {
        let title = diagram.attribute("name").unwrap_or("").to_owned();
        let title = if title.is_empty() {
            format!("{}", i + 1)
        } else {
            title
        };
        if let Some(model) = diagram.children().find(|n| n.has_tag_name("mxGraphModel")) {
            pages.push(sheet(model, title));
            continue;
        }
        let packed = diagram.text().unwrap_or("").trim();
        if packed.is_empty() {
            pages.push(Page {
                title,
                svg: Canvas::new().finish("#ffffff", 0.0),
            });
            continue;
        }
        let open = unpack(packed).ok_or("A sheet of the diagram is damaged")?;
        let xml = Document::parse(&open).map_err(|_| "A sheet of the diagram is damaged")?;
        pages.push(sheet(xml.root_element(), title));
    }
    if pages.is_empty() {
        return Err(not.into());
    }
    Ok(pages)
}

/// Base64, compressed, and with the letters of an address.
fn unpack(packed: &str) -> Option<String> {
    let bytes: Vec<u8> = packed
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let bytes = STANDARD.decode(bytes).ok()?;
    let mut open = String::new();
    let reader = flate2::read::DeflateDecoder::new(bytes.as_slice());
    reader.take(MOST).read_to_string(&mut open).ok()?;
    percent(&open)
}

fn percent(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        out.push((digit(bytes.next())? * 16 + digit(bytes.next())?) as u8);
    }
    String::from_utf8(out).ok()
}

struct Style<'a>(HashMap<&'a str, &'a str>);

impl<'a> Style<'a> {
    fn new(style: &'a str) -> Self {
        let parts = style.split(';').filter(|p| !p.is_empty());
        Self(
            parts
                .map(|p| p.split_once('=').unwrap_or((p, "")))
                .collect(),
        )
    }

    fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    fn get(&self, key: &str) -> &'a str {
        self.0.get(key).copied().unwrap_or("")
    }

    fn on(&self, key: &str) -> bool {
        self.get(key) == "1"
    }

    fn number(&self, key: &str) -> Option<f32> {
        self.get(key).parse::<f32>().ok().filter(|n| n.is_finite())
    }

    /// `None` when there has to be no color.
    fn color(&self, key: &str, usual: &str) -> Option<String> {
        let color = self.get(key);
        // `light-dark(#fff, #000)`: here the paper is white.
        let color = match color.strip_prefix("light-dark(") {
            Some(both) => both.split(',').next().unwrap_or("").trim(),
            None => color,
        };
        match color {
            "none" | "transparent" => None,
            "" | "default" | "inherit" | "swimlane" => {
                (!usual.is_empty()).then(|| usual.to_owned())
            }
            c => Some(c.to_owned()),
        }
    }
}

struct Cell<'a, 'i> {
    node: Node<'a, 'i>,
    parent: &'a str,
    label: String,
    style: Style<'a>,
}

struct Sheet<'a, 'i> {
    cells: HashMap<&'a str, Cell<'a, 'i>>,
    order: Vec<&'a str>,
    children: HashMap<&'a str, Vec<&'a str>>,
    places: HashMap<&'a str, Rect>,
}

fn attribute(node: Node<'_, '_>, key: &str) -> Option<f32> {
    node.attribute(key)?
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
}

fn geometry<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name("mxGeometry"))
}

/// A label with the data of its shape in it: `%name%`.
fn filled(label: &str, node: Node<'_, '_>) -> String {
    let mut out = label.to_owned();
    if node.attribute("placeholders") == Some("1") {
        for a in node.attributes().filter(|a| a.name() != "label") {
            out = out.replace(&format!("%{}%", a.name()), a.value());
        }
    }
    out
}

fn sheet(model: Node<'_, '_>, title: String) -> Page {
    let mut s = Sheet {
        cells: HashMap::new(),
        order: Vec::new(),
        children: HashMap::new(),
        places: HashMap::new(),
    };
    let root = model.children().find(|n| n.has_tag_name("root"));
    for node in root
        .iter()
        .flat_map(|r| r.children())
        .filter(Node::is_element)
    {
        // With data of its own, the cell is inside of them.
        let (id, label, cell) = if node.has_tag_name("mxCell") {
            (node.attribute("id"), node.attribute("value"), Some(node))
        } else {
            let cell = node.children().find(|n| n.has_tag_name("mxCell"));
            (node.attribute("id"), node.attribute("label"), cell)
        };
        let (Some(id), Some(cell)) = (id, cell) else {
            continue;
        };
        let parent = cell.attribute("parent").unwrap_or("");
        s.order.push(id);
        s.children.entry(parent).or_default().push(id);
        s.cells.insert(
            id,
            Cell {
                node: cell,
                parent,
                label: filled(label.unwrap_or(""), node),
                style: Style::new(cell.attribute("style").unwrap_or("")),
            },
        );
    }
    for id in s.order.clone() {
        if let Some(r) = s.place(id, 0) {
            s.places.insert(id, r);
        }
    }
    let mut c = Canvas::new();
    let tops: Vec<&str> = s
        .order
        .iter()
        .copied()
        .filter(|id| {
            s.cells
                .get(id)
                .is_none_or(|c| !s.cells.contains_key(c.parent))
        })
        .collect();
    for id in tops {
        s.draw(&mut c, id, 0);
    }
    let paper = model
        .attribute("background")
        .filter(|b| b.starts_with('#'))
        .unwrap_or("#ffffff");
    Page {
        title,
        svg: c.finish(paper, 12.0),
    }
}

impl<'a> Sheet<'a, '_> {
    /// Where a shape is in the sheet. Those inside another count from it.
    fn place(&self, id: &str, depth: usize) -> Option<Rect> {
        let cell = self.cells.get(id).filter(|_| depth < DEEPEST)?;
        if cell.node.attribute("vertex") != Some("1") {
            return None;
        }
        let g = geometry(cell.node)?;
        let n = |key| attribute(g, key).unwrap_or(0.0);
        let mut r = Rect {
            x: n("x"),
            y: n("y"),
            w: n("width"),
            h: n("height"),
        };
        if let Some(parent) = self.place(cell.parent, depth + 1) {
            if g.attribute("relative") == Some("1") {
                (r.x, r.y) = (r.x * parent.w, r.y * parent.h);
                if let Some(off) = point(g, "offset") {
                    (r.x, r.y) = (r.x + off[0], r.y + off[1]);
                }
            }
            (r.x, r.y) = (r.x + parent.x, r.y + parent.y);
        }
        Some(r)
    }

    fn draw(&self, c: &mut Canvas, id: &str, depth: usize) {
        let Some(cell) = self.cells.get(id).filter(|_| depth < DEEPEST) else {
            return;
        };
        if cell.node.attribute("visible") == Some("0") {
            return;
        }
        let mut line = None;
        if cell.node.attribute("edge") == Some("1") {
            line = self.edge(c, cell);
        } else if let Some(r) = self.places.get(id) {
            vertex(c, cell, r);
        }
        if cell.node.attribute("collapsed") == Some("1") {
            return;
        }
        for child in self.children.get(id).into_iter().flatten() {
            match (&line, self.cells.get(child)) {
                // The texts of a line are along it.
                (Some(line), Some(text)) => {
                    let place = geometry(text.node).map(|g| on_line(line, g));
                    if let Some(at) = place {
                        line_label(c, text, at);
                    }
                }
                _ => self.draw(c, child, depth + 1),
            }
        }
    }

    fn edge(&self, c: &mut Canvas, cell: &Cell<'_, '_>) -> Option<Vec<Point>> {
        let g = geometry(cell.node);
        let style = &cell.style;
        let base = self
            .places
            .get(cell.parent)
            .map_or([0.0, 0.0], |r| [r.x, r.y]);
        let shift = |p: Point| [p[0] + base[0], p[1] + base[1]];
        let array = g.iter().flat_map(|g| g.children());
        let array =
            array.filter(|n| n.has_tag_name("Array") && n.attribute("as") == Some("points"));
        let way: Vec<Point> = array
            .flat_map(|a| a.children())
            .filter(|n| n.has_tag_name("mxPoint"))
            .map(|n| {
                shift([
                    attribute(n, "x").unwrap_or(0.0),
                    attribute(n, "y").unwrap_or(0.0),
                ])
            })
            .collect();
        let end = |cell_key: &str, point_key: &str, x: &str, y: &str| -> Option<End> {
            let shape = cell
                .node
                .attribute(cell_key)
                .and_then(|id| Some((self.places.get(id)?, self.cells.get(id)?)));
            if let Some((r, other)) = shape {
                let fixed = style.number(x).zip(style.number(y));
                return Some(End {
                    rect: r.clone(),
                    fixed: fixed.map(|(x, y)| [x, y]),
                    kind: Kind::of(&other.style),
                });
            }
            let p = shift(point(g?, point_key)?);
            Some(End {
                rect: Rect {
                    x: p[0],
                    y: p[1],
                    w: 0.0,
                    h: 0.0,
                },
                fixed: Some([0.5, 0.5]),
                kind: Kind::Box,
            })
        };
        let from = end("source", "sourcePoint", "exitX", "exitY")?;
        let to = end("target", "targetPoint", "entryX", "entryY")?;
        let kind = style.get("edgeStyle");
        let square = matches!(
            kind,
            "orthogonalEdgeStyle"
                | "elbowEdgeStyle"
                | "segmentEdgeStyle"
                | "entityRelationEdgeStyle"
        );
        let line = if kind == "elbowEdgeStyle" {
            elbow(&from, &to, way.first(), style.get("elbow") == "vertical")
        } else if square {
            orthogonal(&from, &to, &way)
        } else {
            direct(&from, &to, &way)
        };
        let width = style.number("strokeWidth").unwrap_or(1.0).clamp(0.1, 100.0);
        let color = style.color("strokeColor", "#000000");
        for p in &line {
            c.grow(*p);
        }
        if let Some(color) = color {
            let mut shown = line.clone();
            let ends = [
                ("startArrow", "startFill", "startSize", "none", true),
                ("endArrow", "endFill", "endSize", "classic", false),
            ];
            let mut heads = String::new();
            for (head, fill, size, usual, start) in ends {
                let head = if style.has(head) {
                    style.get(head)
                } else {
                    usual
                };
                let size = style.number(size).unwrap_or(6.0).clamp(1.0, 100.0);
                heads.push_str(&arrow(
                    &mut shown,
                    start,
                    head,
                    style.get(fill) != "0",
                    size,
                    width,
                    &color,
                ));
            }
            let d = if style.on("curved") {
                smooth(&shown)
            } else if style.on("rounded") {
                soft(&shown, 10.0)
            } else {
                straight(&shown)
            };
            c.put(format_args!(
                "<g opacity=\"{:.2}\"><path d=\"{d}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width:.2}\" stroke-linejoin=\"round\"{}/>{heads}</g>",
                opacity(style),
                escape(&color),
                dashes(style, width)
            ));
        }
        if !cell.label.is_empty() {
            let at = g.map_or_else(|| along(&line, 0.5), |g| on_line(&line, g));
            line_label(c, cell, at);
        }
        Some(line)
    }
}

fn point(g: Node<'_, '_>, name: &str) -> Option<Point> {
    let p = g
        .children()
        .find(|n| n.has_tag_name("mxPoint") && n.attribute("as") == Some(name))?;
    Some([
        attribute(p, "x").unwrap_or(0.0),
        attribute(p, "y").unwrap_or(0.0),
    ])
}

fn opacity(style: &Style<'_>) -> f32 {
    style.number("opacity").unwrap_or(100.0).clamp(0.0, 100.0) / 100.0
}

fn dashes(style: &Style<'_>, width: f32) -> String {
    if !style.on("dashed") {
        return String::new();
    }
    let pattern: Vec<f32> = style
        .get("dashPattern")
        .split(' ')
        .filter_map(|n| n.parse().ok())
        .collect();
    let pattern = if pattern.is_empty() {
        vec![3.0, 3.0]
    } else {
        pattern
    };
    let all: Vec<String> = pattern
        .iter()
        .map(|n: &f32| format!("{:.1}", (n * width).max(0.1)))
        .collect();
    format!(" stroke-dasharray=\"{}\"", all.join(" "))
}

/// How a line meets a shape.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Box,
    Ellipse,
    Rhombus,
}

impl Kind {
    fn of(style: &Style<'_>) -> Self {
        let shape = style.get("shape");
        let perimeter = style.get("perimeter");
        if style.has("ellipse") || shape.contains("llipse") || perimeter == "ellipsePerimeter" {
            Self::Ellipse
        } else if style.has("rhombus") || shape == "rhombus" || shape.ends_with("decision") {
            Self::Rhombus
        } else {
            Self::Box
        }
    }
}

struct End {
    rect: Rect,
    /// A place of the shape chosen by hand, from 0 to 1.
    fixed: Option<Point>,
    kind: Kind,
}

impl End {
    fn fixed_point(&self) -> Option<Point> {
        let [x, y] = self.fixed?;
        let raw = [self.rect.x + self.rect.w * x, self.rect.y + self.rect.h * y];
        // In a corner of the box of a round one there is nothing: to its edge.
        let on_side = (x - 0.5).abs() < 0.001 || (y - 0.5).abs() < 0.001;
        Some(if self.kind == Kind::Box || on_side {
            raw
        } else {
            self.edge_toward(raw)
        })
    }

    /// Where the line from the middle to a point leaves the shape.
    fn edge_toward(&self, to: Point) -> Point {
        let [cx, cy] = self.rect.center();
        let (dx, dy) = (to[0] - cx, to[1] - cy);
        let (rx, ry) = (self.rect.w / 2.0, self.rect.h / 2.0);
        if rx <= 0.0 || ry <= 0.0 || (dx == 0.0 && dy == 0.0) {
            return [cx, cy];
        }
        let (ux, uy) = (dx.abs() / rx, dy.abs() / ry);
        let far = match self.kind {
            Kind::Box => ux.max(uy),
            Kind::Ellipse => ux.hypot(uy),
            Kind::Rhombus => ux + uy,
        };
        let t = 1.0 / far.max(0.0001);
        [cx + dx * t, cy + dy * t]
    }

    /// Straight up or down at `x`, or across at `y`: where it meets the shape.
    fn side(&self, out: Point, at: f32) -> Point {
        let r = &self.rect;
        let [cx, cy] = r.center();
        let vertical = out[0] == 0.0;
        let (half, middle, other) = if vertical {
            (r.w / 2.0, cx, r.h / 2.0)
        } else {
            (r.h / 2.0, cy, r.w / 2.0)
        };
        let t = if half > 0.0 {
            ((at - middle) / half).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let deep = match self.kind {
            Kind::Box => other,
            Kind::Ellipse => other * (1.0 - t * t).max(0.0).sqrt(),
            Kind::Rhombus => other * (1.0 - t.abs()),
        };
        let at = middle + t * half;
        if vertical {
            [at, cy + out[1] * deep]
        } else {
            [cx + out[0] * deep, at]
        }
    }

    /// The side a fixed place is on.
    fn out(&self) -> Option<Point> {
        let [x, y] = self.fixed?;
        if self.rect.w <= 0.0 && self.rect.h <= 0.0 {
            return None;
        }
        let sides = [
            (x, [-1.0, 0.0]),
            (1.0 - x, [1.0, 0.0]),
            (y, [0.0, -1.0]),
            (1.0 - y, [0.0, 1.0]),
        ];
        sides
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, out)| out)
    }
}

fn direct(from: &End, to: &End, way: &[Point]) -> Vec<Point> {
    let next = way
        .first()
        .copied()
        .or_else(|| to.fixed_point())
        .unwrap_or_else(|| to.rect.center());
    let a = from.fixed_point().unwrap_or_else(|| from.edge_toward(next));
    let before = way
        .last()
        .copied()
        .or_else(|| from.fixed_point())
        .unwrap_or_else(|| from.rect.center());
    let b = to.fixed_point().unwrap_or_else(|| to.edge_toward(before));
    let mut line = vec![a];
    line.extend(way);
    line.push(b);
    line
}

/// The side from which a shape looks at a point, and where in it.
fn facing(end: &End, to: Point) -> (Point, Point) {
    if let (Some(p), Some(out)) = (end.fixed_point(), end.out()) {
        return (p, out);
    }
    let r = &end.rect;
    if r.w <= 0.0 && r.h <= 0.0 {
        let (dx, dy) = (to[0] - r.x, to[1] - r.y);
        let out = if dx.abs() >= dy.abs() {
            [dx.signum(), 0.0]
        } else {
            [0.0, dy.signum()]
        };
        return ([r.x, r.y], out);
    }
    let [cx, cy] = r.center();
    let inside_x = to[0] >= r.x && to[0] <= r.x + r.w;
    let inside_y = to[1] >= r.y && to[1] <= r.y + r.h;
    let across = [(to[0] - cx).signum(), 0.0];
    let down = [0.0, (to[1] - cy).signum()];
    if inside_x && !inside_y {
        (end.side(down, to[0]), down)
    } else if inside_y {
        (end.side(across, to[1]), across)
    } else {
        // By the side with more room.
        let gap_x = (to[0] - cx).abs() - r.w / 2.0;
        let gap_y = (to[1] - cy).abs() - r.h / 2.0;
        if gap_x >= gap_y {
            (end.side(across, cy), across)
        } else {
            (end.side(down, cx), down)
        }
    }
}

const STUB: f32 = 20.0;

/// Two corners: the piece between them is at the height, or at the place across, of a point.
fn elbow(from: &End, to: &End, hint: Option<&Point>, level: bool) -> Vec<Point> {
    let a = from.fixed_point().unwrap_or_else(|| from.rect.center());
    let b = to.fixed_point().unwrap_or_else(|| to.rect.center());
    // Without a point, in the middle of the space between the two.
    let axis = usize::from(level);
    let between = || {
        let ends = |end: &End| match (end.fixed_point(), &end.rect) {
            (Some(p), _) => (p[axis], p[axis]),
            (None, r) if level => (r.y, r.y + r.h),
            (None, r) => (r.x, r.x + r.w),
        };
        let ((a0, a1), (b0, b1)) = (ends(from), ends(to));
        (a0.max(b0) + a1.min(b1)) / 2.0
    };
    let at = hint.map_or_else(between, |h| h[axis]);
    let corner = |p: Point| if level { [p[0], at] } else { [at, p[1]] };
    let (p, q) = (corner(a), corner(b));
    // A corner inside a shape is not one: then they are in front of each other.
    let inside = |end: &End, p: Point| {
        let r = &end.rect;
        end.fixed.is_none() && p[0] >= r.x && p[0] <= r.x + r.w && p[1] >= r.y && p[1] <= r.y + r.h
    };
    if [p, q].into_iter().any(|p| inside(from, p) || inside(to, p)) {
        return orthogonal(from, to, &[]);
    }
    let start = if from.fixed.is_none() {
        facing(from, p).0
    } else {
        a
    };
    let end = if to.fixed.is_none() {
        facing(to, q).0
    } else {
        b
    };
    let mut line = vec![start, p, q, end];
    line.dedup_by(|a, b| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5);
    line
}

/// The line through the points that were moved by hand, as draw.io (mxGraph) makes it: each
/// point gives only the height or only the place across of a piece of the line.
fn through(from: &End, to: &End, way: &[Point]) -> Vec<Point> {
    let in_x = |r: &Rect, p: Point| p[0] >= r.x && p[0] <= r.x + r.w;
    let in_y = |r: &Rect, p: Point| p[1] >= r.y && p[1] <= r.y + r.h;
    let same = |a: f32, b: f32| (a - b).abs() < 0.5;
    let mut way = way;
    let mut across = true;
    for (i, end) in [from, to].into_iter().enumerate() {
        let Some(near) = (if i == 0 { way.first() } else { way.last() }).copied() else {
            break;
        };
        let fixed = end.fixed_point();
        let (beside, over) = (in_y(&end.rect, near), in_x(&end.rect, near));
        let (level, upright) = match fixed {
            Some(p) => (same(p[1], near[1]), same(p[0], near[0])),
            None => (beside, over),
        };
        if level && upright {
            // It says nothing.
            if i == 0 && fixed.is_some() {
                way = &way[1..];
            }
            continue;
        }
        if level || upright {
            across = if i == 1 && way.len().is_multiple_of(2) {
                level
            } else if i == 1 {
                upright
            } else {
                level
            };
            break;
        }
        if fixed.is_some() && (beside || over) {
            across = !beside;
            break;
        }
    }
    let Some(mut hint) = way.first().copied() else {
        return orthogonal(from, to, &[]);
    };
    let mut at = from.fixed_point().unwrap_or_else(|| from.rect.center());
    let mut line = vec![at];
    let apart = |end: &End, hint: Point, axis: usize| match end.fixed_point() {
        Some(p) => !same(p[axis], hint[axis]),
        None if axis == 1 => !in_y(&end.rect, hint),
        None => !in_x(&end.rect, hint),
    };
    if across && apart(from, hint, 1) {
        line.push([at[0], hint[1]]);
    } else if !across && apart(from, hint, 0) {
        line.push([hint[0], at[1]]);
    }
    at[usize::from(across)] = hint[usize::from(across)];
    for next in way {
        across = !across;
        hint = *next;
        at[usize::from(across)] = hint[usize::from(across)];
        line.push(at);
    }
    let end = to.fixed_point().unwrap_or_else(|| to.rect.center());
    if across && apart(to, hint, 1) {
        line.push([end[0], hint[1]]);
    } else if !across && apart(to, hint, 0) {
        line.push([hint[0], end[1]]);
    }
    line.push(end);
    // What is inside the shapes is not seen.
    let within =
        |end: &End, p: Point| end.fixed.is_none() && in_x(&end.rect, p) && in_y(&end.rect, p);
    while line.len() > 2 && within(from, line[1]) {
        line.remove(1);
    }
    while line.len() > 2 && within(to, line[line.len() - 2]) {
        line.remove(line.len() - 2);
    }
    let last = line.len() - 1;
    if from.fixed.is_none() {
        line[0] = facing(from, line[1]).0;
    }
    if to.fixed.is_none() {
        line[last] = facing(to, line[last - 1]).0;
    }
    line.dedup_by(|a, b| same(a[0], b[0]) && same(a[1], b[1]));
    line
}

/// Only lines across and down, as draw.io makes them.
fn orthogonal(from: &End, to: &End, way: &[Point]) -> Vec<Point> {
    if !way.is_empty() {
        return through(from, to, way);
    }
    let (mut a, mut out_a) = facing(
        from,
        way.first().copied().unwrap_or_else(|| to.rect.center()),
    );
    let (mut b, mut out_b) = facing(
        to,
        way.last().copied().unwrap_or_else(|| from.rect.center()),
    );
    let mut line = vec![];
    if way.is_empty() {
        // One in front of the other: a single line, where they both are.
        if from.fixed.is_none() && to.fixed.is_none() {
            let (r, s) = (&from.rect, &to.rect);
            let shared = |a0: f32, a1: f32, b0: f32, b1: f32| {
                let (low, high) = (a0.max(b0), a1.min(b1));
                (high - low > 1.0).then_some((low + high) / 2.0)
            };
            let x = shared(r.x, r.x + r.w, s.x, s.x + s.w);
            let y = shared(r.y, r.y + r.h, s.y, s.y + s.h);
            if let (Some(x), None) = (x, y) {
                let down = [0.0, (s.center()[1] - r.center()[1]).signum()];
                return vec![from.side(down, x), to.side([0.0, -down[1]], x)];
            }
            if let (None, Some(y)) = (x, y) {
                let across = [(s.center()[0] - r.center()[0]).signum(), 0.0];
                return vec![from.side(across, y), to.side([-across[0], 0.0], y)];
            }
        }
        if from.fixed.is_none() && to.fixed.is_some() {
            (a, out_a) = facing(from, b);
        } else if to.fixed.is_none() && from.fixed.is_some() {
            (b, out_b) = facing(to, a);
        }
    }
    let p = [a[0] + out_a[0] * STUB, a[1] + out_a[1] * STUB];
    let q = [b[0] + out_b[0] * STUB, b[1] + out_b[1] * STUB];
    line.push(a);
    if way.is_empty() {
        let (across_a, across_b) = (out_a[1] == 0.0, out_b[1] == 0.0);
        // Whether going on from the end leads to the other one.
        let ahead_a = (q[0] - a[0]) * out_a[0] + (q[1] - a[1]) * out_a[1] >= 0.0;
        let ahead_b = (p[0] - b[0]) * out_b[0] + (p[1] - b[1]) * out_b[1] >= 0.0;
        match (across_a, across_b) {
            (true, true) if out_a[0] != out_b[0] && ahead_a => {
                let x = (a[0] + b[0]) / 2.0;
                line.extend([[x, a[1]], [x, b[1]]]);
            }
            (false, false) if out_a[1] != out_b[1] && ahead_a => {
                let y = (a[1] + b[1]) / 2.0;
                line.extend([[a[0], y], [b[0], y]]);
            }
            // Both look to the same side: around the one that goes further.
            (true, true) if out_a[0] == out_b[0] => {
                let x = if out_a[0] > 0.0 {
                    p[0].max(q[0])
                } else {
                    p[0].min(q[0])
                };
                line.extend([[x, a[1]], [x, b[1]]]);
            }
            (false, false) if out_a[1] == out_b[1] => {
                let y = if out_a[1] > 0.0 {
                    p[1].max(q[1])
                } else {
                    p[1].min(q[1])
                };
                line.extend([[a[0], y], [b[0], y]]);
            }
            (true, false) if ahead_a && ahead_b => line.push([b[0], a[1]]),
            (false, true) if ahead_a && ahead_b => line.push([a[0], b[1]]),
            (true, true) => {
                let y = (a[1] + b[1]) / 2.0;
                line.extend([p, [p[0], y], [q[0], y], q]);
            }
            (false, false) => {
                let x = (a[0] + b[0]) / 2.0;
                line.extend([p, [x, p[1]], [x, q[1]], q]);
            }
            (true, false) => line.extend([p, [p[0], q[1]], q]),
            (false, true) => line.extend([p, [q[0], p[1]], q]),
        }
    }
    line.push(b);
    line.dedup_by(|a, b| (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01);
    line
}

/// The point at a part of a line, from 0 to 1.
fn along(line: &[Point], part: f32) -> Point {
    let long = |w: &[Point]| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
    let mut left = line.windows(2).map(long).sum::<f32>() * part.clamp(0.0, 1.0);
    for w in line.windows(2) {
        let l = long(w);
        if left <= l && l > 0.0 {
            let t = left / l;
            return [
                w[0][0] + (w[1][0] - w[0][0]) * t,
                w[0][1] + (w[1][1] - w[0][1]) * t,
            ];
        }
        left -= l;
    }
    line.last().copied().unwrap_or([0.0, 0.0])
}

/// The place of a text of a line: how far along it, and how far from it.
fn on_line(line: &[Point], g: Node<'_, '_>) -> Point {
    let part = (attribute(g, "x").unwrap_or(0.0) + 1.0) / 2.0;
    let mut at = along(line, part);
    let away = attribute(g, "y").unwrap_or(0.0);
    if away != 0.0 {
        let (a, b) = (along(line, part - 0.01), along(line, part + 0.01));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let long = dx.hypot(dy).max(0.001);
        at = [at[0] + dy / long * away, at[1] - dx / long * away];
    }
    let off = point(g, "offset").unwrap_or([0.0, 0.0]);
    [at[0] + off[0], at[1] + off[1]]
}

/// Draws an end of a line and makes the line shorter, not to be seen through it.
fn arrow(
    line: &mut [Point],
    start: bool,
    head: &str,
    full: bool,
    size: f32,
    width: f32,
    color: &str,
) -> String {
    let n = line.len();
    if n < 2 || matches!(head, "none" | "") {
        return String::new();
    }
    let (tip, from) = if start {
        (line[0], line[1])
    } else {
        (line[n - 1], line[n - 2])
    };
    let long = (tip[0] - from[0]).hypot(tip[1] - from[1]);
    if long < 0.01 {
        return String::new();
    }
    let (ux, uy) = ((tip[0] - from[0]) / long, (tip[1] - from[1]) / long);
    let at = |back: f32, side: f32| {
        [
            tip[0] - ux * back - uy * side,
            tip[1] - uy * back + ux * side,
        ]
    };
    let s = size + width;
    let color = escape(color);
    let shape = |points: &[Point], close: bool| {
        let fill = match (close, full) {
            (false, _) => "none",
            (true, true) => color.as_str(),
            (true, false) => "#ffffff",
        };
        format!(
            "<path d=\"{}{}\" fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"{width:.2}\" stroke-linejoin=\"round\"/>",
            straight(points),
            if close { "Z" } else { "" }
        )
    };
    let (drawn, short) = match head {
        "classic" | "classicThin" => {
            let side = if head == "classic" { s / 2.0 } else { s / 3.0 };
            (
                shape(&[tip, at(s, side), at(s * 0.75, 0.0), at(s, -side)], true),
                s * 0.75,
            )
        }
        "open" | "openThin" => {
            let side = if head == "open" { s / 2.0 } else { s / 3.0 };
            (shape(&[at(s, side), tip, at(s, -side)], false), 0.0)
        }
        "oval" => {
            let r = size / 2.0;
            let fill = if full { color.as_str() } else { "#ffffff" };
            let circle = format!(
                "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"{r:.2}\" fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"{width:.2}\"/>",
                tip[0], tip[1]
            );
            (circle, if full { 0.0 } else { r })
        }
        "diamond" | "diamondThin" => {
            let side = if head == "diamond" { s / 2.0 } else { s / 3.4 };
            (
                shape(
                    &[tip, at(s / 2.0, side), at(s, 0.0), at(s / 2.0, -side)],
                    true,
                ),
                s,
            )
        }
        "ERone" => (shape(&[at(s, s / 2.0), at(s, -s / 2.0)], false), 0.0),
        "ERmandOne" => {
            let two = [at(s / 2.0, s / 2.0), at(s / 2.0, -s / 2.0)];
            (
                shape(&[at(s, s / 2.0), at(s, -s / 2.0)], false) + &shape(&two, false),
                0.0,
            )
        }
        "ERmany" | "ERoneToMany" | "ERzeroToMany" => {
            let mut all = shape(&[at(0.0, s / 2.0), at(s, 0.0), at(0.0, -s / 2.0)], false);
            if head == "ERoneToMany" {
                all += &shape(&[at(s, s / 2.0), at(s, -s / 2.0)], false);
            } else if head == "ERzeroToMany" {
                let [x, y] = at(s * 1.5, 0.0);
                all += &format!(
                    "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{:.2}\" fill=\"#ffffff\" stroke=\"{color}\" stroke-width=\"{width:.2}\"/>",
                    s / 2.0
                );
            }
            (all, 0.0)
        }
        "dash" => (shape(&[at(s, s / 2.0), at(0.0, -s / 2.0)], false), 0.0),
        "cross" => (
            shape(&[at(s, s / 2.0), at(0.0, -s / 2.0)], false)
                + &shape(&[at(0.0, s / 2.0), at(s, -s / 2.0)], false),
            0.0,
        ),
        // `block` and the rest.
        _ => (shape(&[tip, at(s, s / 2.0), at(s, -s / 2.0)], true), s),
    };
    let short = short.min(long * 0.9);
    let new = [tip[0] - ux * short, tip[1] - uy * short];
    if start {
        line[0] = new;
    } else {
        line[n - 1] = new;
    }
    drawn
}

#[derive(Clone, Default, PartialEq, Debug)]
struct Label {
    text: String,
    bold: bool,
    italic: bool,
    size: Option<f32>,
    color: Option<String>,
}

/// The lines of a label with marks of HTML. A mark counts when it is there from the beginning.
fn label(html: &str, marked: bool) -> Label {
    if !marked {
        return Label {
            text: html.to_owned(),
            ..Default::default()
        };
    }
    let mut out = Label::default();
    let mut rest = html;
    let newline = |text: &mut String| {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
    };
    while let Some(at) = rest.find('<') {
        plain(&rest[..at], &mut out.text);
        rest = &rest[at..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let name: String = tag
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '/')
            .collect();
        let first = out.text.trim().is_empty();
        match name.to_ascii_lowercase().trim_end_matches('/') {
            "br" => out.text.push('\n'),
            "div" | "p" | "/p" | "/div" | "tr" | "h1" | "h2" | "h3" | "/h1" | "/h2" | "/h3"
            | "ul" | "ol" => newline(&mut out.text),
            "hr" => newline(&mut out.text),
            "li" => {
                newline(&mut out.text);
                out.text.push_str("• ");
            }
            "td" | "th" if !first => out.text.push(' '),
            "b" | "strong" if first => out.bold = true,
            "i" | "em" if first => out.italic = true,
            _ => {}
        }
        if first {
            let after = |key: &str| {
                let from = tag.find(key)? + key.len();
                let value: String = tag[from..]
                    .chars()
                    .take_while(|c| !matches!(c, ';' | '"' | '\''))
                    .collect();
                Some(value.trim().to_owned())
            };
            if let Some(size) =
                after("font-size:").and_then(|v| v.trim_end_matches("px").parse().ok())
            {
                out.size = Some(size);
            }
            // Not `background-color`.
            let color = after(" color:")
                .or_else(|| after("\"color:"))
                .or_else(|| after("color=\""));
            if let Some(color) = color.filter(|c| c.starts_with('#') || c.starts_with("rgb(")) {
                out.color = Some(color);
            }
            if after("font-weight:")
                .is_some_and(|w| w == "bold" || w.parse::<u32>().is_ok_and(|w| w >= 600))
            {
                out.bold = true;
            }
        }
    }
    plain(rest, &mut out.text);
    out.text = out.text.trim_matches('\n').to_owned();
    out
}

/// Text between marks: its entities, and its new lines as spaces.
fn plain(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.extend(rest[..at].chars().map(|c| if c == '\n' { ' ' } else { c }));
        rest = &rest[at..];
        let end = rest.find(';').filter(|e| *e < 12);
        let Some(end) = end else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..end];
        let number = name
            .strip_prefix('#')
            .and_then(|n| match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => n.parse().ok(),
            });
        match name {
            "nbsp" => out.push(' '),
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => match number.and_then(char::from_u32) {
                Some(c) => out.push(c),
                None => out.push_str(&rest[..=end]),
            },
        }
        rest = &rest[end + 1..];
    }
    out.extend(rest.chars().map(|c| if c == '\n' { ' ' } else { c }));
}

fn letters(style: &Style<'_>, label: &Label) -> Letters {
    let marks = style.number("fontStyle").unwrap_or(0.0) as u32;
    let family = style.get("fontFamily");
    Letters {
        size: label
            .size
            .or_else(|| style.number("fontSize"))
            .unwrap_or(12.0)
            .clamp(1.0, 1000.0),
        family: format!(
            "{}Helvetica, Arial, Liberation Sans, sans-serif",
            if family.is_empty() {
                String::new()
            } else {
                format!("{family}, ")
            }
        ),
        color: label
            .color
            .clone()
            .or_else(|| style.color("fontColor", "#000000"))
            .unwrap_or_else(|| "none".into()),
        bold: label.bold || marks & 1 != 0,
        italic: label.italic || marks & 2 != 0,
        underline: marks & 4 != 0,
        align: 0,
    }
}

fn line_label(c: &mut Canvas, cell: &Cell<'_, '_>, at: Point) {
    let style = &cell.style;
    let label = label(&cell.label, style.on("html"));
    if label.text.trim().is_empty() {
        return;
    }
    let mut letters = letters(style, &label);
    if label.size.is_none() && !style.has("fontSize") {
        letters.size = 11.0;
    }
    let lines: Vec<String> = label.text.lines().map(str::to_owned).collect();
    let step = letters.size * 1.2;
    let high = step * lines.len() as f32;
    let wide = lines
        .iter()
        .map(|l| crate::canvas::wide(l, letters.size, letters.bold))
        .fold(0.0, f32::max);
    // The line does not go through it.
    let back = style.color("labelBackgroundColor", "#ffffff");
    if let Some(back) = back {
        c.put(format_args!(
            "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{high:.2}\" fill=\"{}\"/>",
            at[0] - wide / 2.0 - 1.0,
            at[1] - high / 2.0,
            wide + 2.0,
            escape(&back)
        ));
    }
    c.text(&lines, at[0], at[1] - high / 2.0, step, &letters, None);
}

fn vertex(c: &mut Canvas, cell: &Cell<'_, '_>, r: &Rect) {
    let style = &cell.style;
    let turn = style.number("rotation").unwrap_or(0.0);
    let [cx, cy] = r.center();
    c.put(format_args!(
        "<g opacity=\"{:.2}\" transform=\"rotate({turn:.2} {cx:.2} {cy:.2})\">",
        opacity(style)
    ));
    let start = shape(c, style, r);
    vertex_label(c, cell, r, start);
    c.put(format_args!("</g>"));
    if !style.has("group") {
        c.grow_turned(r, turn);
    }
}

/// Draws a shape. The answer is how high its title is, if it has one.
fn shape(c: &mut Canvas, style: &Style<'_>, r: &Rect) -> Option<f32> {
    let (x, y, w, h) = (r.x, r.y, r.w.max(0.0), r.h.max(0.0));
    let shape = style.get("shape");
    let name = shape.rsplit('.').next().unwrap_or("");
    let is = |key: &str| style.has(key) || shape == key;
    let image = style.get("image");
    if is("image") || !image.is_empty() {
        // `data:image/png,` with the base64 after it: a `;` would end the style.
        if let Some((kind, data)) = image.strip_prefix("data:").and_then(|i| i.split_once(',')) {
            let kind = kind.trim_end_matches(";base64");
            c.put(format_args!(
                "<image x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" xlink:href=\"data:{};base64,{}\"/>",
                escape(kind),
                escape(data)
            ));
            return None;
        }
        c.put(format_args!(
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"4\" fill=\"#eef1f5\" stroke=\"#b8c0ca\"/>"
        ));
        return None;
    }
    let text = is("text") || is("edgeLabel") || is("group") || is("line");
    let fill = style.color("fillColor", if text { "" } else { "#ffffff" });
    let stroke = style.color(
        "strokeColor",
        if text && !is("line") { "" } else { "#000000" },
    );
    let width = style.number("strokeWidth").unwrap_or(1.0).clamp(0.0, 100.0);
    let paint = |fill: &Option<String>| {
        format!(
            "fill=\"{}\" stroke=\"{}\" stroke-width=\"{width:.2}\" stroke-linejoin=\"round\"{}",
            escape(fill.as_deref().unwrap_or("none")),
            escape(stroke.as_deref().unwrap_or("none")),
            dashes(style, width)
        )
    };
    let all = paint(&fill);
    let line = paint(&None);
    let polygon = |c: &mut Canvas, points: &[Point]| {
        c.put(format_args!("<path d=\"{}Z\" {all}/>", straight(points)))
    };
    let size = |usual: f32, of: f32| {
        let size = style.number("size").unwrap_or(usual);
        // From 0 to 1 it is a part.
        (if size <= 1.0 { size * of } else { size }).clamp(0.0, of)
    };
    if is("line") {
        c.put(format_args!(
            "<path d=\"M{x:.2} {:.2}h{w:.2}\" {line}/>",
            y + h / 2.0
        ));
    } else if shape == "doubleEllipse" || shape == "endState" {
        let (rx, ry) = (w / 2.0, h / 2.0);
        let gap = 4.0_f32.min(rx / 2.0);
        c.put(format_args!(
            "<ellipse cx=\"{0:.2}\" cy=\"{1:.2}\" rx=\"{rx:.2}\" ry=\"{ry:.2}\" {all}/><ellipse cx=\"{0:.2}\" cy=\"{1:.2}\" rx=\"{2:.2}\" ry=\"{3:.2}\" {line}/>",
            x + rx,
            y + ry,
            rx - gap,
            (ry - gap).max(0.0)
        ));
    } else if Kind::of(style) == Kind::Ellipse
        || matches!(name, "start" | "start_1" | "start_2" | "on-page_reference")
    {
        c.put(format_args!(
            "<ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{:.2}\" ry=\"{:.2}\" {all}/>",
            x + w / 2.0,
            y + h / 2.0,
            w / 2.0,
            h / 2.0
        ));
    } else if Kind::of(style) == Kind::Rhombus {
        polygon(
            c,
            &[
                [x + w / 2.0, y],
                [x + w, y + h / 2.0],
                [x + w / 2.0, y + h],
                [x, y + h / 2.0],
            ],
        );
    } else if is("triangle") {
        polygon(
            c,
            &match style.get("direction") {
                "north" => [[x, y + h], [x + w / 2.0, y], [x + w, y + h]],
                "south" => [[x, y], [x + w / 2.0, y + h], [x + w, y]],
                "west" => [[x + w, y], [x, y + h / 2.0], [x + w, y + h]],
                _ => [[x, y], [x + w, y + h / 2.0], [x, y + h]],
            },
        );
    } else if is("hexagon") || name == "preparation" {
        let s = size(0.25, w).min(w / 2.0);
        polygon(
            c,
            &[
                [x + s, y],
                [x + w - s, y],
                [x + w, y + h / 2.0],
                [x + w - s, y + h],
                [x + s, y + h],
                [x, y + h / 2.0],
            ],
        );
    } else if shape == "parallelogram" || name == "data" {
        let s = size(0.2, w);
        polygon(c, &[[x + s, y], [x + w, y], [x + w - s, y + h], [x, y + h]]);
    } else if shape == "trapezoid" {
        let s = size(0.2, w).min(w / 2.0);
        polygon(c, &[[x + s, y], [x + w - s, y], [x + w, y + h], [x, y + h]]);
    } else if shape == "step" {
        let s = size(0.2, w);
        polygon(
            c,
            &[
                [x, y],
                [x + w - s, y],
                [x + w, y + h / 2.0],
                [x + w - s, y + h],
                [x, y + h],
                [x + s, y + h / 2.0],
            ],
        );
    } else if shape.starts_with("cylinder")
        || matches!(name, "database" | "datastore" | "database_1" | "database_2")
    {
        let e = style
            .number("size")
            .unwrap_or(h * 0.12)
            .clamp(1.0, (h / 3.0).max(1.0));
        c.put(format_args!(
            "<path d=\"M{x:.2} {0:.2}a{1:.2} {e:.2} 0 0 1 {w:.2} 0v{2:.2}a{1:.2} {e:.2} 0 0 1 -{w:.2} 0z\" {all}/><path d=\"M{x:.2} {0:.2}a{1:.2} {e:.2} 0 0 0 {w:.2} 0\" {line}/>",
            y + e,
            w / 2.0,
            (h - e * 2.0).max(0.0)
        ));
    } else if is("cloud") {
        let p = |fx: f32, fy: f32| format!("{:.2} {:.2}", x + w * fx, y + h * fy);
        c.put(format_args!(
            "<path d=\"M{}C{} {} {}C{} {} {}C{} {} {}C{} {} {}C{} {} {}C{} {} {}Z\" {all}/>",
            p(0.25, 0.25),
            p(0.05, 0.25),
            p(0.0, 0.5),
            p(0.16, 0.55),
            p(0.0, 0.66),
            p(0.18, 0.9),
            p(0.31, 0.8),
            p(0.4, 1.0),
            p(0.7, 1.0),
            p(0.8, 0.8),
            p(1.0, 0.8),
            p(1.0, 0.6),
            p(0.875, 0.5),
            p(1.0, 0.3),
            p(0.8, 0.1),
            p(0.625, 0.2),
            p(0.5, 0.05),
            p(0.3, 0.05),
            p(0.25, 0.25),
        ));
    } else if shape == "document" || name == "document" || name == "document2" {
        let s = size(0.3, h).min(h / 2.0);
        c.put(format_args!(
            "<path d=\"M{x:.2} {y:.2}h{w:.2}v{0:.2}q{1:.2} {2:.2} {3:.2} 0t{3:.2} 0z\" {all}/>",
            h - s / 2.0,
            -w / 4.0,
            -s * 1.0,
            -w / 2.0
        ));
    } else if shape == "note" || shape == "note2" || shape == "card" {
        let s = style.number("size").unwrap_or(30.0).clamp(0.0, w.min(h));
        if shape == "card" {
            polygon(
                c,
                &[
                    [x + s, y],
                    [x + w, y],
                    [x + w, y + h],
                    [x, y + h],
                    [x, y + s],
                ],
            );
        } else {
            polygon(
                c,
                &[
                    [x, y],
                    [x + w - s, y],
                    [x + w, y + s],
                    [x + w, y + h],
                    [x, y + h],
                ],
            );
            c.put(format_args!(
                "<path d=\"M{:.2} {y:.2}v{s:.2}h{s:.2}\" {line}/>",
                x + w - s
            ));
        }
    } else if shape == "folder" || shape == "umlFrame" || shape == "module" && w > 0.0 {
        let tab = style
            .number("tabWidth")
            .or_else(|| style.number("width"))
            .unwrap_or(60.0)
            .clamp(0.0, w);
        let high = style
            .number("tabHeight")
            .or_else(|| style.number("height"))
            .unwrap_or(20.0)
            .clamp(0.0, h);
        if shape == "folder" {
            polygon(
                c,
                &[
                    [x, y],
                    [x + tab, y],
                    [x + tab, y + high],
                    [x + w, y + high],
                    [x + w, y + h],
                    [x, y + h],
                ],
            );
        } else {
            polygon(c, &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
            c.put(format_args!(
                "<path d=\"M{x:.2} {:.2}h{:.2}l10 -10v-{:.2}\" {line}/>",
                y + high,
                tab - 10.0,
                high - 10.0
            ));
        }
    } else if shape == "umlActor" || name == "actor" {
        let head = (w / 2.0).min(h / 8.0);
        let mid = x + w / 2.0;
        c.put(format_args!(
            "<ellipse cx=\"{mid:.2}\" cy=\"{:.2}\" rx=\"{:.2}\" ry=\"{head:.2}\" {all}/><path d=\"M{mid:.2} {:.2}V{:.2}M{x:.2} {:.2}h{w:.2}M{x:.2} {5:.2}L{mid:.2} {3:.2}L{6:.2} {5:.2}\" {line}/>",
            y + head,
            w / 4.0,
            y + head * 2.0,
            y + h * 2.0 / 3.0,
            y + h / 3.0,
            y + h,
            x + w
        ));
    } else if shape == "process" || name == "predefined_process" {
        let s = size(0.1, w).min(w / 2.0);
        polygon(c, &[[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
        c.put(format_args!(
            "<path d=\"M{:.2} {y:.2}v{h:.2}M{:.2} {y:.2}v{h:.2}\" {line}/>",
            x + s,
            x + w - s
        ));
    } else if shape == "cube" {
        let s = style.number("size").unwrap_or(20.0).clamp(0.0, w.min(h));
        polygon(
            c,
            &[
                [x, y],
                [x + w - s, y],
                [x + w, y + s],
                [x + w, y + h],
                [x + s, y + h],
                [x, y + h - s],
            ],
        );
        c.put(format_args!(
            "<path d=\"M{x:.2} {y:.2}l{s:.2} {s:.2}H{:.2}M{:.2} {:.2}V{:.2}\" {line}/>",
            x + w,
            x + s,
            y + s,
            y + h
        ));
    } else if is("partialRectangle") {
        if let Some(fill) = &fill {
            c.put(format_args!(
                "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" fill=\"{}\"/>",
                escape(fill)
            ));
        }
        let side = |key: &str| style.get(key) != "0";
        let mut d = String::new();
        for (on, from, to) in [
            (side("top"), [x, y], [x + w, y]),
            (side("right"), [x + w, y], [x + w, y + h]),
            (side("bottom"), [x, y + h], [x + w, y + h]),
            (side("left"), [x, y], [x, y + h]),
        ] {
            if on {
                d.push_str(&straight(&[from, to]));
            }
        }
        if !d.is_empty() {
            c.put(format_args!("<path d=\"{d}\" {line}/>"));
        }
    } else if is("swimlane") || shape == "table" {
        let head = style.number("startSize").unwrap_or(23.0);
        let sideways = style.get("horizontal") == "0";
        let head = head.clamp(0.0, if sideways { w } else { h });
        let body = style.color("swimlaneFillColor", "");
        let radius = if style.on("rounded") { 8.0 } else { 0.0 };
        c.put(format_args!("<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius}\" {}/>", paint(&body)));
        if head > 0.0 {
            let (hw, hh) = if sideways { (head, h) } else { (w, head) };
            c.put(format_args!("<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{hw:.2}\" height=\"{hh:.2}\" rx=\"{radius}\" {all}/>"));
        }
        return Some(head);
    } else if fill.is_some() || stroke.is_some() {
        let radius = if name == "terminator" {
            h / 2.0
        } else if style.on("rounded") {
            let arc = style.number("arcSize").unwrap_or(15.0);
            if style.on("absoluteArcSize") {
                arc / 2.0
            } else {
                w.min(h) * arc / 100.0
            }
        } else {
            0.0
        };
        let radius = radius.clamp(0.0, w.min(h) / 2.0);
        let shadow = if style.on("shadow") {
            format!(
                "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\" fill=\"#808080\" fill-opacity=\"0.35\"/>",
                x + 2.0,
                y + 3.0
            )
        } else {
            String::new()
        };
        c.put(format_args!(
            "{shadow}<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{w:.2}\" height=\"{h:.2}\" rx=\"{radius:.2}\" {all}/>"
        ));
    }
    None
}

fn vertex_label(c: &mut Canvas, cell: &Cell<'_, '_>, r: &Rect, title: Option<f32>) {
    let style = &cell.style;
    let label = label(&cell.label, style.on("html"));
    if label.text.trim().is_empty() || style.on("noLabel") {
        return;
    }
    let mut letters = letters(style, &label);
    let sideways = style.get("horizontal") == "0";
    let gap =
        |side: &str| style.number(side).unwrap_or(0.0) + style.number("spacing").unwrap_or(2.0);
    let mut area = r.clone();
    if let Some(head) = title {
        if sideways {
            area.w = head;
        } else {
            area.h = head;
        }
        if !style.has("fontStyle") && style.has("swimlane") {
            letters.bold = true;
        }
    }
    // Beside the shape, and not in it.
    match style.get("labelPosition") {
        "left" => area.x -= area.w,
        "right" => area.x += area.w,
        _ => {}
    }
    match style.get("verticalLabelPosition") {
        "top" => area.y -= area.h,
        "bottom" => area.y += area.h,
        _ => {}
    }
    if sideways {
        // It is read from below.
        let [cx, cy] = area.center();
        let turned = Rect {
            x: cx - area.h / 2.0,
            y: cy - area.w / 2.0,
            w: area.h,
            h: area.w,
        };
        c.put(format_args!(
            "<g transform=\"rotate(-90 {cx:.2} {cy:.2})\">"
        ));
        area = turned;
    }
    letters.align = match style.get("align") {
        "left" => -1,
        "right" => 1,
        "" if style.has("text") && !style.has("align") => -1,
        _ => 0,
    };
    let room = area.w - gap("spacingLeft") - gap("spacingRight");
    let lines = if style.get("whiteSpace") == "wrap" && room > 1.0 {
        wrap(&label.text, room, letters.size, letters.bold)
    } else {
        label.text.lines().map(str::to_owned).collect()
    };
    let step = letters.size * 1.2;
    let high = step * lines.len() as f32;
    let up = match (
        style.get("verticalAlign"),
        style.get("verticalLabelPosition"),
    ) {
        ("top", _) | ("", "bottom") => area.y + gap("spacingTop"),
        ("bottom", _) | ("", "top") => area.y + area.h - high - gap("spacingBottom"),
        ("", _) if style.has("text") => area.y + gap("spacingTop"),
        _ => area.y + (area.h - high) / 2.0 + (gap("spacingTop") - gap("spacingBottom")) / 2.0,
    };
    let x = match letters.align {
        -1 => area.x + gap("spacingLeft"),
        0 => area.x + area.w / 2.0,
        _ => area.x + area.w - gap("spacingRight"),
    };
    if sideways {
        // What it takes is already counted: it is inside its shape.
        let mut inner = Canvas::new();
        inner.text(&lines, x, up, step, &letters, None);
        c.body.push_str(&inner.body);
        c.put(format_args!("</g>"));
    } else {
        c.text(&lines, x, up, step, &letters, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_of_a_label() {
        let l = label(
            "<b style=\"font-size: 14px\">A&nbsp;&amp; B</b><div>two<br>three</div>",
            true,
        );
        assert_eq!(
            (l.text.as_str(), l.bold, l.size),
            ("A & B\ntwo\nthree", true, Some(14.0))
        );
        assert_eq!(label("a <b>", false).text, "a <b>");
        assert_eq!(
            label("x &#241; &nothing; & y", true).text,
            "x ñ &nothing; & y"
        );
    }

    #[test]
    fn a_line_with_corners_goes_only_across_and_down() {
        let end = |x: f32, y: f32, fixed: Option<Point>| End {
            rect: Rect {
                x,
                y,
                w: 100.0,
                h: 40.0,
            },
            fixed,
            kind: Kind::Box,
        };
        let places = [
            (300.0, 200.0),
            (0.0, 200.0),
            (300.0, 10.0),
            (-300.0, -200.0),
            (60.0, 45.0),
        ];
        let sides = [
            None,
            Some([0.0, 0.5]),
            Some([1.0, 0.5]),
            Some([0.5, 0.0]),
            Some([0.5, 1.0]),
        ];
        for (x, y) in places {
            for a in sides {
                for b in sides {
                    for way in [
                        &[][..],
                        &[[200.0, 300.0]][..],
                        &[[150.0, -50.0], [150.0, 400.0]][..],
                    ] {
                        let (from, to) = (end(0.0, 0.0, a), end(x, y, b));
                        let line = orthogonal(&from, &to, way);
                        assert!(line.len() >= 2);
                        for w in line.windows(2) {
                            let slope = (w[0][0] - w[1][0]).abs().min((w[0][1] - w[1][1]).abs());
                            assert!(slope < 0.6, "{a:?} {b:?} {way:?} {line:?}");
                        }
                    }
                }
            }
        }
    }
}
