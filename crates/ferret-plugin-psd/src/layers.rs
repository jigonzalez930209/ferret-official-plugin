//! The layers of an image, one by one.
use std::io::{Cursor, Read, Seek};

use ferret_plugin_sdk::read_limited;
use image::RgbaImage;
use zip::ZipArchive;

use crate::bytes::Reader;
use crate::{MAX_PIXELS, psd, xcf};

const MAX_LAYERS: usize = 2000;
const MAX_PART: u64 = 512 * 1024 * 1024;

/// Where its pixels are.
enum Pixels {
    /// It is a group, or it has none.
    None,
    /// Its place in the file.
    At(usize),
    Photoshop(Photoshop),
    /// A part of a ZIP.
    Part(String),
}

/// Each channel with its data: 0, 1 and 2 are colors, and -1 is transparency.
struct Photoshop {
    channels: Vec<(i16, usize, usize)>,
}

pub struct Layer {
    pub name: String,
    /// How many groups it is in.
    pub depth: usize,
    pub group: bool,
    pub visible: bool,
    pub at: (i64, i64),
    /// Unknown until it is drawn in some files.
    pub size: (u32, u32),
    pixels: Pixels,
}

pub struct Layers {
    /// The first one is on top.
    pub list: Vec<Layer>,
    pub canvas: (u32, u32),
}

/// `flat` says how large the whole is when the file does not.
pub fn read(data: &[u8], flat: (u32, u32)) -> Result<Layers, String> {
    let list = if data.starts_with(b"8BPS") {
        photoshop(data)?
    } else if data.starts_with(b"gimp xcf") {
        let open = xcf::open(data)?;
        let layers = open.layers.iter().enumerate().map(|(i, l)| Layer {
            name: l.name.clone(),
            depth: l.path.len().saturating_sub(1),
            group: l.group,
            visible: l.visible,
            at: (l.x, l.y),
            size: (l.width as u32, l.height as u32),
            pixels: if l.group { Pixels::None } else { Pixels::At(i) },
        });
        layers.collect()
    } else {
        let mut zip = open_zip(data)?;
        match part(&mut zip, "stack.xml") {
            Ok(stack) => openraster(&stack)?,
            Err(_) => krita(&mut zip)?,
        }
    };
    Ok(Layers { list, canvas: flat })
}

impl Layers {
    /// What there is in it, and where: only its own pixels.
    pub fn draw(&self, data: &[u8], place: usize) -> Result<(RgbaImage, (i64, i64)), String> {
        let layer = self.list.get(place).ok_or("This layer is not there")?;
        match &layer.pixels {
            Pixels::None => Err("There is nothing in this layer".into()),
            Pixels::At(place) => Ok((xcf::open(data)?.draw(*place)?, layer.at)),
            Pixels::Photoshop(pixels) => Ok((pixels.draw(data, layer.size)?, layer.at)),
            Pixels::Part(name) => {
                let bytes = part(&mut open_zip(data)?, name)?;
                if bytes.starts_with(b"VERSION") {
                    let (image, (x, y)) = tiles(&bytes)?;
                    return Ok((image, (x + layer.at.0, y + layer.at.1)));
                }
                let image = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
                Ok((image.to_rgba8(), layer.at))
            }
        }
    }

    /// The same, in its place in the whole.
    pub fn placed(&self, data: &[u8], place: usize) -> Result<RgbaImage, String> {
        let (image, (x, y)) = self.draw(data, place)?;
        let mut out = RgbaImage::new(self.canvas.0, self.canvas.1);
        image::imageops::replace(&mut out, &image, x, y);
        Ok(out)
    }

    pub fn can_draw(&self, place: usize) -> bool {
        let layer = self.list.get(place);
        layer.is_some_and(|l| !matches!(l.pixels, Pixels::None))
    }
}

