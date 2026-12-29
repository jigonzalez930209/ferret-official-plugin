#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! Sends files to a phone or another computer on the same network, in the way of
//! LocalSend (protocol 2): the other device needs that app, or any other that speaks it.
//! It receives them too, as a listener, and from any browser. Nothing goes to the internet.
mod devices;
mod drop;
mod files;
mod http;
mod identity;
mod receive;
#[cfg(test)]
mod tests;
mod told;
mod web;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use devices::Device;
use ferret_plugin_sdk::{
    Choice, Host, Params, PreviewBlock, Response, human_size, run_plugin_that_listens, tr, trn,
};
use files::Item;
use http::{Answer, Body, Fault, escape};
use serde::Deserialize;

/// Somebody has to take the phone and accept.
const ACCEPT: Duration = Duration::from_secs(300);
const CONNECT: Duration = Duration::from_secs(5);

fn main() {
    run_plugin_that_listens(&["action/run"], |_, params| run(params), receive::run);
}

fn run(params: &Params) -> Result<Response, String> {
    let host = &params.ferret;
    let lang = host.language.as_str();
    let input = params.input.as_deref().unwrap_or_default().trim();
    match params.action.as_str() {
        "send" => {
            let items = chosen(&params.paths, lang)?;
            let searching = || {
                let what = tr(lang, "Looking for devices", "Buscando dispositivos");
                host.progress(None, what);
            };
            Ok(list(&devices::search(&searching)?, &items, lang))
        }
        "address" => {
            let items = chosen(&params.paths, lang)?;
            let address = devices::address(input).ok_or_else(|| {
                tr(
                    lang,
                    "That is not an address of this network. They are like 192.168.1.20",
                    "Eso no es una dirección de esta red. Son como 192.168.1.20",
                )
            })?;
            let us = devices::ourselves(devices::PORT)?;
            let device = devices::ask(address, &us, CONNECT).ok_or_else(|| {
                format!(
                    "{address}: {}",
                    tr(lang, "nobody answers there", "ahí no contesta nadie")
                )
            })?;
            Ok(list(&[device], &items, lang))
        }
        "qr" => drop::show(params),
        "log" => Ok(drop::log(lang)),
        "to" | "to-pin" => {
            let target = params.target.as_deref().unwrap_or_default();
            let device: Device = serde_json::from_str(target).map_err(|e| e.to_string())?;
            if !devices::near(device.address.ip()) {
                return Err("The device is not on this network".into());
            }
            send(&device, &chosen(&params.paths, lang)?, input, host)
        }
        other => Err(format!("Unknown action: {other}")),
    }
}

fn chosen(paths: &[PathBuf], lang: &str) -> Result<Vec<Item>, String> {
    let items = files::all(paths)?;
    if items.is_empty() {
        return Err(tr(
            lang,
            "There are no files to send",
            "No hay archivos que enviar",
        )
        .into());
    }
    Ok(items)
}

fn count(items: &[Item], lang: &str) -> String {
    let files = trn(
        lang,
        items.len(),
        ("file", "files"),
        ("archivo", "archivos"),
    );
    format!(
        "{files}, {}",
        human_size(items.iter().map(|i| i.size).sum())
    )
}

