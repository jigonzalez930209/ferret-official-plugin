#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod notes;
mod odp;

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use craft_pdf::interpret::InterpreterSettings;
use craft_pdf::raster::{Options as RasterOptions, RenderCache, render as render_pdf_page};
use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, GridColumn, GridData, GridQuery, OptionValue, Params,
    PreviewBlock, Response, draw_pages, free_name, paged_text, run_plugin, save_new, tr,
};
use gridcraft_core::{CellRef, Region, Value, region};
use gridcraft_engine::cmd::print::{
    PrintOptions, SheetLayout, layout_sheet, layouts, print_range, render_pdf,
};
use gridcraft_model::Workbook;
use gridcraft_model::sheet::{Sheet, Visibility};
use image::{DynamicImage, RgbaImage};

const MAX_SHEETS: usize = 12;
const MAX_ROWS: u32 = 200;
const MAX_COLS: u32 = 24;
const MAX_SHEET_PAGES: usize = 30;
const MAX_SLIDES: usize = 40;
/// Pixels of the width of a rendered slide or spreadsheet page.
const SLIDE_WIDTH: f64 = 1200.0;
const SHEET_PAGE_WIDTH: f32 = 1200.0;

struct CachedBook {
    path: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
    book: Workbook,
}

fn main() {
    let mut cached: Option<CachedBook> = None;
    let methods = ["preview/render", "data/query", "action/run"];
    run_plugin(&methods, move |method, params| {
        if method == "action/run" {
            return match (params.action.as_str(), params.paths.as_slice()) {
                ("pdf", [path]) => pdf(path, &params.ferret.language),
                (other, _) => Err(format!("Unknown action: {other}")),
            };
        }
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        if method == "data/query" {
            let query = params.query.as_ref().ok_or("Missing params.query")?;
            return query_sheet(path, query, &params.ferret.language, &mut cached);
        }
        render(path, params, &mut cached)
    });
}

fn render(
    path: &Path,
    params: &Params,
    cached: &mut Option<CachedBook>,
) -> Result<Response, String> {
    if is_workbook(path) {
        render_workbook(path, params, cached)
    } else {
        let show = open_slides(path)?;
        let lang = params.ferret.language.as_str();
        let controls = params.ferret.can("controls");
        let mut answer = if controls
            && params.options.get("view").and_then(OptionValue::as_str) == Some("notes")
        {
            Response {
                blocks: notes::of_slides(&show, lang),
                ..Default::default()
            }
        } else {
            render_presentation(&show)?
        };
        if controls {
            answer.controls.extend(notes::control(&show, params));
        }
        Ok(answer)
    }
}

fn extension(path: &Path) -> String {
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    ext.to_ascii_lowercase()
}

fn is_workbook(path: &Path) -> bool {
    matches!(extension(path).as_str(), "xlsx" | "xlsm" | "xls" | "ods")
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

fn open_slides(path: &Path) -> Result<deckcraft_model::Presentation, String> {
    match extension(path).as_str() {
        "pptx" | "ppt" => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            deckcraft_engine::cmd::file::open_presentation(&name, &read(path)?)
                .map_err(|e| e.to_string())
        }
        "odp" => odp::open_odp(&read(path)?),
        ext => Err(format!("Unsupported Office extension: .{ext}")),
    }
}

fn open_book(path: &Path, lang: &str) -> Result<Workbook, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let (mut book, _) =
        gridcraft_engine::io::open_bytes(&name, &read(path)?).map_err(|e| e.to_string())?;
    // Its pages have the figures and dates as the person writes them, like the table.
    book.region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
    Ok(book)
}

fn visible_sheets(book: &Workbook) -> Vec<usize> {
    let seen = |s: &Sheet| s.visibility == Visibility::Visible;
    (0..book.sheets.len())
        .filter(|&i| book.sheet(i).is_some_and(seen))
        .collect()
}

/// A PDF next to the file: a page for each slide, or the sheets as they would be printed.
fn pdf(path: &Path, lang: &str) -> Result<Response, String> {
    let empty = || tr(lang, "There is nothing in it", "No tiene nada").to_owned();
    let bytes = if is_workbook(path) {
        let book = open_book(path, lang)?;
        let pages = visual_layouts(&book, &visible_sheets(&book), usize::MAX);
        if pages.is_empty() {
            return Err(empty());
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let made = render_pdf(&book, &pages, &name, &path.to_string_lossy());
        made.map_err(|e| e.to_string())?.bytes
    } else {
        let show = open_slides(path)?;
        if show.slides.is_empty() {
            return Err(empty());
        }
        let options = serde_json::Value::Null;
        deckcraft_engine::cmd::file::pdf_bytes(&show, &options).map_err(|e| e.to_string())?
    };
    let file = free_name(&path.with_extension("pdf"));
    save_new(&file, &bytes)?;
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
        ..Default::default()
    })
}

