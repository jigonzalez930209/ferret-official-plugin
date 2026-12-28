//! Files that others send to this computer, while the user lets them. Each time it is asked
//! first, and they go to the folder of the downloads.
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use ferret_plugin_sdk::{
    Event, Heard, Host, Listening, free_name, human_size, listener_status, tr, trn,
};
use serde::Deserialize;

use crate::devices::{self, Info, PORT};
use crate::web::{self, Line, Request};
use crate::{drop, files, told};

const API: &str = "/api/localsend/v2/";
/// How long the question waits for the user.
const ANSWER: u64 = 120;
/// Who sends nothing in this time has gone.
const SILENT: Duration = Duration::from_secs(40);
/// When some of its files have failed, it is not waited for so long to send them again.
const GIVES_UP: Duration = Duration::from_secs(10);
const MOST_FILES: usize = 10_000;
const MOST_LINES: usize = 48;

pub struct Post {
    pub host: Host,
    folder: PathBuf,
    us: Info,
    session: Mutex<Option<Session>>,
    /// The question that waits for the user, and who made it.
    asking: Mutex<Option<(String, IpAddr, mpsc::Sender<bool>)>>,
    /// Each question has its number.
    count: AtomicU64,
    lines: AtomicUsize,
    over: AtomicBool,
}

struct Session {
    id: String,
    from: IpAddr,
    alias: String,
    files: BTreeMap<String, Coming>,
    /// The new folder of each one that comes.
    folders: BTreeMap<String, PathBuf>,
    total: usize,
    saved: usize,
    /// Of all the files, and what has come of them.
    size: u64,
    come: u64,
    /// Those that are coming now.
    busy: usize,
    /// The first thing that was saved, where the user sees it.
    first: Option<PathBuf>,
    /// Why the last one that failed did.
    wrong: Option<String>,
    last: Instant,
}

impl Session {
    fn card(&self) -> String {
        format!("in-{}", self.id)
    }

    fn silent(&self) -> bool {
        let most = if self.wrong.is_some() {
            GIVES_UP
        } else {
            SILENT
        };
        self.busy == 0 && self.last.elapsed() > most
    }
}

