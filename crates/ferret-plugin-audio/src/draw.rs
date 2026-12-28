//! The pictures of a sound: its loudness and its tones along the time.
use std::fmt::Write;

use image::{Rgba, RgbaImage, imageops};
use tiny_skia::Pixmap;
use usvg::{FontdbResolver, Options, Resolvers, Transform, Tree};

use crate::sound::{COLUMNS, LOWEST, Shape, TONES};

const LEFT: usize = 70;
const TALL: usize = 230;
const GAP: usize = 24;
const FOOT: usize = 34;

/// `4:05`, or `1:04:05`.
pub fn clock(seconds: f64) -> String {
    let all = seconds.max(0.0).round() as u64;
    let (h, m, s) = (all / 3600, all / 60 % 60, all % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// From the dark of the silence to the light of the loudest.
fn color(loud: f32) -> Rgba<u8> {
    const STOPS: [[f32; 3]; 5] = [
        [10.0, 10.0, 30.0],
        [70.0, 20.0, 110.0],
        [190.0, 50.0, 90.0],
        [250.0, 150.0, 50.0],
        [255.0, 245.0, 190.0],
    ];
    let at = loud.clamp(0.0, 1.0) * 4.0;
    let i = (at as usize).min(3);
    let part = at - i as f32;
    let c = [0, 1, 2].map(|k| (STOPS[i][k] + (STOPS[i + 1][k] - STOPS[i][k]) * part) as u8);
    Rgba([c[0], c[1], c[2], 255])
}

fn letters() -> FontdbResolver {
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

pub fn picture(shape: &Shape) -> Result<RgbaImage, String> {
    let wide = LEFT + COLUMNS + 10;
    let low = TALL + GAP;
    let tall = low + TONES + FOOT;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{wide}\" height=\"{tall}\" \
         font-family=\"sans-serif\" font-size=\"17\" fill=\"#495057\">\
         <rect width=\"100%\" height=\"100%\" fill=\"#ffffff\"/>"
    );
    let middle = TALL as f32 / 2.0 + 6.0;
    let half = TALL as f32 / 2.0 - 8.0;
    // Along the top and back along the bottom. A short sound fills all of it too.
    let step = COLUMNS as f32 / shape.waves.len().max(1) as f32;
    let at = |i: usize| LEFT as f32 + (i as f32 + 0.5) * step;
    let mut path = format!("M{LEFT} {middle}");
    for (i, (_, up)) in shape.waves.iter().enumerate() {
        let _ = write!(
            path,
            "L{:.1} {:.1}",
            at(i),
            middle - up.min(1.0) * half - 0.5
        );
    }
    for (i, (down, _)) in shape.waves.iter().enumerate().rev() {
        let _ = write!(
            path,
            "L{:.1} {:.1}",
            at(i),
            middle - down.max(-1.0) * half + 0.5
        );
    }
    let _ = write!(
        svg,
        "<path d=\"M{LEFT} {middle}h{COLUMNS}\" stroke=\"#ced4da\"/><path d=\"{path}Z\" fill=\"#1c7ed6\"/>"
    );
    for i in 0..=6 {
        let part = i as f64 / 6.0;
        let side = match i {
            0 => "start",
            6 => "end",
            _ => "middle",
        };
        let _ = write!(
            svg,
            "<text x=\"{:.1}\" y=\"{}\" text-anchor=\"{side}\">{}</text>",
            LEFT as f64 + part * COLUMNS as f64,
            tall - 10,
            clock(part * shape.seconds)
        );
    }
    let top = shape.rate as f32 / 2.0;
    for (hertz, name) in [
        (100.0_f32, "100 Hz"),
        (1000.0, "1 kHz"),
        (10_000.0, "10 kHz"),
    ] {
        if hertz < top {
            let up = (hertz / LOWEST).ln() / (top / LOWEST).ln();
            let y = (low + TONES) as f32 - up * TONES as f32 + 6.0;
            let _ = write!(
                svg,
                "<text x=\"{}\" y=\"{y:.1}\" text-anchor=\"end\">{name}</text>",
                LEFT - 8
            );
        }
    }
    svg.push_str("</svg>");
    let letters = letters();
    let resolvers = Resolvers {
        font: &letters,
        image_href: Default::default(),
    };
    let tree = Tree::from_str(&svg, &Options::default(), &resolvers).map_err(|e| e.to_string())?;
    let mut out = Pixmap::new(wide as u32, tall as u32).ok_or("The picture is too large")?;
    resvg::render(&tree, Transform::identity(), &mut out.as_mut());
    let mut out = RgbaImage::from_raw(out.width(), out.height(), out.take())
        .ok_or("The picture cannot be drawn")?;
    let columns = (shape.tones.len() / TONES).max(1);
    let tones = RgbaImage::from_fn(columns as u32, TONES as u32, |x, y| {
        let row = TONES - 1 - y as usize;
        color(
            shape
                .tones
                .get(x as usize * TONES + row)
                .copied()
                .unwrap_or(0.0),
        )
    });
    let tones = imageops::resize(
        &tones,
        COLUMNS as u32,
        TONES as u32,
        imageops::FilterType::Triangle,
    );
    imageops::replace(&mut out, &tones, LEFT as i64, low as i64);
    Ok(out)
}
