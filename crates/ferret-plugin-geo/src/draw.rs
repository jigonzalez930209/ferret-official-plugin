//! The picture of the routes, and that of their heights. Nothing is asked of the internet:
//! there are no streets under them.
use std::fmt::Write;

use image::RgbaImage;
use tiny_skia::Pixmap;
use usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Transform, Tree};

use crate::about::{apart, profile};
use crate::read::{Map, Point};

const WIDE: f64 = 1400.0;
const EDGE: f64 = 60.0;
const COLORS: [&str; 6] = [
    "#d9480f", "#1c7ed6", "#2f9e44", "#9c36b5", "#e8590c", "#0c8599",
];
/// Names of places that are written: more than these are only dots.
const NAMES: usize = 60;

fn escape(text: &str) -> String {
    let clean = text.chars().filter(|c| !c.is_control()).take(40);
    let clean: String = clean.collect();
    clean
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A round number near this one: 1, 2 or 5 and zeros.
fn round(about: f64) -> f64 {
    let ten = 10_f64.powf(about.max(1e-9).log10().floor());
    [5.0, 2.0, 1.0]
        .into_iter()
        .map(|n| n * ten)
        .find(|n| *n <= about)
        .unwrap_or(ten)
}

pub fn far(metres: f64) -> String {
    if metres < 1000.0 {
        format!("{metres:.0} m")
    } else if metres < 100_000.0 {
        let text = format!("{:.2}", metres / 1000.0);
        format!("{} km", text.trim_end_matches('0').trim_end_matches('.'))
    } else {
        format!("{:.0} km", metres / 1000.0)
    }
}

/// As the maps of the internet do: the north is up, and the shapes are kept.
pub fn map(map: &Map) -> String {
    let all = || {
        let of_lines = map.lines.iter().flat_map(|l| &l.points);
        of_lines.chain(map.places.iter().map(|p| &p.point))
    };
    let span = |turn: &dyn Fn(f64) -> f64| {
        all().fold((f64::MAX, f64::MIN), |(a, b), p| {
            (a.min(turn(p.lon)), b.max(turn(p.lon)))
        })
    };
    // Across the line where the day changes, one side goes on after the other.
    let (straight, turned) = (span(&|l| l), span(&|l| if l < 0.0 { l + 360.0 } else { l }));
    let around = turned.1 - turned.0 < straight.1 - straight.0;
    let flat = |p: &Point| {
        let lon = if around && p.lon < 0.0 {
            p.lon + 360.0
        } else {
            p.lon
        };
        let lat = p.lat.clamp(-85.0, 85.0).to_radians();
        let y = (std::f64::consts::FRAC_PI_4 + lat / 2.0).tan().ln();
        [lon.to_radians(), -y]
    };
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in all().map(flat) {
        for i in 0..2 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    // At least some tens of metres: a single place has no size.
    let size = [0, 1].map(|i| (high[i] - low[i]).max(5e-6));
    let tall = (WIDE * size[1] / size[0]).clamp(WIDE * 0.45, WIDE * 1.1);
    let by = ((WIDE - 2.0 * EDGE) / size[0]).min((tall - 2.0 * EDGE) / size[1]);
    let from = [
        (WIDE - by * (high[0] + low[0])) / 2.0,
        (tall - by * (high[1] + low[1])) / 2.0,
    ];
    let at = |p: &Point| {
        let f = flat(p);
        [f[0] * by + from[0], f[1] * by + from[1]]
    };
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDE}\" height=\"{tall:.0}\" \
         font-family=\"sans-serif\"><rect width=\"100%\" height=\"100%\" fill=\"#f8f6f0\"/>"
    );
    for (i, line) in map.lines.iter().enumerate() {
        let mut path = String::new();
        let mut last = [f64::MIN; 2];
        for (n, p) in line.points.iter().enumerate() {
            let now = at(p);
            // What is less than half a dot away is not seen.
            let near = (now[0] - last[0]).abs() + (now[1] - last[1]).abs() < 0.5;
            if near && n + 1 < line.points.len() {
                continue;
            }
            let _ = write!(
                path,
                "{}{:.1} {:.1}",
                if n == 0 { "M" } else { "L" },
                now[0],
                now[1]
            );
            last = now;
        }
        let color = COLORS[i % COLORS.len()];
        if line.area {
            let _ = write!(
                out,
                "<path d=\"{path}Z\" fill=\"{color}\" fill-opacity=\"0.18\" stroke=\"{color}\" stroke-width=\"2\"/>"
            );
            continue;
        }
        let shape = "fill=\"none\" stroke-linejoin=\"round\" stroke-linecap=\"round\"";
        let _ = write!(
            out,
            "<path d=\"{path}\" {shape} stroke=\"#ffffff\" stroke-width=\"9\"/>\
             <path d=\"{path}\" {shape} stroke=\"{color}\" stroke-width=\"5\"/>"
        );
    }
    // Where each one begins, in green, and where it ends, in red.
    for line in map.lines.iter().filter(|l| !l.area) {
        for (p, color) in [
            (line.points.last(), "#c92a2a"),
            (line.points.first(), "#2b8a3e"),
        ] {
            let Some([x, y]) = p.map(at) else { continue };
            let _ = write!(
                out,
                "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"9\" fill=\"{color}\" stroke=\"#ffffff\" stroke-width=\"3\"/>"
            );
        }
    }
    for place in &map.places {
        let [x, y] = at(&place.point);
        let _ = write!(
            out,
            "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"7\" fill=\"#1864ab\" stroke=\"#ffffff\" stroke-width=\"2\"/>"
        );
        if map.places.len() <= NAMES && !place.name.is_empty() {
            // To the left at the right edge, where it would be cut.
            let (x, side) = if x > WIDE * 0.75 {
                (x - 13.0, "end")
            } else {
                (x + 13.0, "start")
            };
            let words = escape(&place.name);
            let _ = write!(
                out,
                "<g font-size=\"20\" text-anchor=\"{side}\"><text x=\"{x:.1}\" y=\"{:.1}\" stroke=\"#f8f6f0\" \
                 stroke-width=\"5\">{words}</text><text x=\"{x:.1}\" y=\"{0:.1}\" fill=\"#212529\">{words}</text></g>",
                y + 7.0
            );
        }
    }
    // How much is a piece of it, measured in its middle.
    let middle = ((low[1] + high[1]) / -2.0)
        .exp()
        .atan()
        .mul_add(2.0, -std::f64::consts::FRAC_PI_2);
    let side = |lon: f64| Point {
        lon,
        lat: middle.to_degrees(),
        ..Default::default()
    };
    let one = apart(&side(0.0), &side(0.001)) / (0.001_f64.to_radians() * by);
    let metres = round(one * 280.0);
    let wide = metres / one;
    let (x, y) = (EDGE / 2.0, tall - 26.0);
    let _ = write!(
        out,
        "<path d=\"M{x} {}V{y}H{:.1}V{0}\" fill=\"none\" stroke=\"#495057\" stroke-width=\"2\"/>\
         <text x=\"{:.1}\" y=\"{:.1}\" font-size=\"18\" text-anchor=\"middle\" fill=\"#495057\">{}</text></svg>",
        y - 8.0,
        x + wide,
        x + wide / 2.0,
        y - 8.0,
        far(metres)
    );
    out
}

