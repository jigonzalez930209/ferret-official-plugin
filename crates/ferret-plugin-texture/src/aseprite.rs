//! The drawings of Aseprite: layers, and frames with how long each one lasts.

use std::io::Read;

use image::{Rgba, RgbaImage};

const MAX_PIXELS: u64 = 16_000_000;
const MAX_LAYERS: usize = 1000;
const MAX_FRAMES: usize = 4000;

pub struct Layer {
    pub name: String,
    pub depth: u16,
    pub group: bool,
    /// Its own eye, without those of its groups.
    pub visible: bool,
    /// Whether it is seen: its eye and those of its groups.
    pub shown: bool,
    background: bool,
    opacity: u8,
}

struct Cel<'a> {
    layer: usize,
    x: i32,
    y: i32,
    opacity: u8,
    content: Content<'a>,
}

#[derive(Clone, Copy)]
enum Content<'a> {
    Raw(u32, u32, &'a [u8]),
    Packed(u32, u32, &'a [u8]),
    /// The same picture as in another frame.
    Linked(usize),
}

pub struct Frame<'a> {
    pub duration: u32,
    cels: Vec<Cel<'a>>,
}

pub struct Sprite<'a> {
    pub width: u32,
    pub height: u32,
    /// Bits of a pixel: 32 color, 16 gray, 8 from the palette.
    pub depth: u16,
    pub layers: Vec<Layer>,
    pub frames: Vec<Frame<'a>>,
    palette: Vec<[u8; 4]>,
    transparent: u8,
    /// Tiles are not drawn yet.
    pub tiles: bool,
}

pub fn is_one(data: &[u8]) -> bool {
    data.get(4..6) == Some(&[0xe0, 0xa5])
}

fn word(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at + 2)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn long(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at + 4)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

pub fn read(data: &[u8]) -> Result<Sprite<'_>, String> {
    let cut = || "This Aseprite file is cut short".to_owned();
    if !is_one(data) {
        return Err("Not an Aseprite file".into());
    }
    let count = usize::from(word(data, 6).ok_or_else(cut)?).min(MAX_FRAMES);
    let width = u32::from(word(data, 8).ok_or_else(cut)?);
    let height = u32::from(word(data, 10).ok_or_else(cut)?);
    let depth = word(data, 12).ok_or_else(cut)?;
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("This drawing is too big".into());
    }
    if ![8, 16, 32].contains(&depth) {
        return Err("Not an Aseprite file".into());
    }
    let solid_layers = long(data, 14).ok_or_else(cut)? & 1 != 0;
    let mut sprite = Sprite {
        width,
        height,
        depth,
        layers: Vec::new(),
        frames: Vec::new(),
        palette: vec![[0, 0, 0, 255]; 256],
        transparent: *data.get(28).ok_or_else(cut)?,
        tiles: false,
    };
    let mut at = 128;
    let mut newer_palette = false;
    for _ in 0..count {
        let size = long(data, at).ok_or_else(cut)? as usize;
        if size < 16 || word(data, at + 4) != Some(0xf1fa) {
            return Err(cut());
        }
        let end = at.checked_add(size).ok_or_else(cut)?;
        let bytes = data.get(at..end).ok_or_else(cut)?;
        let old = u32::from(word(bytes, 6).ok_or_else(cut)?);
        let chunks = long(bytes, 12).ok_or_else(cut)?;
        let chunks = if chunks == 0 { old } else { chunks };
        let mut frame = Frame {
            duration: u32::from(word(bytes, 8).ok_or_else(cut)?),
            cels: Vec::new(),
        };
        let mut from = 16;
        for _ in 0..chunks {
            if from >= bytes.len() {
                break;
            }
            let size = long(bytes, from).ok_or_else(cut)? as usize;
            if size < 6 {
                return Err(cut());
            }
            let chunk = from
                .checked_add(size)
                .and_then(|end| bytes.get(from..end))
                .ok_or_else(cut)?;
            let kind = word(chunk, 4).ok_or_else(cut)?;
            let body = &chunk[6..];
            match kind {
                0x2004 if sprite.layers.len() < MAX_LAYERS => {
                    sprite.add_layer(body, solid_layers).ok_or_else(cut)?;
                }
                0x2005 => frame.cels.extend(cel(body, &mut sprite.tiles)),
                0x2019 => {
                    newer_palette = true;
                    sprite.colors(body).ok_or_else(cut)?;
                }
                0x0004 if !newer_palette => sprite.old_colors(body).ok_or_else(cut)?,
                _ => {}
            }
            from += size;
        }
        sprite.frames.push(frame);
        at = end;
    }
    if sprite.frames.is_empty() {
        return Err(cut());
    }
    Ok(sprite)
}

