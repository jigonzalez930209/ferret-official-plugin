//! What is behind of a sheet or a slide: formulas, comments and the notes of who speaks.
use deckcraft_model::Presentation;
use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Params, PreviewBlock, tr,
};
use gridcraft_core::{CellRef, region};
use gridcraft_model::Workbook;
use gridcraft_model::sheet::Sheet;

use crate::col_letters;

/// Rows of a table.
const MOST: usize = 1000;
/// Cells that are looked at.
const CELLS: u64 = 2_000_000;

/// The cells with something, in order.
fn formulas(sheet: &Sheet) -> impl Iterator<Item = (CellRef, String)> + '_ {
    let used = sheet.used_range();
    let cells = used.into_iter().flat_map(|r| {
        (r.start.row..=r.end.row)
            .flat_map(move |row| (r.start.col..=r.end.col).map(move |col| CellRef { row, col }))
    });
    cells.take(CELLS as usize).filter_map(|at| {
        let formula = sheet.cell(at)?.formula.as_ref()?;
        let text = formula.text.trim_start_matches('=');
        Some((at, format!("={text}")))
    })
}

pub fn has(book: &Workbook, sheets: &[usize]) -> bool {
    sheets
        .iter()
        .filter_map(|i| book.sheet(*i))
        .any(|s| !s.comments.is_empty() || formulas(s).next().is_some())
}

fn name(at: CellRef) -> String {
    format!("{}{}", col_letters(at.col), at.row + 1)
}

pub fn of_book(book: &Workbook, sheets: &[usize], lang: &str) -> Vec<PreviewBlock> {
    let region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
    let cell = tr(lang, "Cell", "Celda");
    let mut out = Vec::new();
    for sheet in sheets.iter().filter_map(|i| book.sheet(*i)) {
        let mut found: Vec<_> = formulas(sheet).take(MOST + 1).collect();
        let more = found.len() > MOST;
        found.truncate(MOST);
        if found.is_empty() && sheet.comments.is_empty() {
            continue;
        }
        out.push(PreviewBlock::heading(2, &sheet.name));
        if !found.is_empty() {
            let row = |(at, text): (CellRef, String)| {
                let shown = gridcraft_engine::display::cell_text_in(book, sheet, at, region);
                vec![name(at), text, shown]
            };
            out.push(PreviewBlock::Table {
                title: Some(tr(lang, "Formulas", "Fórmulas").into()),
                headers: vec![
                    cell.into(),
                    tr(lang, "Formula", "Fórmula").into(),
                    tr(lang, "Result", "Resultado").into(),
                ],
                rows: found.into_iter().map(row).collect(),
            });
            if more {
                out.push(PreviewBlock::note(match lang {
                    "es" => format!("Solo las primeras {MOST} fórmulas."),
                    _ => format!("Only the first {MOST} formulas."),
                }));
            }
        }
        if !sheet.comments.is_empty() {
            let mut rows = Vec::new();
            for (at, comment) in sheet.comments.iter().take(MOST) {
                rows.push(vec![
                    name(*at),
                    comment.author.clone(),
                    comment.text.clone(),
                ]);
                let answers = comment.replies.iter();
                rows.extend(answers.map(|(who, text)| vec!["↳".into(), who.clone(), text.clone()]));
            }
            out.push(comments(rows, cell, lang));
        }
    }
    if out.is_empty() {
        out.push(nothing(lang));
    }
    out
}

fn comments(rows: Vec<Vec<String>>, place: &str, lang: &str) -> PreviewBlock {
    PreviewBlock::Table {
        title: Some(tr(lang, "Comments", "Comentarios").into()),
        headers: vec![
            place.into(),
            tr(lang, "Who", "Quién").into(),
            tr(lang, "Comment", "Comentario").into(),
        ],
        rows,
    }
}

fn nothing(lang: &str) -> PreviewBlock {
    PreviewBlock::note(tr(lang, "There is nothing here.", "Aquí no hay nada."))
}

/// The list to choose between the slides and their notes, when there are some.
pub fn control(show: &Presentation, params: &Params) -> Option<Control> {
    let any = |s: &std::sync::Arc<_>| -> bool {
        let slide: &deckcraft_model::Slide = s;
        !slide.notes_text().trim().is_empty() || !slide.comments.is_empty()
    };
    if !show.slides.iter().any(any) {
        return None;
    }
    let chosen = params.options.get("view").and_then(OptionValue::as_str);
    let option = |id: &str, english: &str, spanish: &str| ControlOption {
        id: id.into(),
        label: english.into(),
        labels: [("es".into(), spanish.into())].into(),
    };
    Some(Control {
        id: "view".into(),
        kind: ControlKind::Choice,
        label: "View".into(),
        labels: [("es".into(), "Vista".into())].into(),
        value: Some(OptionValue::Text(chosen.unwrap_or("slides").into())),
        options: vec![
            option("slides", "Slides", "Diapositivas"),
            option("notes", "Notes and comments", "Notas y comentarios"),
        ],
    })
}

pub fn of_slides(show: &Presentation, lang: &str) -> Vec<PreviewBlock> {
    let mut out = Vec::new();
    for (number, slide) in (1..).zip(&show.slides) {
        let notes = slide.notes_text();
        if notes.trim().is_empty() && slide.comments.is_empty() {
            continue;
        }
        let word = tr(lang, "Slide", "Diapositiva");
        out.push(PreviewBlock::heading(2, format!("{word} {number}")));
        let lines = notes.lines().filter(|l| !l.trim().is_empty());
        out.extend(lines.map(PreviewBlock::text));
        if !slide.comments.is_empty() {
            let mut rows = Vec::new();
            for (n, comment) in (1..).zip(slide.comments.iter().take(MOST)) {
                rows.push(vec![
                    format!("{n}"),
                    comment.author.clone(),
                    comment.text.clone(),
                ]);
                let answers = comment.replies.iter();
                rows.extend(answers.map(|c| vec!["↳".into(), c.author.clone(), c.text.clone()]));
            }
            out.push(comments(rows, "", lang));
        }
    }
    if out.is_empty() {
        out.push(nothing(lang));
    }
    out
}
