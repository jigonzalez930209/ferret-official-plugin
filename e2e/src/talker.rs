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

    let of = |b: &Bench, id: &str| {
        let all = &b.plugin.manifest.actions;
        let action = all.iter().find(|a| a.id == id).expect("an action");
        action.extensions.clone()
    };
    let extensions = of(b, "summary");
    let pictures = of(b, "describe");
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
    for ext in &pictures {
        let photo = b.sample(&format!("sample.{ext}"), &format!("foto.{ext}"));
        for (action, input) in [("describe", ""), ("ask", "Is it green?")] {
            let shown = b.act(action, &[&photo], input);
            let what = format!("{action} with a .{ext}");
            b.says(&what, &shown, "I was given a picture");
        }
        let shown = b.act("names", &[&photo], "");
        b.check(
            shown.changes.len() == 1,
            format!("the name for a .{ext}: {:?}", shown.changes),
        );
        b.makes("table", &[&photo], "fruit, units", b"PK");
    }
    for path in &files {
        b.makes("table", &[path], "fruit, units", b"PK");
    }
    b.write("casa/uno.txt", "The kiwi is in the kitchen of the house");
    b.write("casa/otra/dos.md", "The lime is in the garden of the house");
    let shown = b.act("ask-folder", &[&b.work.join("casa")], "Where is the lime?");
    b.says("a question about a folder", &shown, "in the garden");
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
        "/api/show" if ollama => r#"{"capabilities":["completion","vision"]}"#.to_owned(),
        "/v1/models" if !ollama => r#"{"data":[{"id":"echo:1b"}]}"#.to_owned(),
        "/api/chat" | "/v1/chat/completions" => {
            let user = &body["messages"][1];
            let asked = user["content"].as_str();
            let asked = asked.or(user["content"][0]["text"].as_str());
            let asked = asked.unwrap_or_default();
            // Each program has them in its place, always as a JPEG.
            let photo = user["images"][0].as_str().map(ToOwned::to_owned);
            let photo = photo.or_else(|| {
                let url = user["content"][1]["image_url"]["url"].as_str()?;
                Some(url.strip_prefix("data:image/jpeg;base64,")?.to_owned())
            });
            let photo = photo.is_some_and(|p| p.starts_with("/9j/"));
            let shape = body.get("format").or(body.get("response_format"));
            let shape = shape.map(ToString::to_string).unwrap_or_default();
            let said = if shape.contains("folders") {
                r#"{"folders":[{"name":"Things","files":[1,2,3]}]}"#.to_owned()
            } else if shape.contains("field_1") {
                r#"{"field_1":"kiwi","field_2":"3"}"#.to_owned()
            } else if photo && shape.is_empty() {
                "I was given a picture".to_owned()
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
