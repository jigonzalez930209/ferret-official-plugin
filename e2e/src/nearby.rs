//! Sending to a device nearby: one made here, on every system, and the real LocalSend
//! where its terminal program is next to this one (`localsend-cli`).
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::{
    path::Path,
    process::{Child, Command, Stdio},
};

use ferret_plugins::{PreviewBlock, Response};
use serde_json::{Value, json};
use socket2::{Domain, Protocol, Socket, Type};

use crate::bench::Bench;
use crate::talker::{answer, beside, request};

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
const PIN: &str = "1234";

#[derive(Default)]
struct Received {
    /// Name of each file by its number, and what came in it.
    names: BTreeMap<String, String>,
    files: BTreeMap<String, Vec<u8>>,
    asks_pin: bool,
}

type Phone = Arc<Mutex<Received>>;

pub fn run(b: &mut Bench) {
    let phone = Phone::default();
    let listener = TcpListener::bind("0.0.0.0:0").expect("a port");
    let port = listener.local_addr().expect("its address").port();
    let log = phone.clone();
    std::thread::spawn(move || {
        for line in listener.incoming().flatten() {
            serve(line, &log);
        }
    });
    std::thread::spawn(move || greet(port));
    std::thread::sleep(Duration::from_millis(300));

    let one = b.write("canción ñ.txt", "kiwi");
    let two = b.write("viaje/día 1/foto.jpg", vec![7; 3_000_000]);
    b.write("viaje/vacío.txt", "");
    let folder = b.work.join("viaje");
    let shown = b.act("send", &[&one, &folder], "");
    b.says("send", &shown, "Test phone");
    let shown = b.act("address", &[&one, &folder], &format!("127.0.0.1:{port}"));
    b.says("address", &shown, "without encryption");
    let far = b.try_act("address", &[&one], "", "8.8.8.8");
    b.check(far.is_err(), "it looks for devices on the internet");

    let Some(target) = target(&shown) else {
        return b.fail("there is no device to choose");
    };
    let sent = b.act_on("to", &[&one, &folder], &target, "");
    b.says("to", &sent, "3 files sent to Test phone");
    {
        let got = phone.lock().expect("what came");
        let body = |name: &str| {
            let id = got.names.iter().find(|(_, n)| *n == name).map(|(id, _)| id);
            id.and_then(|id| got.files.get(id)).map(Vec::len)
        };
        b.check(
            body("canción ñ.txt") == Some(4)
                && body("viaje/día 1/foto.jpg") == Some(3_000_000)
                && body("viaje/vacío.txt") == Some(0),
            format!("what arrives is not what was sent: {:?}", got.names),
        );
    }
    b.check(two.is_file(), "it does not leave the files where they were");
    phone.lock().expect("the phone").asks_pin = true;
    let shown = b.act_on("to", &[&one], &target, "");
    b.says("a device with a PIN", &shown, "asks for a PIN");
    let shown = b.act_on("to-pin", &[&one], &target, "0000");
    b.says("a wrong PIN", &shown, "not its PIN");
    let sent = b.act_on("to-pin", &[&one], &target, PIN);
    b.says("to-pin", &sent, "1 file sent");

    #[cfg(feature = "forms")]
    receive(b, &one, &folder);
    #[cfg(target_os = "linux")]
    if let Some(program) = beside("localsend-cli") {
        real(b, &program, &one, &folder);
        #[cfg(feature = "forms")]
        real_sends(b, &program, &one, &folder);
    } else {
        eprintln!("the real LocalSend is not here: only the device of the test was tried");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = beside;
}

/// This computer as the one that receives: from another with LocalSend, which is this same
/// plugin, and from a phone that only has a browser.
#[cfg(feature = "forms")]
fn receive(b: &mut Bench, one: &std::path::Path, folder: &std::path::Path) {
    use ferret_plugins::Happened;
    let to = b.work.join("Descargas");
    std::fs::create_dir_all(&to).expect("a folder");
    // An older Ferret has no button to turn it on, and says how.
    match b.try_act("qr", &[one], "", "") {
        Ok(shown) => b.check(
            shown.actions.iter().any(|a| a == "listener:receive"),
            "a code without anybody to answer",
        ),
        Err(why) => {
            let why = why.to_string();
            b.check(why.contains("Receive files"), format!("it says {why}"));
        }
    }
    let (say, said) = std::sync::mpsc::channel();
    let on = move |h: Happened| {
        let _ = say.send(h);
    };
    let listening = match b.plugin.listen("receive", Some(&to), on) {
        Ok(listening) => listening,
        Err(e) => return b.fail(format!("receive: {e}")),
    };
    let next = || said.recv_timeout(Duration::from_secs(10)).ok();
    let shown = next();
    let seen = matches!(&shown, Some(Happened::Status(s)) if s.contains("Ferret"));
    b.check(seen, format!("receive begins with {shown:?}"));
    let data = b.plugin.data.clone().unwrap_or_default().join("listening");
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&data).ok()?).ok();
    let port = (0..100).find_map(|_| {
        std::thread::sleep(Duration::from_millis(50));
        read()
    });
    let Some(port) = port.and_then(|v| v["port"].as_u64()) else {
        return b.fail("it does not say where it listens");
    };

    let shown = b.act("address", &[one, folder], &format!("127.0.0.1:{port}"));
    b.check(
        !said_without_encryption(&shown),
        "it receives without encryption",
    );
    let Some(target) = target(&shown) else {
        return b.fail("it does not see itself");
    };
    leaves(b, port as u16, &to, &said, &listening);
    // The answers of the user, one for each question.
    let listening = Arc::new(listening);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (user, log) = (listening.clone(), asked.clone());
    let person = std::thread::spawn(move || {
        let mut answers = [false, true, true].into_iter();
        while let Ok(happened) = said.recv_timeout(Duration::from_secs(20)) {
            if let Happened::Event(e) = happened {
                let mut log = log.lock().expect("the questions");
                // How far it is goes apart.
                if e.ask || e.text.contains("saved in") {
                    log.push(format!("{}: {}", e.title, e.text));
                }
                if e.ask {
                    user.answer(&e.id, answers.next().unwrap_or(false));
                }
                if log.iter().filter(|l| l.contains("saved in")).count() == 2 {
                    return;
                }
            }
        }
    });
    let refused = b.try_act("to", &[one], &target, "");
    b.check(refused.is_err(), "it takes what the user refuses");
    b.check(
        crate::bench::names(&to).is_empty(),
        "it saves what the user refuses",
    );
    let sent = b.act_on("to", &[one, folder], &target, "");
    b.says("to ourselves", &sent, "3 files sent");
    let size = |name: &str| to.join(name).metadata().map(|m| m.len()).ok();
    let right = size("canción ñ.txt") == Some(4)
        && size("viaje/día 1/foto.jpg") == Some(3_000_000)
        && size("viaje/vacío.txt") == Some(0);
    b.check(right, format!("it has {:?}", crate::bench::names(&to)));

    // The phone with the code.
    let shown = b.act("qr", &[one], "");
    let text = crate::bench::said(&shown);
    let token = text.split("/t/").nth(1).unwrap_or_default();
    let token: String = token.chars().take_while(char::is_ascii_hexdigit).collect();
    let ask = |what: &str, body: &str| {
        let mut line = TcpStream::connect(("127.0.0.1", port as u16)).ok()?;
        let method = if body.is_empty() { "GET" } else { "POST" };
        write!(
            line,
            "{method} {what} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .ok()?;
        let mut all = String::new();
        line.read_to_string(&mut all).ok()?;
        Some(all)
    };
    let get = |what: &str, body: &str| ask(what, body).unwrap_or_default();
    let page = get(&format!("/t/{token}/"), "");
    let whole = page.contains("canción ñ.txt") && page.contains("type=\"file\"");
    b.check(whole, format!("the page of the phone is {page}"));
    let file = get(&format!("/t/{token}/f/0"), "");
    b.check(file.ends_with("\r\n\r\nkiwi"), format!("it takes {file}"));
    let other = get("/t/00000000000000000000000000000000/", "");
    b.check(!other.contains("canción"), "another code opens it too");
    let files = json!({"files": {"0": {"fileName": "../canción ñ.txt", "size": 5}}});
    let plain = get("/api/localsend/v2/prepare-upload", &files.to_string());
    b.check(plain.contains(" 403 "), "LocalSend without encryption");
    let yes = get(&format!("/t/{token}/prepare"), &files.to_string());
    let yes = yes.split("\r\n\r\n").nth(1).unwrap_or_default();
    let yes: Value = serde_json::from_str(yes).unwrap_or_default();
    let [session, key] = [&yes["sessionId"], &yes["files"]["0"]].map(|v| v.as_str().unwrap_or("?"));
    let place = format!("/t/{token}/upload?sessionId={session}&fileId=0&token=");
    let wrong = get(&format!("{place}00"), "limas");
    b.check(wrong.contains(" 403 "), "it takes a file with another key");
    let right = get(&format!("{place}{key}"), "limas");
    b.check(
        right.contains(" 200 "),
        format!("a file of the phone: {right}"),
    );
    let names = crate::bench::names(&to);
    let apart = names.iter().filter(|n| n.starts_with("canción ñ")).count();
    b.check(
        apart == 2 && size("canción ñ.txt") == Some(4),
        format!("over the one there was: {names:?}"),
    );
    b.check(
        !names.iter().any(|n| n.ends_with(".part")),
        format!("something is left half way: {names:?}"),
    );
    b.check(person.join().is_ok(), "the questions");
    let asked = asked.lock().expect("the questions").clone();
    b.check(asked.len() == 5, format!("it asked {asked:?}"));
    if let Ok(listening) = Arc::try_unwrap(listening) {
        listening.finish(Duration::from_secs(3));
    }
    b.check(!data.exists(), "it does not say that it has stopped");
}