fn photoshop(data: &[u8]) -> Result<Vec<Layer>, String> {
    let psd::Parts { head, layers, .. } = psd::parts(data)?;
    let Some(mut r) = psd::layer_info(layers, head.big) else {
        return Ok(Vec::new());
    };
    // Where the section is in the file, to find its pixels later.
    let base = layers.as_ptr() as usize - data.as_ptr() as usize;
    let count = usize::from((r.u16()? as i16).unsigned_abs()).min(MAX_LAYERS);
    let mut found = Vec::new();
    for _ in 0..count {
        let edge = |r: &mut Reader| r.u32().map(|v| i64::from(v as i32));
        let (top, left, bottom, right) =
            (edge(&mut r)?, edge(&mut r)?, edge(&mut r)?, edge(&mut r)?);
        let mut channels = Vec::new();
        for _ in 0..r.u16()? {
            channels.push((r.u16()? as i16, r.size(head.big)?));
        }
        r.take(8)?; // How it is mixed.
        r.take(2)?;
        let hidden = r.u8()? & 2 != 0;
        r.take(1)?;
        let len = r.size(false)?;
        let mut extra = Reader::at(r.take(len)?, 0);
        for _ in 0..2 {
            let len = extra.size(false)?;
            extra.take(len)?;
        }
        let len = usize::from(extra.u8()?);
        let mut name = String::from_utf8_lossy(extra.take(len)?).into_owned();
        extra.take((4 - (len + 1) % 4) % 4)?;
        let mut section = 0;
        while let Ok(mark) = extra.take(4) {
            if mark != b"8BIM" && mark != b"8B64" {
                break;
            }
            let key: [u8; 4] = extra.array()?;
            let wide = head.big
                && matches!(
                    &key,
                    b"LMsk"
                        | b"Lr16"
                        | b"Lr32"
                        | b"Layr"
                        | b"Mt16"
                        | b"Mt32"
                        | b"Mtrn"
                        | b"Alph"
                        | b"FMsk"
                        | b"lnk2"
                        | b"FEid"
                        | b"FXid"
                        | b"PxSD"
                );
            let len = extra.size(wide)?;
            let body = extra.take(len)?;
            let _ = extra.take(len % 2);
            match &key {
                b"luni" => {
                    let units = body.get(4..).unwrap_or_default().as_chunks::<2>().0;
                    let units: Vec<u16> = units.iter().map(|b| u16::from_be_bytes(*b)).collect();
                    let whole = String::from_utf16_lossy(&units);
                    name = whole.trim_end_matches('\0').to_owned();
                }
                b"lsct" | b"lsdk" => section = body.get(3).copied().unwrap_or(0),
                _ => {}
            }
        }
        let size = (
            u32::try_from(right - left).unwrap_or(0),
            u32::try_from(bottom - top).unwrap_or(0),
        );
        found.push((name, (left, top), size, !hidden, section, channels));
    }
    let mut at = base + r.pos;
    let mut out = Vec::new();
    for (name, place, size, visible, section, channels) in found {
        let channels = channels.into_iter().map(|(id, len)| {
            let from = at;
            at = at.saturating_add(len);
            (id, from, len)
        });
        let channels: Vec<_> = channels.collect();
        let empty = size.0 == 0 || size.1 == 0;
        out.push((
            section,
            Layer {
                name,
                depth: 0,
                group: section == 1 || section == 2,
                visible,
                at: place,
                size,
                pixels: if empty || section != 0 {
                    Pixels::None
                } else {
                    Pixels::Photoshop(Photoshop { channels })
                },
            },
        ));
    }
    // From the top: the name of a group, what is in it, and a mark where it ends.
    let mut depth = 0usize;
    let mut list = Vec::new();
    for (section, mut layer) in out.into_iter().rev() {
        if section == 3 {
            depth = depth.saturating_sub(1);
            continue;
        }
        layer.depth = depth;
        depth += usize::from(layer.group);
        list.push(layer);
    }
    Ok(list)
}

impl Photoshop {
    fn draw(&self, data: &[u8], (width, height): (u32, u32)) -> Result<RgbaImage, String> {
        let head = psd::parts(data)?.head;
        let colors = match head.mode {
            1 | 8 => 1,
            3 => 3,
            4 => 4,
            _ => return Err("Its color mode is not supported".into()),
        };
        if u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Err("This layer is too large".into());
        }
        let plane = |id: i16| -> Result<Option<Vec<u8>>, String> {
            let Some((_, at, len)) = self.channels.iter().find(|c| c.0 == id) else {
                return Ok(None);
            };
            let body = Reader::at(data, *at).take(*len)?;
            channel(body, &head, width as usize, height as usize).map(Some)
        };
        let mut planes = Vec::new();
        for c in 0..colors {
            planes.push(plane(c)?.ok_or("It is damaged")?);
        }
        let alpha = plane(-1)?;
        let mut out = RgbaImage::new(width, height);
        for (i, px) in out.pixels_mut().enumerate() {
            let v = |c: usize| planes[c][i];
            let [r, g, b] = match colors {
                1 => [v(0); 3],
                3 => [v(0), v(1), v(2)],
                // Stored inverted: 255 is no ink.
                _ => [0, 1, 2].map(|c| (u16::from(v(c)) * u16::from(v(3)) / 255) as u8),
            };
            px.0 = [r, g, b, alpha.as_ref().map_or(255, |a| a[i])];
        }
        Ok(out)
    }
}

