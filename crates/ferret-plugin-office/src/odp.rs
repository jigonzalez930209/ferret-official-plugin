//! OpenDocument presentations (`.odp`) as a [`deckcraft_model::Presentation`], so that the
//! engine of DeckCraft draws them: the background and drawings of the master page, pictures,
//! shapes, tables, text with its styles and the notes.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use deckcraft_model::style::{
    ColorRef, Gradient, GradientShape, GradientStop, PictureFill, PictureMode,
};
use deckcraft_model::table::{Cell, Row, Table};
use deckcraft_model::text::{
    Align, Anchor, BodyProps, Bullet, ParaProps, Paragraph, Run, RunProps, TextBody,
};
use deckcraft_model::{
    Background, CustomPath, Fill, Geom, LayoutId, Line, MediaId, MediaItem, Presentation, Rgba,
    Shape, ShapeId, ShapeKind, Size, Slide, SlideId, Xfrm, defaults,
};
use ferret_plugin_sdk::read_limited;
use roxmltree::{Document, Node};

const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;
const MAX_MEDIA_BYTES: u64 = 32 * 1024 * 1024;
/// The cells of a table that are drawn, for those that repeat one a million times.
const MAX_CELLS: usize = 200;
const INK: Rgba = Rgba::rgb(0x1C, 0x20, 0x26);

type Zip<'z> = zip::ZipArchive<Cursor<&'z [u8]>>;

/// What a style says; what it does not say comes from its parent.
#[derive(Clone, Debug, Default)]
struct Style {
    parent: Option<String>,
    /// `none`, `solid`, `gradient`, `bitmap` or `hatch`.
    fill: Option<String>,
    fill_color: Option<Rgba>,
    gradient: Option<String>,
    image: Option<String>,
    /// From 0 to 1.
    opacity: Option<f64>,
    stroke: Option<String>,
    stroke_color: Option<Rgba>,
    stroke_width: Option<f64>,
    text_color: Option<Rgba>,
    font: Option<String>,
    size: Option<f64>,
    bold: Option<bool>,
    italic: Option<bool>,
    align: Option<Align>,
    anchor: Option<Anchor>,
    /// Left, top, right and bottom.
    padding: [Option<f64>; 4],
    /// Whether the background and the drawings of the master page are seen.
    master_background: Option<bool>,
    master_shapes: Option<bool>,
    column_width: Option<f64>,
    row_height: Option<f64>,
}

impl Style {
    /// This one, and `base` for what it does not say.
    fn over(self, base: Style) -> Style {
        let mut padding = self.padding;
        for (mine, other) in padding.iter_mut().zip(base.padding) {
            *mine = mine.or(other);
        }
        Style {
            parent: None,
            fill: self.fill.or(base.fill),
            fill_color: self.fill_color.or(base.fill_color),
            gradient: self.gradient.or(base.gradient),
            image: self.image.or(base.image),
            opacity: self.opacity.or(base.opacity),
            stroke: self.stroke.or(base.stroke),
            stroke_color: self.stroke_color.or(base.stroke_color),
            stroke_width: self.stroke_width.or(base.stroke_width),
            text_color: self.text_color.or(base.text_color),
            font: self.font.or(base.font),
            size: self.size.or(base.size),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            align: self.align.or(base.align),
            anchor: self.anchor.or(base.anchor),
            padding,
            master_background: self.master_background.or(base.master_background),
            master_shapes: self.master_shapes.or(base.master_shapes),
            column_width: self.column_width.or(base.column_width),
            row_height: self.row_height.or(base.row_height),
        }
    }
}

#[derive(Clone, Default)]
struct Styles(HashMap<String, Style>);

impl Styles {
    /// The style with this name and all its parents; an empty one when there is none.
    fn named(&self, name: &str) -> Style {
        let mut out = Style::default();
        let mut next = Some(name.to_owned());
        // A style may be its own ancestor in a damaged file.
        for _ in 0..12 {
            let Some(style) = next.and_then(|n| self.0.get(&n)) else {
                break;
            };
            next = style.parent.clone();
            out = out.over(style.clone());
        }
        out
    }

    fn of(&self, node: Node<'_, '_>, attribute: &str) -> Style {
        attr(node, attribute).map_or_else(Style::default, |n| self.named(&n))
    }

    /// Reads those of a document over the ones there are: both files of a presentation have
    /// a `gr1`, and each means its own.
    fn collect(&mut self, doc: &Document<'_>) {
        for node in doc.descendants() {
            let name = match node.tag_name().name() {
                "style" => attr(node, "name").filter(|n| !n.is_empty()),
                // What a drawing has when nothing says otherwise.
                "default-style" if attr(node, "family").as_deref() == Some("graphic") => {
                    Some(DEFAULT.to_owned())
                }
                _ => None,
            };
            if let Some(name) = name {
                self.0.insert(name, read_style(node));
            }
        }
    }
}

const DEFAULT: &str = "\0default";