fn load_workbook<'a>(
    path: &Path,
    lang: &str,
    cached: &'a mut Option<CachedBook>,
) -> Result<&'a Workbook, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let modified = meta.modified().ok();
    let size = meta.len();
    let hit = cached.as_ref().is_some_and(|c| {
        c.path == path && c.size == size && c.modified == modified && modified.is_some()
    });
    if !hit {
        let mut book = open_book(path, lang)?;
        // Show subtle gridlines on sheets so cell boundaries stay clear on white paper.
        for sheet in &mut book.sheets {
            Arc::make_mut(sheet).print.gridlines = true;
        }
        *cached = Some(CachedBook {
            path: path.to_path_buf(),
            modified,
            size,
            book,
        });
    }
    cached
        .as_ref()
        .map(|c| &c.book)
        .ok_or_else(|| "Workbook could not be loaded".into())
}

fn render_workbook(
    path: &Path,
    params: &Params,
    cached: &mut Option<CachedBook>,
) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let can_controls = params.ferret.can("controls");
    let can_datagrid = params.ferret.can("datagrid");
    let view = params
        .options
        .get("view")
        .and_then(OptionValue::as_str)
        .unwrap_or("pages");
    let chosen_sheet = params.options.get("sheet").and_then(OptionValue::as_str);

    let book = load_workbook(path, lang, cached)?;
    let visible = visible_sheets(book);
    let controls = if can_controls {
        build_controls(book, &visible, view)
    } else {
        Vec::new()
    };

    let selected_indices: Vec<usize> = match chosen_sheet {
        Some(id) if id != "all" => id
            .parse::<usize>()
            .ok()
            .filter(|i| visible.contains(i))
            .map_or_else(|| visible.clone(), |i| vec![i]),
        _ if view == "table" && can_datagrid => visible.first().copied().into_iter().collect(),
        _ => visible.clone(),
    };

    if view == "notes" {
        return Ok(Response {
            blocks: notes::of_book(book, &selected_indices, lang),
            controls,
            ..Default::default()
        });
    }

    if view == "table" {
        let blocks = if can_datagrid {
            datagrid_blocks(book, &selected_indices, lang)
        } else {
            sheet_tables(book, &selected_indices, lang)
        };
        return Ok(Response {
            blocks,
            controls,
            ..Default::default()
        });
    }

    // Visual Page Layout rendering via GridCraft's PDF layout & craft-pdf rasterization.
    let sheet_layouts = visual_layouts(book, &selected_indices, MAX_SHEET_PAGES * 10);
    if !sheet_layouts.is_empty() {
        let total_pages: usize = sheet_layouts.iter().map(|l| l.pages.len()).sum();
        let shown = total_pages.min(MAX_SHEET_PAGES);
        let capped = cap_layouts(&sheet_layouts, shown);
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        let path_str = path.to_string_lossy();
        if let Ok(rendered) = render_pdf(book, &capped, &file_name, &path_str)
            && let Ok(frames) = rasterize_pdf(book, "sheets", &rendered.bytes, &capped, shown)
        {
            let region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
            let texts = page_texts_of_layouts(book, &capped, region, shown);
            return Ok(Response {
                text: Some(paged_text(texts)),
                frames,
                total_pages: u32::try_from(total_pages).ok(),
                controls,
                ..Default::default()
            });
        }
    }

    // Empty workbook or fallback: structured tables.
    Ok(Response {
        blocks: sheet_tables(book, &selected_indices, lang),
        controls,
        ..Default::default()
    })
}

