#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! Where a picture, a video or a sound comes from: its Content Credentials (C2PA), checked
//! on the computer, and the labels that programs leave in it.
mod audit;
mod labels;

use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use c2pa::assertions::Actions;
use c2pa::{Context, Error, Manifest, Reader, ValidationState};
use ferret_plugin_sdk::{PreviewBlock, Response, StyledSpan, run_plugin, tr};

/// The companies that may sign, by the C2PA. See `trust/README.md`.
const SIGNERS: &str = include_str!("../trust/C2PA-TRUST-LIST.pem");
const CLOCKS: &str = include_str!("../trust/C2PA-TSA-TRUST-LIST.pem");
const LIST_DATE: &str = "2026-12-22";
const MAX_STEPS: usize = 30;

fn main() {
    run_plugin(&["action/run"], |_, params| match params.action.as_str() {
        "origin" => match params.paths.as_slice() {
            [path] => origin(path, &params.ferret.language),
            several => audit::run(several, &params.ferret),
        },
        "folder" => audit::run(&params.paths, &params.ferret),
        other => Err(format!("Unknown action: {other}")),
    });
}

fn origin(path: &Path, lang: &str) -> Result<Response, String> {
    let fail = |e: String| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(|e| fail(e.to_string()))?;
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let mut blocks = Vec::new();
    match read(&ext.to_lowercase(), file) {
        Ok(found) => credentials(&found, lang, &mut blocks),
        Err(Error::JumbfNotFound | Error::UnsupportedType) => none(lang, &mut blocks),
        Err(Error::InvalidAsset(_)) => {
            let title = tr(
                lang,
                "The file is damaged: its credentials cannot be looked for",
                "El archivo está dañado: no se pueden buscar sus credenciales",
            );
            blocks.push(verdict(GRAY, title));
        }
        // They are kept in the site of who made it: Ferret does not go to look for them.
        Err(Error::RemoteManifestUrl(url)) => {
            blocks.push(verdict(
                BLUE,
                tr(
                    lang,
                    "Its credentials are on the Internet",
                    "Sus credenciales están en internet",
                ),
            ));
            blocks.push(PreviewBlock::text(url));
        }
        Err(e) => {
            let title = tr(
                lang,
                "It has credentials, but they are damaged",
                "Tiene credenciales, pero están dañadas",
            );
            blocks.push(verdict(RED, title));
            blocks.push(PreviewBlock::note(e.to_string()));
        }
    }
    let labels = labels::find(path, lang).map_err(|e| fail(e.to_string()))?;
    if !labels.is_empty() {
        let title = tr(
            lang,
            "Labels inside the file",
            "Etiquetas dentro del archivo",
        );
        blocks.push(PreviewBlock::heading(3, title));
        blocks.extend(labels.into_iter().map(item));
        blocks.push(PreviewBlock::note(tr(
            lang,
            "Labels are not signed: anybody can write, change or remove them.",
            "Las etiquetas no van firmadas: cualquiera puede escribirlas, cambiarlas o quitarlas.",
        )));
    }
    Ok(Response {
        blocks,
        ..Default::default()
    })
}

fn read(ext: &str, file: File) -> Result<Reader, Error> {
    // The lists of who may sign are read only once: it is what takes the longest.
    static LISTS: Mutex<Option<Arc<Context>>> = Mutex::new(None);
    let mut lists = LISTS.lock().unwrap_or_else(PoisonError::into_inner);
    let context = match &*lists {
        Some(context) => context.clone(),
        None => lists.insert(Arc::new(context()?)).clone(),
    };
    drop(lists);
    Reader::from_shared_context(&context).with_stream(ext, BufReader::new(file))
}

fn context() -> Result<Context, Error> {
    let settings = serde_json::json!({
        "trust": { "anchors": [
            { "trust_anchors": SIGNERS, "trust_kind": "manifest", "trust_uri": "https://c2pa.org/trust-list" },
            { "trust_anchors": CLOCKS, "trust_kind": "tsa", "trust_uri": "https://c2pa.org/tsa-trust-list" },
        ]},
        "verify": { "remote_manifest_fetch": false, "ocsp_fetch": false },
    });
    Context::new().with_settings(settings)
}

const GREEN: &str = "#2ea043";
const YELLOW: &str = "#c98a00";
const RED: &str = "#e5484d";
const BLUE: &str = "#3b82f6";
const GRAY: &str = "#808890";

/// What was found, in one line. The letters of Ferret have no colored circles (emoji).
fn verdict(color: &str, title: &str) -> PreviewBlock {
    PreviewBlock::Paragraph {
        spans: vec![StyledSpan {
            text: format!("● {title}"),
            color: Some(color.into()),
            bold: true,
            ..Default::default()
        }],
    }
}

