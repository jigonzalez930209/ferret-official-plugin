//! Who is near: LocalSend answers when somebody greets on the network.
use std::collections::BTreeMap;
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};

use crate::http::{Fault, Server, read_request};
use crate::identity;

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
pub const PORT: u16 = 53317;
/// How long the answers are waited for.
const LISTEN: Duration = Duration::from_millis(2500);
const REGISTER: &str = "/api/localsend/v2/register";

/// What the devices say of themselves.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Info {
    pub alias: String,
    pub version: String,
    pub device_model: Option<String>,
    pub device_type: Option<String>,
    pub fingerprint: String,
    pub port: Option<u16>,
    pub protocol: Option<String>,
    pub download: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announce: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Device {
    pub alias: String,
    pub model: String,
    pub address: SocketAddr,
    pub https: bool,
    /// Of its certificate, which it must still have when the files go.
    pub fingerprint: String,
}

impl Device {
    fn new(info: Info, ip: IpAddr) -> Option<Self> {
        let https = info.protocol.as_deref() != Some("http");
        let device = Self {
            alias: info.alias,
            model: info.device_model.or(info.device_type).unwrap_or_default(),
            address: SocketAddr::new(ip, info.port.unwrap_or(PORT)),
            https,
            fingerprint: info.fingerprint,
        };
        // Without one there would be no way to know that it is the same.
        (near(ip) && !(https && device.fingerprint.is_empty())).then_some(device)
    }

    pub fn server(&self) -> Server<'_> {
        Server {
            address: self.address,
            https: self.https,
            fingerprint: &self.fingerprint,
        }
    }
}

/// Only what is on the same network: nothing goes to the internet.
pub fn near(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

/// What is said of this computer.
pub fn ourselves(port: u16) -> Result<Info, String> {
    let name = std::fs::read_to_string("/etc/hostname").ok();
    let name = name.or_else(|| std::env::var("COMPUTERNAME").ok());
    let name = name.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    Ok(Info {
        alias: name.map_or("Ferret".into(), |n| format!("Ferret ({n})")),
        version: "2.0".into(),
        device_model: Some("Ferret".into()),
        device_type: Some("desktop".into()),
        // Newer versions check that it is that of our certificate.
        fingerprint: identity::fingerprint(&identity::ours()?.cert),
        port: Some(port),
        protocol: Some("http".into()),
        download: false,
        announce: None,
    })
}

/// The devices that answer. `tick` is called meanwhile.
pub fn search(tick: &(dyn Fn() + Sync)) -> Result<Vec<Device>, String> {
    let us = ourselves(PORT)?;
    let found = Mutex::new(BTreeMap::new());
    let interfaces = interfaces();
    // Also inside this computer, for a program that listens only there.
    let mut rooms = interfaces.clone();
    if !rooms.contains(&Ipv4Addr::LOCALHOST) {
        rooms.push(Ipv4Addr::LOCALHOST);
    }
    greet(&rooms, us.clone(), &found, tick);
    if found
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_empty()
    {
        // Many networks and firewalls do not let the greeting, or its answer, through.
        knock(&interfaces, &us, &found, tick);
    }
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut all: Vec<Device> = found.into_values().collect();
    all.sort_by_key(|d| (d.alias.to_lowercase(), d.address));
    Ok(all)
}

type Found = Mutex<BTreeMap<String, Device>>;

fn add(found: &Found, us: &Info, info: Info, ip: IpAddr) {
    if info.fingerprint == us.fingerprint {
        return;
    }
    if let Some(device) = Device::new(info, ip) {
        let key = if device.fingerprint.is_empty() {
            device.address.to_string()
        } else {
            device.fingerprint.clone()
        };
        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
        found.entry(key).or_insert(device);
    }
}

/// The addresses of this computer on its networks, without those of its containers.
pub fn interfaces() -> Vec<Ipv4Addr> {
    let all = if_addrs::get_if_addrs().unwrap_or_default();
    let real = |name: &str| {
        let made = ["docker", "br-", "veth", "virbr", "vEthernet"];
        !made.iter().any(|m| name.starts_with(m))
    };
    let mut out: Vec<Ipv4Addr> = all
        .iter()
        .filter(|i| real(&i.name))
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && near(i.ip()) => Some(ip),
            _ => None,
        })
        .take(4)
        .collect();
    if out.is_empty() {
        out.push(Ipv4Addr::LOCALHOST);
    }
    out
}