/// A phone that goes without waiting for the answer, and files that are not as they said.
#[cfg(feature = "forms")]
fn leaves(
    b: &mut Bench,
    port: u16,
    to: &std::path::Path,
    said: &std::sync::mpsc::Receiver<ferret_plugins::Happened>,
    listening: &ferret_plugins::Listening,
) {
    use ferret_plugins::Happened;
    let one = b.write("una.txt", "kiwi");
    b.act("qr", &[&one], "");
    let data = b.plugin.data.clone().unwrap_or_default().join("shared");
    let shared: Value =
        serde_json::from_slice(&std::fs::read(data).unwrap_or_default()).unwrap_or_default();
    let base = format!("/t/{}", shared["token"].as_str().unwrap_or("?"));
    let next = |right: &dyn Fn(&Happened) -> bool| {
        let since = std::time::Instant::now();
        while since.elapsed() < Duration::from_secs(20) {
            match said.recv_timeout(Duration::from_secs(1)) {
                Ok(h) if right(&h) => return Some(h),
                _ => {}
            }
        }
        None
    };
    let post = |what: &str, says: usize, body: &str| {
        let mut line = TcpStream::connect(("127.0.0.1", port)).expect("the listener");
        write!(
            line,
            "POST {base}/{what} HTTP/1.1\r\nHost: x\r\nContent-Length: {says}\r\n\r\n{body}"
        )
        .expect("what is asked");
        line
    };
    let all = |mut line: TcpStream| {
        let mut out = String::new();
        let _ = line.read_to_string(&mut out);
        out
    };
    let files = json!({"files": {
        "0": {"fileName": "grande.txt", "size": 3}, "1": {"fileName": "cortado.txt", "size": 9},
    }})
    .to_string();
    let gone = post("prepare", files.len(), &files);
    let asks = |h: &Happened| matches!(h, Happened::Event(e) if e.ask);
    b.check(next(&asks).is_some(), "it does not ask");
    drop(gone);
    let left = next(&|h| matches!(h, Happened::Withdrawn(_)));
    b.check(left.is_some(), "the question stays when the phone has gone");

    let line = post("prepare", files.len(), &files);
    let Some(Happened::Event(asked)) = next(&asks) else {
        return b.fail("it does not ask again");
    };
    listening.answer(&asked.id, true);
    let yes = all(line);
    let yes = yes.split("\r\n\r\n").nth(1).unwrap_or_default();
    let yes: Value = serde_json::from_str(yes).unwrap_or_default();
    let place = |id: &str| {
        let text = |v: &Value| v.as_str().unwrap_or("?").to_owned();
        let (session, key) = (text(&yes["sessionId"]), text(&yes["files"][id]));
        format!("upload?sessionId={session}&fileId={id}&token={key}")
    };
    // Phones do not always know the size of a photo.
    let right = all(post(&place("0"), 10, "0123456789"));
    b.check(right.contains(" 200 "), format!("a longer one: {right}"));
    let line = post(&place("1"), 9, "0123");
    let _ = line.shutdown(std::net::Shutdown::Write);
    let wrong = all(line);
    b.check(wrong.contains(" 500 "), format!("half a file: {wrong}"));
    let over = next(&|h| matches!(h, Happened::Event(e) if e.text.contains("did not arrive")));
    b.check(over.is_some(), "it does not say that a file is missing");
    b.check(
        crate::bench::names(to).iter().eq(["grande.txt"]),
        format!("it has {:?}", crate::bench::names(to)),
    );
    let _ = std::fs::remove_file(to.join("grande.txt"));
    let shown = b.act("log", &[&one], "");
    b.says("log", &shown, "cortado.txt");
}

