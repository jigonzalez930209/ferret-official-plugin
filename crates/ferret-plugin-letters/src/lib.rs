//! The letters of the pages of a PDF, with the place of each one.
use craft_pdf::interpret::font::Glyph;
use craft_pdf::interpret::hayro_cmap::BfString;
use craft_pdf::interpret::{
    BlendMode, ClipPath, Context, Device, GlyphDrawMode, Image, InterpreterCache,
    InterpreterSettings, Paint, PathDrawMode, SoftMask, TransformExt, interpret_page,
};
use craft_pdf::syntax::page::Page;
use kurbo::{Affine, BezPath, Shape};
pub use kurbo::{Point, Rect};

/// The letters of a page, and where each one is, in points from the top left.
#[derive(Default)]
pub struct Letters {
    pub text: String,
    /// Where it starts in the text, and its box.
    pub boxes: Vec<(usize, Rect)>,
    /// Those that do not say which letter they are.
    pub unknown: usize,
    pub pictures: usize,
    last: Option<(Point, f64)>,
}

impl<'a> Device<'a> for Letters {
    fn set_soft_mask(&mut self, _: Option<SoftMask<'a>>) {}
    fn set_blend_mode(&mut self, _: BlendMode) {}
    fn draw_path(&mut self, _: &BezPath, _: Affine, _: &Paint<'a>, _: &PathDrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: Affine) {
        self.pictures += 1;
    }
    fn pop_clip_path(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        at: Affine,
        own: Affine,
        _: &Paint<'a>,
        _: &GlyphDrawMode,
    ) {
        let place = at * own;
        let start = place * Point::ZERO;
        // A letter has a thousand parts. Those that are drawings have their own size.
        let (em, wide) = match glyph {
            Glyph::Outline(g) => (((place * Point::new(0.0, 1000.0)) - start).hypot(), {
                let shape = g.outline();
                if shape.elements().is_empty() {
                    250.0
                } else {
                    shape.bounding_box().x1.clamp(200.0, 2000.0)
                }
            }),
            Glyph::Type3(_) => (12.0, 0.0),
        };
        let shape = match glyph {
            Glyph::Outline(_) => {
                place.transform_rect_bbox(Rect::new(-40.0, -260.0, wide + 60.0, 960.0))
            }
            Glyph::Type3(_) => Rect::new(
                start.x - 2.0,
                start.y - em,
                start.x + em,
                start.y + em / 3.0,
            ),
        };
        let finish = match glyph {
            Glyph::Outline(_) => place * Point::new(wide, 0.0),
            Glyph::Type3(_) => start,
        };
        let letter = match glyph.as_unicode() {
            Some(BfString::Char(c)) => c.to_string(),
            Some(BfString::String(s)) => s,
            None => {
                self.unknown += 1;
                "\u{fffd}".into()
            }
        };
        // Many programs do not write the spaces: they only leave the place.
        if let Some((end, size)) = self.last {
            let gap = (start - end).hypot();
            let size = size.max(em).max(1.0);
            if gap > size * 1.5 {
                self.text.push('\n');
            } else if gap > size * 0.27 && matches!(glyph, Glyph::Outline(_)) {
                self.text.push(' ');
            }
        }
        self.last = Some((finish, em));
        self.boxes.push((self.text.len(), shape));
        self.text.push_str(&letter);
    }
}

pub fn letters(page: &Page<'_>) -> Letters {
    let (w, h) = page.render_dimensions();
    let place = page.initial_transform(true).to_kurbo();
    let cache = InterpreterCache::new();
    let area = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
    let mut context = Context::new(
        place,
        area,
        &cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut out = Letters::default();
    interpret_page(page, &mut context, &mut out);
    out
}

/// From where a letter is seen to where the PDF has it.
pub fn on_paper(page: &Page<'_>, seen: Rect) -> Rect {
    let place = page.initial_transform(true).to_kurbo();
    place.inverse().transform_rect_bbox(seen)
}