fn build_controls(book: &Workbook, visible: &[usize], view: &str) -> Vec<Control> {
    let table_mode = view == "table";
    let mut controls = vec![Control {
        id: "view".into(),
        kind: ControlKind::Choice,
        label: "View".into(),
        labels: [("es".into(), "Vista".into())].into(),
        value: Some(OptionValue::Text(view.into())),
        options: vec![
            ControlOption {
                id: "pages".into(),
                label: "Pages".into(),
                labels: [("es".into(), "Páginas".into())].into(),
            },
            ControlOption {
                id: "table".into(),
                label: "Table".into(),
                labels: [("es".into(), "Tabla".into())].into(),
            },
        ],
    }];
    if notes::has(book, visible) {
        controls[0].options.push(ControlOption {
            id: "notes".into(),
            label: "Formulas and comments".into(),
            labels: [("es".into(), "Fórmulas y comentarios".into())].into(),
        });
    }
    if visible.len() > 1 || table_mode {
        let mut options = Vec::new();
        if !table_mode {
            options.push(ControlOption {
                id: "all".into(),
                label: "All sheets".into(),
                labels: [("es".into(), "Todas las hojas".into())].into(),
            });
        }
        for &si in visible {
            if let Some(sheet) = book.sheet(si) {
                options.push(ControlOption {
                    id: si.to_string(),
                    label: sheet.name.clone(),
                    labels: Default::default(),
                });
            }
        }
        if options.len() > 1 {
            let default_val = options.first().map(|o| OptionValue::Text(o.id.clone()));
            controls.push(Control {
                id: "sheet".into(),
                kind: ControlKind::Choice,
                label: "Sheet".into(),
                labels: [("es".into(), "Hoja".into())].into(),
                value: default_val,
                options,
            });
        }
    }
    controls
}

fn cap_layouts(layouts: &[SheetLayout], max_pages: usize) -> Vec<SheetLayout> {
    let mut left = max_pages;
    let mut out = Vec::new();
    for lay in layouts {
        if left == 0 {
            break;
        }
        let mut copy = lay.clone();
        if copy.pages.len() > left {
            copy.pages.truncate(left);
        }
        left -= copy.pages.len();
        out.push(copy);
    }
    out
}

fn visual_layouts(book: &Workbook, indices: &[usize], most: usize) -> Vec<SheetLayout> {
    let opts = PrintOptions::default();
    let mut out = Vec::new();
    let mut total = 0usize;
    for &si in indices {
        if total >= most {
            break;
        }
        let Some(sheet) = book.sheet(si) else {
            continue;
        };
        if print_range(sheet).is_none() {
            continue;
        }
        if let Some(lay) = layout_sheet(book, si, &opts, None)
            && !lay.pages.is_empty()
        {
            total += lay.pages.len();
            out.push(lay);
        }
    }
    if out.is_empty() && indices.len() > 1 {
        let all = layouts(
            book,
            &PrintOptions {
                all_sheets: true,
                ..Default::default()
            },
        );
        if all.iter().any(|l| {
            book.sheet(l.sheet)
                .is_some_and(|s| print_range(s).is_some())
        }) {
            return all;
        }
    }
    out
}

fn rasterize_pdf(
    book: &Workbook,
    prefix: &str,
    pdf_bytes: &[u8],
    sheet_layouts: &[SheetLayout],
    shown: usize,
) -> Result<Vec<ferret_plugin_sdk::ImageFrame>, String> {
    let bytes = Arc::new(pdf_bytes.to_vec());
    let pdf = craft_pdf::open(bytes, None).map_err(|e| format!("Sheet PDF open error: {e}"))?;
    let pages = pdf.pages();
    let count = pages.len().min(shown);
    if count == 0 {
        return Err("No pages to draw".into());
    }
    let labels = page_labels(book, sheet_layouts, count);
    let settings = InterpreterSettings::default();
    let mut frames = draw_pages(prefix, count, |i| {
        let cache = RenderCache::new();
        let page = &pages[i];
        let (width, _) = page.render_dimensions();
        let scale = (SHEET_PAGE_WIDTH / width.max(1.0)).clamp(0.75, 2.5);
        let opts = RasterOptions {
            scale: [scale, scale],
            background: [255, 255, 255, 255],
            ..RasterOptions::default()
        };
        let raster = render_pdf_page(page, &cache, &settings, &opts)
            .map_err(|e| format!("Sheet page {} render error: {e:?}", i + 1))?;
        RgbaImage::from_raw(raster.width, raster.height, raster.bytes().to_vec())
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| "Cannot draw a spreadsheet page".into())
    })?;
    for (frame, label) in frames.iter_mut().zip(labels) {
        frame.label = label;
    }
    Ok(frames)
}

/// With several sheets, the name of each one.
fn page_labels(book: &Workbook, layouts: &[SheetLayout], count: usize) -> Vec<Option<String>> {
    let multi = layouts.len() > 1;
    let mut out = Vec::with_capacity(count);
    for lay in layouts {
        let total = lay.pages.len();
        let name = book.sheet(lay.sheet).map_or("", |s| s.name.as_str());
        for idx in 0..total {
            if out.len() >= count {
                return out;
            }
            out.push(match (multi, total > 1) {
                (true, true) => Some(format!("{name} · {}/{total}", idx + 1)),
                (true, false) => Some(name.to_owned()),
                (false, true) => Some(format!("{}/{total}", idx + 1)),
                (false, false) => None,
            });
        }
    }
    out
}