#[cfg(feature = "forms")]
fn said_without_encryption(shown: &Response) -> bool {
    crate::bench::said(shown).contains("without encryption")
}

fn target(shown: &Response) -> Option<String> {
    shown.blocks.iter().find_map(|x| match x {
        PreviewBlock::Choices { items } => Some(items.first()?.id.clone()),
        _ => None,
    })
}

fn info(port: u16) -> Value {
    json!({
        "alias": "Test phone", "version": "2.0", "deviceModel": "Kiwi", "deviceType": "mobile",
        "fingerprint": "test-phone", "port": port, "protocol": "http", "download": false,
    })
}

/// Answers those who ask who is there, as the protocol says.
fn greet(port: u16) {
    let ears = || -> std::io::Result<UdpSocket> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_reuse_address(true)?;
        #[cfg(unix)]
        socket.set_reuse_port(true)?;
        socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 53317).into())?;
        // Inside this computer: a firewall drops what comes from the network.
        socket.join_multicast_v4(&GROUP, &Ipv4Addr::LOCALHOST)?;
        Ok(socket.into())
    };
    let ears = match ears() {
        Ok(ears) => ears,
        Err(e) => return eprintln!("nobody listens to the greetings: {e}"),
    };
    let mut buf = [0; 4096];
    while let Ok((n, from)) = ears.recv_from(&mut buf) {
        let hello: Value = serde_json::from_slice(&buf[..n]).unwrap_or_default();
        let Some(port_of) = hello["port"].as_u64().filter(|_| hello["announce"] == true) else {
            continue;
        };
        let body = info(port).to_string();
        let port_of = u16::try_from(port_of).unwrap_or_default();
        if let Ok(mut line) = TcpStream::connect((from.ip(), port_of)) {
            let _ = write!(
                line,
                "POST /api/localsend/v2/register HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = line.read(&mut [0; 1024]);
        }
    }
}

