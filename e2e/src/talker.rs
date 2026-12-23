//! The assistant, with a program that answers as Ollama or as LM Studio do, and says what
//! it was given: so each format is known to arrive to the model.
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

use crate::bench::Bench;

/// The ports where the plugin looks, in its order.
const PORTS: [u16; 4] = [11434, 1234, 8080, 1337];

pub fn run(b: &mut Bench) {
    let free = PORTS
        .iter()
        .find_map(|p| Some((*p, TcpListener::bind(("127.0.0.1", *p)).ok()?)));
    let Some((port, listener)) = free else {
        return b.skip("the ports of the models are all in use");
    };
    let ollama = port == PORTS[0];
    std::thread::spawn(move || {
        for line in listener.incoming().flatten() {
            std::thread::spawn(move || serve(line, ollama));
        }
    });

    let extensions = b.plugin.manifest.actions[0].extensions.clone();
    let files: Vec<PathBuf> = extensions
        .iter()
        .map(|ext| {
            let name = format!("a.{ext}");
            let body = "The kiwi is a fruit of New Zealand";
            match ext.as_str() {
                "html" => b.write(&name, format!("<p>{body}</p><script>no()</script>")),
                "txt" | "log" | "json" | "xml" | "srt" => b.write(&name, body),
                other => b.sample(&format!("sample.{other}"), &name),
            }
        })
        .collect();
    let shown = b.act("models", &[&files[0]], "");
    b.says("models", &shown, "echo:1b");
    b.act_on("use", &[&files[0]], &format!("{port}/echo:1b"), "");
    for (path, ext) in files.iter().zip(&extensions) {
        let shown = b.act("summary", &[path], "");
        b.says(&format!("the summary of a .{ext}"), &shown, "I was given");
        if ext == "html" {
            b.says("the summary of a page", &shown, "New Zealand");
        }
        let shown = b.act("ask", &[path], "Is it a fruit?");
        b.says(
            &format!("the answer about a .{ext}"),
            &shown,
            "Is it a fruit",
        );
        let shown = b.act("names", &[path], "");
        let new = path.with_file_name(format!("Good name.{ext}"));
        b.check(
            shown.changes.len() == 1 && shown.changes[0].to == new,
            format!("the name for a .{ext}: {:?}", shown.changes),
        );
    }
    let folder = b.work.join("suelto");
    for name in ["uno.txt", "dos.txt", "tres.jpg", "cuatro.pdf"] {
        b.write(&format!("suelto/{name}"), "x");
    }
    let shown = b.act("order", &[&folder], "");
    b.check(
        shown.changes.len() == 3
            && shown
                .changes
                .iter()
                .all(|c| c.to.starts_with(folder.join("Things"))),
        format!("the order: {:?}", shown.changes),
    );
    b.check(
        folder.join("uno.txt").is_file(),
        "it moved something by itself",
    );
}

fn serve(mut line: TcpStream, ollama: bool) -> Option<()> {
    let (head, body) = request(&mut line)?;
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let reply = match head.split(' ').nth(1)? {
        "/api/tags" if ollama => r#"{"models":[{"name":"echo:1b"}]}"#.to_owned(),
        "/v1/models" if !ollama => r#"{"data":[{"id":"echo:1b"}]}"#.to_owned(),
        "/api/chat" | "/v1/chat/completions" => {
            let asked = body["messages"][1]["content"].as_str().unwrap_or_default();
            let shape = body.get("format").or(body.get("response_format"));
            let shape = shape.map(ToString::to_string).unwrap_or_default();
            let said = if shape.contains("folders") {
                r#"{"folders":[{"name":"Things","files":[1,2,3]}]}"#.to_owned()
            } else if shape.contains("name") {
                r#"{"name":"Good name"}"#.to_owned()
            } else {
                let text = asked.split_once("<document>")?.1;
                let (text, after) = text.split_once("</document>")?;
                // An empty one would be a format that is not read.
                let some = text.chars().filter(|c| c.is_alphanumeric()).count() > 9;
                let what = if some { "I was given" } else { "Nothing" };
                let text: String = text.chars().take(200).collect();
                format!("{what}: {text} {after}")
            };
            if ollama {
                serde_json::json!({"message": {"content": said}, "done": true}).to_string()
            } else {
                let said = serde_json::json!({"choices": [{"delta": {"content": said}}]});
                format!("data: {said}\n\ndata: [DONE]\n\n")
            }
        }
        _ => {
            let _ = line
                .write_all(b"HTTP/1.1 404 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return None;
        }
    };
    answer(&mut line, 200, &reply)
}

pub fn answer(line: &mut TcpStream, status: u16, body: &str) -> Option<()> {
    write!(
        line,
        "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .ok()
}

/// The first line of a request, and its body.
pub fn request(line: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let (mut all, mut buf) = (Vec::new(), vec![0; 1 << 16]);
    loop {
        if let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&all[..end]).to_lowercase();
            let length = head.split("content-length:").nth(1);
            let length = length.and_then(|l| l.lines().next()?.trim().parse().ok());
            if let Some(body) = all[end + 4..].get(..length.unwrap_or(0)) {
                let head = String::from_utf8_lossy(&all[..end]);
                return Some((head.lines().next()?.to_owned(), body.to_vec()));
            }
        }
        let n = line.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        all.extend_from_slice(&buf[..n]);
    }
}

/// A program of the tests that is not in the packages.
pub fn beside(name: &str) -> Option<PathBuf> {
    let here = std::env::current_exe().ok()?;
    Some(here.parent()?.join(name)).filter(|p: &PathBuf| Path::is_file(p))
}
