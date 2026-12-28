//! Just enough HTTP to be asked: requests with their body, over TLS or without it.
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use rustls::crypto::ring;
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::identity;

const MAX_HEAD: u64 = 64 * 1024;
const READ: Duration = Duration::from_secs(30);

pub trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub type Line = BufReader<Box<dyn Stream>>;

pub struct Request {
    pub method: String,
    /// Without what goes after `?`.
    pub path: String,
    pub query: BTreeMap<String, String>,
    headers: BTreeMap<String, String>,
    /// It came with our certificate.
    pub safe: bool,
}

/// With our certificate.
pub fn config() -> Result<Arc<ServerConfig>, String> {
    let us = identity::ours()?;
    // See `http.rs`.
    #[allow(deprecated)]
    let provider = Arc::new(ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_no_client_auth()
        .with_single_cert(us.chain(), us.key())
        .map_err(|e| e.to_string())?;
    Ok(Arc::new(config))
}

/// Whether who called has gone without waiting for the answer. It says nothing more while it
/// waits, so anything that comes is its goodbye.
pub fn gone(tcp: &TcpStream, safe: bool) -> bool {
    let _ = tcp.set_read_timeout(Some(Duration::from_millis(2)));
    let mut next = [0; 5];
    let gone = match tcp.peek(&mut next) {
        Ok(0) => true,
        // An alert of TLS, on its own or inside the encryption.
        Ok(n) => safe && n == 5 && (next[0] == 0x15 || (next[0] == 0x17 && next[3..] == [0, 19])),
        Err(e) => !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut),
    };
    let _ = tcp.set_read_timeout(Some(READ));
    gone
}

/// Who calls says with its first byte whether it wants TLS.
pub fn open(tcp: TcpStream, config: &Arc<ServerConfig>) -> io::Result<(Line, bool)> {
    tcp.set_nonblocking(false)?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(READ))?;
    tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut first = [0];
    if tcp.peek(&mut first)? == 0 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    let safe = first[0] == 0x16;
    let line: Box<dyn Stream> = if safe {
        let tls = ServerConnection::new(config.clone()).map_err(io::Error::other)?;
        Box::new(StreamOwned::new(tls, tcp))
    } else {
        Box::new(tcp)
    };
    Ok((BufReader::with_capacity(1 << 16, line), safe))
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = text.get(i + 1..i + 3);
        let code = code.and_then(|c| u8::from_str_radix(c, 16).ok());
        match (bytes[i], code) {
            (b'%', Some(code)) => {
                out.push(code);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What is asked, up to its body.
pub fn read(line: &mut Line, safe: bool) -> Option<Request> {
    let mut head = line.by_ref().take(MAX_HEAD).lines();
    let first = head.next()?.ok()?;
    let mut words = first.split(' ');
    let (method, target) = (words.next()?.to_owned(), words.next()?);
    let mut headers = BTreeMap::new();
    loop {
        let one = head.next()?.ok()?;
        if one.is_empty() {
            break;
        }
        let (key, value) = one.split_once(':')?;
        headers.insert(key.to_ascii_lowercase(), value.trim().to_owned());
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query.split('&').filter_map(|p| p.split_once('='));
    Some(Request {
        method,
        path: unescape(path),
        query: query.map(|(k, v)| (unescape(k), unescape(v))).collect(),
        headers,
        safe,
    })
}

impl Request {
    pub fn value(&self, key: &str) -> &str {
        self.query.get(key).map_or("", String::as_str)
    }

    /// How long it says that its body is. Nothing when it comes in pieces, which say where
    /// they end.
    pub fn length(&self) -> Option<u64> {
        let header = |key: &str| self.headers.get(key).map(String::as_str);
        let pieces = header("transfer-encoding").is_some_and(|v| v.contains("chunked"));
        let length = header("content-length").and_then(|v| v.parse().ok());
        (!pieces).then(|| length.unwrap_or(0))
    }

    /// Its body, as it comes.
    pub fn body<'a>(&self, line: &'a mut Line) -> io::Result<Box<dyn Read + 'a>> {
        let header = |key: &str| self.headers.get(key).map(String::as_str);
        if header("expect").is_some_and(|v| v.eq_ignore_ascii_case("100-continue")) {
            let out = line.get_mut();
            out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
            out.flush()?;
        }
        if header("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
            return Ok(Box::new(Chunks {
                line,
                left: 0,
                first: true,
                over: false,
            }));
        }
        let length = header("content-length").and_then(|v| v.parse().ok());
        Ok(Box::new(line.take(length.unwrap_or(0))))
    }

    /// The same, when it has to be small.
    pub fn small_body(&self, line: &mut Line) -> io::Result<Vec<u8>> {
        const MOST: u64 = 8 << 20;
        let mut out = Vec::new();
        self.body(line)?.take(MOST).read_to_end(&mut out)?;
        Ok(out)
    }
}

/// A body whose length is not known when it begins.
struct Chunks<'a> {
    line: &'a mut Line,
    left: u64,
    first: bool,
    over: bool,
}

