//! Shared JSON-RPC 2.0 stdio SDK for official Ferret preview plugins.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod html;

use std::io::{self, BufRead, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// Longest side of a preview frame: enough for the expanded view, quick to encode.
pub const MAX_FRAME_SIDE: u32 = 1600;

static FRAME_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StyledSpan {
    pub text: String,
    pub color: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub highlight: bool,
    pub url: Option<String>,
}

impl StyledSpan {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: None,
            bold: false,
            italic: false,
            highlight: false,
            url: None,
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
        /// Nesting level (0 = top); hosts that do not know it show a flat list.
        #[serde(default)]
        depth: u8,
    },
    Rule,
}

impl PreviewBlock {
    pub fn heading(level: u8, text: impl Into<String>) -> Self {
        Self::Heading {
            level,
            text: text.into(),
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Paragraph {
            spans: vec![StyledSpan::plain(text)],
        }
    }

    /// `label: value`, with the label in bold.
    pub fn field(label: &str, value: impl Into<String>) -> Self {
        Self::Paragraph {
            spans: vec![
                StyledSpan {
                    text: format!("{label}: "),
                    bold: true,
                    ..Default::default()
                },
                StyledSpan::plain(value),
            ],
        }
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self::Quote { text: text.into() }
    }

    /// Unstyled lines in a monospace box.
    pub fn code<'a>(language: Option<&str>, lines: impl IntoIterator<Item = &'a str>) -> Self {
        Self::Code {
            language: language.map(ToOwned::to_owned),
            lines: lines
                .into_iter()
                .map(|l| vec![StyledSpan::plain(l)])
                .collect(),
        }
    }
}

/// `1536` → `1.5 KB`.
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Reads at most `limit` bytes and fails on more, so a small archive entry that
/// inflates to gigabytes cannot exhaust the memory.
pub fn read_limited(reader: impl Read, limit: u64, what: &str) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("Cannot read {what}: {e}"))?;
    if buf.len() as u64 > limit {
        return Err(format!("{what} is too large to preview"));
    }
    Ok(buf)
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

/// Writes `img` as a still frame, scaled down to [`MAX_FRAME_SIDE`].
pub fn image_frame(
    prefix: &str,
    idx: usize,
    img: image::DynamicImage,
    label: Option<String>,
) -> Result<ImageFrame, String> {
    let img = if img.width().max(img.height()) > MAX_FRAME_SIDE {
        img.thumbnail(MAX_FRAME_SIDE, MAX_FRAME_SIDE)
    } else {
        img
    };
    let rgba = img.into_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(ImageFrame {
        path: write_rgba_png(prefix, idx, width, height, rgba.as_raw())?,
        delay_ms: 0,
        width,
        height,
        label,
    })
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
            // A damaged file must not take the plugin down without an answer.
            let outcome = catch_unwind(AssertUnwindSafe(|| handler(&path, req.params.dark)))
                .unwrap_or_else(|_| {
                    Err("This file is damaged or uses an unsupported feature".into())
                });
            match outcome {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_limits() {
        assert_eq!(human_size(999), "999 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(read_limited(&b"abcd"[..], 4, "x").unwrap(), b"abcd");
        assert!(read_limited(&b"abcde"[..], 4, "x").is_err());
    }

    #[test]
    fn big_images_are_scaled_down() {
        let img = image::DynamicImage::new_rgb8(4000, 1000);
        let frame = image_frame("test", 0, img, None).unwrap();
        assert_eq!((frame.width, frame.height), (1600, 400));
        std::fs::remove_file(frame.path).unwrap();
    }
}
