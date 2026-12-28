//! The models that run on this computer: those of Ollama with its own language, and those
//! of LM Studio, llama.cpp and others with that of OpenAI, which all of them speak.
use std::io::{BufRead, BufReader};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferret_plugin_sdk::{Host, data_dir, tr};
use serde_json::{Value, json};

/// Ollama, LM Studio, llama.cpp and Jan.
pub const PORTS: [u16; 4] = [11434, 1234, 8080, 1337];

/// What a model has to remember, in tokens: more takes more memory of the computer.
const CONTEXT: usize = 8192;
/// Letters of a document at a time. In the languages of Europe a token has 3 or 4, and
/// the question and the answer need their room.
const ROOM: usize = 15_000;
/// One that goes round in circles is stopped.
const LONGEST: usize = 40_000;

#[derive(Clone, Debug)]
pub struct Model {
    pub name: String,
    /// Its size, when it is known.
    pub about: String,
    port: u16,
    ollama: bool,
    /// Already in the memory.
    loaded: bool,
}

/// What is asked, with a picture as a JPEG when it is about one.
#[derive(Clone, Copy)]
pub struct Asked<'a> {
    pub text: &'a str,
    pub picture: Option<&'a [u8]>,
}

impl<'a> From<&'a String> for Asked<'a> {
    fn from(text: &'a String) -> Self {
        Self {
            text,
            picture: None,
        }
    }
}

/// What it is busy with: a file, and which part of how many.
pub struct Step {
    pub what: String,
    pub step: Option<(usize, usize)>,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_millis(500)))
        // Whatever the settings of the system say, this never leaves the computer.
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
}

fn get(port: u16, path: &str) -> Option<Value> {
    let answer = agent()
        .get(format!("http://127.0.0.1:{port}{path}"))
        .config()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .call();
    let mut answer = answer.ok().filter(|a| a.status() == 200)?;
    serde_json::from_reader(answer.body_mut().as_reader()).ok()
}

pub fn all(ports: &[u16]) -> Vec<Model> {
    std::thread::scope(|scope| {
        let asked: Vec<_> = ports.iter().map(|p| scope.spawn(|| at(*p))).collect();
        asked
            .into_iter()
            .filter_map(|a| a.join().ok())
            .flatten()
            .collect()
    })
}

fn at(port: u16) -> Vec<Model> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut out: Vec<Model> =
        if let Some(tags) = get(port, "/api/tags").filter(|t| t["models"].is_array()) {
            let running = get(port, "/api/ps").unwrap_or_default();
            let running: Vec<_> = list(&running["models"])
                .iter()
                .map(|m| text(&m["name"]))
                .collect();
            // Those that Ollama runs on its own servers would send the document out.
            let here = |m: &Value| m["remote_host"].as_str().is_none_or(str::is_empty);
            let here = |m: &Value| here(m) && !text(&m["name"]).ends_with("cloud");
            let model = |m: &Value| Model {
                name: text(&m["name"]),
                about: text(&m["details"]["parameter_size"]),
                port,
                ollama: true,
                loaded: running.contains(&text(&m["name"])),
            };
            list(&tags["models"])
                .iter()
                .filter(|m| here(m))
                .map(model)
                .collect()
        } else {
            let models = get(port, "/v1/models").unwrap_or_default();
            let model = |m: &Value| Model {
                name: text(&m["id"]),
                about: String::new(),
                port,
                ollama: false,
                loaded: false,
            };
            list(&models["data"]).iter().map(model).collect()
        };
    // Those that only compare texts cannot write.
    out.retain(|m| {
        !m.name.is_empty()
            && !["embed", "bge-", "rerank"]
                .iter()
                .any(|w| m.name.contains(w))
    });
    out
}

/// The one that the user chose, or the one in the memory, or the first.
pub fn preferred(all: &[Model]) -> Option<&Model> {
    let chosen = data_dir().ok().map(|d| d.join("model"));
    let chosen = chosen.and_then(|p| std::fs::read_to_string(p).ok());
    let chosen = chosen.and_then(|id| all.iter().find(|m| m.id() == id.trim()));
    chosen
        .or_else(|| all.iter().find(|m| m.loaded))
        .or(all.first())
}

/// The one to look at pictures: the preferred one if it can, or another that does.
pub fn that_sees<'a>(all: &'a [Model], first: &'a Model) -> Option<&'a Model> {
    // The others do not tell it: they answer with an error when they cannot.
    if first.sees() != Some(false) {
        return Some(first);
    }
    all.iter().find(|m| m.sees() == Some(true))
}

pub fn remember(model: &Model) {
    if let Ok(folder) = data_dir() {
        let _ = std::fs::write(folder.join("model"), model.id());
    }
}

impl Model {
    pub fn id(&self) -> String {
        format!("{}/{}", self.port, self.name)
    }