fn cel<'a>(body: &'a [u8], tiles: &mut bool) -> Option<Cel<'a>> {
    let content = match word(body, 7)? {
        kind @ (0 | 2) => {
            let w = u32::from(word(body, 16)?);
            let h = u32::from(word(body, 18)?);
            let pixels = body.get(20..)?;
            if kind == 0 {
                Content::Raw(w, h, pixels)
            } else {
                Content::Packed(w, h, pixels)
            }
        }
        1 => Content::Linked(usize::from(word(body, 16)?)),
        _ => {
            *tiles = true;
            return None;
        }
    };
    Some(Cel {
        layer: usize::from(word(body, 0)?),
        x: i32::from(word(body, 2)? as i16),
        y: i32::from(word(body, 4)? as i16),
        opacity: *body.get(6)?,
        content,
    })
}

impl Sprite<'_> {
    fn add_layer(&mut self, body: &[u8], solid_layers: bool) -> Option<()> {
        let flags = word(body, 0)?;
        let depth = word(body, 4)?;
        let length = usize::from(word(body, 16)?);
        let name = String::from_utf8_lossy(body.get(18..18 + length)?).into_owned();
        let visible = flags & 1 != 0;
        // The nearest layer above with less depth is its group.
        let group = self.layers.iter().rev().find(|l| l.depth < depth);
        let shown = visible && group.is_none_or(|g| g.shown);
        self.layers.push(Layer {
            name,
            depth,
            group: word(body, 2)? == 1,
            visible,
            shown,
            background: flags & 8 != 0,
            opacity: if solid_layers { *body.get(12)? } else { 255 },
        });
        Some(())
    }

    fn colors(&mut self, body: &[u8]) -> Option<()> {
        let first = long(body, 4)?;
        let last = long(body, 8)?;
        let mut at = 20;
        for i in first..=last.min(255) {
            let named = word(body, at)? & 1 != 0;
            let color = body.get(at + 2..at + 6)?;
            *self.palette.get_mut(i as usize)? = [color[0], color[1], color[2], color[3]];
            at += 6;
            if named {
                at += 2 + usize::from(word(body, at)?);
            }
        }
        Some(())
    }

    fn old_colors(&mut self, body: &[u8]) -> Option<()> {
        let mut at = 2;
        let mut index = 0;
        for _ in 0..word(body, 0)? {
            index += usize::from(*body.get(at)?);
            let count = match *body.get(at + 1)? {
                0 => 256,
                n => usize::from(n),
            };
            at += 2;
            for _ in 0..count {
                let color = body.get(at..at + 3)?;
                if let Some(place) = self.palette.get_mut(index) {
                    *place = [color[0], color[1], color[2], 255];
                }
                index += 1;
                at += 3;
            }
        }
        Some(())
    }

    /// One frame as it is seen, or only one of its layers.
    pub fn draw(&self, frame: usize, only: Option<usize>) -> Result<RgbaImage, String> {
        let mut out = RgbaImage::new(self.width, self.height);
        let Some(found) = self.frames.get(frame) else {
            return Ok(out);
        };
        let mut cels: Vec<&Cel> = found.cels.iter().collect();
        cels.sort_by_key(|c| c.layer);
        for cel in cels {
            let Some(layer) = self.layers.get(cel.layer) else {
                continue;
            };
            if only.map_or(!layer.shown, |o| o != cel.layer) {
                continue;
            }
            let content = match cel.content {
                Content::Linked(other) => {
                    let linked = self.frames.get(other);
                    let linked = linked.and_then(|f| f.cels.iter().find(|c| c.layer == cel.layer));
                    match linked {
                        Some(c) => c.content,
                        None => continue,
                    }
                }
                own => own,
            };
            let opacity = u32::from(cel.opacity) * u32::from(layer.opacity) / 255;
            self.put(&mut out, cel, content, opacity, layer.background)?;
        }
        Ok(out)
    }

    fn put(
        &self,
        out: &mut RgbaImage,
        cel: &Cel,
        content: Content,
        opacity: u32,
        background: bool,
    ) -> Result<(), String> {
        let bytes = usize::from(self.depth / 8);
        let damaged = "This Aseprite file is damaged";
        let mut unpacked = Vec::new();
        let (w, h, pixels): (u32, u32, &[u8]) = match content {
            Content::Raw(w, h, pixels) => (w, h, pixels),
            Content::Packed(w, h, packed) => {
                if u64::from(w) * u64::from(h) > MAX_PIXELS {
                    return Err(damaged.into());
                }
                let length = u64::from(w) * u64::from(h) * bytes as u64;
                flate2::read::ZlibDecoder::new(packed)
                    .take(length)
                    .read_to_end(&mut unpacked)
                    .map_err(|_| damaged)?;
                (w, h, &unpacked)
            }
            Content::Linked(_) => return Ok(()),
        };
        if w == 0 {
            return Ok(());
        }
        for (i, p) in pixels
            .chunks_exact(bytes)
            .take((w * h) as usize)
            .enumerate()
        {
            let x = cel.x + (i as u32 % w) as i32;
            let y = cel.y + (i as u32 / w) as i32;
            let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                continue;
            };
            if x >= self.width || y >= self.height {
                continue;
            }
            let color = match *p {
                [r, g, b, a] => [r, g, b, a],
                [v, a] => [v, v, v, a],
                [index] if index == self.transparent && !background => continue,
                [index] => self.palette[usize::from(index)],
                _ => continue,
            };
            over(out.get_pixel_mut(x, y), color, opacity);
        }
        Ok(())
    }
}

