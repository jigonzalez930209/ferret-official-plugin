//! The pictures of a page that are in it or beside it. Nothing is asked of the internet.
use std::fs::File;
use std::io::Cursor;
use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ferret_plugin_sdk::read_limited;
use image::{DynamicImage, ImageReader, Limits};

const MAX_BYTES: u64 = 20 * 1024 * 1024;
const MAX_SIDE: u32 = 12_000;
const SHOWN_SIDE: u32 = 1200;
/// Smaller ones are icons, lines and what counts the visits.
const MIN_SIDE: u32 = 24;

pub fn read(page: &Path, src: &str) -> Option<DynamicImage> {
    let src = src.trim();
    let bytes = match src.get(..5) {
        Some(start) if start.eq_ignore_ascii_case("data:") => {
            let (kind, data) = src[5..].split_once(',')?;
            if !kind.ends_with(";base64") {
                return None;
            }
            let packed: String = unescaped(data)?.split_whitespace().collect();
            STANDARD.decode(packed).ok()?
        }
        _ => {
            let path = beside(page, src)?;
            if !path.metadata().ok()?.is_file() {
                return None;
            }
            read_limited(File::open(path).ok()?, MAX_BYTES, "a picture").ok()?
        }
    };
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    if image.width().min(image.height()) < MIN_SIDE {
        return None;
    }
    let large = image.width().max(image.height()) > SHOWN_SIDE;
    Some(if large {
        image.thumbnail(SHOWN_SIDE, SHOWN_SIDE)
    } else {
        image
    })
}

/// A file in the folder of the page or under it. A page from others could name one of
/// another computer, and Windows would give it the user's name to get in.
fn beside(page: &Path, src: &str) -> Option<PathBuf> {
    let name = unescaped(src.split(['?', '#']).next()?)?;
    if name.is_empty() || name.contains(['\\', ':', '\0']) {
        return None;
    }
    let only_down = |c: Component| matches!(c, Component::Normal(_) | Component::CurDir);
    let name = Path::new(&name);
    name.components()
        .all(only_down)
        .then(|| page.parent().map(|folder| folder.join(name)))?
}

/// `a%20b` is `a b`.
fn unescaped(text: &str) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let digit = |b: Option<u8>| char::from(b?).to_digit(16);
        let (high, low) = (digit(bytes.next())?, digit(bytes.next())?);
        out.push((high * 16 + low) as u8);
    }
    String::from_utf8(out).ok()
}