    pub fn program(&self) -> &'static str {
        match self.port {
            _ if self.ollama => "Ollama",
            1234 => "LM Studio",
            1337 => "Jan",
            _ => "llama.cpp",
        }
    }

    pub fn room(&self) -> usize {
        ROOM
    }

    /// Whether it can look at pictures. Only Ollama tells it.
    fn sees(&self) -> Option<bool> {
        if !self.ollama {
            return None;
        }
        let answer = agent()
            .post(format!("http://127.0.0.1:{}/api/show", self.port))
            .config()
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .send(json!({ "model": self.name }).to_string());
        let mut answer = answer.ok().filter(|a| a.status() == 200)?;
        let about: Value = serde_json::from_reader(answer.body_mut().as_reader()).ok()?;
        let can = about["capabilities"].as_array()?;
        Some(can.iter().any(|c| c == "vision"))
    }

    /// What it writes. `shape` is the JSON that it must give, if it has to.
    pub fn write(
        &self,
        rules: &str,
        what: Asked,
        shape: Option<&Value>,
        host: &Host,
        step: &Step,
    ) -> Result<String, String> {
        let lang = host.language.as_str();
        let packed = what.picture.map(|p| STANDARD.encode(p));
        let user = match packed {
            None => json!({ "role": "user", "content": what.text }),
            Some(p) if self.ollama => {
                json!({ "role": "user", "content": what.text, "images": [p] })
            }
            Some(p) => json!({ "role": "user", "content": [
                { "type": "text", "text": what.text },
                { "type": "image_url",
                  "image_url": { "url": format!("data:image/jpeg;base64,{p}") } },
            ]}),
        };
        let messages = json!([{ "role": "system", "content": rules }, user]);
        let (path, body) = if self.ollama {
            let mut body = json!({
                "model": self.name, "messages": messages, "stream": true, "think": false,
                "options": { "num_ctx": CONTEXT, "temperature": 0.2 },
            });
            if let Some(shape) = shape {
                body["format"] = shape.clone();
            }
            ("/api/chat", body)
        } else {
            let mut body = json!({
                "model": self.name, "messages": messages, "stream": true, "temperature": 0.2,
            });
            for (key, value) in quick() {
                body[key] = value;
            }
            if let Some(shape) = shape {
                let shape = json!({ "name": "answer", "strict": true, "schema": shape });
                body["response_format"] = json!({ "type": "json_schema", "json_schema": shape });
            }
            ("/v1/chat/completions", body)
        };
        let tell = |now: Now| {
            let doing = match now {
                Now::Reading => tr(lang, "Reading", "Leyendo"),
                Now::Thinking => tr(lang, "Thinking", "Pensando"),
                Now::Writing => tr(lang, "Writing", "Escribiendo"),
            };
            let (part, done) = match step.step {
                Some((n, of)) if of > 1 => {
                    (format!(" · {} / {of}", n + 1), Some(n as f32 / of as f32))
                }
                _ => (String::new(), None),
            };
            host.progress(done, &format!("{doing} · {}{part}", step.what));
        };
        let answer = std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::channel();
            let work = scope.spawn(move || self.stream(path, body, &tx));
            // A large model takes its time to say the first word.
            let mut now = Now::Reading;
            while !work.is_finished() {
                if let Ok(new) = rx.recv_timeout(Duration::from_millis(300)) {
                    now = new;
                }
                tell(now);
            }
            work.join()
        });
        let answer = answer.map_err(|_| "the model stopped".to_owned())?;
        let answer = answer.map_err(|e| format!("{}: {e}", self.program()))?;
        let answer = without_thoughts(&answer).trim().to_owned();
        if answer.is_empty() {
            return Err(crate::confused(lang));
        }
        Ok(answer)
    }

    fn stream(
        &self,
        path: &str,
        mut body: Value,
        tell: &std::sync::mpsc::Sender<Now>,
    ) -> Result<String, String> {
        let send = |body: &Value| {
            agent()
                .post(format!("http://127.0.0.1:{}{path}", self.port))
                .header("Content-Type", "application/json")
                .send(body.to_string())
                .map_err(|e| e.to_string())
        };
        let mut answer = send(&body)?;
        // A program can refuse what it does not know.
        if !self.ollama && answer.status() == 400 {
            for (key, _) in quick() {
                if let Some(all) = body.as_object_mut() {
                    all.remove(key);
                }
            }
            answer = send(&body)?;
        }
        let status = answer.status();
        let mut lines = BufReader::new(answer.body_mut().as_reader());
        let mut out = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            if lines.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
                break;
            }
            // Ollama sends one object in each line, and the others put `data:` before it.
            let text = line.trim();
            let text = text.strip_prefix("data:").unwrap_or(text).trim();
            let Ok(part) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            let error = &part["error"];
            if let Some(why) = error.as_str().or(error["message"].as_str()) {
                return Err(why.chars().take(300).collect());
            }
            let new = &part["message"]["content"];
            let new = new
                .as_str()
                .or(part["choices"][0]["delta"]["content"].as_str());
            out += new.unwrap_or_default();
            // Those that think aloud with `<think>` have not begun to write either.
            let _ = tell.send(if without_thoughts(&out).trim().is_empty() {
                Now::Thinking
            } else {
                Now::Writing
            });
            if part["done"] == true || out.len() > LONGEST {
                break;
            }
        }
        if status != 200 {
            return Err(format!("HTTP {status}"));
        }
        Ok(out)
    }
}

#[derive(Clone, Copy)]
enum Now {
    Reading,
    Thinking,
    Writing,
}

/// Asks a model that thinks first not to do it: here it takes minutes and adds little.
/// Each program has its own way.
fn quick() -> [(&'static str, Value); 2] {
    [
        ("reasoning_effort", "none".into()),
        ("chat_template_kwargs", json!({ "enable_thinking": false })),
    ]
}

/// Some models think aloud first.
fn without_thoughts(text: &str) -> &str {
    match text.rsplit_once("</think>") {
        Some((_, answer)) => answer,
        None if text.trim_start().starts_with("<think>") => "",
        None => text,
    }
}

/// The JSON of an answer, also between other words.
pub fn json(text: &str) -> Option<Value> {
    let (from, to) = (text.find('{')?, text.rfind('}')?);
    serde_json::from_str(text.get(from..=to)?).ok()
}
