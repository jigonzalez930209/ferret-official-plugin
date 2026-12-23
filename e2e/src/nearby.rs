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

    #[cfg(target_os = "linux")]
    if let Some(program) = beside("localsend-cli") {
        real(b, &program, &one, &folder);
    } else {
        eprintln!("the real LocalSend is not here: only the device of the test was tried");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = beside;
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