fn page_texts_of_layouts(
    book: &Workbook,
    sheet_layouts: &[SheetLayout],
    region: &Region,
    shown: usize,
) -> Vec<String> {
    let mut out = Vec::with_capacity(shown);
    for lay in sheet_layouts {
        let Some(sheet) = book.sheet(lay.sheet) else {
            continue;
        };
        for &(rb, cb) in &lay.pages {
            if out.len() >= shown {
                return out;
            }
            let (Some(&(r0, r1)), Some(&(c0, c1))) = (lay.row_bands.get(rb), lay.col_bands.get(cb))
            else {
                out.push(sheet.name.clone());
                continue;
            };
            let mut lines = vec![sheet.name.clone()];
            for row in r0..=r1.min(r0.saturating_add(500)) {
                let mut cells = Vec::new();
                for col in c0..=c1.min(c0.saturating_add(64)) {
                    let t = gridcraft_engine::display::cell_text_in(
                        book,
                        sheet,
                        CellRef { row, col },
                        region,
                    );
                    if !t.is_empty() {
                        cells.push(t);
                    }
                }
                if !cells.is_empty() {
                    lines.push(cells.join("\t"));
                }
            }
            out.push(lines.join("\n"));
        }
    }
    out
}

fn datagrid_blocks(book: &Workbook, indices: &[usize], lang: &str) -> Vec<PreviewBlock> {
    let Some(&si) = indices.first() else {
        return vec![PreviewBlock::note(tr(
            lang,
            "This workbook has no visible sheets.",
            "Este libro no tiene hojas visibles.",
        ))];
    };
    let Some(sheet) = book.sheet(si) else {
        return Vec::new();
    };
    let Some(used) = sheet.used_range() else {
        return vec![
            PreviewBlock::heading(2, &sheet.name),
            PreviewBlock::note(tr(lang, "This sheet is empty.", "Esta hoja está vacía.")),
        ];
    };
    let region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
    let col_end = used.end.col.min(used.start.col + 255);
    let columns: Vec<GridColumn> = (used.start.col..=col_end)
        .map(|col| {
            let header = gridcraft_engine::display::cell_text_in(
                book,
                sheet,
                CellRef {
                    row: used.start.row,
                    col,
                },
                region,
            );
            let title = if header.trim().is_empty() {
                col_letters(col)
            } else {
                header
            };
            let sample_row = (used.start.row + 1).min(used.end.row);
            let sample = gridcraft_engine::display::cell_text_in(
                book,
                sheet,
                CellRef {
                    row: sample_row,
                    col,
                },
                region,
            );
            let number = sample_row > used.start.row
                && !sample.is_empty()
                && sample
                    .trim_matches(['$', '€', '%', ' '])
                    .replace([',', '.'], "")
                    .trim_start_matches(['-', '+'])
                    .chars()
                    .all(|c| c.is_ascii_digit());
            GridColumn { title, number }
        })
        .collect();
    let data_rows = u64::from(used.end.row.saturating_sub(used.start.row));
    if data_rows == 0 {
        return vec![table(book, sheet, region)];
    }
    vec![PreviewBlock::Datagrid {
        id: format!("sheet:{si}"),
        columns,
        rows: data_rows,
        sort: true,
        filter: true,
    }]
}