fn read_style(node: Node<'_, '_>) -> Style {
    let mut st = Style {
        parent: attr(node, "parent-style-name").filter(|p| !p.is_empty()),
        ..Default::default()
    };
    let is = |v: Option<String>| v.map(|v| v == "true");
    for prop in node.children().filter(Node::is_element) {
        let get = |name: &str| attr(prop, name);
        let color = |name: &str| get(name).and_then(|c| parse_hex_color(&c));
        let length = |name: &str| get(name).and_then(|l| parse_length_pt(&l));
        match prop.tag_name().name() {
            "graphic-properties" | "drawing-page-properties" | "table-cell-properties" => {
                st.fill = get("fill").or(st.fill);
                st.fill_color = color("fill-color")
                    .or_else(|| color("background-color"))
                    .or(st.fill_color);
                st.gradient = get("fill-gradient-name").or(st.gradient);
                st.image = get("fill-image-name").or(st.image);
                st.opacity = get("opacity").and_then(|o| percent(&o)).or(st.opacity);
                st.stroke = get("stroke").or(st.stroke);
                st.stroke_color = color("stroke-color").or(st.stroke_color);
                st.stroke_width = length("stroke-width").or(st.stroke_width);
                st.anchor = match get("textarea-vertical-align").as_deref() {
                    Some("top") => Some(Anchor::Top),
                    Some("middle") => Some(Anchor::Middle),
                    Some("bottom") => Some(Anchor::Bottom),
                    _ => st.anchor,
                };
                let sides = ["left", "top", "right", "bottom"];
                for (slot, side) in st.padding.iter_mut().zip(sides) {
                    let own = length(&format!("padding-{side}"));
                    *slot = own.or_else(|| length("padding")).or(*slot);
                }
                st.master_background = is(get("background-visible")).or(st.master_background);
                st.master_shapes = is(get("background-objects-visible")).or(st.master_shapes);
            }
            "paragraph-properties" => {
                st.align = match get("text-align").as_deref() {
                    Some("center") => Some(Align::Center),
                    Some("end" | "right") => Some(Align::Right),
                    Some("justify") => Some(Align::Justify),
                    Some("start" | "left") => Some(Align::Left),
                    _ => st.align,
                };
            }
            "text-properties" => {
                st.text_color = color("color").or(st.text_color);
                st.size = length("font-size").filter(|s| *s >= 4.0).or(st.size);
                st.font = get("font-family")
                    .or_else(|| get("font-name"))
                    .map(|f| f.trim_matches(['\'', '"']).trim().to_owned())
                    .filter(|f| !f.is_empty())
                    .or(st.font);
                st.bold = get("font-weight")
                    .map(|w| w == "bold" || w.parse::<u16>().is_ok_and(|n| n >= 600))
                    .or(st.bold);
                st.italic = get("font-style")
                    .map(|s| matches!(s.as_str(), "italic" | "oblique"))
                    .or(st.italic);
            }
            "table-column-properties" => st.column_width = length("column-width"),
            "table-row-properties" => {
                st.row_height = length("row-height").or_else(|| length("min-row-height"));
            }
            _ => {}
        }
    }
    st
}

/// What is under a slide, from its master page.
#[derive(Clone, Default)]
struct Master {
    background: Option<Fill>,
    shapes: Vec<Shape>,
}

struct Reader<'z> {
    deck: Presentation,
    zip: Zip<'z>,
    /// The pictures already read, by their path in the file.
    media: HashMap<String, Option<MediaId>>,
    gradients: HashMap<String, Gradient>,
    /// The path of each picture that fills something.
    images: HashMap<String, String>,
    page: Size,
    /// Where the next thing without a position goes.
    next_y: f64,
}

/// Parses an `.odp` archive into a [`Presentation`] ready for `deckcraft_render`.
pub fn open_odp(bytes: &[u8]) -> Result<Presentation, String> {
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("ODP zip error: {e}"))?;
    let content_xml = read_part_str(&mut zip, "content.xml").ok_or("ODP missing content.xml")?;
    let styles_xml = read_part_str(&mut zip, "styles.xml").unwrap_or_default();
    let doc = Document::parse(&content_xml).map_err(|e| format!("ODP XML error: {e}"))?;
    let common = Document::parse(&styles_xml).ok();

    let mut master_styles = Styles::default();
    if let Some(common) = &common {
        master_styles.collect(common);
    }
    let mut styles = master_styles.clone();
    styles.collect(&doc);

    let page = common
        .as_ref()
        .and_then(find_page_size)
        .or_else(|| find_page_size(&doc))
        .unwrap_or(defaults::WIDE);
    let mut deck = defaults::blank_presentation(page, Default::default(), false);
    deck.slides.clear();
    let layout = deck
        .masters
        .first()
        .and_then(|m| {
            let blank = |l: &&deckcraft_model::Layout| l.name.eq_ignore_ascii_case("Blank");
            m.layouts.iter().find(blank).or_else(|| m.layouts.first())
        })
        .map_or(LayoutId(1), |l| l.id);

    let mut r = Reader {
        deck,
        zip,
        media: HashMap::new(),
        gradients: HashMap::new(),
        images: HashMap::new(),
        page,
        next_y: 0.0,
    };
    for node in common.iter().chain([&doc]).flat_map(|d| d.descendants()) {
        let Some(name) = attr(node, "name") else {
            continue;
        };
        match node.tag_name().name() {
            "gradient" => {
                r.gradients.insert(name, read_gradient(node));
            }
            "fill-image" => {
                if let Some(href) = attr(node, "href") {
                    r.images.insert(name, href);
                }
            }
            _ => {}
        }
    }

    let mut masters = HashMap::new();
    for node in common.iter().flat_map(|d| d.descendants()) {
        if node.tag_name().name() == "master-page"
            && let Some(name) = attr(node, "name")
        {
            let style = master_styles.of(node, "style-name");
            // The boxes with a class are where each slide puts its own title, date and so on.
            let shapes = r.shapes_of(node, &master_styles, |n| attr(n, "class").is_none());
            let background = r.fill_of(&style);
            masters.insert(name, Master { background, shapes });
        }
    }

    let pages = doc.descendants().filter(|n| {
        n.is_element()
            && n.tag_name().name() == "page"
            && n.parent()
                .is_some_and(|p| p.tag_name().name() == "presentation")
    });
    for (idx, node) in pages.enumerate() {
        let style = styles.of(node, "style-name");
        let master = attr(node, "master-page-name")
            .and_then(|n| masters.get(&n))
            .cloned()
            .unwrap_or_default();
        let under = master
            .background
            .filter(|_| style.master_background != Some(false));
        let fill = r.fill_of(&style).or(under);
        let mut shapes = master.shapes;
        if style.master_shapes == Some(false) {
            shapes.clear();
        }
        shapes.extend(r.shapes_of(node, &styles, |_| true));
        let notes: Vec<String> = node
            .children()
            .filter(|c| c.tag_name().name() == "notes")
            .map(plain_text)
            .filter(|t| !t.is_empty())
            .collect();
        let id = SlideId(r.new_id());
        r.deck.slides.push(Arc::new(Slide {
            id,
            layout,
            name: attr(node, "name")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Slide {}", idx + 1)),
            shapes,
            background: Some(Background::Fill {
                fill: fill.unwrap_or_else(|| solid(Rgba::rgb(0xFF, 0xFF, 0xFF))),
            }),
            show_master_shapes: false,
            notes: if notes.is_empty() {
                TextBody::default()
            } else {
                TextBody::from_text(&notes.join("\n"))
            },
            has_notes_slide: !notes.is_empty(),
            ..Default::default()
        }));
    }
    r.deck.fix_next_id();
    Ok(r.deck)
}