fn none(lang: &str, blocks: &mut Vec<PreviewBlock>) {
    blocks.push(verdict(
        GRAY,
        tr(
            lang,
            "It has no Content Credentials",
            "No tiene credenciales de contenido",
        ),
    ));
    blocks.push(PreviewBlock::text(tr(
        lang,
        "This proves nothing, neither that it is real nor that it is not: most files have none, and messaging apps and social networks remove them.",
        "Esto no demuestra nada, ni que sea real ni que no lo sea: casi ningún archivo las tiene, y las apps de mensajería y las redes sociales las quitan.",
    )));
}

fn credentials(found: &Reader, lang: &str, blocks: &mut Vec<PreviewBlock>) {
    let state = found.validation_state();
    let (color, title, meaning) = match state {
        ValidationState::Trusted => (
            GREEN,
            tr(
                lang,
                "Signed, and unchanged since then",
                "Firmado, y sin cambios desde entonces",
            ),
            tr(
                lang,
                "Who signs is on the official C2PA list. The signature says who tells this story, not that the story is true.",
                "Quien firma está en la lista oficial de C2PA. La firma dice quién cuenta esta historia, no que la historia sea cierta.",
            ),
        ),
        ValidationState::Valid => (
            YELLOW,
            tr(
                lang,
                "Unchanged since it was signed, but by someone unknown",
                "Sin cambios desde que se firmó, pero por alguien desconocido",
            ),
            tr(
                lang,
                "Who signs is not on the official C2PA list: anybody can make a signature with any name.",
                "Quien firma no está en la lista oficial de C2PA: cualquiera puede hacerse una firma con cualquier nombre.",
            ),
        ),
        ValidationState::Invalid => (
            RED,
            tr(lang, "The signature is not valid", "La firma no es válida"),
            tr(
                lang,
                "The file changed after it was signed, or its credentials were touched. Do not trust what they say.",
                "El archivo cambió después de firmarse, o alguien tocó sus credenciales. No te fíes de lo que dicen.",
            ),
        ),
    };
    blocks.push(verdict(color, title));
    blocks.push(PreviewBlock::text(meaning));
    if state == ValidationState::Invalid {
        let mut why: Vec<_> = found
            .validation_status()
            .unwrap_or_default()
            .iter()
            .map(|s| s.explanation().unwrap_or_else(|| s.code()).to_owned())
            .collect();
        why.dedup();
        blocks.extend(why.into_iter().take(5).map(PreviewBlock::note));
    }
    let Some(manifest) = found.active_manifest() else {
        return;
    };
    let mut field = |en, es, value: Option<String>| {
        if let Some(v) = value.filter(|v| !v.trim().is_empty()) {
            blocks.push(PreviewBlock::field(tr(lang, en, es), v));
        }
    };
    field("Signed by", "Firmado por", manifest.issuer());
    field("Date", "Fecha", manifest.time());
    field("Program", "Programa", maker(manifest));
    field("Title", "Título", manifest.title().map(ToOwned::to_owned));

    if let Some(actions) = actions(manifest) {
        let steps = actions.actions();
        let kind = kind(&actions, lang);
        if let Some(kind) = kind {
            blocks.push(PreviewBlock::field(tr(lang, "What it is", "Qué es"), kind));
        }
        if !steps.is_empty() {
            let title = tr(lang, "What was done to it", "Qué se le hizo");
            blocks.push(PreviewBlock::heading(3, title));
        }
        let shown = steps.iter().take(MAX_STEPS).map(|a| {
            let what = step(a.action(), lang);
            match a.when().or(a.description()) {
                Some(more) => format!("{what} · {more}"),
                None => what,
            }
        });
        blocks.extend(shown.map(item));
    }
    let parts = manifest.ingredients();
    if !parts.is_empty() {
        let title = tr(lang, "What it was made with", "Con qué se hizo");
        blocks.push(PreviewBlock::heading(3, title));
        for part in parts.iter().take(MAX_STEPS) {
            let name = part.title().unwrap_or("—");
            let signed = part
                .active_manifest()
                .and_then(|m| found.get_manifest(m))
                .and_then(Manifest::issuer);
            blocks.push(item(match signed {
                Some(by) => format!("{name} · {} {by}", tr(lang, "signed by", "firmado por")),
                None => name.to_owned(),
            }));
        }
    }
    let list = match lang {
        "es" => format!(
            "Comprobado en tu equipo con la lista oficial del {LIST_DATE}, sin conectarse a internet."
        ),
        _ => format!(
            "Checked on your computer with the official list of {LIST_DATE}, without going online."
        ),
    };
    blocks.push(PreviewBlock::note(list));
}