impl Read for Chunks<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 && !self.over {
            let mut size = String::new();
            if !self.first {
                self.line.by_ref().take(2).read_line(&mut size)?;
                size.clear();
            }
            self.first = false;
            self.line.by_ref().take(1024).read_line(&mut size)?;
            let size = size.split(';').next().unwrap_or_default().trim();
            let bad = |_| io::Error::from(ErrorKind::InvalidData);
            self.left = u64::from_str_radix(size, 16).map_err(bad)?;
            self.over = self.left == 0;
            // What is after the last piece is of the body too.
            while self.over {
                let mut end = String::new();
                if self.line.by_ref().take(1024).read_line(&mut end)? <= 2 {
                    break;
                }
            }
        }
        if self.over {
            return Ok(0);
        }
        let most = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let n = self.line.read(&mut buf[..most])?;
        if n == 0 && most > 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// The beginning of an answer. `more` are whole lines.
pub fn head(line: &mut Line, status: u16, kind: &str, length: u64, more: &str) -> io::Result<()> {
    let out = line.get_mut();
    let word = if status < 300 { "OK" } else { "No" };
    write!(
        out,
        "HTTP/1.1 {status} {word}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n{more}\r\n"
    )
}

pub fn answer(line: &mut Line, status: u16, kind: &str, body: &str) -> io::Result<()> {
    head(line, status, kind, body.len() as u64, "")?;
    let out = line.get_mut();
    out.write_all(body.as_bytes())?;
    out.flush()
}

pub fn json(line: &mut Line, status: u16, body: &str) -> io::Result<()> {
    answer(line, status, "application/json", body)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(io::Cursor<Vec<u8>>);
    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            // As a network does, not all at once.
            let most = buf.len().min(7);
            self.0.read(&mut buf[..most])
        }
    }
    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn asked(text: &str) -> Option<(Request, Vec<u8>)> {
        let fake: Box<dyn Stream> = Box::new(Fake(io::Cursor::new(text.as_bytes().to_vec())));
        let mut line = BufReader::new(fake);
        let request = read(&mut line, false)?;
        let body = request.small_body(&mut line).ok()?;
        Some((request, body))
    }

    #[test]
    fn requests_with_both_kinds_of_body() {
        let (r, body) =
            asked("POST /a%20b?x=1%2B&y= HTTP/1.1\r\nContent-Length: 3\r\n\r\nabcdef").unwrap();
        assert_eq!(
            (r.path.as_str(), r.value("x"), body),
            ("/a b", "1+", b"abc".to_vec())
        );
        let chunks = "PUT / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\nA;x\r\n0123456789\r\n0\r\n\r\n";
        assert_eq!(asked(chunks).unwrap().1, b"abc0123456789");
        assert!(asked(&chunks[..chunks.len() - 14]).is_none());
        assert!(asked("nothing").is_none());
        assert_eq!(unescape("%ñ%4"), "%ñ%4");
    }
}