/// The address that goes out to the rest of the network is the first one: it is the one that a
/// phone can reach, and not that of a virtual machine or a VPN. Nothing is sent to know it.
pub fn reachable() -> Vec<Ipv4Addr> {
    let mut all = interfaces();
    let out = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| {
        s.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
        s.local_addr()
    });
    if let Ok(SocketAddr::V4(out)) = out {
        all.sort_by_key(|ip| ip != out.ip());
    }
    all
}

/// Answers to those who greet, and greets, until `over`: so the others see this computer.
/// `blocked` is told whether a firewall stops what comes: our own greeting has to come back.
pub fn be_seen(us: &Info, over: &AtomicBool, blocked: &dyn Fn(bool)) {
    let Ok(hello) = serde_json::to_vec(&Info {
        announce: Some(true),
        ..us.clone()
    }) else {
        return;
    };
    let Ok(json) = serde_json::to_string(us) else {
        return;
    };
    let mut known = Vec::new();
    let mut ears = None;
    let mut heard = false;
    let mut told = None;
    let mut tell = |now: bool| {
        if told != Some(now) {
            told = Some(now);
            blocked(now);
        }
    };
    let mut buf = [0; 4096];
    while !over.load(Ordering::Relaxed) {
        // The network can change while it listens.
        let now = interfaces();
        if now != known || ears.is_none() {
            ears = shared_socket().ok();
            if let Some(ears) = &ears {
                for ip in now.iter().chain([&Ipv4Addr::LOCALHOST]) {
                    let _ = ears.join_multicast_v4(&GROUP, ip);
                }
                let _ = ears.set_read_timeout(Some(Duration::from_millis(500)));
            }
            heard = false;
            known = now;
        }
        let mut greeted = false;
        if !heard {
            for ip in &known {
                greeted |= !ip.is_loopback() && say(*ip, &hello).is_ok();
            }
        }
        let Some(ears) = &ears else {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        };
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(10) && !over.load(Ordering::Relaxed) {
            // Windows does not send it back through its firewall, so nothing is known there.
            if cfg!(unix) && greeted && !heard && since.elapsed() > Duration::from_secs(3) {
                greeted = false;
                tell(true);
            }
            let Ok((n, from)) = ears.recv_from(&mut buf) else {
                continue;
            };
            let info = serde_json::from_slice::<Info>(&buf[..n]).ok();
            let Some(info) = info.filter(|i| i.announce == Some(true) && near(from.ip())) else {
                continue;
            };
            if info.fingerprint == us.fingerprint {
                // Our own greeting, or our actions, which only look for others.
                if !from.ip().is_loopback() && info.port == us.port {
                    heard = true;
                    tell(false);
                }
                continue;
            }
            if let Some(device) = Device::new(info, from.ip()) {
                let wait = Duration::from_secs(1);
                let _ = device
                    .server()
                    .post_json(REGISTER, &json, wait, wait, &mut || {});
            }
        }
    }
}

/// Another program can be listening there: LocalSend itself.
fn shared_socket() -> std::io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    socket.set_reuse_port(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, PORT).into())?;
    Ok(socket.into())
}