fn serve(mut line: TcpStream, phone: &Phone) -> Option<()> {
    let (head, body) = request(&mut line)?;
    let path = head.split(' ').nth(1)?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let value = |key: &str| {
        let mut all = query.split('&').filter_map(|p| p.split_once('='));
        all.find(|(k, _)| *k == key).map(|(_, v)| v.to_owned())
    };
    let mut phone = phone.lock().ok()?;
    match path.rsplit('/').next()? {
        "register" => answer(&mut line, 200, &info(0).to_string()),
        "prepare-upload" => {
            if phone.asks_pin && value("pin").as_deref() != Some(PIN) {
                return answer(&mut line, 401, "{}");
            }
            let asked: Value = serde_json::from_slice(&body).ok()?;
            let names = asked["files"].as_object()?.iter();
            phone.names = names
                .map(|(id, f)| {
                    (
                        id.clone(),
                        f["fileName"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect();
            phone.files.clear();
            let tokens: Value = phone
                .names
                .keys()
                .map(|id| (id.clone(), json!(format!("t{id}"))))
                .collect();
            let reply = json!({"sessionId": "s", "files": tokens});
            answer(&mut line, 200, &reply.to_string())
        }
        "upload" => {
            let id = value("fileId")?;
            if value("token") != Some(format!("t{id}")) || value("sessionId")? != "s" {
                return answer(&mut line, 403, "");
            }
            phone.files.insert(id, body);
            answer(&mut line, 200, "")
        }
        _ => answer(&mut line, 404, ""),
    }
}

/// Stopped at the end, also when a case breaks.
#[cfg(target_os = "linux")]
struct Running(Child);

#[cfg(target_os = "linux")]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program of LocalSend, with its encryption and its rules, in a terminal of its own.
#[cfg(target_os = "linux")]
fn real(b: &mut Bench, program: &Path, one: &Path, folder: &Path) {
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|l| l.local_addr())
        .expect("a free port")
        .port();
    let got = b.work.join("recibido");
    let home = b.work.join("casa de localsend");
    for dir in [&got, &home] {
        std::fs::create_dir_all(dir).expect("a folder");
    }
    // It asks with a key, so it needs a terminal: `script` makes one.
    let mut child = Command::new("script")
        .args(["-qfec", "exec \"$LOCALSEND\"", "/dev/null"])
        .env("LOCALSEND", program)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("TERM", "xterm")
        .env("LOCALSEND_ALIAS", "Real LocalSend")
        .env("LOCALSEND_PORT", port.to_string())
        .env("LOCALSEND_DESTINATION", &got)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("script");
    let mut keys = child.stdin.take().expect("its keys");
    let mut screen = child.stdout.take().expect("its screen");
    let _running = Running(child);
    std::thread::spawn(move || {
        let mut buf = [0; 4096];
        let mut last = String::new();
        while let Ok(n @ 1..) = screen.read(&mut buf) {
            last += &String::from_utf8_lossy(&buf[..n]);
            if last.contains("Accept?") {
                let _ = keys.write_all(b"y").and_then(|()| keys.flush());
                last.clear();
            }
        }
    });
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let shown = b.act("address", &[one, folder], &format!("127.0.0.1:{port}"));
    b.says("the real LocalSend", &shown, "Real LocalSend");
    let Some(target) = target(&shown) else {
        return;
    };
    // Another device with its address is not trusted.
    let mut other: Value = serde_json::from_str(&target).unwrap_or_default();
    other["fingerprint"] = "00".repeat(32).into();
    let bad = b.try_act("to", &[one], &other.to_string(), "");
    b.check(
        bad.is_err(),
        "it sends to a device with another certificate",
    );
    let sent = b.act_on("to", &[one, folder], &target, "");
    b.says("to the real LocalSend", &sent, "3 files sent");
    let size = |name: &str| got.join(name).metadata().map(|m| m.len()).ok();
    // This program puts all the files together.
    b.check(
        size("canción ñ.txt") == Some(4) && size("foto.jpg") == Some(3_000_000),
        format!("the real LocalSend has {:?}", crate::bench::names(&got)),
    );
}

/// The real LocalSend sends to this computer. It only knows the usual port.
#[cfg(all(target_os = "linux", feature = "forms"))]
fn real_sends(b: &mut Bench, program: &Path, one: &Path, folder: &Path) {
    use ferret_plugins::Happened;
    if TcpListener::bind(("0.0.0.0", 53317)).is_err() {
        return b.skip("the port of LocalSend is in use");
    }
    let to = b.work.join("del LocalSend de verdad");
    let home = b.work.join("casa de localsend");
    std::fs::create_dir_all(&to).expect("a folder");
    let (say, said) = std::sync::mpsc::channel();
    let on = move |h: Happened| {
        let _ = say.send(h);
    };
    let listening = match b.plugin.listen("receive", Some(&to), on) {
        Ok(listening) => listening,
        Err(e) => return b.fail(format!("receive: {e}")),
    };
    let _ = said.recv_timeout(Duration::from_secs(10));
    let child = Command::new(program)
        .args(["send", "--to", "127.0.0.1"])
        .args([one, folder])
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("LOCALSEND_ALIAS", "Real LocalSend")
        .env("LOCALSEND_PORT", "53327")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("LocalSend");
    let _running = Running(child);
    let mut heard = Vec::new();
    while let Ok(happened) = said.recv_timeout(Duration::from_secs(15)) {
        if let Happened::Event(e) = happened {
            if e.ask {
                listening.answer(&e.id, true);
            }
            heard.push(format!("{}: {}", e.title, e.text));
            if e.text.contains("saved in") {
                break;
            }
        }
    }
    let size = |name: &str| to.join(name).metadata().map(|m| m.len()).ok();
    let photo = size("viaje/día 1/foto.jpg").or(size("foto.jpg"));
    b.check(
        size("canción ñ.txt") == Some(4) && photo == Some(3_000_000),
        format!(
            "from the real LocalSend: {heard:?}, {:?}",
            crate::bench::names(&to)
        ),
    );
    let known = heard.first().is_some_and(|h| h.contains("Real LocalSend"));
    b.check(known, format!("who sends is {heard:?}"));
    listening.finish(Duration::from_secs(3));
}
