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
use crate::{drop, files};

const API: &str = "/api/localsend/v2/";
/// How long the question waits for the user.
const ANSWER: u64 = 120;
/// Who sends nothing in this time has gone.
const SILENT: Duration = Duration::from_secs(40);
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
    last: Instant,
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
    // The usual port may be of LocalSend itself, which can go on open.
    let server = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT))
        .or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)))
        .map_err(|e| e.to_string())?;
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
    let visible = format!(
        "{} {}",
        tr(&lang, "Visible as", "Visible como"),
        post.us.alias
    );
    listener_status(&visible);
    drop::alive(port);
    let seen = post.clone();
    std::thread::spawn(move || devices::be_seen(&seen.us, &seen.over));
    let door = post.clone();
    std::thread::spawn(move || attend(&server, &config, &door));
    loop {
        match listening.heard.recv_timeout(Duration::from_secs(5)) {
            Ok(Heard::Answer { id, accepted }) => {
                let asking = lock(&post.asking);
                if let Some((_, _, to)) = asking.as_ref().filter(|a| a.0 == id) {
                    let _ = to.send(accepted);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                drop::alive(port);
                let mut session = lock(&post.session);
                if session.as_ref().is_some_and(|s| s.last.elapsed() > SILENT) {
                    *session = None;
                    listener_status(&visible);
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
            let _ = serve(tcp, from.ip(), &config, &post);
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
    let (mut line, safe) = web::open(tcp, config)?;
    let Some(request) = web::read(&mut line, safe) else {
        return Ok(());
    };
    if let Some(rest) = request.path.strip_prefix("/t/") {
        let rest = rest.to_owned();
        return drop::serve(&rest, &request, &mut line, from, post);
    }
    let what = request.path.strip_prefix(API);
    let info = serde_json::to_string(&post.us).unwrap_or_default();
    match (request.method.as_str(), what) {
        ("GET", Some("info")) => web::json(&mut line, 200, &info),
        ("POST", Some("register")) => {
            request.small_body(&mut line)?;
            web::json(&mut line, 200, &info)
        }
        // The others see that we ask for encryption.
        (_, Some(_)) if !request.safe => web::json(&mut line, 403, "{}"),
        ("POST", Some("prepare-upload")) => prepare(&request, &mut line, from, None, post),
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
        let session = lock(&post.session);
        let busy = session.as_ref().is_some_and(|s| s.last.elapsed() < SILENT);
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
    let accepted = answer.recv_timeout(Duration::from_secs(ANSWER + 5));
    // What was asked is over, whatever the answer.
    let mine = {
        let mut asking = lock(&post.asking);
        let mine = asking.as_ref().is_some_and(|a| a.0 == id);
        if mine {
            *asking = None;
        }
        mine
    };
    if !matches!(accepted, Ok(true)) || !mine {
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
    *lock(&post.session) = Some(session);
    web::json(line, 200, &reply)
}

pub fn cancel(from: IpAddr, post: &Post) {
    let mut asking = lock(&post.asking);
    if let Some((id, _, _)) = asking.take_if(|a| a.1 == from) {
        Event::withdraw(&id);
    }
    lock(&post.session).take_if(|s| s.from == from);
}

/// A file of the ones that were accepted.
pub fn upload(
    request: &Request,
    line: &mut Line,
    from: IpAddr,
    post: &Post,
) -> std::io::Result<()> {
    let lang = post.host.language.as_str();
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
            Some((s.files.remove(id)?, s.id.clone()))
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
    if let Err(why) = &saved {
        // It can be sent again.
        s.files.insert(id.to_owned(), coming);
        let message = serde_json::json!({"message": why.to_string()}).to_string();
        std::mem::drop(now);
        return web::json(line, 500, &message);
    }
    s.saved += 1;
    let state = format!("{} ← {} / {}", s.alias, s.saved, s.total);
    if s.saved == s.total {
        let files = trn(
            lang,
            s.saved,
            ("file saved in", "files saved in"),
            ("archivo guardado en", "archivos guardados en"),
        );
        Event {
            id: format!("done-{}", s.id),
            title: s.alias.clone(),
            text: format!("{files} {}", post.folder.display()),
            ..Default::default()
        }
        .send();
        listener_status(&format!(
            "{} {}",
            tr(lang, "Visible as", "Visible como"),
            post.us.alias
        ));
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
    let (mut size, mut told) = (0u64, Instant::now());
    loop {
        let n = body.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > coming.size || post.over.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("it is not what was accepted"));
        }
        out.write_all(&buf[..n])?;
        if told.elapsed() > Duration::from_secs(1) {
            told = Instant::now();
            // While it comes, it has not gone. If it was cancelled, there is no more to do.
            match lock(&post.session).as_mut().filter(|s| s.id == session) {
                Some(s) => s.last = told,
                None => return Err(std::io::Error::other("cancelled")),
            }
        }
    }
    if size != coming.size {
        return Err(std::io::Error::other("it is not whole"));
    }
    out.sync_all()?;
    std::mem::drop(out);
    let mut now = lock(&post.session);
    let now = now.as_mut().filter(|s| s.id == session);
    let now = now.ok_or_else(|| std::io::Error::other("cancelled"))?;
    let to = place(&post.folder, &coming.name, &mut now.folders)?;
    std::fs::rename(part, to)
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