fn channel(body: &[u8], head: &psd::Header, w: usize, h: usize) -> Result<Vec<u8>, String> {
    let bytes = match head.depth {
        8 => 1,
        16 => 2,
        32 => 4,
        _ => return Err("Its color depth is not supported".into()),
    };
    let row = w * bytes;
    let mut r = Reader::at(body, 0);
    let whole = match r.u16()? {
        0 => r.take(row * h)?.to_vec(),
        1 => {
            let mut lengths = Vec::with_capacity(h);
            for _ in 0..h {
                lengths.push(if head.big {
                    r.size(false)?
                } else {
                    usize::from(r.u16()?)
                });
            }
            let (mut all, mut line) = (Vec::with_capacity(row * h), Vec::new());
            for len in lengths {
                psd::unpack_bits(r.take(len)?, row, &mut line);
                all.extend_from_slice(&line);
            }
            all
        }
        kind @ (2 | 3) => {
            let mut all = Vec::with_capacity(row * h);
            let packed = body.get(2..).unwrap_or_default();
            flate2::read::ZlibDecoder::new(packed)
                .take((row * h) as u64)
                .read_to_end(&mut all)
                .map_err(|_| "It is damaged")?;
            all.resize(row * h, 0);
            if kind == 3 {
                all.chunks_exact_mut(row).for_each(|l| predicted(l, bytes));
            }
            all
        }
        _ => return Err("Its compression is not supported".into()),
    };
    let mut out = vec![0; w * h];
    for (line, out) in whole.chunks_exact(row).zip(out.chunks_exact_mut(w)) {
        psd::to_8_bit(line, head.depth, out);
    }
    Ok(out)
}

/// Each value was saved as what it changes from the one before.
fn predicted(line: &mut [u8], bytes: usize) {
    match bytes {
        2 => {
            let mut last = 0u16;
            for v in line.as_chunks_mut::<2>().0 {
                last = last.wrapping_add(u16::from_be_bytes(*v));
                *v = last.to_be_bytes();
            }
        }
        // The first bytes of all the numbers go together, then the second ones…
        4 => {
            for i in 1..line.len() {
                line[i] = line[i].wrapping_add(line[i - 1]);
            }
            let w = line.len() / 4;
            let mixed = line.to_vec();
            for (i, v) in line.iter_mut().enumerate() {
                *v = mixed[i / 4 + i % 4 * w];
            }
        }
        _ => {
            for i in 1..line.len() {
                line[i] = line[i].wrapping_add(line[i - 1]);
            }
        }
    }
}

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn open_zip(data: &[u8]) -> Result<Zip<'_>, String> {
    ZipArchive::new(Cursor::new(data)).map_err(|e| format!("Damaged image archive: {e}"))
}

fn part<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Result<Vec<u8>, String> {
    let file = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    read_limited(file, MAX_PART, name)
}

fn text(bytes: &[u8]) -> Result<&str, String> {
    std::str::from_utf8(bytes).map_err(|e| e.to_string())
}

fn xml(text: &str) -> Result<roxmltree::Document<'_>, String> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: 200_000,
        ..Default::default()
    };
    roxmltree::Document::parse_with_options(text, options).map_err(|e| e.to_string())
}

fn number(node: &roxmltree::Node, name: &str) -> i64 {
    let value = node.attribute(name).and_then(|v| v.parse().ok());
    value.unwrap_or(0)
}

