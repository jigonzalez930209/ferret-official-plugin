//! All the sheets in a PDF, a page for each one. Lines go on being lines, and letters, letters.
use std::collections::HashMap;

use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};
use svg2pdf::usvg::{ImageHrefResolver, Options, Tree};

use crate::Page;

/// Points of an inch for each of its 96 pixels.
const POINT: f32 = 72.0 / 96.0;
/// The most that a page can measure.
const LONGEST: f32 = 14_400.0;

pub fn of(pages: &[Page]) -> Result<Vec<u8>, String> {
    let mut options = Options {
        // Only the pictures it has inside: never a file or an address.
        image_href_resolver: ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            ..Default::default()
        },
        ..Default::default()
    };
    options.fontdb_mut().load_system_fonts();
    let mut next = Ref::new(1);
    let (catalog, tree) = (next.bump(), next.bump());
    let mut pdf = Pdf::new();
    pdf.catalog(catalog).pages(tree);
    let mut kids = Vec::new();
    for page in pages {
        let drawing =
            Tree::from_str(&page.svg, &options).map_err(|e| format!("Cannot draw it: {e}"))?;
        let (w, h) = (drawing.size().width(), drawing.size().height());
        let by = POINT.min(LONGEST / w.max(h));
        let (w, h) = (w * by, h * by);
        let (chunk, picture) =
            svg2pdf::to_chunk(&drawing, Default::default()).map_err(|e| e.to_string())?;
        let mut new = HashMap::new();
        let chunk = chunk.renumber(|old| *new.entry(old).or_insert_with(|| next.bump()));
        let picture = *new.get(&picture).ok_or("Cannot draw it")?;
        let (id, words) = (next.bump(), next.bump());
        let mut sheet = pdf.page(id);
        sheet.media_box(Rect::new(0.0, 0.0, w, h));
        sheet.parent(tree);
        sheet.contents(words);
        let mut resources = sheet.resources();
        resources.x_objects().pair(Name(b"D"), picture);
        resources.finish();
        sheet.finish();
        let mut content = Content::new();
        content
            .save_state()
            .transform([w, 0.0, 0.0, h, 0.0, 0.0])
            .x_object(Name(b"D"))
            .restore_state();
        pdf.stream(words, &content.finish());
        pdf.extend(&chunk);
        kids.push(id);
    }
    pdf.pages(tree)
        .count(i32::try_from(kids.len()).map_err(|e| e.to_string())?)
        .kids(kids);
    Ok(pdf.finish())
}