/// The engine does not draw SVG pictures, so they are given to it as pixels.
fn svg_as_png(data: &[u8]) -> Option<Vec<u8>> {
    const LONGEST: f32 = 1600.0;
    let xml = std::str::from_utf8(data).ok()?;
    let fonts = usvg::FontdbResolver::system();
    let resolvers = usvg::Resolvers {
        font: &fonts,
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_str(xml, &usvg::Options::default(), &resolvers).ok()?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = LONGEST / w.max(h);
    let side = |s: f32| (s * scale).round().clamp(1.0, LONGEST) as u32;
    let mut pixels = tiny_skia::Pixmap::new(side(w), side(h))?;
    let change = usvg::Transform::from_scale(scale, scale);
    resvg::render(&tree, change, &mut pixels.as_mut());
    pixels.encode_png().ok()
}

fn solid(color: Rgba) -> Fill {
    Fill::solid(ColorRef::rgb(color))
}

/// The drawings of a group, and of those inside it, or the element itself.
fn ungrouped<'a, 'i>(node: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
    let mut out = Vec::new();
    let mut left = vec![node];
    while let Some(node) = left.pop() {
        // A link around a drawing changes nothing in how it looks.
        if matches!(node.tag_name().name(), "g" | "a") {
            left.extend(node.children().rev());
        } else if node.is_element() {
            out.push(node);
        }
    }
    out
}

impl Reader<'_> {
    fn new_id(&mut self) -> u32 {
        self.deck.alloc_id().unwrap_or(1)
    }

    fn shapes_of(
        &mut self,
        page: Node<'_, '_>,
        styles: &Styles,
        wanted: impl Fn(Node<'_, '_>) -> bool,
    ) -> Vec<Shape> {
        self.next_y = 48.0;
        page.children()
            .flat_map(ungrouped)
            .filter(|n| wanted(*n))
            .filter_map(|n| match n.tag_name().name() {
                "frame" => self.frame(n, styles),
                "rect" | "custom-shape" | "ellipse" | "circle" | "path" | "polygon"
                | "polyline" | "line" | "connector" => self.drawing(n, styles),
                _ => None,
            })
            .collect()
    }

    /// How something is filled; `None` when it has nothing, or does not say.
    fn fill_of(&mut self, st: &Style) -> Option<Fill> {
        let alpha = st.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
        let seen = |c: Rgba| Rgba {
            a: (f64::from(c.a) * alpha).round() as u8,
            ..c
        };
        match st.fill.as_deref() {
            Some("none") => None,
            Some("gradient") => {
                let mut gradient = self.gradients.get(st.gradient.as_deref()?)?.clone();
                for (stop, color) in gradient.stops.iter_mut().filter_map(|s| {
                    let deckcraft_model::style::ColorBase::Rgb { rgb } = s.color.base else {
                        return None;
                    };
                    Some((s, rgb))
                }) {
                    stop.color = ColorRef::rgb(seen(color));
                }
                Some(Fill::Gradient(gradient))
            }
            Some("bitmap") => {
                let href = self.images.get(st.image.as_deref()?)?.clone();
                Some(Fill::Picture(PictureFill {
                    media: self.picture(&href)?,
                    mode: PictureMode::default(),
                    alpha: st.opacity,
                    ..Default::default()
                }))
            }
            // The lines of a hatch are not drawn, only what is behind.
            _ => st.fill_color.map(|c| solid(seen(c))),
        }
    }

    /// Where a drawing is: with its `x` and `y`, or with a turn and a shift.
    fn place(&mut self, node: Node<'_, '_>, height: f64) -> Xfrm {
        let length = |name: &str| attr(node, name).and_then(|s| parse_length_pt(&s));
        let size = |name: &str| length(name).filter(|l| *l >= 0.0);
        let radius = size("r").map(|r| r * 2.0);
        let w = size("width").or(radius);
        let h = size("height").or(radius);
        if let Some(change) = attr(node, "transform").filter(|t| t.contains('(')) {
            return transformed(&change, w.unwrap_or(0.0), h.unwrap_or(0.0));
        }
        let corner =
            |at: &str, center: &str| length(at).or_else(|| Some(length(center)? - size("r")?));
        let x = corner("x", "cx").unwrap_or(56.0);
        let h = h.unwrap_or(height);
        let y = corner("y", "cy").unwrap_or_else(|| {
            let y = self.next_y;
            self.next_y = (y + h + 18.0).min(self.page.height - 36.0);
            y
        });
        let w = w.unwrap_or((self.page.width - x - 56.0).max(120.0));
        Xfrm::new(x, y, w, h)
    }

    /// The pictures, texts and tables, which are inside a frame.
    fn frame(&mut self, frame: Node<'_, '_>, styles: &Styles) -> Option<Shape> {
        let class = attr(frame, "class").unwrap_or_default();
        let title = matches!(class.as_str(), "title" | "centered-title");
        let xfrm = self.place(frame, if title { 84.0 } else { 180.0 });
        let id = ShapeId(self.new_id());
        let base = Shape {
            id,
            name: attr(frame, "name").unwrap_or_default(),
            xfrm: Some(xfrm),
            ..Default::default()
        };
        let child = |name: &str| frame.children().find(|c| c.tag_name().name() == name);

        if let Some(table) = child("table") {
            return Some(Shape {
                kind: ShapeKind::Table(self.table(table, styles, xfrm)),
                ..base
            });
        }
        // The same picture may come in several formats: the first one that can be drawn. That
        // of a chart is a picture too.
        let pictures = frame
            .children()
            .filter(|c| c.tag_name().name() == "image")
            .filter_map(|c| attr(c, "href"));
        for href in pictures {
            if let Some(media) = self.picture(&href) {
                return Some(Shape {
                    kind: ShapeKind::Picture {
                        fill: PictureFill {
                            media,
                            ..Default::default()
                        },
                    },
                    ..base
                });
            }
        }

        let texts = Texts::new(
            styles,
            frame,
            match class.as_str() {
                "title" | "centered-title" => 30.0,
                "subtitle" => 22.0,
                _ => 20.0,
            },
            title,
        );
        let text = child("text-box").and_then(|b| texts.body(b, Anchor::Top));
        let own = &texts.levels[0];
        let fill = self.fill_of(own);
        let line = line_of(own);
        if text.is_none() && fill.is_none() && line.is_none() {
            return None;
        }
        Some(Shape {
            kind: ShapeKind::Shape,
            text_box: fill.is_none() && line.is_none(),
            fill: Some(fill.unwrap_or(Fill::None)),
            line: Some(line.unwrap_or_else(Line::none)),
            text,
            ..base
        })
    }

    fn drawing(&mut self, node: Node<'_, '_>, styles: &Styles) -> Option<Shape> {
        let texts = Texts::new(styles, node, 18.0, false);
        let style = &texts.levels[0];
        let kind = node.tag_name().name();
        let is_line = matches!(kind, "line" | "connector" | "polyline");
        let (xfrm, geom) = match kind {
            "line" | "connector" => straight(node)?,
            "ellipse" | "circle" => (self.place(node, 96.0), Geom::preset("ellipse")),
            "path" | "polygon" | "polyline" => {
                let xfrm = self.place(node, 96.0);
                (xfrm, freehand(node, !is_line)?)
            }
            "custom-shape" => {
                let xfrm = self.place(node, 96.0);
                let shape = node
                    .children()
                    .find(|c| c.tag_name().name() == "enhanced-geometry");
                (
                    Xfrm {
                        flip_h: shape.is_some_and(|s| mirrored(s, "mirror-horizontal")),
                        flip_v: shape.is_some_and(|s| mirrored(s, "mirror-vertical")),
                        ..xfrm
                    },
                    shape.map_or_else(|| Geom::preset("rect"), named_shape),
                )
            }
            _ => {
                let round = attr(node, "corner-radius")
                    .and_then(|r| parse_length_pt(&r))
                    .is_some_and(|r| r > 0.0);
                let name = if round { "roundRect" } else { "rect" };
                (self.place(node, 96.0), Geom::preset(name))
            }
        };
        let plain = style.fill.is_none() && style.fill_color.is_none();
        let fill = match self.fill_of(style) {
            _ if is_line => Fill::None,
            Some(fill) => fill,
            None if plain => solid(Rgba::rgb(0xE8, 0xEE, 0xF5)),
            None => Fill::None,
        };
        let line = line_of(style);
        if fill.is_none() && line.is_none() && style.stroke.as_deref() == Some("none") {
            // Only its text is seen, if there is any.
            texts.body(node, Anchor::Middle)?;
        }
        Some(Shape {
            id: ShapeId(self.new_id()),
            name: attr(node, "name").unwrap_or_default(),
            xfrm: Some(xfrm),
            kind: ShapeKind::Shape,
            geom,
            fill: Some(fill),
            line: Some(line.unwrap_or_else(|| {
                if style.stroke.is_none() {
                    Line::solid(ColorRef::rgb(Rgba::rgb(0x5B, 0x78, 0x9E)), 1.0)
                } else {
                    Line::none()
                }
            })),
            text: texts.body(node, Anchor::Middle),
            ..Default::default()
        })
    }

    fn table(&mut self, table: Node<'_, '_>, styles: &Styles, at: Xfrm) -> Table {
        let mut cols = Vec::new();
        for col in table
            .descendants()
            .filter(|n| n.tag_name().name() == "table-column")
        {
            let width = styles.of(col, "style-name").column_width;
            let left = MAX_CELLS.saturating_sub(cols.len());
            cols.extend(std::iter::repeat_n(
                width,
                repeated(col, "columns").min(left),
            ));
        }
        let given: f64 = cols.iter().flatten().sum();
        let missing = cols.iter().filter(|c| c.is_none()).count().max(1) as f64;
        let share = ((at.w - given) / missing).max(12.0);

        let mut rows: Vec<Row> = Vec::new();
        for row in table
            .descendants()
            .filter(|n| n.tag_name().name() == "table-row")
            .take(MAX_CELLS)
        {
            let usual = attr(row, "default-cell-style-name");
            let mut cells: Vec<Cell> = Vec::new();
            for node in row.children().filter(Node::is_element) {
                let covered = node.tag_name().name() == "covered-table-cell";
                if !covered && node.tag_name().name() != "table-cell" {
                    continue;
                }
                let name = attr(node, "style-name").or_else(|| usual.clone());
                let own = name.map_or_else(Style::default, |n| styles.named(&n));
                let fill = self.fill_of(&own);
                let anchor = own.anchor;
                let texts = Texts::with(styles, own, 16.0, false);
                let span = |name| {
                    attr(node, name)
                        .and_then(|n| n.parse().ok())
                        .unwrap_or(1u32)
                        .clamp(1, MAX_CELLS as u32)
                };
                // A covered cell belongs to the one at its left, or else to the one above.
                let wide = cells
                    .iter()
                    .enumerate()
                    .any(|(i, c)| !c.is_covered() && i + c.grid_span as usize > cells.len());
                let cell = Cell {
                    text: texts.body(node, Anchor::Top).unwrap_or_default(),
                    fill,
                    borders: std::array::from_fn(|_| {
                        Some(Line::solid(ColorRef::rgb(Rgba::rgb(0xB0, 0xB6, 0xBE)), 0.5))
                    }),
                    anchor,
                    grid_span: span("number-columns-spanned"),
                    row_span: span("number-rows-spanned"),
                    h_merge: covered && wide,
                    v_merge: covered && !wide,
                    ..Default::default()
                };
                let left = MAX_CELLS.saturating_sub(cells.len());
                cells.extend(std::iter::repeat_n(
                    cell,
                    repeated(node, "columns").min(left),
                ));
            }
            rows.push(Row {
                height: styles.of(row, "style-name").row_height.unwrap_or(24.0),
                cells,
            });
        }
        let widest = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
        cols.resize(widest, None);
        for row in &mut rows {
            row.cells.resize_with(widest, || Cell::new(""));
        }
        Table {
            cols: cols.into_iter().map(|c| c.unwrap_or(share)).collect(),
            rows,
            style: String::new(),
            first_row: false,
            band_row: false,
            ..Default::default()
        }
    }

    fn picture(&mut self, href: &str) -> Option<MediaId> {
        let key = href.trim_start_matches("./");
        if let Some(known) = self.media.get(key) {
            return *known;
        }
        let read = self.read_picture(key);
        self.media.insert(key.to_owned(), read);
        read
    }

    fn read_picture(&mut self, key: &str) -> Option<MediaId> {
        let mut entry = self.zip.by_name(key).ok()?;
        let data = read_limited((&mut entry).take(MAX_MEDIA_BYTES + 1), MAX_MEDIA_BYTES, key);
        drop(entry);
        let mut data = data.ok()?;
        if key.to_ascii_lowercase().ends_with(".svg") {
            data = svg_as_png(&data)?;
        }
        // The picture of a chart has no extension, so its first bytes tell.
        let content_type = match data.get(..12)? {
            [0x89, b'P', b'N', b'G', ..] => "image/png",
            [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
            [b'G', b'I', b'F', b'8', ..] => "image/gif",
            [b'B', b'M', ..] => "image/bmp",
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => "image/webp",
            _ => return None,
        };
        let id = MediaId(self.deck.alloc_id()?);
        self.deck.media.push(MediaItem {
            id,
            name: key.rsplit('/').next().unwrap_or(key).to_owned(),
            content_type: content_type.into(),
            data: Arc::new(data),
            link: None,
        });
        Some(id)
    }
}

/// How the text inside something looks, for each level of its lists.
struct Texts<'s> {
    styles: &'s Styles,
    levels: Vec<Style>,
    size: f64,
    title: bool,
}