fn greet(interfaces: &[Ipv4Addr], mut us: Info, found: &Found, tick: &(dyn Fn() + Sync)) {
    // The usual port is the one that a firewall lets through.
    let server = TcpListener::bind((Ipv4Addr::UNSPECIFIED, PORT));
    let Ok(server) = server.or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))) else {
        return;
    };
    us.port = server.local_addr().ok().map(|a| a.port());
    let mut hello = us.clone();
    hello.announce = Some(true);
    let (Ok(hello), Ok(answer)) = (serde_json::to_vec(&hello), serde_json::to_string(&us)) else {
        return;
    };
    let ears = shared_socket().ok();
    if let Some(ears) = &ears {
        for ip in interfaces {
            let _ = ears.join_multicast_v4(&GROUP, ip);
        }
        let _ = ears.set_read_timeout(Some(Duration::from_millis(100)));
    }
    let _ = server.set_nonblocking(true);
    let over = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Those that call back.
        scope.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                match server.accept() {
                    Ok((mut line, from)) => {
                        let (us, answer) = (&us, &answer);
                        scope.spawn(move || {
                            if let Some(info) = called(&mut line, answer) {
                                add(found, us, info, from.ip());
                            }
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        // Those that answer to all.
        if let Some(ears) = &ears {
            scope.spawn(|| {
                let mut buf = [0; 4096];
                while !over.load(Ordering::Relaxed) {
                    if let Ok((n, from)) = ears.recv_from(&mut buf)
                        && let Ok(info) = serde_json::from_slice(&buf[..n])
                    {
                        add(found, &us, info, from.ip());
                    }
                }
            });
        }
        let start = Instant::now();
        let mut greeted = 0;
        while start.elapsed() < LISTEN {
            // Twice: a phone that sleeps may miss the first one.
            if greeted < 2 && start.elapsed() >= Duration::from_millis(700) * greeted {
                greeted += 1;
                for ip in interfaces {
                    let _ = say(*ip, &hello);
                }
            }
            tick();
            std::thread::sleep(Duration::from_millis(100));
        }
        over.store(true, Ordering::Relaxed);
    });
}

fn say(from: Ipv4Addr, hello: &[u8]) -> std::io::Result<()> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.bind(&SocketAddrV4::new(from, 0).into())?;
    socket.set_multicast_if_v4(&from)?;
    socket.set_multicast_loop_v4(true)?;
    let socket: UdpSocket = socket.into();
    socket.send_to(hello, (GROUP, PORT)).map(|_| ())
}

fn called(line: &mut TcpStream, answer: &str) -> Option<Info> {
    line.set_nonblocking(false).ok()?;
    line.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    line.set_write_timeout(Some(Duration::from_secs(1))).ok()?;
    let (what, body) = read_request(line)?;
    let info = what
        .contains(REGISTER)
        .then(|| serde_json::from_slice(&body));
    let _ = write!(
        line,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
    info?.ok()
}

/// Asks each address of the network, as LocalSend does when nobody answers.
fn knock(interfaces: &[Ipv4Addr], us: &Info, found: &Found, tick: &(dyn Fn() + Sync)) {
    let addresses: Vec<Ipv4Addr> = interfaces
        .iter()
        .flat_map(|ip| {
            let [a, b, c, us] = ip.octets();
            let range = if ip.is_loopback() { 1..=1 } else { 1..=254 };
            let others = range.filter(move |d| ip.is_loopback() || *d != us);
            others.map(move |d| Ipv4Addr::new(a, b, c, d))
        })
        .collect();
    let next = AtomicUsize::new(0);
    let left = AtomicUsize::new(64);
    std::thread::scope(|scope| {
        for _ in 0..64 {
            scope.spawn(|| {
                while let Some(ip) = addresses.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let address = SocketAddr::new((*ip).into(), PORT);
                    if let Some(device) = ask(address, us, Duration::from_millis(500)) {
                        let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                        let key = device.fingerprint.clone();
                        if key != us.fingerprint {
                            found.entry(key).or_insert(device);
                        }
                    }
                }
                left.fetch_sub(1, Ordering::Relaxed);
            });
        }
        while left.load(Ordering::Relaxed) > 0 {
            tick();
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}

/// The device at an address, if there is one.
pub fn ask(address: SocketAddr, us: &Info, connect: Duration) -> Option<Device> {
    let json = serde_json::to_string(us).ok()?;
    for https in [true, false] {
        let server = Server {
            address,
            https,
            fingerprint: "",
        };
        let wait = Duration::from_secs(3);
        match server.post_json(REGISTER, &json, connect, wait, &mut || {}) {
            Ok(answer) if answer.status == 200 => {
                let mut info: Info = serde_json::from_slice(&answer.body).ok()?;
                info.port = Some(address.port());
                info.protocol = Some(if https { "https" } else { "http" }.into());
                if https {
                    // What it is, and not what it says.
                    info.fingerprint = answer.fingerprint;
                }
                return Device::new(info, address.ip());
            }
            Err(Fault::Away(_)) => return None,
            // It is there: perhaps it does not speak with a certificate.
            _ => {}
        }
    }
    None
}

/// `192.168.1.20`, or `192.168.1.20:53317`.
pub fn address(text: &str) -> Option<SocketAddr> {
    let text = text.trim();
    let alone = |t: &str| t.parse().ok().map(|ip: IpAddr| SocketAddr::new(ip, PORT));
    let address = alone(text).or_else(|| text.parse().ok())?;
    near(address.ip()).then_some(address)
}