fn list(devices: &[Device], items: &[Item], lang: &str) -> Response {
    let what = [PreviewBlock::field(
        tr(lang, "To send", "Para enviar"),
        count(items, lang),
    )];
    let mut blocks = what.to_vec();
    if devices.is_empty() {
        blocks.push(PreviewBlock::text(tr(
            lang,
            "No device answers. On the other one, check that:",
            "No contesta ningún dispositivo. En el otro, comprueba que:",
        )));
        for (en, es) in [
            (
                "LocalSend is installed and open. It is free, for phones and computers: localsend.org",
                "LocalSend está instalado y abierto. Es gratuito, para móviles y ordenadores: localsend.org",
            ),
            (
                "It is on the same network as this computer, and not on mobile data or a guest Wi-Fi.",
                "Está en la misma red que este ordenador, y no con datos móviles ni en un Wi-Fi de invitados.",
            ),
            (
                "Its address, which LocalSend shows with the (i) button, works with \u{201c}By Its Address\u{2026}\u{201d}",
                "Su dirección, que LocalSend muestra con el botón (i), funciona con \u{201c}Por su dirección\u{2026}\u{201d}",
            ),
        ] {
            blocks.push(PreviewBlock::Item {
                ordered: false,
                index: None,
                checked: None,
                spans: vec![ferret_plugin_sdk::StyledSpan::plain(tr(lang, en, es))],
                depth: 0,
            });
        }
    } else {
        let items = devices.iter().map(|d| {
            let mut detail = d.address.ip().to_string();
            if !d.model.is_empty() {
                detail = format!("{} · {detail}", d.model);
            }
            if !d.https {
                detail += tr(lang, " · without encryption", " · sin cifrar");
            }
            choice(d, detail, "to")
        });
        blocks.push(PreviewBlock::Choices {
            items: items.collect(),
        });
    }
    Response {
        blocks,
        actions: vec!["address".into()],
        ..Default::default()
    }
}

fn choice(device: &Device, detail: String, action: &str) -> Choice {
    Choice {
        id: serde_json::to_string(device).unwrap_or_default(),
        title: device.alias.clone(),
        detail,
        action: action.into(),
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Accepted {
    session_id: String,
    /// The key of each file that it wants.
    files: BTreeMap<String, String>,
}

fn send(device: &Device, items: &[Item], pin: &str, host: &Host) -> Result<Response, String> {
    let lang = host.language.as_str();
    let to = device.alias.as_str();
    let files: BTreeMap<String, serde_json::Value> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let file = serde_json::json!({
                "id": i.to_string(),
                "fileName": item.name,
                "size": item.size,
                "fileType": files::kind(&item.name),
                "metadata": { "modified": item.modified },
            });
            (i.to_string(), file)
        })
        .collect();
    let us = devices::ourselves(devices::PORT)?;
    let ask = serde_json::json!({ "info": us, "files": files }).to_string();
    let mut path = "/api/localsend/v2/prepare-upload".to_owned();
    if !pin.is_empty() {
        path += &format!("?pin={}", escape(pin));
    }
    let waiting = format!(
        "{} {to}",
        tr(lang, "Accept the files on", "Acepta los archivos en")
    );
    let mut tick = || host.progress(None, &waiting);
    tick();
    let answer = device
        .server()
        .post_json(&path, &ask, CONNECT, ACCEPT, &mut tick)
        .map_err(|e| fault(e, to, lang))?;
    let accepted: Accepted = match answer.status {
        200 => serde_json::from_slice(&answer.body).map_err(|e| format!("{to}: {e}"))?,
        // It has them already.
        204 => return Ok(done(to, 0, items, Vec::new(), lang)),
        401 => return Ok(ask_pin(device, !pin.is_empty(), lang)),
        _ => return Err(refusal(&answer, to, lang)),
    };
    let total = items.iter().map(|i| i.size).sum::<u64>().max(1);
    let (mut before, mut sent, mut failed) = (0, 0, Vec::new());
    for (i, item) in items.iter().enumerate() {
        let id = i.to_string();
        if let Some(token) = accepted.files.get(&id) {
            let path = format!(
                "/api/localsend/v2/upload?sessionId={}&fileId={id}&token={}",
                escape(&accepted.session_id),
                escape(token)
            );
            let tell = |n: u64| {
                let done = (before + n) as f32 / total as f32;
                host.progress(Some(done), &format!("{to} ← {}", item.name));
            };
            match upload(device, &path, item, &tell) {
                Ok(answer) if answer.status == 200 || answer.status == 204 => sent += 1,
                Ok(answer) => {
                    let why = refusal(&answer, to, lang);
                    // It was cancelled there: the others would fail too.
                    if matches!(answer.status, 403 | 409) {
                        return Err(why);
                    }
                    failed.push(format!("{}: {why}", item.name));
                }
                Err(Fault::Line(e)) if e.get_ref().is_some() => {
                    failed.push(format!("{}: {e}", item.name));
                }
                Err(e) => return Err(fault(e, to, lang)),
            }
        }
        before += item.size;
    }
    if sent == 0 && !failed.is_empty() {
        return Err(failed.join("\n"));
    }
    Ok(done(to, sent, items, failed, lang))
}

