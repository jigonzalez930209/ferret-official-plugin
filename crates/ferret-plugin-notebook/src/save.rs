//! The notebook as a page, as Markdown or as only its code.
use std::fmt::Write as _;
use std::path::Path;

use base64::Engine as _;
use ferret_plugin_sdk::{Params, Response, free_name, save_new, tr};

use crate::outputs::Output;
use crate::{Kind, Notebook, read};

pub fn run(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let [path] = params.paths.as_slice() else {
        return Err(tr(lang, "Choose one notebook", "Elige un cuaderno").into());
    };
    let nb = read(path)?;
    let title = path.file_stem().unwrap_or_default().to_string_lossy();
    let (extension, text) = match params.action.as_str() {
        "html" => ("html", page(&nb, &title)),
        "md" => ("md", markdown(&nb, path)?),
        "code" => (nb.extension.as_str(), code(&nb)),
        other => return Err(format!("Unknown action: {other}")),
    };
    let to = free_name(&path.with_extension(extension));
    save_new(&to, text.as_bytes())?;
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    Ok(Response {
        message: Some(format!("{} {name}", tr(lang, "Saved as", "Guardado como"))),
        refresh: true,
        ..Default::default()
    })
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Everything in one file. Nothing of it runs nor asks for anything to the internet.
fn page(nb: &Notebook, title: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, html::push_html};
    let mut out = format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\">\
        <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data:; \
        style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\">\
        <meta name=\"viewport\" content=\"width=device-width\"><title>{}</title><style>\
        body{{max-width:56rem;margin:2rem auto;padding:0 1rem;font:16px/1.55 system-ui,sans-serif;\
        color:#1f2328;background:#fff}}pre{{padding:.8rem;overflow:auto;border-radius:6px;\
        background:#f6f8fa;font:13px/1.45 ui-monospace,monospace}}pre.out{{background:none;\
        border-left:3px solid #d0d7de;border-radius:0}}img{{max-width:100%}}\
        table{{border-collapse:collapse;display:block;overflow:auto;font-size:14px}}\
        td,th{{border:1px solid #d0d7de;padding:.3rem .6rem;text-align:left}}</style></head><body>\n",
        escaped(title)
    );
    for cell in &nb.cells {
        match cell.kind {
            Kind::Markdown => {
                // Tags written by hand stay as text: they could be anything.
                let events = Parser::new_ext(&cell.source, Options::all()).map(|e| match e {
                    Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
                    other => other,
                });
                push_html(&mut out, events);
            }
            _ => {
                let _ = writeln!(out, "<pre>{}</pre>", escaped(&cell.source));
            }
        }
        for output in &cell.outputs {
            let _ = match output {
                Output::Text(text) => {
                    writeln!(out, "<pre class=\"out\">{}</pre>", escaped(text))
                }
                Output::Picture(p) => {
                    let bytes = base64::engine::general_purpose::STANDARD.encode(&p.bytes);
                    let kind = p.mime;
                    writeln!(
                        out,
                        "<p><img alt=\"\" src=\"data:{kind};base64,{bytes}\"></p>"
                    )
                }
                Output::Table { headers, rows } => {
                    let line = |tag: &str, cells: &[String]| {
                        let cells = cells
                            .iter()
                            .map(|c| format!("<{tag}>{}</{tag}>", escaped(c)));
                        format!("<tr>{}</tr>\n", cells.collect::<String>())
                    };
                    out.push_str("<table>\n");
                    if !headers.is_empty() {
                        out.push_str(&line("th", headers));
                    }
                    rows.iter().for_each(|r| out.push_str(&line("td", r)));
                    writeln!(out, "</table>")
                }
            };
        }
    }
    out.push_str("</body></html>\n");
    out
}

/// A fence longer than those inside.
fn fenced(out: &mut String, language: &str, text: &str) {
    let mut fence = String::from("```");
    while text.contains(&fence) {
        fence.push('`');
    }
    let _ = writeln!(out, "{fence}{language}\n{}\n{fence}\n", text.trim_end());
}

/// Its pictures go in a folder next to it.
fn markdown(nb: &Notebook, path: &Path) -> Result<String, String> {
    let mut out = String::new();
    let mut folder = None;
    let mut count = 0;
    for cell in &nb.cells {
        match cell.kind {
            Kind::Markdown => {
                let _ = writeln!(out, "{}\n", cell.source.trim_end());
            }
            Kind::Code => fenced(&mut out, &nb.language.to_lowercase(), &cell.source),
            Kind::Raw => fenced(&mut out, "", &cell.source),
        }
        for output in &cell.outputs {
            match output {
                Output::Text(text) => fenced(&mut out, "", text),
                Output::Table { headers, rows } => {
                    let wide = rows.iter().map(Vec::len).max().unwrap_or(0);
                    let wide = wide.max(headers.len());
                    let mut line = |cells: &[String]| {
                        let cell = |i| cells.get(i).map_or("", String::as_str);
                        let cells = (0..wide).map(|i| cell(i).replace('|', "\\|"));
                        let cells: Vec<_> = cells.collect();
                        let _ = writeln!(out, "| {} |", cells.join(" | "));
                    };
                    line(headers);
                    line(&vec!["---".to_owned(); wide]);
                    rows.iter().for_each(|r| line(r));
                    out.push('\n');
                }
                Output::Picture(picture) => {
                    if folder.is_none() {
                        let name = path.file_stem().unwrap_or_default().to_string_lossy();
                        let new = free_name(&path.with_file_name(format!("{name} files")));
                        std::fs::create_dir(&new).map_err(|e| e.to_string())?;
                        folder = Some(new);
                    }
                    if let Some(folder) = &folder {
                        count += 1;
                        let name = format!("{count}.{}", picture.extension);
                        save_new(&folder.join(&name), &picture.bytes)?;
                        let folder = folder.file_name().unwrap_or_default().to_string_lossy();
                        let _ = writeln!(out, "![](<{folder}/{name}>)\n");
                    }
                }
            }
        }
    }
    Ok(out)
}

/// With the marks that Jupyter, VS Code and Spyder know, to go back to a notebook.
fn code(nb: &Notebook) -> String {
    let mark = match nb.language.to_lowercase().as_str() {
        "javascript" | "typescript" | "rust" | "c++" | "c" | "java" | "scala" | "kotlin" | "go"
        | "c#" | "csharp" | "swift" | "php" => "//",
        "sql" | "haskell" | "lua" => "--",
        "matlab" => "%",
        _ => "#",
    };
    let mut out = String::new();
    for cell in &nb.cells {
        let kind = match cell.kind {
            Kind::Markdown => " [markdown]",
            Kind::Code => "",
            Kind::Raw => " [raw]",
        };
        let _ = writeln!(out, "{mark} %%{kind}");
        for line in cell.source.lines() {
            let _ = match cell.kind {
                Kind::Code => writeln!(out, "{line}"),
                _ => writeln!(out, "{}", format!("{mark} {line}").trim_end()),
            };
        }
        out.push('\n');
    }
    out
}