fn openraster(stack: &[u8]) -> Result<Vec<Layer>, String> {
    let doc = xml(text(stack)?)?;
    fn walk(node: roxmltree::Node, depth: usize, out: &mut Vec<Layer>) {
        for n in node.children().filter(|n| n.is_element()) {
            let group = n.has_tag_name("stack");
            if (!group && !n.has_tag_name("layer")) || out.len() >= MAX_LAYERS {
                continue;
            }
            let source = n.attribute("src").filter(|_| !group);
            out.push(Layer {
                name: n.attribute("name").unwrap_or_default().to_owned(),
                depth,
                group,
                visible: n.attribute("visibility") != Some("hidden"),
                at: (number(&n, "x"), number(&n, "y")),
                size: (0, 0),
                pixels: source.map_or(Pixels::None, |s| Pixels::Part(s.to_owned())),
            });
            if group && depth < 32 {
                walk(n, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(root) = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("stack"))
    {
        walk(root, 0, &mut out);
    }
    Ok(out)
}

fn krita(zip: &mut Zip) -> Result<Vec<Layer>, String> {
    let main = part(zip, "maindoc.xml")?;
    let doc = xml(text(&main)?)?;
    let image = doc.descendants().find(|n| n.has_tag_name("IMAGE"));
    let image = image.ok_or("It has no layers")?;
    let folder = image.attribute("name").unwrap_or_default();
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| Some(n.ok()?.into_owned()))
        .collect();
    fn walk(
        node: roxmltree::Node,
        depth: usize,
        find: &dyn Fn(&str) -> Pixels,
        out: &mut Vec<Layer>,
    ) {
        let lists = node
            .children()
            .filter(|n| n.tag_name().name().eq_ignore_ascii_case("layers"));
        for n in lists.flat_map(|l| l.children()) {
            if !n.tag_name().name().eq_ignore_ascii_case("layer") || out.len() >= MAX_LAYERS {
                continue;
            }
            let kind = n.attribute("nodetype").unwrap_or_default();
            // Those of 8 bits of each color are the ones that can be read.
            let plain = kind == "paintlayer" && n.attribute("colorspacename") == Some("RGBA");
            out.push(Layer {
                name: n.attribute("name").unwrap_or_default().to_owned(),
                depth,
                group: kind == "grouplayer",
                visible: n.attribute("visible") != Some("0"),
                at: (number(&n, "x"), number(&n, "y")),
                size: (0, 0),
                pixels: n
                    .attribute("filename")
                    .filter(|_| plain)
                    .map_or(Pixels::None, find),
            });
            if depth < 32 {
                walk(n, depth + 1, find, out);
            }
        }
    }
    let find = |file: &str| {
        let wanted = format!("{folder}/layers/{file}");
        let name = names.iter().find(|n| **n == wanted).or_else(|| {
            // Its folder keeps the name the image had once.
            let end = format!("/layers/{file}");
            names.iter().find(|n| n.ends_with(&end))
        });
        name.map_or(Pixels::None, |n| Pixels::Part(n.clone()))
    };
    let mut out = Vec::new();
    walk(image, 0, &find, &mut out);
    Ok(out)
}

/// The pixels of Krita: squares that say where they are, with LZF.
fn tiles(data: &[u8]) -> Result<(RgbaImage, (i64, i64)), String> {
    const DAMAGED: &str = "It is damaged";
    let mut at = 0;
    let mut line = || {
        let rest = data.get(at..)?;
        let end = rest.iter().position(|b| *b == b'\n')?;
        at += end + 1;
        Some((std::str::from_utf8(&rest[..end]).ok()?, at))
    };
    let mut side = (0usize, 0usize);
    let count = loop {
        let (text, _) = line().ok_or(DAMAGED)?;
        let (key, value) = text.split_once(' ').ok_or(DAMAGED)?;
        let value: usize = value.trim().parse().map_err(|_| DAMAGED)?;
        match key {
            "TILEWIDTH" => side.0 = value,
            "TILEHEIGHT" => side.1 = value,
            "PIXELSIZE" if value != 4 => return Err("Its colors are not supported".into()),
            "DATA" => break value,
            _ => {}
        }
    };
    let (w, h) = side;
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return Err(DAMAGED.into());
    }
    let mut squares = Vec::new();
    let mut from = line().map(|l| (l.0, l.1));
    for _ in 0..count {
        let (text, body) = from.ok_or(DAMAGED)?;
        let mut parts = text.split(',');
        let mut next = || parts.next().ok_or(DAMAGED);
        let x: i64 = next()?.parse().map_err(|_| DAMAGED)?;
        let y: i64 = next()?.parse().map_err(|_| DAMAGED)?;
        next()?;
        let len: usize = next()?.trim().parse().map_err(|_| DAMAGED)?;
        let packed = Reader::at(data, body).take(len)?;
        let (kind, packed) = packed.split_first().ok_or(DAMAGED)?;
        squares.push((x, y, *kind == 1, packed));
        let after = body + len;
        let rest = data.get(after..).unwrap_or_default();
        from = rest
            .iter()
            .position(|b| *b == b'\n')
            .and_then(|end| Some((std::str::from_utf8(&rest[..end]).ok()?, after + end + 1)));
    }
    let left = squares
        .iter()
        .map(|s| s.0)
        .min()
        .ok_or("There is nothing in this layer")?;
    let top = squares.iter().map(|s| s.1).min().unwrap_or(0);
    let right = squares
        .iter()
        .map(|s| s.0)
        .max()
        .unwrap_or(0)
        .saturating_add(w as i64);
    let bottom = squares
        .iter()
        .map(|s| s.1)
        .max()
        .unwrap_or(0)
        .saturating_add(h as i64);
    let wide = u32::try_from(right.saturating_sub(left)).map_err(|_| DAMAGED)?;
    let tall = u32::try_from(bottom.saturating_sub(top)).map_err(|_| DAMAGED)?;
    if u64::from(wide) * u64::from(tall) > MAX_PIXELS {
        return Err("This layer is too large".into());
    }
    let mut out = RgbaImage::new(wide, tall);
    let all = w * h * 4;
    for (x, y, lzf, packed) in squares {
        let whole = if lzf {
            unpacked(packed, all)?
        } else {
            packed.to_vec()
        };
        if whole.len() < all {
            return Err(DAMAGED.into());
        }
        for i in 0..w * h {
            // First all the blues, then all the greens…
            let v = |c: usize| {
                if lzf {
                    whole[c * w * h + i]
                } else {
                    whole[i * 4 + c]
                }
            };
            let to = (
                (x - left) as u32 + (i % w) as u32,
                (y - top) as u32 + (i / w) as u32,
            );
            out.put_pixel(to.0, to.1, image::Rgba([v(2), v(1), v(0), v(3)]));
        }
    }
    Ok((out, (left, top)))
}

fn unpacked(mut src: &[u8], most: usize) -> Result<Vec<u8>, String> {
    const DAMAGED: &str = "It is damaged";
    let mut out = Vec::with_capacity(most);
    while let Some((op, rest)) = src.split_first() {
        src = rest;
        let op = usize::from(*op);
        if op < 32 {
            let (raw, rest) = src.split_at_checked(op + 1).ok_or(DAMAGED)?;
            out.extend_from_slice(raw);
            src = rest;
        } else {
            let mut len = op >> 5;
            let mut byte = || {
                let (b, rest) = src.split_first().ok_or(DAMAGED)?;
                src = rest;
                Ok::<usize, String>(usize::from(*b))
            };
            if len == 7 {
                len += byte()?;
            }
            let back = ((op & 31) << 8 | byte()?) + 1;
            let from = out.len().checked_sub(back).ok_or(DAMAGED)?;
            for i in 0..len + 2 {
                out.push(out[from + i]);
            }
        }
        if out.len() > most {
            return Err(DAMAGED.into());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_krita_packs() {
        assert_eq!(
            unpacked(&[1, 7, 8, 0x20 << 1, 1], 9).unwrap(),
            [7, 8, 7, 8, 7, 8]
        );
        assert!(unpacked(&[0x20, 5], 9).is_err());
        let mut data = b"VERSION 2\nTILEWIDTH 2\nTILEHEIGHT 1\nPIXELSIZE 4\nDATA 2\n".to_vec();
        // Eight bytes as they are: two blues, two greens, two reds and how solid.
        data.extend(b"-2,3,LZF,10\n\x01\x07");
        data.extend([1, 2, 3, 4, 5, 6, 255, 254]);
        data.extend(b"0,3,LZF,9\n\0");
        data.extend([9, 8, 7, 6, 0, 0, 0, 0]);
        let (image, at) = tiles(&data).unwrap();
        let pixels: Vec<_> = image.pixels().map(|p| p.0).collect();
        assert_eq!(at, (-2, 3));
        assert_eq!(
            pixels,
            [[5, 3, 1, 255], [6, 4, 2, 254], [7, 8, 9, 6], [0; 4]]
        );
        for len in 0..data.len() {
            assert!(tiles(&data[..len]).is_err(), "{len}");
        }
    }

    #[test]
    fn numbers_saved_as_their_change() {
        let mut line = [0, 250, 0, 10, 255, 255];
        predicted(&mut line, 2);
        assert_eq!(line, [0, 250, 1, 4, 1, 3]);
        let mut line = [63, 0, 1, 0, 0, 0, 0, 0];
        predicted(&mut line, 4);
        assert_eq!(line, [63, 64, 64, 64, 63, 64, 64, 64]);
    }
}