fn query_sheet(
    path: &Path,
    query: &GridQuery,
    lang: &str,
    cached: &mut Option<CachedBook>,
) -> Result<Response, String> {
    let book = load_workbook(path, lang, cached)?;
    let si = query
        .grid
        .strip_prefix("sheet:")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or_else(|| book.active_sheet());
    let sheet = book.sheet(si).ok_or("Sheet not found")?;
    let Some(used) = sheet.used_range() else {
        return Ok(Response {
            data: Some(GridData::default()),
            ..Default::default()
        });
    };
    let region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
    let col_end = used.end.col.min(used.start.col + 255);
    let first_data_row = used.start.row.saturating_add(1);
    if first_data_row > used.end.row {
        return Ok(Response {
            data: Some(GridData::default()),
            ..Default::default()
        });
    }

    let read = |row| read_grid_row(book, sheet, region, row, used.start.col, col_end);
    let first = usize::try_from(query.first).unwrap_or(usize::MAX);
    let count = query.count as usize;
    let all = first_data_row..=used.end.row;

    // Without a filter or an order, only the rows in sight are read.
    if query.filter.is_none() && query.sort.is_none() {
        return Ok(Response {
            data: Some(GridData {
                total: u64::from(used.end.row - first_data_row + 1),
                rows: all.skip(first).take(count).map(read).collect(),
            }),
            ..Default::default()
        });
    }

    let mut found: Vec<u32> = match &query.filter {
        Some(filter) if !filter.text.is_empty() => {
            let wanted = filter.text.to_lowercase();
            let has = |text: &Option<String>| {
                text.as_ref()
                    .is_some_and(|t| t.to_lowercase().contains(&wanted))
            };
            all.filter(|row| {
                let cells = read(*row);
                match filter.column {
                    Some(c) => cells.get(c).is_some_and(has),
                    None => cells.iter().any(has),
                }
            })
            .collect()
        }
        _ => all.collect(),
    };
    if let Some(sort) = query.sort {
        let col = used
            .start
            .col
            .saturating_add(u32::try_from(sort.column).unwrap_or(u32::MAX));
        let mut keyed: Vec<(SortKey, u32)> = found
            .into_iter()
            .map(|row| (SortKey::of(&sheet.value(CellRef { row, col })), row))
            .collect();
        keyed.sort_by(|(a, _), (b, _)| a.compare(b, sort.descending));
        found = keyed.into_iter().map(|(_, row)| row).collect();
    }
    Ok(Response {
        data: Some(GridData {
            total: found.len() as u64,
            rows: found
                .into_iter()
                .skip(first)
                .take(count)
                .map(read)
                .collect(),
        }),
        ..Default::default()
    })
}

/// What a cell is sorted by: its value, not how it is written, so that `1,200 €` goes after
/// `900 €` and dates go by time.
enum SortKey {
    Number(f64),
    Text(String),
    Empty,
}

impl SortKey {
    fn of(value: &Value) -> Self {
        match value {
            Value::Empty => Self::Empty,
            Value::Number(n) => Self::Number(*n),
            Value::Text(t) if t.is_empty() => Self::Empty,
            Value::Text(t) => Self::Text(t.to_lowercase()),
            Value::Bool(b) => Self::Text(b.to_string()),
            _ => Self::Text(String::new()),
        }
    }

    /// Numbers, then texts, and the empty ones always at the end.
    fn compare(&self, other: &Self, descending: bool) -> Ordering {
        let kind = |k: &Self| match k {
            Self::Number(_) => 0,
            Self::Text(_) => 1,
            Self::Empty => 2,
        };
        let order = match (self, other) {
            (Self::Empty, _) | (_, Self::Empty) => return kind(self).cmp(&kind(other)),
            (Self::Number(a), Self::Number(b)) => a.total_cmp(b),
            (Self::Text(a), Self::Text(b)) => a.cmp(b),
            _ => kind(self).cmp(&kind(other)),
        };
        if descending { order.reverse() } else { order }
    }
}

fn read_grid_row(
    book: &Workbook,
    sheet: &Sheet,
    region: &Region,
    row: u32,
    col_start: u32,
    col_end: u32,
) -> Vec<Option<String>> {
    (col_start..=col_end)
        .map(|col| {
            let text =
                gridcraft_engine::display::cell_text_in(book, sheet, CellRef { row, col }, region);
            (!text.is_empty()).then_some(text)
        })
        .collect()
}

