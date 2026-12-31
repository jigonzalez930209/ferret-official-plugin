//! Shared JSON-RPC 2.0 stdio SDK for official Ferret preview plugins.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod html;

use std::collections::BTreeMap;
use std::io::{self, BufRead, Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    /// One of the `frames` in its place (only for a host with the `picture` capability).
    Picture {
        frame: u32,
        #[serde(default)]
        text: String,
    },
    /// A history with branches (only for a host with the `graph` capability).
    Graph {
        headers: Vec<String>,
        rows: Vec<GraphRow>,
    },
    /// A virtualized table of any number of rows (`data/query`, API 4).
    Datagrid {
        id: String,
        columns: Vec<GridColumn>,
        rows: u64,
        #[serde(default)]
        sort: bool,
        #[serde(default)]
        filter: bool,
    },
    /// Things to choose from (only for a host with the `choices` capability).
    Choices {
        items: Vec<Choice>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridColumn {
    pub title: String,
    pub number: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridQuery {
    pub grid: String,
    pub first: u64,
    pub count: u32,
    pub sort: Option<GridSort>,
    pub filter: Option<GridFilter>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridSort {
    pub column: usize,
    pub descending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GridFilter {
    pub text: String,
    pub column: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridData {
    pub rows: Vec<Vec<Option<String>>>,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub page: u32,
    pub width: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area: Option<[u32; 4]>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageTextRange {
    pub first: u32,
    pub count: u32,
}

pub type Options = BTreeMap<String, OptionValue>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OptionValue {
    Flag(bool),
    Text(String),
    Many(Vec<String>),
}

impl OptionValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Flag(b) => Some(*b),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlKind {
    Choice,
    Toggle,
    Chips,
    Text,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Control {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: ControlKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ControlOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<OptionValue>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlOption {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

/// Something to choose: its button runs `action` with `id` as the target.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub action: String,
}

/// A file to rename or to move, which Ferret does if the user agrees.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// A row of a graph: its lines go from the top to the centre and from there to the
/// bottom, as `[from lane, to lane, color]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphRow {
    pub id: String,
    pub text: String,
    pub lane: u16,
    pub color: u16,
    pub top: Vec<[u16; 3]>,
    pub bottom: Vec<[u16; 3]>,
    pub hollow: bool,
    pub pending: bool,
    pub badges: Vec<GraphBadge>,
    pub columns: Vec<String>,
    /// The heading it goes under, as a day. Ferret 0.50 draws one where it changes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// What says when, under a heading, in place of the last column.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub time: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphBadge {
    pub id: String,
    pub text: String,
    /// `current`, `branch`, `remote`, `tag`, `stash` or `other`.
    pub kind: String,
}

/// A short text next to the name of a file: `kind` is `success`, `warning`, `danger`
/// or `muted`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub text: String,
    pub kind: String,
    pub tip: Option<String>,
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

/// The text in the language of Ferret: English or Spanish.
pub fn tr<'a>(language: &str, english: &'a str, spanish: &'a str) -> &'a str {
    if language == "es" { spanish } else { english }
}

/// `3 pages`: a number with its word, as `(one, many)` in English and in Spanish.
pub fn trn(language: &str, n: usize, english: (&str, &str), spanish: (&str, &str)) -> String {
    let (one, many) = if language == "es" { spanish } else { english };
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `path`, or `name (2).ext` and so on when there is already one.
pub fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()));
    let ext = ext.unwrap_or_default();
    let mut free = path.to_path_buf();
    let mut n = 2;
    while free.symlink_metadata().is_ok() {
        free.set_file_name(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    free
}

/// Writes a file that must not exist yet: nothing is ever replaced. One that fails
/// halfway is not left behind.
pub fn save_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let fail = |e: io::Error| format!("Cannot write {}: {e}", path.display());
    let mut file = std::fs::File::create_new(path).map_err(fail)?;
    file.write_all(bytes).map_err(|e| {
        let _ = std::fs::remove_file(path);
        fail(e)
    })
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

/// How large a picture really is, and the texts in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<Scale>,
    /// In the order they are read.
    pub boxes: Vec<TextBox>,
}

/// How wide the whole picture is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scale {
    pub width: f64,
    pub unit: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextBox {
    /// Left, top, width and height, as parts of the picture: from 0 to 1.
    pub area: [f32; 4],
    pub text: String,
}

/// A heading or a bookmark of a document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutlineItem {
    pub title: String,
    /// 1 for the main ones.
    pub level: u8,
    /// From 1.
    pub page: u32,
}

/// The fields of a document. What is written in them goes to `action`, in `form`: only those
/// that have changed, by their id and always as a text.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fill {
    pub action: String,
    pub fields: Vec<FillField>,
}

/// A field, in one of the places where it is seen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FillField {
    pub id: String,
    /// From 1.
    pub page: u32,
    /// Left, top, width and height, as parts of the page: from 0 to 1.
    pub area: [f32; 4],
    #[serde(rename = "type")]
    pub kind: FillKind,
    pub label: String,
    pub value: String,
    /// The value of a `checkbox` or a `radio` when this one is on. Empty is off.
    pub option: String,
    /// Of a `select`.
    pub options: Vec<FillOption>,
    pub multiline: bool,
    pub required: bool,
    /// The most letters, or 0.
    pub longest: u32,
    /// How high its letters are, as a part of the page, or 0 for as they fit.
    pub size: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillKind {
    #[default]
    Text,
    Checkbox,
    Radio,
    Select,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Response {
    pub message: Option<String>,
    pub text: Option<String>,
    pub refresh: bool,
    pub blocks: Vec<PreviewBlock>,
    pub frames: Vec<ImageFrame>,
    /// A 3D model to turn by hand, for a Ferret that [`Host::can`] show a `scene`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<PathBuf>,
    /// What goes over the picture of the file, for a Ferret that [`Host::can`] show an `overlay`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay: Option<Overlay>,
    pub total_pages: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub page_sizes: Vec<[u32; 2]>,
    /// The id of the action that saves the pages in another order, for a Ferret that lets the
    /// user arrange them. An older one ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrange: Option<String>,
    /// What can be filled in over the pages (capability `fill`). An older one ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
    /// Its headings, to go to their pages (capability `outline`). An older one ignores them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outline: Vec<OutlineItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<Control>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<GridData>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub marks: BTreeMap<String, Mark>,
    /// Ids of the actions to offer as buttons above the result.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<Change>,
}

#[derive(Deserialize)]
struct RpcRequest {
    id: Option<serde_json::Value>,
    method: String,
    #[serde(default)]
    params: Params,
}

/// What a request is about; each method fills only its own fields.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Params {
    pub path: Option<PathBuf>,
    pub dark: bool,
    pub action: String,
    pub paths: Vec<PathBuf>,
    pub target: Option<String>,
    pub input: Option<String>,
    pub options: Options,
    pub parts: Vec<Part>,
    pub text: Option<PageTextRange>,
    pub query: Option<GridQuery>,
    pub form: BTreeMap<String, serde_json::Value>,
    /// What is started with `listener/start`, and the only folder it can change.
    pub listener: String,
    pub folder: Option<PathBuf>,
    pub ferret: Host,
}

/// What the Ferret that asks can do.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Host {
    pub api: u32,
    pub capabilities: Vec<String>,
    pub language: String,
}

impl Host {
    /// Whether this Ferret has a capability.
    pub fn can(&self, what: &str) -> bool {
        self.capabilities.iter().any(|c| c == what)
    }

    /// Tells Ferret how far the work is, from 0 to 1 when it is known. It also shows that
    /// the plugin is alive: its time to answer starts again.
    pub fn progress(&self, done: Option<f32>, text: &str) {
        static LAST: Mutex<Option<(Instant, String)>> = Mutex::new(None);
        if !self.can("progress") {
            return;
        }
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        let soon = Duration::from_millis(100);
        if matches!(&*last, Some((at, said)) if at.elapsed() < soon && said == text) {
            return;
        }
        *last = Some((Instant::now(), text.to_owned()));
        let line = serde_json::json!({
            "method": "progress",
            "params": { "done": done, "text": text },
        });
        let mut out = io::stdout().lock();
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            // Ferret is not there any more: nobody waits for this.
            std::process::exit(1);
        }
    }
}

/// The folder of the plugin for what its updates must keep.
pub fn data_dir() -> Result<PathBuf, String> {
    std::env::var_os("FERRET_PLUGIN_DATA")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .ok_or_else(|| "There is no folder for the data of this plugin".into())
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

/// A new name in the folder of what is shown, which Ferret deletes once it is read.
pub fn frame_path(prefix: &str, idx: usize, extension: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("ferret-plugin-frames");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create frame temp dir: {e}"))?;
    let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
    // In the sandbox the number of the process is the same each time, and another preview
    // would write over this one.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_nanos());
    let name = format!(
        "{prefix}-{}-{now:x}-{idx}-{seq}.{extension}",
        std::process::id()
    );
    Ok(dir.join(name))
}

/// Writes an RGBA8 buffer as a PNG file inside `std::env::temp_dir()/ferret-plugin-frames`.
pub fn write_rgba_png(
    prefix: &str,
    idx: usize,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<PathBuf, String> {
    let path = frame_path(prefix, idx, "png")?;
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

/// The first `count` pages, drawn by several threads at once.
pub fn draw_pages(
    prefix: &str,
    count: usize,
    draw: impl Fn(usize) -> Result<image::DynamicImage, String> + Sync,
) -> Result<Vec<ImageFrame>, String> {
    let threads = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(1, 6)
        .min(count.max(1));
    let one = |i: usize| Ok::<_, String>((i, image_frame(prefix, i, draw(i)?, None)?));
    let mut frames = std::thread::scope(|scope| {
        let one = &one;
        let workers: Vec<_> = (0..threads)
            .map(|t| scope.spawn(move || (t..count).step_by(threads).map(one).collect::<Vec<_>>()))
            .collect();
        let mut all = Vec::new();
        for w in workers {
            all.extend(w.join().map_err(|_| "Cannot draw a page".to_owned())?);
        }
        all.into_iter().collect::<Result<Vec<_>, String>>()
    })?;
    frames.sort_by_key(|f| f.0);
    Ok(frames.into_iter().map(|f| f.1).collect())
}

/// The text of a document, with a form feed where each page begins: Ferret finds in it
/// the page of a word.
pub fn paged_text<S: AsRef<str>>(pages: impl IntoIterator<Item = S>) -> String {
    /// Ferret keeps 256 KB.
    const MOST: usize = 250 * 1024;
    let mut out = String::new();
    for (i, page) in pages.into_iter().enumerate() {
        if i > 0 {
            out.push_str("\n\u{c}");
        }
        let page = page.as_ref().trim_end();
        if out.len() + page.len() > MOST {
            break;
        }
        out.extend(page.chars().filter(|c| *c != '\u{c}'));
    }
    out
}

/// Answers one `preview/render` request from stdin.
pub fn run_preview_plugin(handler: impl Fn(&Path, bool) -> Result<Response, String>) {
    run_plugin(&["preview/render"], |_, params| {
        let path = params.path.as_deref().ok_or("Missing params.path")?;
        handler(path, params.dark)
    });
}

/// Answers requests from stdin, one line per JSON-RPC 2.0 request, until stdin closes.
///
/// Works seamlessly in both one-shot mode (where Ferret closes stdin after sending one
/// request) and persistent `session = true` mode (API 4, where Ferret reuses the process
/// across requests).
pub fn run_plugin(
    methods: &[&str],
    handler: impl FnMut(&str, &Params) -> Result<Response, String>,
) {
    run_plugin_that_listens(methods, handler, |_| Err("It does not listen".into()));
}

/// What Ferret tells to a listener.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// What the user said to an [`Event`] with `ask`.
    Answer {
        id: String,
        accepted: bool,
    },
    Stop,
}

/// A listener that has been started. It has to end soon after [`Heard::Stop`], or when nothing
/// more can be heard.
pub struct Listening {
    /// Which one, its folder and the Ferret that started it.
    pub params: Params,
    pub heard: std::sync::mpsc::Receiver<Heard>,
}

/// Something that a listener tells to the user, or asks.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub text: String,
    pub ask: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_secs: Option<u64>,
}

impl Event {
    pub fn send(&self) {
        tell("listener/event", &serde_json::json!(self));
    }

    /// It does not matter any more.
    pub fn withdraw(id: &str) {
        tell("listener/withdraw", &serde_json::json!({ "id": id }));
    }
}

/// What the listener is doing, in a line.
pub fn listener_status(text: &str) {
    tell("listener/status", &serde_json::json!({ "text": text }));
}

fn tell(method: &str, params: &serde_json::Value) {
    let line = serde_json::json!({"jsonrpc": "2.0", "method": method, "params": params});
    let mut out = io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

fn heard(line: &str) -> Option<Heard> {
    let told: serde_json::Value = serde_json::from_str(line).ok()?;
    match told["method"].as_str()? {
        "listener/stop" => Some(Heard::Stop),
        "listener/answer" => Some(Heard::Answer {
            id: told["params"]["id"].as_str()?.to_owned(),
            accepted: told["params"]["accepted"] == true,
        }),
        _ => None,
    }
}

/// The same for a plugin with `[[listeners]]`: `listen` goes on until it is stopped.
pub fn run_plugin_that_listens(
    methods: &[&str],
    mut handler: impl FnMut(&str, &Params) -> Result<Response, String>,
    listen: impl FnOnce(Listening) -> Result<(), String>,
) {
    let mut first = String::new();
    if !matches!(io::stdin().read_line(&mut first), Ok(1..)) {
        return;
    }
    let start = serde_json::from_str::<RpcRequest>(&first);
    if let Some(start) = start.ok().filter(|r| r.method == "listener/start") {
        let (to, from) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in io::stdin().lines().map_while(Result::ok) {
                if let Some(what) = heard(&line)
                    && to.send(what).is_err()
                {
                    break;
                }
            }
        });
        let id = start.id.unwrap_or(serde_json::Value::Null);
        let done = listen(Listening {
            params: start.params,
            heard: from,
        });
        match done {
            Ok(()) => {
                let reply = serde_json::json!({"jsonrpc": "2.0", "id": id, "result": {}});
                let mut out = io::stdout().lock();
                let _ = writeln!(out, "{reply}").and_then(|()| out.flush());
            }
            Err(why) => write_error(id, -32000, why),
        }
        return;
    }
    if !first.trim().is_empty() {
        handle_rpc_line(&first, methods, &mut handler);
    }
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) if line.trim().is_empty() => continue,
            Ok(_) => handle_rpc_line(&line, methods, &mut handler),
        }
    }
}