#[derive(Clone)]
struct Coming {
    name: String,
    size: u64,
    token: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Asked {
    info: Info,
    files: BTreeMap<String, AskedFile>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AskedFile {
    file_name: String,
    size: u64,
    /// The text itself, when it is only a text.
    preview: Option<String>,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Nobody can guess it.
pub fn token() -> Result<String, String> {
    let mut bytes = [0; 16];
    // See `http.rs`.
    #[allow(deprecated)]
    let random = rustls::crypto::ring::default_provider().secure_random;
    random.fill(&mut bytes).map_err(|_| "No random numbers")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn run(listening: Listening) -> Result<(), String> {
    let host = listening.params.ferret.clone();
    let lang = host.language.clone();
    let folder = listening.params.folder.clone().ok_or_else(|| {
        tr(
            &lang,
            "To save what comes, this plugin needs the permission to change files, in Settings › Plugins",
            "Para guardar lo que llega, este complemento necesita el permiso de cambiar archivos, en Ajustes › Complementos",
        )
    })?;
    let server = door().map_err(|e| e.to_string())?;
    let port = server.local_addr().map_err(|e| e.to_string())?.port();
    server.set_nonblocking(true).map_err(|e| e.to_string())?;
    let config = web::config()?;
    let mut us = devices::ourselves(port)?;
    us.protocol = Some("https".into());
    let post = Arc::new(Post {
        host,
        folder,
        us,
        session: Mutex::default(),
        asking: Mutex::default(),
        count: AtomicU64::new(0),
        lines: AtomicUsize::new(0),
        over: AtomicBool::new(false),
    });
    let visible = visible_as(&post, None);
    drop::alive(port, None);
    listener_status(&visible);
    told::note(&format!(
        "{visible}, {} {port}",
        tr(&lang, "port", "puerto")
    ));
    if port != PORT {
        told::note(tr(
            &lang,
            "Another program has the usual port 53317, perhaps LocalSend. Old versions of it may not find this computer",
            "Otro programa tiene el puerto habitual, el 53317, quizá LocalSend. Algunas versiones pueden no encontrar este ordenador",
        ));
    }
    told::ports(&post.host, port, None);
    let shut = Arc::new(Mutex::new(None));
    let (seen, known) = (post.clone(), shut.clone());
    std::thread::spawn(move || {
        devices::be_seen(&seen.us, &seen.over, &|blocked| {
            *lock(&known) = Some(blocked);
            drop::alive(port, Some(blocked));
            told::ports(&seen.host, port, Some(blocked));
            let lang = seen.host.language.as_str();
            let visible = visible_as(&seen, Some(blocked));
            if blocked {
                told::note(tr(
                    lang,
                    "The firewall of this computer stops what comes from the others",
                    "El cortafuegos de este ordenador no deja entrar lo que llega de los demás",
                ));
            } else {
                told::note(tr(
                    lang,
                    "The others can reach this computer",
                    "Los demás pueden llegar a este ordenador",
                ));
            }
            listener_status(&visible);
        });
    });
    let door = post.clone();
    std::thread::spawn(move || attend(&server, &config, &door));
    let mut said = Instant::now();
    loop {
        match listening.heard.recv_timeout(Duration::from_secs(1)) {
            Ok(Heard::Answer { id, accepted }) => {
                // The card of what is coming has only one button.
                let stopped = lock(&post.session).take_if(|s| s.card() == id);
                if let Some(s) = stopped {
                    told::note(&format!(
                        "{}: {}",
                        s.alias,
                        tr(&lang, "cancelled here", "cancelado aquí")
                    ));
                    continue;
                }
                let asking = lock(&post.asking);
                if let Some((_, _, to)) = asking.as_ref().filter(|a| a.0 == id) {
                    let _ = to.send(accepted);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if said.elapsed() >= Duration::from_secs(5) {
                    said = Instant::now();
                    drop::alive(port, *lock(&shut));
                }
                let silent = lock(&post.session).take_if(|s| s.silent());
                if let Some(s) = silent {
                    ended(&s, &post);
                }
            }
            Ok(Heard::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    post.over.store(true, Ordering::Relaxed);
    drop::gone();
    // Nobody waits for an answer any more, and a file that is half way is deleted.
    *lock(&post.asking) = None;
    *lock(&post.session) = None;
    let since = Instant::now();
    while post.lines.load(Ordering::Relaxed) > 0 && since.elapsed() < Duration::from_millis(1200) {
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// The usual port, which a search of ours can have for a moment. If LocalSend itself is open
/// it stays with it, and then the next ones: always the same, so a firewall can let them.
fn door() -> std::io::Result<TcpListener> {
    let usual = || TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT));
    for _ in 0..10 {
        if let Ok(server) = usual() {
            return Ok(server);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let next = (PORT + 1..PORT + 5).chain([0]);
    let mut others = next.map(|p| TcpListener::bind((Ipv4Addr::UNSPECIFIED, p)));
    others.find_map(Result::ok).map_or_else(usual, Ok)
}

fn visible_as(post: &Post, blocked: Option<bool>) -> String {
    let lang = post.host.language.as_str();
    let mut out = format!(
        "{} {}",
        tr(lang, "Visible as", "Visible como"),
        post.us.alias
    );
    if blocked == Some(true) {
        out += tr(
            lang,
            " · the firewall lets nothing in",
            " · el cortafuegos no deja entrar nada",
        );
    }
    out
}

/// Everything has come, or nothing more will: the user knows how it went.
fn ended(s: &Session, post: &Post) {
    let lang = post.host.language.as_str();
    let folder = post.folder.display();
    let files = trn(
        lang,
        s.saved,
        ("file saved in", "files saved in"),
        ("archivo guardado en", "archivos guardados en"),
    );
    let mut text = match s.saved {
        0 => tr(lang, "Nothing was received", "No se ha recibido nada").to_owned(),
        _ => format!("{files} {folder}"),
    };
    if s.saved < s.total {
        let left = trn(
            lang,
            s.total - s.saved,
            ("file did not arrive", "files did not arrive"),
            ("archivo no llegó", "archivos no llegaron"),
        );
        let why = tr(
            lang,
            "the other device stopped sending",
            "el otro dispositivo dejó de enviar",
        );
        text += &format!(". {left}: {}", s.wrong.as_deref().unwrap_or(why));
    }
    told::over(&post.host, &s.card(), &s.alias, &text, s.first.as_ref());
}

/// Opens to those who call.
fn attend(server: &TcpListener, config: &Arc<rustls::ServerConfig>, post: &Arc<Post>) {
    while !post.over.load(Ordering::Relaxed) {
        let Ok((tcp, from)) = server.accept() else {
            std::thread::sleep(Duration::from_millis(30));
            continue;
        };
        // Nobody from the internet, nor more at once than any device needs.
        let busy = post.lines.load(Ordering::Relaxed) >= MOST_LINES;
        if !devices::near(from.ip()) || busy {
            continue;
        }
        post.lines.fetch_add(1, Ordering::Relaxed);
        let (config, post) = (config.clone(), post.clone());
        std::thread::spawn(move || {
            if let Err(e) = serve(tcp, from.ip(), &config, &post) {
                told::note(&format!("{}: {e}", from.ip()));
            }
            post.lines.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

fn serve(
    tcp: TcpStream,
    from: IpAddr,
    config: &Arc<rustls::ServerConfig>,
    post: &Post,
) -> std::io::Result<()> {
    let watch = tcp.try_clone()?;
    let (mut line, safe) = web::open(tcp, config)?;
    let Some(request) = web::read(&mut line, safe) else {
        return Ok(());
    };
    if let Some(rest) = request.path.strip_prefix("/t/") {
        let rest = rest.to_owned();
        return drop::serve(&rest, &request, &mut line, &watch, from, post);
    }
    let what = request.path.strip_prefix(API);
    let info = serde_json::to_string(&post.us).unwrap_or_default();
    match (request.method.as_str(), what) {
        ("GET", Some("info")) => web::json(&mut line, 200, &info),
        ("POST", Some("register")) => {
            let body = request.small_body(&mut line)?;
            if let Ok(who) = serde_json::from_slice::<Info>(&body)
                && who.fingerprint != post.us.fingerprint
            {
                let seen = tr(
                    &post.host.language,
                    "sees this computer",
                    "ve este ordenador",
                );
                let who: String = who.alias.chars().take(60).collect();
                told::note(&format!("{who} ({from}) {seen}"));
            }
            web::json(&mut line, 200, &info)
        }
        // The others see that we ask for encryption.
        (_, Some(_)) if !request.safe => web::json(&mut line, 403, "{}"),
        ("POST", Some("prepare-upload")) => prepare(&request, &mut line, &watch, from, None, post),
        ("POST", Some("upload")) => upload(&request, &mut line, from, post),
        ("POST", Some("cancel")) => {
            cancel(from, post);
            web::json(&mut line, 200, "")
        }
        _ => web::json(&mut line, 404, "{}"),
    }
}

/// Somebody wants to send: the user decides. `alias` is how it is called when it does not say.
pub fn prepare(
    request: &Request,
    line: &mut Line,
    watch: &TcpStream,
    from: IpAddr,
    alias: Option<&str>,
    post: &Post,
) -> std::io::Result<()> {
    let lang = post.host.language.as_str();
    let body = request.small_body(line)?;
    let Ok(asked) = serde_json::from_slice::<Asked>(&body) else {
        return web::json(line, 400, "{}");
    };
    if asked.files.is_empty() || asked.files.len() > MOST_FILES {
        return web::json(line, 400, "{}");
    }
    let who = alias.map_or(asked.info.alias.as_str(), |a| a).trim();
    let who: String = if who.is_empty() { "?" } else { who }
        .chars()
        .take(60)
        .collect();
    let (to, answer) = mpsc::channel();
    let id = post.count.fetch_add(1, Ordering::Relaxed).to_string();
    {
        let mut asking = lock(&post.asking);
        // Who asks again has left what it had half way.
        if let Some((before, _, _)) = asking.take_if(|a| a.1 == from) {
            Event::withdraw(&before);
        }
        let mut session = lock(&post.session);
        if let Some(before) = session.take_if(|s| s.from == from && s.busy == 0) {
            ended(&before, post);
        }
        let busy = session.is_some();
        if asking.is_some() || busy || post.over.load(Ordering::Relaxed) {
            return web::json(line, 409, "{}");
        }
        *asking = Some((id.clone(), from, to));
    }
    let total: u64 = asked
        .files
        .values()
        .fold(0, |a, f| a.saturating_add(f.size));
    let count = asked.files.len();
    let mut text = format!(
        "{}, {}",
        trn(lang, count, ("file", "files"), ("archivo", "archivos")),
        human_size(total)
    );
    let mut one = asked.files.values();
    match (one.next(), count) {
        (
            Some(AskedFile {
                preview: Some(p), ..
            }),
            1,
        ) => {
            text = p.chars().take(300).collect();
        }
        _ => {
            let names = asked.files.values().take(4).map(|f| f.file_name.as_str());
            text.push_str(": ");
            text.push_str(&names.collect::<Vec<_>>().join(", "));
            if count > 4 {
                text.push('…');
            }
        }
    }
    Event {
        id: id.clone(),
        title: format!("{who} ({from})"),
        text,
        ask: true,
        expires_secs: Some(ANSWER),
    }
    .send();
    let since = Instant::now();
    let accepted = loop {
        match answer.recv_timeout(Duration::from_millis(300)) {
            Err(mpsc::RecvTimeoutError::Timeout) if since.elapsed().as_secs() < ANSWER + 5 => {}
            other => break other.ok(),
        }
        // An answer now would be for nobody.
        if web::gone(watch, request.safe) {
            let mut asking = lock(&post.asking);
            if asking.take_if(|a| a.0 == id).is_some() {
                Event::withdraw(&id);
                let left = tr(
                    lang,
                    "it left before the answer",
                    "se fue antes de la respuesta",
                );
                told::over(&post.host, &format!("left-{id}"), &who, left, None);
            }
            return Ok(());
        }
    };
    // What was asked is over, whatever the answer.
    let mine = {
        let mut asking = lock(&post.asking);
        let mine = asking.as_ref().is_some_and(|a| a.0 == id);
        if mine {
            *asking = None;
        }
        mine
    };
    if accepted != Some(true) || !mine {
        let no = tr(lang, "not accepted", "no aceptado");
        told::note(&format!("{who} ({from}): {no}"));
        return web::json(line, 403, "{}");
    }
    let mut session = Session {
        id: token().map_err(std::io::Error::other)?,
        from,
        alias: who,
        files: BTreeMap::new(),
        folders: BTreeMap::new(),
        total: count,
        saved: 0,
        size: total.max(1),
        come: 0,
        busy: 0,
        first: None,
        wrong: None,
        last: Instant::now(),
    };
    for (id, file) in asked.files {
        let coming = Coming {
            name: file.file_name,
            size: file.size,
            token: token().map_err(std::io::Error::other)?,
        };
        session.files.insert(id, coming);
    }
    let tokens: BTreeMap<_, _> = session.files.iter().map(|(id, f)| (id, &f.token)).collect();
    let reply = serde_json::json!({"sessionId": session.id, "files": tokens}).to_string();
    let waiting = tr(lang, "Waiting for the files", "Esperando los archivos");
    told::progress(&post.host, &session.card(), &session.alias, waiting, 0.0);
    *lock(&post.session) = Some(session);
    web::json(line, 200, &reply)
}

pub fn cancel(from: IpAddr, post: &Post) {
    let mut asking = lock(&post.asking);
    if let Some((id, _, _)) = asking.take_if(|a| a.1 == from) {
        Event::withdraw(&id);
    }
    let left = lock(&post.session).take_if(|s| s.from == from);
    if let Some(mut s) = left {
        let why = tr(
            &post.host.language,
            "cancelled on the other device",
            "cancelado en el otro dispositivo",
        );
        s.wrong = Some(why.into());
        ended(&s, post);
    }
}

/// A file of the ones that were accepted.
pub fn upload(
    request: &Request,
    line: &mut Line,
    from: IpAddr,
    post: &Post,
) -> std::io::Result<()> {
    let id = request.value("fileId");
    let coming = {
        let mut session = lock(&post.session);
        let right = session.as_mut().filter(|s| {
            let file = s.files.get(id);
            s.id == request.value("sessionId")
                && s.from == from
                && file.is_some_and(|f| f.token == request.value("token"))
        });
        // Each one comes only once.
        right.and_then(|s| {
            s.last = Instant::now();
            let file = s.files.remove(id)?;
            s.busy += 1;
            Some((file, s.id.clone()))
        })
    };
    let Some((coming, session)) = coming else {
        return web::json(line, 403, "{}");
    };
    let part = post.folder.join(format!(".{}.part", coming.token));
    let saved = save(request, line, &coming, &session, &part, post);
    if saved.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    let mut now = lock(&post.session);
    let Some(s) = now.as_mut().filter(|s| s.id == session) else {
        return web::json(line, 409, "{}");
    };
    s.busy = s.busy.saturating_sub(1);
    s.last = Instant::now();
    if let Err(why) = &saved {
        // It can be sent again.
        told::note(&format!("{} ({from}), {}: {why}", s.alias, coming.name));
        s.wrong = Some(format!("{} ({why})", coming.name));
        s.files.insert(id.to_owned(), coming);
        let message = serde_json::json!({"message": why.to_string()}).to_string();
        std::mem::drop(now);
        return web::json(line, 500, &message);
    }
    s.saved += 1;
    let state = format!("{} ← {} / {}", s.alias, s.saved, s.total);
    if s.saved == s.total {
        ended(s, post);
        listener_status(&visible_as(post, None));
        *now = None;
    } else if s.saved % 10 == 1 {
        listener_status(&state);
    }
    std::mem::drop(now);
    web::json(line, 200, "")
}

fn save(
    request: &Request,
    line: &mut Line,
    coming: &Coming,
    session: &str,
    part: &Path,
    post: &Post,
) -> std::io::Result<()> {
    let mut body = request.body(line)?;
    let mut out = std::fs::File::options()
        .write(true)
        .create_new(true)
        .open(part)?;
    let mut buf = vec![0; 1 << 17];
    let (mut size, mut counted, mut beat) = (0u64, 0u64, Instant::now());
    // Phones do not always know the size of a photo before they read it. What matters is that
    // it comes whole, and that it is not much more than what the user accepted.
    let most = coming.size.saturating_add((coming.size / 4).max(16 << 20));
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > most || post.over.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("it is not what was accepted"));
        }
        out.write_all(&buf[..n])?;
        if beat.elapsed() > Duration::from_millis(300) {
            beat = Instant::now();
            // While it comes, it has not gone. If it was cancelled, there is no more to do.
            match lock(&post.session).as_mut().filter(|s| s.id == session) {
                Some(s) => {
                    s.last = beat;
                    s.come += size - counted;
                    counted = size;
                    let done = (s.come as f64 / s.size as f64).min(1.0) as f32;
                    let text = format!("{} / {} · {}", s.saved + 1, s.total, coming.name);
                    told::progress(&post.host, &s.card(), &s.alias, &text, done);
                }
                None => return Err(std::io::Error::other("cancelled")),
            }
        }
    }
    let whole = request.length().is_none_or(|n| n == size);
    if !whole || (size == 0 && coming.size > 0) {
        return Err(std::io::Error::other("it is not whole"));
    }
    out.sync_all()?;
    std::mem::drop(out);
    let mut now = lock(&post.session);
    let now = now.as_mut().filter(|s| s.id == session);
    let now = now.ok_or_else(|| std::io::Error::other("cancelled"))?;
    let to = place(&post.folder, &coming.name, &mut now.folders)?;
    std::fs::rename(part, &to)?;
    now.come += size - counted;
    if now.first.is_none() {
        let inside = to.strip_prefix(&post.folder).ok();
        let top = inside.and_then(|p| p.components().next());
        now.first = top.map(|top| post.folder.join(top));
    }
    Ok(())
}

/// Where a file goes. A folder that comes is always a new one, and nothing is replaced.
fn place(
    folder: &Path,
    name: &str,
    folders: &mut BTreeMap<String, PathBuf>,
) -> std::io::Result<PathBuf> {
    let parts: Vec<String> = name
        .split(['/', '\\'])
        .filter(|p| !matches!(p.trim(), "" | "." | ".."))
        .map(clean)
        .collect();
    let Some((file, inside)) = parts.split_last() else {
        return Ok(free_name(&folder.join("file")));
    };
    let mut to = folder.to_owned();
    if let Some((top, rest)) = inside.split_first() {
        to = match folders.get(top) {
            Some(known) => known.clone(),
            None => {
                let new = free_name(&folder.join(top));
                std::fs::create_dir(&new)?;
                folders.insert(top.clone(), new.clone());
                new
            }
        };
        to.extend(rest);
        std::fs::create_dir_all(&to)?;
    }
    Ok(free_name(&to.join(file)))
}

/// A name that every system takes.
fn clean(name: &str) -> String {
    let odd = |c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c);
    let name: String = name.chars().map(|c| if odd(c) { '_' } else { c }).collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    // Long ones keep their ending.
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() && e.len() <= 12 => (stem, format!(".{e}")),
        _ => (name, String::new()),
    };
    let mut stem = stem.to_owned();
    while stem.len() > 180 {
        stem.pop();
    }
    let first = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_uppercase();
    let device = matches!(first.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (first.len() == 4
            && (first.starts_with("COM") || first.starts_with("LPT"))
            && first.ends_with(|c: char| c.is_ascii_digit()));
    if stem.is_empty() || device {
        stem.insert(0, '_');
    }
    stem + &ending
}

/// A file of this computer to somebody who has the link.
pub fn give(line: &mut Line, item: &files::Item) -> std::io::Result<()> {
    let Ok(file) = std::fs::File::open(&item.path) else {
        return web::json(line, 404, "{}");
    };
    let size = file.metadata()?.len();
    let name = item.name.rsplit('/').next().unwrap_or_default();
    let name = crate::http::escape(name);
    let more = format!("Content-Disposition: attachment; filename*=UTF-8''{name}\r\n");
    web::head(line, 200, "application/octet-stream", size, &more)?;
    std::io::copy(&mut file.take(size), line.get_mut())?;
    line.get_mut().flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_come_from_others() {
        assert_eq!(clean("a<b>:c.txt. "), "a_b__c.txt");
        assert_eq!(
            (clean("nul.txt"), clean("COM1")),
            ("_nul.txt".into(), "_COM1".into())
        );
        assert!(clean(&"ñ".repeat(400)).len() <= 180 && clean("...") == "_");
        let long = clean(&format!("{}.jpg", "x".repeat(400)));
        assert!(long.ends_with("x.jpg"));
    }

    #[test]
    fn nothing_goes_out_of_the_folder_nor_over_another() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("a.txt"), "mine").unwrap();
        std::fs::create_dir(root.join("trip")).unwrap();
        let mut folders = BTreeMap::new();
        let mut at = |name: &str| place(root, name, &mut folders).unwrap();
        for name in ["../../a.txt", "/a.txt", "..\\a.txt", "a.txt"] {
            let to = at(name);
            assert!(to.parent() == Some(root) && !to.exists(), "{to:?}");
        }
        let (one, two) = (at("trip/day 1/a.jpg"), at("trip/b.jpg"));
        assert_ne!(two.parent(), Some(root.join("trip").as_path()));
        assert!(one.starts_with(two.parent().unwrap()) && one.parent().unwrap().is_dir());
        assert_eq!(at(""), root.join("file"));
    }
}