/// The program that made it.
fn maker(manifest: &Manifest) -> Option<String> {
    let info = manifest.claim_generator_info.iter().flatten().next();
    let own = info.map(|i| match &i.version {
        Some(version) => format!("{} {version}", i.name),
        None => i.name.clone(),
    });
    own.or_else(|| manifest.claim_generator().map(ToOwned::to_owned))
}

fn actions(manifest: &Manifest) -> Option<Actions> {
    let find = |name| manifest.find_assertion::<Actions>(name).ok();
    find("c2pa.actions").or_else(|| find("c2pa.actions.v2"))
}

/// Whether it is a photo, made by artificial intelligence…
fn kind(actions: &Actions, lang: &str) -> Option<String> {
    let all = actions.actions().iter().filter_map(|a| a.source_type());
    all.filter_map(|k| serde_json::to_value(k).ok())
        .find_map(|k| labels::source(k.as_str()?, lang))
}

/// The usual actions of the C2PA, in words.
fn step(action: &str, lang: &str) -> String {
    let (en, es) = match action {
        "c2pa.created" => ("Created", "Creado"),
        "c2pa.opened" => ("Opened to edit it", "Abierto para editarlo"),
        "c2pa.edited" | "c2pa.edited.metadata" => ("Edited", "Editado"),
        "c2pa.color_adjustments" | "c2pa.adjustedColor" => ("Colours changed", "Colores cambiados"),
        "c2pa.cropped" => ("Cropped", "Recortado"),
        "c2pa.resized" | "c2pa.resized.proportional" => ("Resized", "Cambiado de tamaño"),
        "c2pa.orientation" => ("Turned", "Girado"),
        "c2pa.filtered" => ("Filters applied", "Filtros aplicados"),
        "c2pa.drawing" => ("Drawn on", "Dibujado encima"),
        "c2pa.placed" => ("Something else placed in it", "Se le puso otra cosa"),
        "c2pa.removed" => ("Something removed", "Se le quitó algo"),
        "c2pa.converted" | "c2pa.transcoded" | "c2pa.repackaged" => {
            ("Saved in another format", "Guardado en otro formato")
        }
        "c2pa.published" => ("Published", "Publicado"),
        "c2pa.redacted" => (
            "Part of its history removed",
            "Se quitó parte de su historia",
        ),
        "c2pa.watermarked" | "c2pa.watermarked.bound" | "c2pa.watermarked.unbound" => {
            ("Watermarked", "Con marca de agua")
        }
        "c2pa.unknown" => ("Something not told", "Algo que no se cuenta"),
        other => return other.to_owned(),
    };
    tr(lang, en, es).into()
}

fn item(text: String) -> PreviewBlock {
    PreviewBlock::Item {
        ordered: false,
        index: None,
        checked: None,
        spans: vec![ferret_plugin_sdk::StyledSpan::plain(text)],
        depth: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNED: &[u8] = include_bytes!("../tests/signed.jpg");

    fn ask(name: &str, body: &[u8]) -> String {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(name);
        std::fs::write(&file, body).unwrap();
        format!("{:?}", origin(&file, "en").unwrap().blocks)
    }

    #[test]
    fn a_signature_of_nobody_known_is_not_trusted() {
        let shown = ask("a.jpg", SIGNED);
        assert!(
            shown.contains("by someone unknown") && shown.contains("C2PA Test Signing Cert"),
            "{shown}"
        );
        assert!(shown.contains("What was done to it"), "{shown}");
    }

    #[test]
    fn a_picture_touched_after_signing_is_told() {
        let mut body = SIGNED.to_vec();
        let near_the_end = body.len() - 2000;
        body[near_the_end] ^= 0x55;
        assert!(ask("a.jpg", &body).contains("not valid"));
    }

    #[test]
    fn without_credentials_nothing_is_proved() {
        let png = include_bytes!("../../ferret-plugin-ocr/tests/ticket.png");
        let shown = ask("a.png", png);
        assert!(
            shown.contains("no Content Credentials") && shown.contains("proves nothing"),
            "{shown}"
        );
        assert!(!shown.contains("Labels"), "{shown}");
        assert!(ask("a.png", b"\x89PNG\r\n\x1a\n").contains("damaged"));
    }

    #[test]
    fn both_lists_can_be_read() {
        // A list that cannot be read is an error for every file.
        let file = tempfile::tempfile().unwrap();
        assert!(matches!(
            read("jpg", file),
            Err(Error::JumbfNotFound | Error::UnsupportedType | Error::InvalidAsset(_))
        ));
    }
}