fn handle_rpc_line(
    line: &str,
    methods: &[&str],
    handler: &mut impl FnMut(&str, &Params) -> Result<Response, String>,
) {
    let reply = match serde_json::from_str::<RpcRequest>(line) {
        Ok(req) => {
            let id = req.id.unwrap_or(serde_json::Value::Null);
            if !methods.contains(&req.method.as_str()) {
                write_error(id, -32601, format!("Unsupported method: {}", req.method));
                return;
            }
            // A damaged file must not take the plugin down without an answer.
            let outcome = catch_unwind(AssertUnwindSafe(|| handler(&req.method, &req.params)))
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
    fn nothing_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.b.pdf");
        assert_eq!(free_name(&file), file);
        save_new(&file, b"1").unwrap();
        let second = free_name(&file);
        assert_eq!(second, dir.path().join("a.b (2).pdf"));
        assert!(save_new(&file, b"2").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"1");
    }

    #[test]
    fn languages() {
        assert_eq!(tr("es", "a", "b"), "b");
        assert_eq!(
            trn("en", 1, ("page", "pages"), ("página", "páginas")),
            "1 page"
        );
        assert_eq!(
            trn("es", 2, ("page", "pages"), ("página", "páginas")),
            "2 páginas"
        );
    }

    #[test]
    fn big_images_are_scaled_down() {
        let img = image::DynamicImage::new_rgb8(4000, 1000);
        let frame = image_frame("test", 0, img, None).unwrap();
        assert_eq!((frame.width, frame.height), (1600, 400));
        std::fs::remove_file(frame.path).unwrap();
    }
}