/// The heights along the way, if they are known.
pub fn heights(map: &Map) -> Option<String> {
    let lines = profile(&map.lines);
    let all = || lines.iter().flatten();
    let long = all().map(|p| p.0).fold(0.0, f64::max);
    let (low, high) = all().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
    if long <= 0.0 || low > high {
        return None;
    }
    let (tall, left, foot) = (420.0, 90.0, 50.0);
    // A flat way is seen flat.
    let step = round((high - low).max(40.0) / 3.0);
    let (low, high) = (
        (low / step).floor() * step,
        (high / step).ceil().max((low / step).floor() + 2.0) * step,
    );
    let x = |far: f64| left + far / long * (WIDE - left - 30.0);
    let y = |height: f64| 24.0 + (high - height) / (high - low) * (tall - foot - 24.0);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDE}\" height=\"{tall}\" font-family=\"sans-serif\" \
         font-size=\"18\"><rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>"
    );
    let mut height = low;
    while height <= high + step / 2.0 {
        let at = y(height);
        let _ = write!(
            out,
            "<path d=\"M{left} {at:.1}H{}\" stroke=\"#dee2e6\"/><text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\" \
             fill=\"#495057\">{height:.0} m</text>",
            WIDE - 30.0,
            left - 10.0,
            at + 6.0
        );
        height += step;
    }
    let each = round(long / 4.0);
    let mut way = 0.0;
    while way <= long {
        let side = if way == 0.0 { "start" } else { "middle" };
        if x(way) < WIDE - 60.0 {
            let _ = write!(
                out,
                "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"{side}\" fill=\"#495057\">{}</text>",
                x(way),
                tall - 18.0,
                far(way)
            );
        }
        way += each;
    }
    for (i, line) in lines.iter().enumerate() {
        let color = COLORS[i % COLORS.len()];
        let mut path = String::new();
        let mut last = f64::MIN;
        for (n, &(way, height)) in line.iter().enumerate() {
            let now = x(way);
            if now - last < 0.5 && n + 1 < line.len() && n > 0 {
                continue;
            }
            let _ = write!(
                path,
                "{}{now:.1} {:.1}",
                if n == 0 { "M" } else { "L" },
                y(height)
            );
            last = now;
        }
        let begin = line.first().map_or(left, |p| x(p.0));
        let _ = write!(
            out,
            "<path d=\"{path}V{:.1}H{begin:.1}Z\" fill=\"{color}\" fill-opacity=\"0.18\"/>\
             <path d=\"{path}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"3\" stroke-linejoin=\"round\"/>",
            y(low)
        );
    }
    Some(out + "</svg>")
}

/// The letters of the system.
pub fn letters() -> FontdbResolver {
    FontdbResolver::new(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let plain = [
            "Arial",
            "Liberation Sans",
            "Noto Sans",
            "DejaVu Sans",
            "Segoe UI",
        ];
        let has = |name: &&str| {
            db.faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name))
        };
        if let Some(name) = plain.iter().find(|n| has(n)) {
            db.set_sans_serif_family(*name);
        }
        db
    })
}

pub fn paint(svg: &str, letters: &FontdbResolver) -> Result<RgbaImage, String> {
    let resolvers = Resolvers {
        font: letters,
        image_href: ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
    };
    let tree = Tree::from_str(svg, &Options::default(), &resolvers).map_err(|e| e.to_string())?;
    let size = tree.size().to_int_size();
    let mut out = Pixmap::new(size.width(), size.height()).ok_or("The picture is too large")?;
    resvg::render(&tree, Transform::identity(), &mut out.as_mut());
    RgbaImage::from_raw(out.width(), out.height(), out.take())
        .ok_or_else(|| "Cannot draw it".into())
}