fn col_letters(mut col: u32) -> String {
    let mut chars = Vec::new();
    loop {
        chars.push(char::from(b'A' + (col % 26) as u8));
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    chars.into_iter().rev().collect()
}

/// The slides as they are seen, drawn by the engine of DeckCraft.
fn render_presentation(show: &deckcraft_model::Presentation) -> Result<Response, String> {
    let total = show.slides.len();
    if total == 0 {
        return Ok(Response {
            blocks: vec![PreviewBlock::note("Empty presentation")],
            ..Default::default()
        });
    }
    let scale = (SLIDE_WIDTH / show.slide_size.width.max(1.0)).clamp(0.1, 4.0);
    let frames = draw_pages("slides", total.min(MAX_SLIDES), |i| {
        let options = deckcraft_render::RenderOpts {
            scale,
            ..Default::default()
        };
        let drawn = deckcraft_render::render_slide(show, i, &options);
        RgbaImage::from_raw(drawn.width, drawn.height, drawn.pixels)
            .map(DynamicImage::ImageRgba8)
            .ok_or_else(|| "Cannot draw a slide".into())
    })?;
    let text = show.slides.iter().map(|slide| {
        let mut lines = Vec::new();
        deckcraft_model::walk(&slide.shapes, &mut |shape, _| {
            lines.extend(shape.text.as_ref().map(|t| t.text()));
        });
        lines.push(slide.notes_text());
        lines.retain(|l| !l.trim().is_empty());
        lines.join("\n")
    });
    Ok(Response {
        text: Some(paged_text(text)),
        frames,
        total_pages: u32::try_from(total).ok(),
        ..Default::default()
    })
}

/// Fallback structured tables for each sheet.
fn sheet_tables(book: &Workbook, indices: &[usize], lang: &str) -> Vec<PreviewBlock> {
    let region = region::lookup(if lang == "es" { "es-ES" } else { "en-US" });
    let mut out = Vec::new();
    let total = indices.len();
    for &si in indices.iter().take(MAX_SHEETS) {
        let Some(sheet) = book.sheet(si) else {
            continue;
        };
        out.push(table(book, sheet, region));
        let used = sheet.used_range();
        let (rows, cols) = used.map_or((0, 0), |r| (r.end.row + 1, r.end.col + 1));
        if rows > MAX_ROWS || cols > MAX_COLS {
            out.push(PreviewBlock::note(match lang {
                "es" => format!("La hoja completa tiene {rows} filas y {cols} columnas."),
                _ => format!("The whole sheet has {rows} rows and {cols} columns."),
            }));
        }
    }
    if total > MAX_SHEETS {
        let more = tr(lang, "more sheets", "hojas más");
        out.push(PreviewBlock::note(format!(
            "+ {} {more}",
            total - MAX_SHEETS
        )));
    }
    out
}

fn table(book: &Workbook, sheet: &Sheet, region: &Region) -> PreviewBlock {
    let mut rows: Vec<Vec<String>> = Vec::new();
    if let Some(used) = sheet.used_range() {
        let last = used.end.col.min(used.start.col + MAX_COLS - 1);
        for row in used.start.row..=used.end.row.min(used.start.row + MAX_ROWS - 1) {
            let text = |col| {
                gridcraft_engine::display::cell_text_in(book, sheet, CellRef { row, col }, region)
            };
            rows.push((used.start.col..=last).map(text).collect());
        }
    }
    let headers = if rows.is_empty() {
        Vec::new()
    } else {
        rows.remove(0)
    };
    PreviewBlock::Table {
        title: Some(sheet.name.clone()),
        headers,
        rows,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deckcraft_model::ShapeKind;
    use ferret_plugin_sdk::{GridFilter, GridSort, Host};

    #[test]
    fn renders_odp_slides_visually_with_text() {
        let sample = Path::new("../../e2e/fixtures/sample.odp");
        let bytes = std::fs::read(sample).unwrap();
        let show = odp::open_odp(&bytes).unwrap();
        assert_eq!(show.slides.len(), 2);
        let resp = render_presentation(&show).unwrap();
        assert_eq!(resp.frames.len(), 2);
        assert!(resp.text.as_deref().unwrap().contains("Kiwi slides"));
        assert!(resp.text.as_deref().unwrap().contains("The second one"));
        for f in &resp.frames {
            assert!(f.path.is_file());
            let _ = std::fs::remove_file(&f.path);
        }
    }

    #[test]
    fn renders_spreadsheets_visually_and_queries_datagrid() {
        let sample = Path::new("../../e2e/fixtures/sample.xlsx");
        let mut cached = None;
        let params = Params {
            path: Some(sample.to_path_buf()),
            ferret: Host {
                api: 4,
                capabilities: vec![
                    "controls".into(),
                    "datagrid".into(),
                    "frames".into(),
                    "pages".into(),
                ],
                language: "en".into(),
            },
            ..Default::default()
        };
        let resp = render(sample, &params, &mut cached).unwrap();
        assert!(!resp.frames.is_empty(), "expected visual spreadsheet page");
        assert!(resp.text.as_deref().unwrap().contains("kiwi"));
        assert!(!resp.controls.is_empty());
        for f in &resp.frames {
            let _ = std::fs::remove_file(&f.path);
        }

        // Switch to Table mode (`datagrid`) and run `data/query`.
        let mut table_params = params.clone();
        table_params
            .options
            .insert("view".into(), OptionValue::Text("table".into()));
        let grid_resp = render(sample, &table_params, &mut cached).unwrap();
        assert!(matches!(
            grid_resp.blocks.first(),
            Some(PreviewBlock::Datagrid { .. })
        ));

        let q = GridQuery {
            grid: "sheet:0".into(),
            first: 0,
            count: 10,
            sort: None,
            filter: None,
        };
        let data = query_sheet(sample, &q, "en", &mut cached)
            .unwrap()
            .data
            .unwrap();
        assert_eq!(data.total, 2);
        assert_eq!(data.rows[0][0].as_deref(), Some("kiwi"));
        let mut ask = |sort, filter| {
            let q = GridQuery {
                sort,
                filter,
                ..q.clone()
            };
            let data = query_sheet(sample, &q, "en", &mut cached).unwrap().data;
            let data = data.unwrap();
            let first = data.rows.first().and_then(|r| r[0].clone());
            (data.total, first.unwrap_or_default())
        };
        let by_price = |descending| {
            Some(GridSort {
                column: 1,
                descending,
            })
        };
        let having = |text: &str| {
            Some(GridFilter {
                text: text.into(),
                column: None,
            })
        };
        assert_eq!(ask(by_price(false), None), (2, "apple".into()));
        assert_eq!(ask(by_price(true), None), (2, "kiwi".into()));
        assert_eq!(ask(None, having("APPL")), (1, "apple".into()));
        assert_eq!(ask(by_price(true), having("nothing")), (0, String::new()));
    }

    #[test]
    fn a_pdf_next_to_it() {
        let dir = tempfile::tempdir().unwrap();
        for ext in ["xlsx", "xlsm", "xls", "ods", "pptx", "ppt", "odp"] {
            let file = dir.path().join(format!("{ext}.{ext}"));
            let sample = format!("../../e2e/fixtures/sample.{ext}");
            std::fs::copy(sample, &file).unwrap();
            pdf(&file, "en").unwrap();
            let made = std::fs::read(file.with_extension("pdf")).unwrap();
            let pages = craft_pdf::open(Arc::new(made), None).unwrap().pages().len();
            let slides = !is_workbook(&file);
            assert!(pages >= if slides { 2 } else { 1 }, "{ext}: {pages}");
        }
    }

    #[test]
    fn cells_are_sorted_by_their_value() {
        let mut keys = [
            Value::Empty,
            Value::Text("Zeta".into()),
            Value::Number(1200.0),
            Value::Text("alpha".into()),
            Value::Number(900.0),
        ];
        let mut sorted = |descending| {
            keys.sort_by(|a, b| SortKey::of(a).compare(&SortKey::of(b), descending));
            format!("{keys:?}")
        };
        let up = sorted(false);
        let place = |s: &str, text: &str| s.find(text).unwrap();
        assert!(place(&up, "900") < place(&up, "1200"));
        assert!(place(&up, "1200") < place(&up, "alpha"));
        assert!(place(&up, "alpha") < place(&up, "Zeta"));
        assert!(place(&up, "Zeta") < place(&up, "Empty"));
        let down = sorted(true);
        assert!(place(&down, "1200") < place(&down, "900"));
        assert!(place(&down, "900") < place(&down, "Empty"));
    }

    /// The master page, the styles with the same name in both files, a turn and a table.
    #[test]
    fn odp_is_drawn_as_libreoffice_writes_it() {
        let spaces = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
            xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
            xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"
            xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
            xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0""#;
        let styles = format!(
            r##"<office:document-styles {spaces}>
            <style:page-layout style:name="Notes"><style:page-layout-properties fo:page-width="21cm" fo:page-height="29.7cm"/></style:page-layout>
            <style:page-layout style:name="Wide"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout>
            <draw:fill-image draw:name="paper" xlink:href="Pictures/paper.svg"/>
            <style:style style:name="dp1"><style:drawing-page-properties draw:fill="bitmap" draw:fill-image-name="paper"/></style:style>
            <style:style style:name="gr1"><style:graphic-properties draw:stroke="none" draw:fill="solid" draw:fill-color="#ff0000"/></style:style>
            <style:master-page style:name="M" style:page-layout-name="Wide" draw:style-name="dp1">
            <draw:polygon draw:style-name="gr1" svg:x="0cm" svg:y="0cm" svg:width="7cm" svg:height="7cm" svg:viewBox="0 0 10 10" draw:points="0,0 10,0 0,10"/>
            <draw:frame presentation:class="title" svg:x="0cm" svg:y="0cm" svg:width="9cm" svg:height="9cm"><draw:text-box><text:p>Click here</text:p></draw:text-box></draw:frame>
            </style:master-page></office:document-styles>"##
        );
        let content = format!(
            r##"<office:document-content {spaces}>
            <style:style style:name="gr1"><style:graphic-properties draw:stroke="none" draw:fill="solid" draw:fill-color="#0000ff"/></style:style>
            <office:presentation><draw:page draw:name="p" draw:master-page-name="M">
            <draw:rect draw:style-name="gr1" svg:width="4cm" svg:height="2cm" draw:transform="rotate (1.5707963267949) translate (20cm 10cm)"/>
            <draw:frame svg:x="8cm" svg:y="2cm" svg:width="8cm" svg:height="3cm"><table:table><table:table-column table:number-columns-repeated="2"/>
            <table:table-row><table:table-cell table:number-columns-spanned="2"><text:p>Fruit</text:p></table:table-cell><table:covered-table-cell/></table:table-row>
            <table:table-row><table:table-cell><text:p>kiwi</text:p></table:table-cell><table:table-cell><text:p>3</text:p></table:table-cell></table:table-row>
            </table:table></draw:frame></draw:page></office:presentation></office:document-content>"##
        );
        let paper = r##"<svg xmlns="http://www.w3.org/2000/svg" width="28" height="16"><rect width="28" height="16" fill="#00ff00"/></svg>"##;
        let bytes = packed(&[
            ("styles.xml", &styles),
            ("content.xml", &content),
            ("Pictures/paper.svg", paper),
        ]);
        let show = odp::open_odp(&bytes).unwrap();
        assert!((show.slide_size.width / show.slide_size.height - 28.0 / 15.75).abs() < 0.01);
        assert_eq!(
            show.slides[0].shapes.len(),
            3,
            "the title of the master is not a drawing"
        );
        let drawn = deckcraft_render::render_slide(&show, 0, &Default::default());
        let (w, h) = (f64::from(drawn.width), f64::from(drawn.height));
        // In centimetres.
        let at = |x: f64, y: f64| {
            let (x, y) = ((x / 28.0 * w) as usize, (y / 15.75 * h) as usize);
            let i = (y * drawn.width as usize + x) * 4;
            [drawn.pixels[i], drawn.pixels[i + 1], drawn.pixels[i + 2]]
        };
        assert_eq!(at(1.0, 1.0), [255, 0, 0], "the drawing of the master");
        assert_eq!(at(6.0, 6.0), [0, 255, 0], "its background");
        // Standing up, from 6 to 10.
        assert_eq!(at(21.0, 6.5), [0, 0, 255], "the turned box");
        assert_eq!(at(23.0, 9.0), [0, 255, 0], "where it is not");
        let ShapeKind::Table(table) = &show.slides[0].shapes[2].kind else {
            panic!("not a table");
        };
        assert_eq!((table.rows.len(), table.cols.len()), (2, 2));
        assert!(table.rows[0].cells[1].h_merge);
        assert_eq!(table.rows[1].cells[0].text.text(), "kiwi");
    }

    fn packed(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut zip, body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn odp_keeps_what_is_in_groups_and_out_of_the_slide() {
        let page = r##"<draw:page draw:name="p"><draw:g><draw:g>
            <draw:custom-shape svg:x="-1cm" svg:y="2cm" svg:width="4cm" svg:height="3cm"><text:p>Deep</text:p>
            <draw:enhanced-geometry draw:type="ellipse"/></draw:custom-shape></draw:g></draw:g></draw:page>"##;
        let xml = format!(
            r##"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
            xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
            xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0">
            <style:style style:name="a"><style:graphic-properties draw:fill-color="#é1234"/></style:style><office:presentation>{page}</office:presentation></office:document-content>"##
        );
        let bytes = packed(&[("content.xml", &xml)]);
        let show = odp::open_odp(&bytes).unwrap();
        let shape = &show.slides[0].shapes[0];
        assert!(shape.xfrm.unwrap().rect().x0 < 0.0);
        assert_eq!(shape.geom.preset_name(), Some("ellipse"));
    }

    #[test]
    fn parses_odf_lengths() {
        assert!((odp::parse_length_pt("2.54cm").unwrap() - 72.0).abs() < 0.01);
        assert!((odp::parse_length_pt("1in").unwrap() - 72.0).abs() < 0.01);
        assert!((odp::parse_length_pt("18pt").unwrap() - 18.0).abs() < 0.01);
    }
}