/// `top` over what is there. Layers that mix in other ways are shown as normal ones.
fn over(under: &mut Rgba<u8>, top: [u8; 4], opacity: u32) {
    let front = u32::from(top[3]) * opacity / 255;
    let back = u32::from(under.0[3]) * (255 - front) / 255;
    let alpha = front + back;
    if alpha == 0 {
        return;
    }
    for (below, above) in under.0.iter_mut().zip(top).take(3) {
        let mixed = u32::from(above) * front + u32::from(*below) * back;
        *below = (mixed / alpha).min(255) as u8;
    }
    under.0[3] = alpha.min(255) as u8;
}

#[cfg(test)]
pub mod tests {
    use std::io::Write;

    use super::*;

    fn chunk(kind: u16, body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32 + 6).to_le_bytes().to_vec();
        out.extend(kind.to_le_bytes());
        out.extend(body);
        out
    }

    fn layer(flags: u16, name: &str) -> Vec<u8> {
        let mut body = vec![0; 16];
        body[0..2].copy_from_slice(&flags.to_le_bytes());
        body[12] = 255;
        body.extend((name.len() as u16).to_le_bytes());
        body.extend(name.bytes());
        chunk(0x2004, &body)
    }

    fn pixel(layer: u16, x: i16, color: [u8; 4], packed: bool) -> Vec<u8> {
        let mut body = layer.to_le_bytes().to_vec();
        body.extend(x.to_le_bytes());
        body.extend([0, 0, 255]);
        body.extend(u16::from(if packed { 2u8 } else { 0 }).to_le_bytes());
        body.resize(16, 0);
        body.extend([1, 0, 1, 0]);
        if packed {
            let mut pack = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
            pack.write_all(&color).unwrap();
            body.extend(pack.finish().unwrap());
        } else {
            body.extend(color);
        }
        chunk(0x2005, &body)
    }

    /// 2 × 1, two frames, a red pixel that is seen and a hidden layer.
    pub fn drawing() -> Vec<u8> {
        let red = [255, 0, 0, 255];
        let first = [
            layer(1, "kiwi"),
            layer(0, "hidden"),
            pixel(0, 0, red, true),
            pixel(1, 1, red, false),
        ];
        let mut linked = 0u16.to_le_bytes().to_vec();
        linked.extend([0, 0, 0, 0, 255, 1, 0]);
        linked.resize(16, 0);
        linked.extend(0u16.to_le_bytes());
        let second = [chunk(0x2005, &linked)];
        let mut frames = Vec::new();
        for (duration, chunks) in [(120u16, &first[..]), (80, &second[..])] {
            let body = chunks.concat();
            frames.extend((body.len() as u32 + 16).to_le_bytes());
            frames.extend(0xf1fau16.to_le_bytes());
            frames.extend((chunks.len() as u16).to_le_bytes());
            frames.extend(duration.to_le_bytes());
            frames.extend([0; 6]);
            frames.extend(body);
        }
        let mut out = vec![0; 128];
        out[0..4].copy_from_slice(&(128 + frames.len() as u32).to_le_bytes());
        out[4..6].copy_from_slice(&0xa5e0u16.to_le_bytes());
        out[6] = 2;
        out[8] = 2;
        out[10] = 1;
        out[12] = 32;
        out[14] = 1;
        out.extend(frames);
        out
    }

    #[test]
    fn frames_layers_and_linked_pictures_are_read() {
        let data = drawing();
        let sprite = read(&data).unwrap();
        assert_eq!((sprite.width, sprite.height), (2, 1));
        assert_eq!(sprite.frames.len(), 2);
        assert_eq!(sprite.frames[0].duration, 120);
        let names: Vec<_> = sprite
            .layers
            .iter()
            .map(|l| (l.name.as_str(), l.shown))
            .collect();
        assert_eq!(names, [("kiwi", true), ("hidden", false)]);
        for frame in 0..2 {
            let seen = sprite.draw(frame, None).unwrap();
            assert_eq!(seen.get_pixel(0, 0).0, [255, 0, 0, 255]);
            assert_eq!(seen.get_pixel(1, 0).0, [0; 4]);
        }
        let alone = sprite.draw(0, Some(1)).unwrap();
        assert_eq!(alone.get_pixel(1, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn a_file_cut_anywhere_is_refused_without_failing() {
        let data = drawing();
        for length in 0..data.len() {
            if let Ok(sprite) = read(&data[..length]) {
                let _ = sprite.draw(0, None);
            }
        }
    }
}
