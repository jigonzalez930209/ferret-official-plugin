//! A page for a phone without LocalSend: its camera reads a code, and its browser takes the
//! files or sends others. The listener is who has it.
use std::io::Write;
use std::net::{IpAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use ferret_plugin_sdk::{Params, PreviewBlock, Response, data_dir, human_size, image_frame, tr};
use serde::{Deserialize, Serialize};

use crate::receive::{self, Post};
use crate::told::{self, now};
use crate::web::{self, Line, Request};
use crate::{devices, files};

/// The listener says that it goes on every 5 seconds.
const ALIVE: u64 = 15;
/// How long a code can be used.
const LASTS: Duration = Duration::from_secs(3600);

#[derive(Default, Deserialize, Serialize)]
struct Alive {
    port: u16,
    at: u64,
    /// A firewall stops what comes, if it is known.
    blocked: Option<bool>,
}

/// What the last code gives.
#[derive(Default, Deserialize, Serialize)]
struct Shared {
    token: String,
    paths: Vec<PathBuf>,
    until: u64,
}

fn read<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    let bytes = std::fs::read(data_dir().ok()?.join(name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whole or nothing: the other program can be reading it.
fn write(name: &str, what: &impl Serialize) -> Result<(), String> {
    let folder = data_dir()?;
    let new = folder.join(format!("{name}.{}.new", std::process::id()));
    let bytes = serde_json::to_vec(what).map_err(|e| e.to_string())?;
    std::fs::write(&new, bytes)
        .and_then(|()| std::fs::rename(&new, folder.join(name)))
        .map_err(|e| e.to_string())
}

pub fn alive(port: u16, blocked: Option<bool>) {
    let at = now();
    let _ = write("listening", &Alive { port, at, blocked });
}

/// All that is known of what has happened.
pub fn log(lang: &str) -> Response {
    let all = told::lately(400, lang);
    let none = tr(
        lang,
        "Nothing has happened yet.",
        "Todavía no ha pasado nada.",
    );
    let all = if all.is_empty() {
        none.into()
    } else {
        all.join("\n")
    };
    Response {
        text: Some(all),
        ..Default::default()
    }
}

/// What has happened last, under the code.
fn lately(out: &mut Response, lang: &str) {
    let last = told::lately(5, lang);
    if last.is_empty() {
        return;
    }
    let title = tr(lang, "Lately", "Lo último");
    out.blocks.push(PreviewBlock::heading(3, title));
    for line in last {
        out.blocks.push(PreviewBlock::Item {
            ordered: false,
            index: None,
            checked: None,
            spans: vec![ferret_plugin_sdk::StyledSpan::plain(&line)],
            depth: 0,
        });
    }
    out.actions.push("log".into());
}

pub fn gone() {
    if let Ok(folder) = data_dir() {
        let _ = std::fs::remove_file(folder.join("listening"));
        let _ = std::fs::remove_file(folder.join("shared"));
    }
}

/// The code to read with the phone.
pub fn show(params: &Params) -> Result<Response, String> {
    let lang = params.ferret.language.as_str();
    let alive: Alive = read("listening").unwrap_or_default();
    if alive.at + ALIVE < now() && params.ferret.can("listener-cards") {
        // Ferret turns it on with this button, and asks for the code again.
        let what = tr(
            lang,
            "For the phone to reach this computer, it has to be receiving. What comes is saved in Downloads, and it asks you each time.",
            "Para que el móvil llegue a este ordenador, tiene que estar recibiendo. Lo que llega se guarda en Descargas, y te pregunta cada vez.",
        );
        let mut out = Response {
            blocks: vec![PreviewBlock::text(what)],
            actions: vec!["listener:receive".into()],
            ..Default::default()
        };
        lately(&mut out, lang);
        return Ok(out);
    }
    if alive.at + ALIVE < now() {
        let first = tr(
            lang,
            "First turn on “Receive files”: in Settings › Plugins, or by writing its name in the command palette (Ctrl+Shift+P). Then try again.",
            "Primero activa «Recibir archivos»: en Ajustes › Complementos, o escribiendo su nombre en la paleta de comandos (Ctrl+Mayús+P). Después prueba otra vez.",
        );
        return Err(first.into());
    }
    let items = files::all(&params.paths)?;
    // The same code goes on while it is for the same files: a phone can have it open.
    let before: Shared = read("shared").unwrap_or_default();
    let same = before.token.len() == 32 && before.paths == params.paths && before.until > now();
    let shared = Shared {
        token: if same {
            before.token
        } else {
            receive::token()?
        },
        paths: params.paths.clone(),
        until: now() + LASTS.as_secs(),
    };
    write("shared", &shared)?;
    let links = devices::reachable().into_iter();
    let links = links.map(|ip| format!("http://{ip}:{}/t/{}/", alive.port, shared.token));
    let links: Vec<String> = links.collect();
    let link = links.first().ok_or("There is no network")?;
    let what = if items.is_empty() {
        tr(
            lang,
            "Read this code with the camera of the phone, to send files from it to this computer.",
            "Lee este código con la cámara del móvil, para enviar archivos desde él a este ordenador.",
        )
    } else {
        tr(
            lang,
            "Read this code with the camera of the phone, to take these files or to send others from it.",
            "Lee este código con la cámara del móvil, para llevarte estos archivos o enviar otros desde él.",
        )
    };
    let mut out = Response {
        blocks: vec![PreviewBlock::text(what)],
        ..Default::default()
    };
    if alive.blocked == Some(true) {
        out.blocks.push(PreviewBlock::note(tr(
            lang,
            "The firewall of this computer lets nothing in, so the phone will not open the page. Let in port 53317 (TCP and UDP) from your own network.",
            "El cortafuegos de este ordenador no deja entrar nada, así que el móvil no abrirá la página. Deja entrar el puerto 53317 (TCP y UDP) desde tu propia red.",
        )));
    }
    if !items.is_empty() {
        let label = tr(lang, "To take", "Para llevarse");
        out.blocks
            .push(PreviewBlock::field(label, crate::count(&items, lang)));
    }
    if params.ferret.can("picture") {
        out.frames
            .push(image_frame("nearby", 0, code(link)?, None)?);
        out.blocks.push(PreviewBlock::Picture {
            frame: 0,
            text: link.clone(),
        });
    }
    let or = tr(
        lang,
        "Or write this in its browser:",
        "O escribe esto en su navegador:",
    );
    out.blocks.push(PreviewBlock::text(or));
    out.blocks
        .push(PreviewBlock::code(None, links.iter().map(String::as_str)));
    out.blocks.push(PreviewBlock::note(tr(
        lang,
        "Both have to be on the same network. It works for an hour, or until a code is made for other files. It goes without encryption: on a network of others, better with LocalSend.",
        "Los dos tienen que estar en la misma red. Funciona durante una hora, o hasta que se haga un código para otros archivos. Va sin cifrar: en una red ajena, mejor con LocalSend.",
    )));
    lately(&mut out, lang);
    Ok(out)
}

fn code(link: &str) -> Result<image::DynamicImage, String> {
    const DOT: u32 = 7;
    // The white around it is part of the code.
    const EDGE: u32 = 4;
    let code = qrcode::QrCode::new(link).map_err(|e| e.to_string())?;
    let wide = code.width() as u32;
    let dots = code.to_colors();
    let side = (wide + 2 * EDGE) * DOT;
    let picture = image::GrayImage::from_fn(side, side, |x, y| {
        let at = |v: u32| (v / DOT).checked_sub(EDGE).filter(|v| *v < wide);
        let dark = at(x)
            .zip(at(y))
            .is_some_and(|(x, y)| dots.get((y * wide + x) as usize) == Some(&qrcode::Color::Dark));
        image::Luma([if dark { 0 } else { 255 }])
    });
    Ok(picture.into())
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// What is asked with a code: `rest` goes after `/t/`.
pub fn serve(
    rest: &str,
    request: &Request,
    line: &mut Line,
    watch: &TcpStream,
    from: IpAddr,
    post: &Post,
) -> std::io::Result<()> {
    let lang = post.host.language.as_str();
    let (token, what) = rest.split_once('/').unwrap_or((rest, ""));
    let shared: Shared = read("shared").unwrap_or_default();
    if shared.token.len() < 32 || shared.token != token || shared.until < now() {
        let over = tr(
            lang,
            "This code is not valid any more. Make another one in Ferret.",
            "Este código ya no sirve. Haz otro en Ferret.",
        );
        return web::answer(line, 404, "text/plain; charset=utf-8", over);
    }
    let browser = tr(lang, "A phone with the code", "Un móvil con el código");
    match (request.method.as_str(), what) {
        ("POST", "prepare") => receive::prepare(request, line, watch, from, Some(browser), post),
        ("POST", "upload") => receive::upload(request, line, from, post),
        ("GET", "") => {
            let opened = tr(
                lang,
                "opened the page of the code",
                "abrió la página del código",
            );
            told::note(&format!("{from} {opened}"));
            let items = files::all(&shared.paths).unwrap_or_default();
            page(line, &items, lang)
        }
        ("GET", what) => {
            let items = files::all(&shared.paths).unwrap_or_default();
            let item = what
                .strip_prefix("f/")
                .and_then(|n| n.parse::<usize>().ok());
            match item.and_then(|n| items.get(n)) {
                Some(item) => receive::give(line, item),
                None => web::json(line, 404, "{}"),
            }
        }
        _ => web::json(line, 404, "{}"),
    }
}

fn page(line: &mut Line, items: &[files::Item], lang: &str) -> std::io::Result<()> {
    let mut list = String::new();
    for (i, item) in items.iter().enumerate() {
        list.push_str(&format!(
            "<li><a href=\"f/{i}\" download>{}</a> <small>{}</small></li>",
            escaped(&item.name),
            human_size(item.size)
        ));
    }
    if !list.is_empty() {
        let title = tr(lang, "To take", "Para llevarte");
        list = format!("<h2>{title}</h2><ul>{list}</ul>");
    }
    let said = serde_json::json!({
        "ask": tr(lang, "Accept it on the computer…", "Acéptalo en el ordenador…"),
        "no": tr(lang, "It was not accepted.", "No se ha aceptado."),
        "busy": tr(lang, "The computer is busy with other files. Try again in a moment.", "El ordenador está ocupado con otros archivos. Prueba en un momento."),
        "done": tr(lang, "Sent. You can choose more.", "Enviado. Puedes elegir más."),
        "bad": tr(lang, "The connection was lost.", "Se ha perdido la conexión."),
    });
    let nonce = receive::token().map_err(std::io::Error::other)?;
    let html = format!(
        r##"<!doctype html><html lang="{lang}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>Ferret</title>
<style nonce="{nonce}">body{{font:17px/1.5 system-ui,sans-serif;max-width:34rem;margin:0 auto;padding:1.2rem;
color-scheme:light dark}}li{{margin:.7rem 0;overflow-wrap:anywhere}}ul{{padding-left:1.2rem}}small{{opacity:.7}}
label{{display:block;padding:1.6rem;border:2px dashed;border-radius:14px;text-align:center;font-weight:600}}
input{{position:absolute;opacity:0;width:1px;height:1px}}input:focus-visible+span{{text-decoration:underline}}
progress{{width:100%;margin-top:1rem}}</style></head><body><h1>Ferret</h1>{list}
<h2>{send}</h2><label><input id="files" type="file" multiple><span>{choose}</span></label>
<progress id="bar" max="1" value="0" hidden></progress><p id="say" role="status"></p>
<script nonce="{nonce}">
const T={said},$=i=>document.getElementById(i),say=t=>$('say').textContent=t;
$('files').onchange=async e=>{{
 const all=[...e.target.files];if(!all.length)return;
 const files={{}};all.forEach((f,i)=>files[i]={{id:String(i),fileName:f.name,size:f.size}});
 $('files').disabled=true;say(T.ask);
 try{{
  const r=await fetch('prepare',{{method:'POST',body:JSON.stringify({{files}})}});
  if(!r.ok){{say(r.status==409?T.busy:T.no);return}}
  const s=await r.json(),total=all.reduce((a,f)=>a+f.size,0)||1;let before=0;$('bar').hidden=false;
  for(let i=0;i<all.length;i++){{
   say(all[i].name);
   await new Promise((ok,no)=>{{const x=new XMLHttpRequest();
    x.open('POST','upload?sessionId='+s.sessionId+'&fileId='+i+'&token='+s.files[i]);
    x.upload.onprogress=p=>$('bar').value=(before+p.loaded)/total;
    x.onload=()=>x.status==200?ok():no();x.onerror=no;x.send(all[i])}});
   before+=all[i].size;$('bar').value=before/total}}
  say(T.done)
 }}catch(_){{say(T.bad)}}finally{{$('files').disabled=false;$('files').value='';$('bar').hidden=true}}
}};</script></body></html>"##,
        send = tr(lang, "To send to the computer", "Para enviar al ordenador"),
        choose = tr(lang, "Choose photos or files", "Elige fotos o archivos"),
    );
    let more = format!(
        "Content-Security-Policy: default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; connect-src 'self'; base-uri 'none'; form-action 'none'\r\nReferrer-Policy: no-referrer\r\n"
    );
    web::head(
        line,
        200,
        "text/html; charset=utf-8",
        html.len() as u64,
        &more,
    )?;
    let out = line.get_mut();
    out.write_all(html.as_bytes())?;
    out.flush()
}
