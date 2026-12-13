//! Shared JSON-RPC 2.0 stdio SDK for official Ferret preview plugins.
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

static FRAME_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StyledSpan {
    pub text: String,
    pub color: Option<String>,
    pub bold: bool,
    pub italic: bool,
}

impl StyledSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: None,
            bold: false,
            italic: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PreviewBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        spans: Vec<StyledSpan>,
    },
    Code {
        language: Option<String>,
        lines: Vec<Vec<StyledSpan>>,
    },
    Table {
        title: Option<String>,
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Slide {
        number: u32,
        title: Option<String>,
        lines: Vec<String>,
        notes: Option<String>,
    },
    Quote {
        text: String,
    },
    Item {
        ordered: bool,
        index: Option<u32>,
        checked: Option<bool>,
        spans: Vec<StyledSpan>,
    },
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageFrame {
    pub path: PathBuf,
    pub delay_ms: u32,
    pub width: u32,
    pub height: u32,
    pub label: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Response {
    pub message: Option<String>,
    pub text: Option<String>,
    pub refresh: bool,
    pub blocks: Vec<PreviewBlock>,
    pub frames: Vec<ImageFrame>,
    pub total_pages: Option<u32>,
}

#[derive(Deserialize)]
struct RpcRequest {
    id: Option<serde_json::Value>,
    method: String,
    #[serde(default)]
    params: PreviewParams,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PreviewParams {
    path: Option<PathBuf>,
    dark: bool,
}

#[derive(Serialize)]
struct RpcReply<'a> {
    jsonrpc: &'static str,
    id: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<&'a Response>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RpcError>,
}

#[derive(Serialize)]
struct RpcError {
    code: i32,
    message: String,
}

/// Writes an RGBA8 buffer as a PNG file inside `std::env::temp_dir()/ferret-plugin-frames`.
pub fn write_rgba_png(
    prefix: &str,
    idx: usize,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("ferret-plugin-frames");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create frame temp dir: {e}"))?;
    let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{prefix}-{}-{idx}-{seq}.png", std::process::id()));
    image::save_buffer(&path, rgba, width, height, image::ColorType::Rgba8)
        .map_err(|e| format!("Cannot save frame PNG: {e}"))?;
    Ok(path)
}

/// Runs a single-request JSON-RPC 2.0 `preview/render` loop over stdin/stdout.
pub fn run_preview_plugin(handler: impl Fn(&Path, bool) -> Result<Response, String>) {
    let stdin = io::stdin();
    let mut line = String::new();
    if stdin.lock().read_line(&mut line).is_err() || line.trim().is_empty() {
        return;
    }
    let reply = match serde_json::from_str::<RpcRequest>(&line) {
        Ok(req) => {
            let id = req.id.unwrap_or(serde_json::Value::Null);
            if req.method != "preview/render" {
                write_error(id, -32601, format!("Unsupported method: {}", req.method));
                return;
            }
            let Some(path) = req.params.path else {
                write_error(id, -32602, "Missing params.path".to_owned());
                return;
            };
            match handler(&path, req.params.dark) {
                Ok(resp) => {
                    let out = RpcReply {
                        jsonrpc: "2.0",
                        id,
                        result: Some(&resp),
                        error: None,
                    };
                    serde_json::to_string(&out)
                }
                Err(msg) => {
                    write_error(id, -32000, msg);
                    return;
                }
            }
        }
        Err(e) => {
            write_error(
                serde_json::Value::Null,
                -32700,
                format!("Invalid JSON: {e}"),
            );
            return;
        }
    };
    if let Ok(json) = reply {
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "{json}");
        let _ = stdout.flush();
    }
}

fn write_error(id: serde_json::Value, code: i32, message: String) {
    let out = RpcReply {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(RpcError { code, message }),
    };
    if let Ok(json) = serde_json::to_string(&out) {
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "{json}");
        let _ = stdout.flush();
    }
}