fn upload(device: &Device, path: &str, item: &Item, tell: &dyn Fn(u64)) -> Result<Answer, Fault> {
    let mut file = std::fs::File::open(&item.path)
        .map_err(|e| Fault::Line(std::io::Error::other(e.to_string())))?;
    let body = Body {
        length: item.size,
        from: &mut file,
        sent: &mut |n| tell(n),
    };
    let kind = files::kind(&item.name);
    let wait = Duration::from_secs(120);
    let mut tick = || tell(item.size);
    tell(0);
    device
        .server()
        .post(path, kind, body, CONNECT, wait, &mut tick)
}

fn done(to: &str, sent: usize, items: &[Item], failed: Vec<String>, lang: &str) -> Response {
    let left = items.len() - sent - failed.len();
    let mut blocks: Vec<_> = failed.into_iter().map(PreviewBlock::note).collect();
    if left > 0 {
        blocks.push(PreviewBlock::note(format!(
            "{to}: {} {}",
            left,
            tr(
                lang,
                "not taken: it did not want them, or has them already",
                "sin recibir: no los quiso, o ya los tiene",
            )
        )));
    }
    let files = trn(
        lang,
        sent,
        ("file sent to", "files sent to"),
        ("archivo enviado a", "archivos enviados a"),
    );
    Response {
        message: (sent > 0).then(|| format!("{files} {to}")),
        blocks,
        ..Default::default()
    }
}

fn ask_pin(device: &Device, wrong: bool, lang: &str) -> Response {
    let why = if wrong {
        tr(lang, "That is not its PIN.", "Ese no es su PIN.")
    } else {
        tr(
            lang,
            "This device asks for a PIN.",
            "Este dispositivo pide un PIN.",
        )
    };
    Response {
        blocks: vec![
            PreviewBlock::text(why),
            PreviewBlock::Choices {
                items: vec![choice(device, device.address.ip().to_string(), "to-pin")],
            },
        ],
        ..Default::default()
    }
}

fn refusal(answer: &Answer, to: &str, lang: &str) -> String {
    let why = match answer.status {
        403 => tr(lang, "it did not accept them", "no los ha aceptado"),
        409 => tr(
            lang,
            "it is busy with other files. Finish or close them there, and try again",
            "está ocupado con otros archivos. Termínalos o ciérralos allí, y prueba otra vez",
        ),
        422 => tr(
            lang,
            "a file did not arrive well",
            "un archivo no llegó bien",
        ),
        429 => tr(
            lang,
            "too many attempts. Wait a little",
            "demasiados intentos. Espera un poco",
        ),
        other => return format!("{to}: HTTP {other}"),
    };
    format!("{to}: {why}")
}

fn fault(fault: Fault, to: &str, lang: &str) -> String {
    let why = match fault {
        Fault::Other => tr(
            lang,
            "at that address there is now another device. Look for it again",
            "en esa dirección hay ahora otro dispositivo. Búscalo otra vez",
        )
        .to_owned(),
        Fault::Away(e) | Fault::Line(e) if e.kind() == std::io::ErrorKind::TimedOut => tr(
            lang,
            "it did not answer in time",
            "no ha contestado a tiempo",
        )
        .to_owned(),
        Fault::Away(_) | Fault::Line(_) => tr(
            lang,
            "the connection was lost. Check that LocalSend is still open there",
            "se ha perdido la conexión. Comprueba que LocalSend sigue abierto allí",
        )
        .to_owned(),
        Fault::Talk(e) => e,
    };
    format!("{to}: {why}")
}
