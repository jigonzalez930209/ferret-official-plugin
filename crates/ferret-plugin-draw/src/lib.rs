//! Drawings as pictures: SVG, and the diagrams that are written (Mermaid and Graphviz).
pub mod written;

use image::RgbaImage;
use resvg::render;
use tiny_skia::Pixmap;
use usvg::{FontdbResolver, ImageHrefResolver, Options, Resolvers, Transform, Tree};

/// The letters of this computer.
pub fn fonts() -> FontdbResolver {
    FontdbResolver::new(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let has = |db: &fontdb::Database, name: &str| {
            db.faces()
                .any(|f| f.families.iter().any(|(n, _)| n == name))
        };
        let plain = [
            "Arial",
            "Liberation Sans",
            "Noto Sans",
            "DejaVu Sans",
            "Segoe UI",
        ];
        if let Some(name) = plain.into_iter().find(|n| has(&db, n)) {
            db.set_sans_serif_family(name);
        }
        let mono = [
            "Consolas",
            "Liberation Mono",
            "Noto Sans Mono",
            "DejaVu Sans Mono",
            "Courier New",
        ];
        if let Some(name) = mono.into_iter().find(|n| has(&db, n)) {
            db.set_monospace_family(name);
        }
        db
    })
}

pub fn tree(svg: &str, fonts: &FontdbResolver) -> Result<Tree, String> {
    let resolvers = Resolvers {
        font: fonts,
        // Only the pictures it has inside: never a file or an address.
        image_href: ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            ..Default::default()
        },
    };
    Tree::from_str(svg, &Options::default(), &resolvers).map_err(|e| format!("Cannot draw it: {e}"))
}

/// A piece of a sheet, on white paper or `clear`. `by` is how much it is enlarged.
pub fn paint(
    tree: &Tree,
    [x, y, w, h]: [u32; 4],
    by: f32,
    clear: bool,
) -> Result<RgbaImage, String> {
    let mut out = Pixmap::new(w.max(1), h.max(1)).ok_or("The picture is too large")?;
    if !clear {
        out.fill(tiny_skia::Color::WHITE);
    }
    let place = Transform::from_scale(by, by).post_translate(-(x as f32), -(y as f32));
    render(tree, place, &mut out.as_mut());
    let (w, h) = (out.width(), out.height());
    // On white paper nothing is seen through.
    let bytes = if clear {
        out.take_demultiplied()
    } else {
        out.take()
    };
    RgbaImage::from_raw(w, h, bytes).ok_or_else(|| "Cannot draw it".into())
}
