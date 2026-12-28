#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod check;
mod order;
mod parts;
#[cfg(test)]
mod tests;

use std::fs::File;
use std::path::Path;

use ferret_plugin_sdk::{
    Control, ControlKind, ControlOption, OptionValue, Params, PreviewBlock, Response, StyledSpan,
    free_name, read_limited, run_plugin, save_new, tr,
};
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use crate::check::Mistake;
use crate::parts::Parts;

/// Bytes of a line that are shown.
const LONGEST: usize = 4000;
const MAX_ORDERED: u64 = 64 * 1024 * 1024;

fn main() {
    run_plugin(&["preview/render", "action/run"], |method, params| {
        if method == "preview/render" {
            return render(params);
        }
        let lang = params.ferret.language.as_str();
        let [path] = params.paths.as_slice() else {
            return Err(tr(lang, "Select only one file", "Selecciona un solo archivo").into());
        };
        save(path, &params.action, lang)
    });
}

fn render(params: &Params) -> Result<Response, String> {
    let path = params.path.as_deref().ok_or("Missing params.path")?;
    let lang = params.ferret.language.as_str();
    let mut file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let parts = Parts::of(&mut file).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let chosen = params.options.get("part").and_then(OptionValue::as_str);
    let chosen = chosen.and_then(|id| id.parse().ok()).unwrap_or(0);
    let part = parts.read(&mut file, chosen)?;
    let mistake = check::first(path, &mut file);

    let mut blocks = Vec::new();
    if let Some(mistake) = &mistake {
        blocks.push(PreviewBlock::note(mistake.say(lang)));
    }
    let (code, long) = highlight(path, &part, params.dark, mistake.as_ref());
    blocks.push(code);
    if long {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "The longest lines are cut.",
            "Las líneas más largas están cortadas.",
        )));
    }
    if part.cut {
        blocks.push(PreviewBlock::note(tr(
            lang,
            "Its lines are too long to show them all.",
            "Sus líneas son demasiado largas para verlas todas.",
        )));
    } else if part.first + part.count < parts.lines && !params.ferret.can("controls") {
        let first = tr(
            lang,
            "Only the first lines are shown:",
            "Solo se ven las primeras líneas:",
        );
        blocks.push(PreviewBlock::note(format!("{first} {}", part.count)));
    }
    Ok(Response {
        blocks,
        controls: list(&parts, chosen, lang).into_iter().collect(),
        ..Default::default()
    })
}

/// The list to go to another part, when there is more than one.
fn list(parts: &Parts, chosen: usize, lang: &str) -> Option<Control> {
    if parts.starts.len() < 2 {
        return None;
    }
    let options = parts.starts.iter().enumerate().map(|(i, start)| {
        let end = parts.starts.get(i + 1).map_or(parts.lines, |s| s.line);
        ControlOption {
            id: i.to_string(),
            label: format!("{} – {end}", start.line + 1),
            labels: Default::default(),
        }
    });
    Some(Control {
        id: "part".into(),
        kind: ControlKind::Choice,
        label: tr(lang, "Lines", "Líneas").into(),
        labels: Default::default(),
        options: options.collect(),
        value: Some(OptionValue::Text(chosen.to_string())),
    })
}

fn syntax<'a>(set: &'a SyntaxSet, path: &Path, source: &str) -> &'a SyntaxReference {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    set.find_syntax_by_extension(ext)
        .or_else(|| set.find_syntax_by_extension(&name.to_ascii_lowercase()))
        .or_else(|| set.find_syntax_by_first_line(source.lines().next()?))
        .unwrap_or_else(|| set.find_syntax_plain_text())
}

fn highlight(
    path: &Path,
    part: &parts::Part,
    dark: bool,
    mistake: Option<&Mistake>,
) -> (PreviewBlock, bool) {
    let set = two_face::syntax::extra_newlines();
    let themes = ThemeSet::load_defaults();
    let name = if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    };
    let theme = themes
        .themes
        .get(name)
        .or_else(|| themes.themes.values().next());
    let syntax = syntax(&set, path, &part.text);
    let mut painter = theme.map(|t| HighlightLines::new(syntax, t));
    let mut long = false;
    let mut lines = Vec::new();
    for (i, whole) in LinesWithEndings::from(&part.text).enumerate() {
        let line = if whole.len() > LONGEST {
            &whole[..whole.floor_char_boundary(LONGEST)]
        } else {
            whole
        };
        let painted = painter
            .as_mut()
            .and_then(|p| p.highlight_line(line, &set).ok());
        // The lines before only tell whether the part begins inside a comment.
        if i < part.before {
            continue;
        }
        long |= line.len() < whole.len();
        let plain = line.trim_end_matches(['\r', '\n']);
        let mut spans: Vec<StyledSpan> = match painted {
            Some(ranges) => ranges.into_iter().filter_map(span).collect(),
            None => vec![StyledSpan::plain(plain)],
        };
        if line.len() < whole.len() {
            spans.push(StyledSpan::plain("…"));
        }
        if mistake.is_some_and(|m| m.line == part.first + i - part.before + 1) {
            spans.iter_mut().for_each(|s| s.highlight = true);
        }
        lines.push(spans);
    }
    let language = Some(syntax.name.clone());
    (PreviewBlock::Code { language, lines }, long)
}

fn span((style, text): (syntect::highlighting::Style, &str)) -> Option<StyledSpan> {
    let text = text.trim_end_matches(['\r', '\n']);
    let c = style.foreground;
    (!text.is_empty()).then(|| StyledSpan {
        color: Some(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)),
        bold: style.font_style.contains(FontStyle::BOLD),
        italic: style.font_style.contains(FontStyle::ITALIC),
        ..StyledSpan::plain(text)
    })
}

/// Saves a copy with each thing in its line, or all in the least room.
fn save(path: &Path, action: &str, lang: &str) -> Result<Response, String> {
    let word = match action {
        "format" => tr(lang, "in order", "ordenado"),
        "minify" => tr(lang, "without spaces", "sin espacios"),
        other => return Err(format!("Unknown action: {other}")),
    };
    let file = File::open(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let bytes = read_limited(file, MAX_ORDERED, "This file")?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| {
            tr(
                lang,
                "Only files in UTF-8 can be put in order",
                "Solo se pueden ordenar archivos en UTF-8",
            )
        })?
        .trim_start_matches('\u{feff}');
    let kind = check::kind(path);
    if let Some(mistake) = kind.and_then(|k| check::text(k, text)) {
        return Err(mistake.say(lang));
    }
    let indent = action == "format";
    let done = match kind {
        Some(check::Kind::Json) => order::json(text, indent),
        Some(check::Kind::Xml) => order::xml(text, indent)?,
        _ => return Err(format!("Cannot put {} in order", path.display())),
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let to = free_name(&path.with_file_name(format!("{stem} - {word}.{ext}")));
    save_new(&to, done.as_bytes())?;
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
        ..Default::default()
    })
}