impl<'s> Texts<'s> {
    fn new(styles: &'s Styles, node: Node<'_, '_>, size: f64, title: bool) -> Self {
        let name = attr(node, "style-name").unwrap_or_default();
        let mut out = Self::with(styles, styles.named(&name), size, title);
        let own = styles.of(node, "text-style-name");
        out.levels[0] = own.clone().over(out.levels[0].clone());
        // The outline of a slide has a style for each level: `Name-outline2`.
        if let Some(outline) = styles.outline_of(&name) {
            for level in 2..=9 {
                let name = format!("{outline}{level}");
                if !styles.0.contains_key(&name) {
                    break;
                }
                let style = styles.named(&name).over(styles.named(DEFAULT));
                out.levels.push(own.clone().over(style));
            }
        }
        out
    }

    fn with(styles: &'s Styles, own: Style, size: f64, title: bool) -> Self {
        let base = styles.named(DEFAULT);
        // Of the default only the text: a shape without a style is not filled with it.
        let text = Style {
            text_color: base.text_color,
            font: base.font,
            size: base.size,
            ..Default::default()
        };
        Self {
            styles,
            levels: vec![own.over(text)],
            size,
            title,
        }
    }

    /// `None` when there is no text.
    fn body(&self, node: Node<'_, '_>, anchor: Anchor) -> Option<TextBody> {
        let mut paragraphs = Vec::new();
        self.collect(node, 0, false, &mut paragraphs);
        if paragraphs.iter().all(|p| p.runs.is_empty()) {
            return None;
        }
        let own = &self.levels[0];
        let [l, t, r, b] = own.padding;
        Some(TextBody {
            body: BodyProps {
                inset_l: l,
                inset_t: t,
                inset_r: r,
                inset_b: b,
                anchor: Some(own.anchor.unwrap_or(anchor)),
                ..Default::default()
            },
            paragraphs,
            ..Default::default()
        })
    }

