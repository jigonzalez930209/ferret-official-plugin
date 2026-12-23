//! Just enough HTTP to talk with LocalSend, which signs its own certificate. There is no
//! authority to ask about it: what counts is that it is the one of the chosen device.
use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, Error, StreamOwned,
};

use crate::identity;

/// An answer longer than this is not from LocalSend.
const MOST: usize = 8 << 20;
/// How often it is told that it is still waiting.
const TICK: Duration = Duration::from_millis(300);

#[derive(Debug)]
struct Pinned {
    provider: Arc<CryptoProvider>,
    /// The fingerprint it must have. Empty, any.
    wanted: String,
    /// The one it has.
    seen: Mutex<String>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let sum = identity::fingerprint(cert);
        let right = self.wanted.is_empty() || self.wanted.eq_ignore_ascii_case(&sum);
        *self.seen.lock().unwrap_or_else(PoisonError::into_inner) = sum;
        if right {
            Ok(ServerCertVerified::assertion())
        } else {
            let other = CertificateError::ApplicationVerificationFailure;
            Err(Error::InvalidCertificate(other))
        }
    }

    // That it has the key of the certificate: without this anybody could show a copy.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, known)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, known)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        let known = &self.provider.signature_verification_algorithms;
        known.supported_schemes()
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
    /// That of the certificate; empty without one.
    pub fingerprint: String,
}

/// Why there is no answer.
#[derive(Debug)]
pub enum Fault {
    /// Nobody is there.
    Away(io::Error),
    /// Somebody is, but went silent or the line was cut.
    Line(io::Error),
    /// It is not the device that was chosen.
    Other,
    /// It does not speak with a certificate, or not as LocalSend does.
    Talk(String),
}

impl From<io::Error> for Fault {
    fn from(e: io::Error) -> Self {
        let tls = e.get_ref().and_then(|e| e.downcast_ref::<Error>());
        match tls {
            Some(Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure)) => {
                Self::Other
            }
            Some(e) => Self::Talk(e.to_string()),
            None => Self::Line(e),
        }
    }
}

pub struct Server<'a> {
    pub address: SocketAddr,
    pub https: bool,
    /// Empty when it is not known yet.
    pub fingerprint: &'a str,
}

pub struct Body<'a> {
    pub length: u64,
    pub from: &'a mut dyn Read,
    /// Hears how much has gone.
    pub sent: &'a mut dyn FnMut(u64),
}

impl Server<'_> {
    pub fn post_json(
        &self,
        path: &str,
        json: &str,
        connect: Duration,
        patience: Duration,
        tick: &mut dyn FnMut(),
    ) -> Result<Answer, Fault> {
        let body = Body {
            length: json.len() as u64,
            from: &mut json.as_bytes(),
            sent: &mut |_| {},
        };
        self.post(path, "application/json", body, connect, patience, tick)
    }

    /// `patience` is how long it waits for the answer; `tick` is called meanwhile.
    pub fn post(
        &self,
        path: &str,
        kind: &str,
        body: Body<'_>,
        connect: Duration,
        patience: Duration,
        tick: &mut dyn FnMut(),
    ) -> Result<Answer, Fault> {
        let tcp = TcpStream::connect_timeout(&self.address, connect).map_err(Fault::Away)?;
        tcp.set_nodelay(true)?;
        tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
        // For the greeting. The answer may need somebody to press a button.
        tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
        let clock = tcp.try_clone()?;
        // The other one is built with a C compiler and an assembler, and LocalSend itself has
        // no key exchange that only it would have.
        #[allow(deprecated)]
        let provider = Arc::new(ring::default_provider());
        let pinned = Arc::new(Pinned {
            provider: provider.clone(),
            wanted: self.fingerprint.to_owned(),
            seen: Mutex::default(),
        });
        let mut line: Box<dyn Stream> = if self.https {
            let us = identity::ours().map_err(Fault::Talk)?;
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| Fault::Talk(e.to_string()))?
                .dangerous()
                .with_custom_certificate_verifier(pinned.clone())
                .with_client_auth_cert(us.chain(), us.key())
                .map_err(|e| Fault::Talk(e.to_string()))?;
            let name = ServerName::from(self.address.ip());
            let mut tls = ClientConnection::new(Arc::new(config), name)
                .map_err(|e| Fault::Talk(e.to_string()))?;
            let mut tcp = tcp;
            while tls.is_handshaking() {
                tls.complete_io(&mut tcp)?;
            }
            Box::new(StreamOwned::new(tls, tcp))
        } else {
            Box::new(tcp)
        };
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.address, body.length
        );
        let written = line
            .write_all(head.as_bytes())
            .and_then(|()| pour(body, &mut line))
            .and_then(|()| line.flush());
        clock.set_read_timeout(Some(TICK))?;
        // It may have said no before it had it all: its reason is worth more.
        let patience = if written.is_ok() { patience } else { TICK * 4 };
        let answer = read_answer(&mut line, patience, tick);
        let (status, body) = match (written, answer) {
            (_, Ok(answer)) => answer,
            (Err(e), Err(_)) | (Ok(()), Err(e)) => return Err(e.into()),
        };
        let fingerprint = pinned
            .seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        Ok(Answer {
            status,
            body,
            fingerprint,
        })
    }
}

