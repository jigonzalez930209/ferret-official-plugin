//! How the pages are put together: one by one, or two at a time as in an open book.
use ferret_plugin_sdk::Part;
use image::imageops::{self, FilterType};
use image::{GenericImageView, RgbaImage};

/// Nothing is drawn larger than this.
const MOST_WIDTH: u32 = 16_384;
const MOST_SIDE: u32 = 4096;
/// For the pages whose size is not known.
const USUAL: [u32; 2] = [1000, 1500];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Single,
    Spread,
    Manga,
}

/// What is shown as a page: one of the comic, or two. Each has its size.
pub struct Leaf(Vec<(usize, [u32; 2])>);

impl Layout {
    pub fn named(name: Option<&str>) -> Self {
        match name {
            Some("spread") => Self::Spread,
            Some("manga") => Self::Manga,
            _ => Self::Single,
        }
    }

    pub fn leaves(self, sizes: &[Option<[u32; 2]>]) -> Vec<Leaf> {
        let usual = sizes.iter().flatten().next().copied().unwrap_or(USUAL);
        let pages = sizes.iter().map(|s| s.unwrap_or(usual)).enumerate();
        let mut leaves: Vec<Leaf> = Vec::new();
        for (page, size) in pages {
            let wide = |[w, h]: [u32; 2]| w > h;
            // The cover goes alone, and so does a picture that takes two pages.
            let joins = self != Self::Single
                && leaves.len() > 1
                && !wide(size)
                && leaves
                    .last()
                    .is_some_and(|l| l.0.len() == 1 && !wide(l.0[0].1));
            match leaves.last_mut().filter(|_| joins) {
                Some(leaf) if self == Self::Manga => leaf.0.insert(0, (page, size)),
                Some(leaf) => leaf.0.push((page, size)),
                None => leaves.push(Leaf(vec![(page, size)])),
            }
        }
        leaves
    }
}

impl Leaf {
    pub fn numbers(&self) -> Vec<usize> {
        self.0.iter().map(|(page, _)| *page).collect()
    }

    /// Both pages have the height of the tallest one.
    pub fn size(&self) -> [u32; 2] {
        let height = self.0.iter().map(|(_, s)| s[1]).max().unwrap_or(1).max(1);
        let width: f64 = self.0.iter().map(|(_, s)| width_at(*s, height)).sum();
        [(width.round() as u32).max(1), height]
    }

    /// Draws it, or the piece that `part` asks for. `find` gives the picture of a page.
    pub fn draw<'a>(
        &self,
        part: &Part,
        find: impl Fn(usize) -> Option<&'a RgbaImage>,
    ) -> Option<RgbaImage> {
        // The real sizes, now that they are here.
        let pages: Vec<&RgbaImage> = self
            .0
            .iter()
            .map(|(p, _)| find(*p))
            .collect::<Option<_>>()?;
        let real = pages
            .iter()
            .enumerate()
            .map(|(i, p)| (i, [p.width(), p.height()]));
        let [w, h] = Leaf(real.collect()).size();
        let width = part.width.clamp(1, MOST_WIDTH);
        let scale = f64::from(width) / f64::from(w);
        let height = (f64::from(h) * scale).round().max(1.0) as u32;
        let [left, top, wide, high] = part.area.unwrap_or([0, 0, width, height]);
        let wide = wide.min(width.checked_sub(left)?).min(MOST_SIDE);
        let high = high.min(height.checked_sub(top)?).min(MOST_SIDE);
        if wide == 0 || high == 0 {
            return None;
        }
        let mut out = RgbaImage::new(wide, high);
        let mut at = 0.0;
        for page in pages {
            let page_width = width_at([page.width(), page.height()], h) * scale;
            // The part of this page that is seen, in pixels of the answer.
            let from = f64::from(left).max(at).round();
            let to = f64::from(left + wide).min(at + page_width).round();
            if to > from {
                let across = f64::from(page.width()) / page_width;
                let down = f64::from(page.height()) / f64::from(height);
                let (x, y) = ((from - at).max(0.0) * across, f64::from(top) * down);
                let seen = imageops::crop_imm(
                    page,
                    (x as u32).min(page.width() - 1),
                    (y as u32).min(page.height() - 1),
                    (((to - from) * across).round() as u32).max(1),
                    ((f64::from(high) * down).round() as u32).max(1),
                );
                let target = (to - from) as u32;
                // It keeps the thin lines of a page that is made smaller.
                let filter = if seen.width() > target {
                    FilterType::Triangle
                } else {
                    FilterType::CatmullRom
                };
                let piece = imageops::resize(&*seen, target, high, filter);
                imageops::overlay(&mut out, &piece, from as i64 - i64::from(left), 0);
            }
            at += page_width;
        }
        Some(out)
    }
}

/// The width of a page that is made as tall as `height`.
fn width_at([w, h]: [u32; 2], height: u32) -> f64 {
    f64::from(w) * f64::from(height) / f64::from(h.max(1))
}