    fn collect(&self, node: Node<'_, '_>, level: u8, bullets: bool, out: &mut Vec<Paragraph>) {
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "p" | "h" => out.push(self.paragraph(child, level, bullets)),
                "list" => {
                    let deeper = if bullets { (level + 1).min(8) } else { level };
                    for item in child.children() {
                        match item.tag_name().name() {
                            "list-item" => self.collect(item, deeper, true, out),
                            "list-header" => self.collect(item, deeper, false, out),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn paragraph(&self, node: Node<'_, '_>, level: u8, bullet: bool) -> Paragraph {
        let last = self.levels.len() - 1;
        let around = self.levels[usize::from(level).min(last)].clone();
        let style = self.styles.of(node, "style-name").over(around);
        let mut runs = Vec::new();
        self.runs(node, &style, &mut runs);
        let mut props = ParaProps {
            align: style.align,
            ..Default::default()
        };
        if bullet && !runs.is_empty() {
            props.bullet = Some(Bullet::Char { char: "•".into() });
            props.margin_left = Some(18.0 + f64::from(level) * 18.0);
            props.indent = Some(-14.0);
        }
        Paragraph {
            level,
            props,
            runs,
            ..Default::default()
        }
    }

    fn runs(&self, node: Node<'_, '_>, style: &Style, out: &mut Vec<Run>) {
        for child in node.children() {
            if let Some(text) = child.text().filter(|_| child.is_text()) {
                self.push(out, text, style);
                continue;
            }
            match child.tag_name().name() {
                "s" => {
                    let count = attr(child, "c").and_then(|c| c.parse().ok()).unwrap_or(1);
                    self.push(out, &" ".repeat(count.min(64)), style);
                }
                "tab" => self.push(out, "    ", style),
                "line-break" => self.push(out, "\u{b}", style),
                "span" => {
                    let own = self.styles.of(child, "style-name");
                    self.runs(child, &own.over(style.clone()), out);
                }
                _ => self.runs(child, style, out),
            }
        }
    }

    fn push(&self, out: &mut Vec<Run>, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        out.push(Run {
            text: text.to_owned(),
            props: RunProps {
                font: style.font.clone(),
                size: Some(style.size.unwrap_or(self.size).clamp(4.0, 400.0)),
                bold: Some(style.bold.unwrap_or(self.title)),
                italic: Some(style.italic.unwrap_or(false)),
                fill: Some(solid(style.text_color.unwrap_or(INK))),
                ..Default::default()
            },
            ..Run::new("")
        });
    }
}

impl Styles {
    /// `Name-outline`, when `name` or one of its parents is `Name-outline1`.
    fn outline_of(&self, name: &str) -> Option<String> {
        let mut next = name.to_owned();
        for _ in 0..12 {
            if let Some(outline) = next.strip_suffix('1').filter(|n| n.ends_with("-outline")) {
                return Some(outline.to_owned());
            }
            next = self.0.get(&next)?.parent.clone()?;
        }
        None
    }
}

fn line_of(st: &Style) -> Option<Line> {
    if st.stroke.as_deref()? == "none" {
        return None;
    }
    let color = st.stroke_color.unwrap_or(Rgba::rgb(0x34, 0x65, 0xA4));
    let width = st.stroke_width.unwrap_or(0.0).clamp(0.5, 200.0);
    Some(Line::solid(ColorRef::rgb(color), width))
}

/// The shapes with a name that DeckCraft knows too, or the path of the others.
fn named_shape(shape: Node<'_, '_>) -> Geom {
    let kind = attr(shape, "type").unwrap_or_default();
    let name = match kind.as_str() {
        "rectangle" => "rect",
        "ellipse" => "ellipse",
        "round-rectangle" => "roundRect",
        "isosceles-triangle" => "triangle",
        "right-triangle" => "rtTriangle",
        "diamond" => "diamond",
        "parallelogram" => "parallelogram",
        "trapezoid" => "trapezoid",
        "pentagon" => "pentagon",
        "hexagon" => "hexagon",
        "octagon" => "octagon",
        "cross" => "plus",
        "ring" => "donut",
        "star5" => "star5",
        "heart" => "heart",
        "cloud" => "cloud",
        "right-arrow" => "rightArrow",
        "left-arrow" => "leftArrow",
        "up-arrow" => "upArrow",
        "down-arrow" => "downArrow",
        "left-right-arrow" => "leftRightArrow",
        "chevron" => "chevron",
        "pentagon-right" => "homePlate",
        "rectangular-callout" => "wedgeRectCallout",
        "round-rectangular-callout" => "wedgeRoundRectCallout",
        "flowchart-alternate-process" => "flowChartAlternateProcess",
        "flowchart-document" => "flowChartDocument",
        // Those that come from PowerPoint keep its name.
        other => match other.strip_prefix("ooxml-") {
            Some(name) if name != "non-primitive" => name,
            _ => "",
        },
    };
    if deckcraft_geom::preset::build(name, 100.0, 100.0, &[]).is_some() {
        return Geom::preset(name);
    }
    // `N` ends a part, and `F` and `S` say what is painted: none is of a path.
    let path = attr(shape, "enhanced-path").unwrap_or_default();
    let path: String = path
        .split_whitespace()
        .filter(|w| !matches!(*w, "N" | "F" | "S"))
        .collect::<Vec<_>>()
        .join(" ");
    // With variables or with arcs of its own it is not a common path.
    let common = |c: char| c.is_ascii_digit() || " .-MLCQZ".contains(c);
    path.chars()
        .all(common)
        .then(|| custom(&path, view_box(shape)?, true))
        .flatten()
        .unwrap_or_else(|| Geom::preset("rect"))
}

fn mirrored(shape: Node<'_, '_>, name: &str) -> bool {
    attr(shape, name).as_deref() == Some("true")
}

/// Left, top, width and height.
fn view_box(node: Node<'_, '_>) -> Option<[f64; 4]> {
    let numbers: Vec<f64> = attr(node, "viewBox")?
        .split([' ', ','])
        .filter_map(|n| n.parse().ok())
        .collect();
    let [x, y, w, h] = numbers[..] else {
        return None;
    };
    // The box of a straight line has no width or no height.
    [x, y, w, h]
        .iter()
        .all(|n| n.is_finite())
        .then_some([x, y, w.max(1.0), h.max(1.0)])
}

fn freehand(node: Node<'_, '_>, closed: bool) -> Option<Geom> {
    let area = view_box(node)?;
    if let Some(d) = attr(node, "d") {
        return custom(&d, area, closed);
    }
    let end = if closed { " Z" } else { "" };
    custom(&format!("M {}{end}", attr(node, "points")?), area, closed)
}

/// An SVG path, relative or not, as the one DeckCraft reads.
fn custom(d: &str, [x0, y0, w, h]: [f64; 4], filled: bool) -> Option<Geom> {
    use std::fmt::Write as _;
    use svgtypes::SimplePathSegment as Seg;
    let mut out = String::new();
    for segment in svgtypes::SimplifyingPathParser::from(d) {
        // What there is before a mistake is drawn.
        let Ok(segment) = segment else { break };
        let (x, y) = (|v: f64| v - x0, |v: f64| v - y0);
        let _ = match segment {
            Seg::MoveTo { x: a, y: b } => write!(out, "M {} {} ", x(a), y(b)),
            Seg::LineTo { x: a, y: b } => write!(out, "L {} {} ", x(a), y(b)),
            Seg::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x: a,
                y: b,
            } => write!(
                out,
                "C {} {} {} {} {} {} ",
                x(x1),
                y(y1),
                x(x2),
                y(y2),
                x(a),
                y(b)
            ),
            Seg::Quadratic { x1, y1, x: a, y: b } => {
                write!(out, "Q {} {} {} {} ", x(x1), y(y1), x(a), y(b))
            }
            Seg::ClosePath => write!(out, "Z "),
        };
    }
    let mut path = CustomPath {
        w,
        h,
        d: out.trim_end().to_owned(),
        ..Default::default()
    };
    if !filled {
        path.fill = deckcraft_geom::preset::FillMode::None;
    }
    (!path.d.is_empty()).then(|| Geom::Custom { paths: vec![path] })
}

/// A line between two points. That of a connector is straight too.
fn straight(node: Node<'_, '_>) -> Option<(Xfrm, Geom)> {
    let get = |name: &str| attr(node, name).and_then(|s| parse_length_pt(&s));
    let (x1, y1, x2, y2) = (get("x1")?, get("y1")?, get("x2")?, get("y2")?);
    let at = Xfrm {
        flip_h: x2 < x1,
        flip_v: y2 < y1,
        ..Xfrm::new(x1.min(x2), y1.min(y2), (x2 - x1).abs(), (y2 - y1).abs())
    };
    Some((at, Geom::preset("line")))
}

/// `rotate (0.5) translate (2cm 3cm)`, in the order that they are written.
fn transformed(change: &str, w: f64, h: f64) -> Xfrm {
    let (mut x, mut y, mut turn) = (w / 2.0, h / 2.0, 0.0);
    for part in change.split(')') {
        let Some((name, values)) = part.split_once('(') else {
            continue;
        };
        let values: Vec<f64> = values
            .split([' ', ','])
            .filter_map(parse_length_pt)
            .collect();
        match (name.trim(), &values[..]) {
            // In radians, and against the clock.
            ("rotate", [angle, ..]) => {
                let (sin, cos) = angle.sin_cos();
                (x, y) = (x * cos + y * sin, y * cos - x * sin);
                turn -= angle.to_degrees();
            }
            ("translate", [dx, rest @ ..]) => {
                x += dx;
                y += rest.first().copied().unwrap_or(0.0);
            }
            _ => {}
        }
    }
    Xfrm {
        rot: turn,
        ..Xfrm::new(x - w / 2.0, y - h / 2.0, w, h)
    }
}

fn read_gradient(node: Node<'_, '_>) -> Gradient {
    let color = |name: &str| {
        let color = attr(node, name).and_then(|c| parse_hex_color(&c));
        color.unwrap_or(Rgba::rgb(0xFF, 0xFF, 0xFF))
    };
    let (start, end) = (color("start-color"), color("end-color"));
    let stop = |pos, color| GradientStop {
        pos,
        color: ColorRef::rgb(color),
    };
    let border = attr(node, "border")
        .and_then(|b| percent(&b))
        .unwrap_or(0.0);
    let kind = attr(node, "style").unwrap_or_default();
    let (stops, shape) = match kind.as_str() {
        "radial" | "ellipsoid" | "square" | "rectangular" => {
            let round = matches!(kind.as_str(), "radial" | "ellipsoid");
            let at = |name| attr(node, name).and_then(|c| percent(&c)).unwrap_or(0.5);
            let (cx, cy) = (at("cx"), at("cy"));
            (
                // From the middle outwards.
                vec![stop(0.0, end), stop(1.0 - border, start), stop(1.0, start)],
                GradientShape::Path {
                    path: if round { "circle" } else { "rect" }.into(),
                    focus: [cx, cy, 1.0 - cx, 1.0 - cy],
                },
            )
        }
        _ => {
            // In tenths of a degree, or with its unit.
            let angle = attr(node, "angle").unwrap_or_default();
            let angle = match angle.strip_suffix("deg") {
                Some(degrees) => degrees.parse().unwrap_or(0.0),
                None => angle.parse::<f64>().unwrap_or(0.0) / 10.0,
            };
            let stops = if kind == "axial" {
                vec![
                    stop(0.0, start),
                    stop(border / 2.0, start),
                    stop(0.5, end),
                    stop(1.0 - border / 2.0, start),
                    stop(1.0, start),
                ]
            } else {
                vec![stop(0.0, start), stop(border, start), stop(1.0, end)]
            };
            (
                stops,
                GradientShape::Linear {
                    angle: (90.0 - angle).rem_euclid(360.0),
                    scaled: false,
                },
            )
        }
    };
    Gradient {
        stops,
        shape,
        flip: None,
        rotate_with_shape: true,
        tile: [0.0; 4],
    }
}

fn read_part_str(zip: &mut Zip<'_>, name: &str) -> Option<String> {
    let mut file = zip.by_name(name).ok()?;
    let bytes = read_limited((&mut file).take(MAX_XML_BYTES + 1), MAX_XML_BYTES, name).ok()?;
    String::from_utf8(bytes).ok()
}

fn attr(node: Node<'_, '_>, local: &str) -> Option<String> {
    node.attributes()
        .find(|a| a.name() == local)
        .map(|a| a.value().trim().to_owned())
}

/// `number-columns-repeated` and the like.
fn repeated(node: Node<'_, '_>, what: &str) -> usize {
    attr(node, &format!("number-{what}-repeated"))
        .and_then(|n| n.parse().ok())
        .unwrap_or(1)
}

/// `45%` is 0.45.
fn percent(raw: &str) -> Option<f64> {
    let value: f64 = raw.trim().strip_suffix('%')?.trim().parse().ok()?;
    value.is_finite().then_some(value / 100.0)
}

/// Converts ODF length (`"20cm"`, `"2.5in"`, `"72pt"`, `"150mm"`, `"96px"`) into points (1/72 in).
pub(crate) fn parse_length_pt(raw: &str) -> Option<f64> {
    let s = raw.trim();
    let (num, scale) = if let Some(v) = s.strip_suffix("cm") {
        (v, 72.0 / 2.54)
    } else if let Some(v) = s.strip_suffix("mm") {
        (v, 72.0 / 25.4)
    } else if let Some(v) = s.strip_suffix("in") {
        (v, 72.0)
    } else if let Some(v) = s.strip_suffix("pt") {
        (v, 1.0)
    } else if let Some(v) = s.strip_suffix("pc") {
        (v, 12.0)
    } else if let Some(v) = s.strip_suffix("px") {
        (v, 0.75)
    } else {
        (s, 1.0)
    };
    let val: f64 = num.trim().parse().ok()?;
    val.is_finite().then_some(val * scale)
}

fn parse_hex_color(raw: &str) -> Option<Rgba> {
    let hex = raw.trim().strip_prefix('#').filter(|h| h.is_ascii())?;
    let part = |from: usize, len: usize| u8::from_str_radix(hex.get(from..from + len)?, 16).ok();
    match hex.len() {
        6 => Some(Rgba::rgb(part(0, 2)?, part(2, 2)?, part(4, 2)?)),
        3 => Some(Rgba::rgb(
            part(0, 1)? * 17,
            part(1, 1)? * 17,
            part(2, 1)? * 17,
        )),
        _ => None,
    }
}

/// The size of the slides. A file has that of its notes and handouts too, so it is asked for
/// the one of the first master page.
fn find_page_size(doc: &Document<'_>) -> Option<Size> {
    let wanted = doc
        .descendants()
        .find(|n| n.tag_name().name() == "master-page")
        .and_then(|n| attr(n, "page-layout-name"));
    let size = |node: Node<'_, '_>| {
        let props = node
            .children()
            .find(|c| c.tag_name().name() == "page-layout-properties")?;
        let side = |name| {
            attr(props, name)
                .and_then(|s| parse_length_pt(&s))
                .filter(|s| *s >= 72.0)
                .map(|s| s.min(4000.0))
        };
        Some(Size::new(side("page-width")?, side("page-height")?))
    };
    let layouts = || {
        doc.descendants()
            .filter(|n| n.tag_name().name() == "page-layout")
    };
    layouts()
        .filter(|n| wanted.is_some() && attr(*n, "name") == wanted)
        .find_map(size)
        .or_else(|| layouts().find_map(size))
}

fn plain_text(node: Node<'_, '_>) -> String {
    let mut parts = Vec::new();
    for p in node
        .descendants()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "p" | "h"))
    {
        let t: String = p
            .descendants()
            .filter(|d| d.is_text())
            .filter_map(|d| d.text())
            .collect();
        let trimmed = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if !trimmed.is_empty() {
            parts.push(trimmed);
        }
    }
    parts.join("\n")
}