fn pour(body: Body<'_>, line: &mut dyn Write) -> io::Result<()> {
    let mut left = body.length;
    let mut buf = vec![0; 1 << 17];
    while left > 0 {
        let most = usize::try_from(left).unwrap_or(usize::MAX).min(buf.len());
        let n = body.from.read(&mut buf[..most])?;
        if n == 0 {
            return Err(io::Error::other("the file has changed"));
        }
        line.write_all(&buf[..n])?;
        left -= n as u64;
        (body.sent)(body.length - left);
    }
    Ok(())
}

fn read_answer(
    line: &mut dyn Read,
    patience: Duration,
    tick: &mut dyn FnMut(),
) -> io::Result<(u16, Vec<u8>)> {
    let start = std::time::Instant::now();
    let mut all = Vec::new();
    let mut buf = [0; 1 << 14];
    loop {
        if let Some(answer) = parse(&all, false) {
            return Ok(answer);
        }
        match line.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => all.extend_from_slice(&buf[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if start.elapsed() > patience {
                    return Err(ErrorKind::TimedOut.into());
                }
                tick();
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            // Closed without a goodbye, as many do.
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        if all.len() > MOST {
            return Err(io::Error::other("the answer is too long"));
        }
    }
    parse(&all, true).ok_or_else(|| ErrorKind::UnexpectedEof.into())
}

/// The answer, if it is whole. `closed` is that no more will come.
fn parse(all: &[u8], closed: bool) -> Option<(u16, Vec<u8>)> {
    let end = all.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&all[..end]);
    let mut lines = head.lines();
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let body = &all[end + 4..];
    if status == 204 {
        return Some((status, Vec::new()));
    }
    let mut length = None;
    for line in lines {
        let (key, value) = line.split_once(':')?;
        let value = value.trim();
        if key.eq_ignore_ascii_case("content-length") {
            length = value.parse::<usize>().ok();
        } else if key.eq_ignore_ascii_case("transfer-encoding") && value.contains("chunked") {
            return unchunk(body).map(|b| (status, b));
        }
    }
    match length {
        Some(n) => body.get(..n).map(|b| (status, b.to_vec())),
        None => closed.then(|| (status, body.to_vec())),
    }
}

fn unchunk(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&body[..end]).ok()?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        body = &body[end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size.checked_add(2)?..)?;
    }
}

/// `a b` → `a%20b`.
pub fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out += &format!("%{b:02X}");
        }
    }
    out
}

/// What is asked of us, and its body.
pub fn read_request(line: &mut dyn Read) -> Option<(String, Vec<u8>)> {
    let mut all = Vec::new();
    let mut buf = [0; 4096];
    loop {
        if let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&all[..end]).into_owned();
            let length = head.lines().skip(1).find_map(|l| {
                let (key, value) = l.split_once(':')?;
                let it_is = key.eq_ignore_ascii_case("content-length");
                it_is.then(|| value.trim().parse::<usize>().ok())?
            });
            if let Some(body) = all[end + 4..].get(..length.unwrap_or(0)) {
                return Some((head.lines().next()?.to_owned(), body.to_vec()));
            }
        }
        let n = line.read(&mut buf).ok()?;
        if n == 0 || all.len() > 1 << 16 {
            return None;
        }
        all.extend_from_slice(&buf[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_as_they_come() {
        let known = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse(known, false), Some((200, b"{}".to_vec())));
        assert_eq!(parse(&known[..known.len() - 1], true), None);
        assert_eq!(
            parse(b"HTTP/1.1 204 No Content\r\n\r\n", false),
            Some((204, vec![]))
        );
        let open = b"HTTP/1.0 403 No\r\nServer: x\r\n\r\nno";
        assert_eq!(parse(open, false), None);
        assert_eq!(parse(open, true), Some((403, b"no".to_vec())));
        let chunks = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\nA;x=1\r\n0123456789\r\n0\r\n\r\n";
        assert_eq!(parse(chunks, false), Some((200, b"abc0123456789".to_vec())));
        assert_eq!(parse(&chunks[..60], false), None);
        assert_eq!(escape("a b/ñ"), "a%20b%2F%C3%B1");
    }
}
