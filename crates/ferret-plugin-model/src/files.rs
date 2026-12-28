//! The formats: STL, OBJ, PLY and glTF. (3MF has a module of its own.)
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use ferret_plugin_sdk::read_limited;
use image::RgbaImage;

use crate::mesh::{MAX_FACES, Material, Mesh, V3};

const MAX_FILE: u64 = 1 << 30;
const MAX_TEXTURE: u64 = 128 * 1024 * 1024;

pub fn too_many() -> String {
    format!(
        "It has more than {} million triangles",
        MAX_FACES / 1_000_000
    )
}

pub fn read(path: &Path) -> Result<Vec<u8>, String> {
    let what = path.file_name().unwrap_or_default().to_string_lossy();
    let file = std::fs::File::open(path).map_err(|e| format!("Cannot read {what}: {e}"))?;
    read_limited(file, MAX_FILE, &what)
}

pub fn load(path: &Path) -> Result<Mesh, String> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let bytes = read(path)?;
    let folder = path.parent().unwrap_or(Path::new("."));
    let mesh = match ext.as_str() {
        "stl" => stl(&bytes)?,
        "obj" => obj(&String::from_utf8_lossy(&bytes), folder)?,
        "ply" => ply(&bytes)?,
        "glb" | "gltf" => scene(&bytes, folder)?,
        "step" | "stp" => crate::step::load(&bytes)?,
        "3mf" => crate::threemf::load(&bytes)?,
        other => return Err(format!("Unknown format: {other}")),
    };
    mesh.check()
}

fn stl(bytes: &[u8]) -> Result<Mesh, String> {
    let mut mesh = Mesh {
        unit_mm: Some(1.0),
        ..Default::default()
    };
    let count = bytes
        .get(80..84)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_le_bytes) as usize;
    // Many binary files begin with "solid" too: their size tells them apart.
    let binary = count > 0 && bytes.len() >= 84 + count * 50;
    if binary {
        if count > MAX_FACES {
            return Err(too_many());
        }
        for (i, face) in bytes[84..]
            .as_chunks::<50>()
            .0
            .iter()
            .take(count)
            .enumerate()
        {
            let number = |at: usize| {
                f32::from_le_bytes([face[at], face[at + 1], face[at + 2], face[at + 3]])
            };
            for corner in 0..3 {
                mesh.points
                    .push(std::array::from_fn(|c| number(12 + corner * 12 + c * 4)));
            }
            let first = i as u32 * 3;
            mesh.faces.push([first, first + 1, first + 2]);
        }
        return Ok(mesh);
    }
    let text = String::from_utf8_lossy(bytes);
    let mut words = text.split_ascii_whitespace();
    while let Some(word) = words.next() {
        if word.eq_ignore_ascii_case("vertex") {
            let mut number = || words.next().and_then(|w| w.parse::<f32>().ok());
            let (Some(x), Some(y), Some(z)) = (number(), number(), number()) else {
                return Err("This STL is damaged".into());
            };
            mesh.points.push([x, y, z]);
        }
    }
    if mesh.points.len() / 3 > MAX_FACES {
        return Err(too_many());
    }
    mesh.faces = (0..mesh.points.len() as u32 / 3)
        .map(|i| [i * 3, i * 3 + 1, i * 3 + 2])
        .collect();
    Ok(mesh)
}

/// A file named by another: only one that is beside it, or in a folder inside.
fn beside(folder: &Path, name: &str) -> Option<PathBuf> {
    let name = PathBuf::from(name.trim().replace('\\', "/"));
    let inside = name
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    inside.then(|| folder.join(name))
}

fn picture(bytes: &[u8]) -> Option<RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_TEXTURE * 4);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    // More than is seen only takes memory.
    let img = if img.width().max(img.height()) > 1024 {
        img.thumbnail(1024, 1024)
    } else {
        img
    };
    (img.width() > 0 && img.height() > 0).then(|| img.into_rgba8())
}

fn texture(folder: &Path, name: &str) -> Option<RgbaImage> {
    let file = std::fs::File::open(beside(folder, name)?).ok()?;
    picture(&read_limited(file, MAX_TEXTURE, name).ok()?)
}

fn obj(text: &str, folder: &Path) -> Result<Mesh, String> {
    let mut mesh = Mesh {
        y_up: true,
        ..Default::default()
    };
    let mut places: Vec<[f32; 2]> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut paint = None;
    let mut textured = false;
    // The object and the group of the faces that follow, by name.
    let mut object = None;
    let mut part = None;
    let mut known: HashMap<(Option<u32>, String), u32> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        let Some((word, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let numbers = || {
            rest.split_ascii_whitespace()
                .map_while(|w| w.parse::<f32>().ok())
        };
        match word {
            "v" => {
                let v: Vec<f32> = numbers().take(6).collect();
                let [x, y, z, ..] = v[..] else {
                    return Err("This OBJ is damaged".into());
                };
                mesh.points.push([x, y, z]);
                if let [_, _, _, r, g, b] = v[..] {
                    mesh.colors.push([r, g, b]);
                }
            }
            "vt" => {
                let mut n = numbers();
                places.push([n.next().unwrap_or(0.0), 1.0 - n.next().unwrap_or(0.0)]);
            }
            "f" => {
                // From 1, or from the last one when negative.
                let index = |s: &str, len: usize| match s.parse::<i64>().ok()? {
                    n if n > 0 => u32::try_from(n - 1).ok(),
                    n => u32::try_from(len as i64 + n).ok(),
                };
                let corners: Vec<(u32, [f32; 2])> = rest
                    .split_ascii_whitespace()
                    .filter_map(|c| {
                        let mut parts = c.split('/');
                        let point = index(parts.next()?, mesh.points.len())?;
                        let place = parts.next().and_then(|t| index(t, places.len()));
                        let place = place.and_then(|t| places.get(t as usize)).copied();
                        Some((point, place.unwrap_or_default()))
                    })
                    .collect();
                for i in 2..corners.len() {
                    let face = [corners[0], corners[i - 1], corners[i]];
                    mesh.faces.push(face.map(|c| c.0));
                    mesh.uvs.push(face.map(|c| c.1));
                    mesh.paint.push(paint);
                }
                if let Some(part) = part {
                    mesh.give(part);
                }
                if mesh.faces.len() > MAX_FACES {
                    return Err(too_many());
                }
            }
            "o" | "g" => {
                let name = rest.trim().to_owned();
                let parent = object.filter(|_| word == "g");
                let next = mesh.parts.len();
                let at = *known
                    .entry((parent, name.clone()))
                    .or_insert_with(|| next as u32);
                if at as usize == next {
                    mesh.begin(&name, parent);
                }
                if word == "o" {
                    object = Some(at);
                }
                part = Some(at);
            }
            "mtllib" => {
                let file = beside(folder, rest).and_then(|p| read(&p).ok());
                if let Some(file) = file {
                    materials(
                        &String::from_utf8_lossy(&file),
                        folder,
                        &mut mesh.materials,
                        &mut names,
                    );
                    textured = mesh.materials.iter().any(|m| m.texture.is_some());
                }
            }
            "usemtl" => {
                paint = names
                    .iter()
                    .position(|n| n == rest.trim())
                    .and_then(|i| u16::try_from(i).ok())
            }
            _ => {}
        }
    }
    if !textured {
        mesh.uvs.clear();
    }
    Ok(mesh)
}

fn materials(text: &str, folder: &Path, out: &mut Vec<Material>, names: &mut Vec<String>) {
    for line in text.lines() {
        let Some((word, rest)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        match (word, out.last_mut()) {
            ("newmtl", _) => {
                names.push(rest.trim().to_owned());
                out.push(Material {
                    color: [0.8; 3],
                    texture: None,
                });
            }
            ("Kd", Some(m)) => {
                let c: Vec<f32> = rest
                    .split_ascii_whitespace()
                    .filter_map(|w| w.parse().ok())
                    .collect();
                if let [r, g, b, ..] = c[..] {
                    m.color = [r, g, b];
                }
            }
            ("map_Kd", Some(m)) => {
                m.texture = texture(folder, rest);
                if m.texture.is_some() {
                    m.color = [1.0; 3];
                }
            }
            _ => {}
        }
    }
}

fn ply(bytes: &[u8]) -> Result<Mesh, String> {
    let damaged = || "This PLY is damaged".to_owned();
    let end = bytes
        .windows(10)
        .position(|w| w == b"end_header")
        .ok_or_else(damaged)?;
    let body = end
        + bytes[end..]
            .iter()
            .position(|b| *b == b'\n')
            .ok_or_else(damaged)?
        + 1;
    let head = String::from_utf8_lossy(&bytes[..end]);
    /// A property: its name, its type and, in a list, the type of its length.
    type Property = (String, String, Option<String>);
    let mut elements: Vec<(String, usize, Vec<Property>)> = Vec::new();
    let mut format = "";
    for line in head.lines() {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        match words[..] {
            ["format", f, ..] => format = f,
            ["element", name, n] => {
                elements.push((name.into(), n.parse().map_err(|_| damaged())?, Vec::new()))
            }
            ["property", "list", len, kind, name] => {
                let e = elements.last_mut().ok_or_else(damaged)?;
                e.2.push((name.into(), kind.into(), Some(len.into())));
            }
            ["property", kind, name] => {
                let e = elements.last_mut().ok_or_else(damaged)?;
                e.2.push((name.into(), kind.into(), None));
            }
            _ => {}
        }
    }
    let ascii = format == "ascii";
    let big = format == "binary_big_endian";
    let text = if ascii {
        String::from_utf8_lossy(&bytes[body..])
    } else {
        "".into()
    };
    let mut words = text.split_ascii_whitespace();
    let mut at = body;
    let mut next = |kind: &str| -> Option<f64> {
        if ascii {
            return words.next()?.parse().ok();
        }
        let size = match kind {
            "char" | "int8" | "uchar" | "uint8" => 1,
            "short" | "int16" | "ushort" | "uint16" => 2,
            "double" | "float64" => 8,
            _ => 4,
        };
        let mut raw = [0; 8];
        raw[..size].copy_from_slice(bytes.get(at..at + size)?);
        at += size;
        if big {
            raw[..size].reverse();
        }
        let four = [raw[0], raw[1], raw[2], raw[3]];
        Some(match kind {
            "char" | "int8" => f64::from(raw[0] as i8),
            "uchar" | "uint8" => f64::from(raw[0]),
            "short" | "int16" => f64::from(i16::from_le_bytes([raw[0], raw[1]])),
            "ushort" | "uint16" => f64::from(u16::from_le_bytes([raw[0], raw[1]])),
            "int" | "int32" => f64::from(i32::from_le_bytes(four)),
            "uint" | "uint32" => f64::from(u32::from_le_bytes(four)),
            "double" | "float64" => f64::from_le_bytes(raw),
            _ => f64::from(f32::from_le_bytes(four)),
        })
    };
    let mut mesh = Mesh::default();
    for (name, count, properties) in &elements {
        for _ in 0..*count {
            let (mut point, mut color, mut colored) = ([0.0; 3], [0.0; 3], false);
            for (property, kind, list) in properties {
                if let Some(len) = list {
                    let len = next(len).ok_or_else(damaged)? as usize;
                    let mut corners: Vec<u32> = Vec::new();
                    for _ in 0..len {
                        corners.push(next(kind).ok_or_else(damaged)? as u32);
                    }
                    if name == "face" && property.starts_with("vertex_ind") {
                        for i in 2..corners.len() {
                            mesh.faces.push([corners[0], corners[i - 1], corners[i]]);
                        }
                    }
                    continue;
                }
                let value = next(kind).ok_or_else(damaged)?;
                let part = |names: [&str; 3]| names.iter().position(|n| n == property);
                if let Some(c) = part(["x", "y", "z"]) {
                    point[c] = value as f32;
                } else if let Some(c) = part(["red", "green", "blue"]) {
                    let most = if kind.contains("char") || kind.contains("int8") {
                        255.0
                    } else {
                        1.0
                    };
                    color[c] = value as f32 / most;
                    colored = true;
                }
            }
            if name == "vertex" {
                mesh.points.push(point);
                if colored {
                    mesh.colors.push(color);
                }
            }
            if mesh.faces.len() > MAX_FACES || mesh.points.len() > MAX_FACES * 3 {
                return Err(too_many());
            }
        }
    }
    if mesh.faces.is_empty() && !mesh.points.is_empty() {
        return Err("It is a cloud of points, without a surface".into());
    }
    Ok(mesh)
}

/// glTF and GLB.
fn scene(bytes: &[u8], folder: &Path) -> Result<Mesh, String> {
    let file = gltf::Gltf::from_slice(bytes).or_else(|e| {
        // What it needs that is not known here: nearly always a compression.
        let file = gltf::Gltf::from_slice_without_validation(bytes).map_err(|e| e.to_string())?;
        let needs: Vec<&str> = file.extensions_required().collect();
        Err(match needs.is_empty() {
            true => format!("This model is damaged: {e}"),
            false => format!(
                "This model uses something that is not supported: {}",
                needs.join(", ")
            ),
        })
    })?;
    let from = |uri: &str| -> Option<Vec<u8>> {
        if let Some(data) = uri.strip_prefix("data:") {
            let (_, data) = data.split_once(";base64,")?;
            return base64::engine::general_purpose::STANDARD.decode(data).ok();
        }
        // Names with spaces and accents come as in a web address.
        let mut name = Vec::new();
        let mut rest = uri.bytes();
        while let Some(b) = rest.next() {
            let hex = |b: Option<u8>| char::from(b?).to_digit(16).map(|d| d as u8);
            name.push(if b == b'%' {
                hex(rest.next())? * 16 + hex(rest.next())?
            } else {
                b
            });
        }
        read(&beside(folder, &String::from_utf8(name).ok()?)?).ok()
    };
    let mut buffers = Vec::new();
    for b in file.buffers() {
        buffers.push(match b.source() {
            gltf::buffer::Source::Bin => file.blob.clone().unwrap_or_default(),
            gltf::buffer::Source::Uri(uri) => {
                from(uri).ok_or_else(|| "A file this model needs is missing".to_owned())?
            }
        });
    }
    let mut mesh = Mesh {
        y_up: true,
        unit_mm: Some(1000.0),
        ..Default::default()
    };
    for m in file.materials() {
        let pbr = m.pbr_metallic_roughness();
        let texture = pbr
            .base_color_texture()
            .and_then(|t| match t.texture().source().source() {
                gltf::image::Source::Uri { uri, .. } => picture(&from(uri)?),
                gltf::image::Source::View { view, .. } => {
                    let data = buffers.get(view.buffer().index())?;
                    picture(data.get(view.offset()..view.offset().checked_add(view.length())?)?)
                }
            });
        let [r, g, b, _] = pbr.base_color_factor();
        // Its colors are those of the light; a picture has them as they are seen.
        let seen = |c: f32| c.max(0.0).powf(1.0 / 2.2);
        mesh.materials.push(Material {
            color: [seen(r), seen(g), seen(b)],
            texture,
        });
    }
    let shown = file.default_scene().or_else(|| file.scenes().next());
    let mut pending: Vec<(gltf::Node, Matrix, u8, Option<u32>)> = Vec::new();
    let same = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    pending.extend(
        shown
            .iter()
            .flat_map(|s| s.nodes())
            .map(|n| (n, same, 0, None)),
    );
    let mut uvs = false;
    let mut colors = false;
    while let Some((node, parent, depth, group)) = pending.pop() {
        let own = times(parent, node.transform().matrix());
        let name = node
            .name()
            .or_else(|| node.mesh().and_then(|m| m.name()))
            .filter(|n| !n.trim().is_empty())
            .map_or_else(|| format!("#{}", node.index() + 1), str::to_owned);
        let piece = mesh.begin(&name, group);
        // A damaged file could go round in circles.
        if depth < 64 {
            pending.extend(node.children().map(|c| (c, own, depth + 1, Some(piece))));
        }
        for part in node.mesh().iter().flat_map(|m| m.primitives()) {
            let reader = part.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let Some(points) = reader.read_positions() else {
                continue;
            };
            let first = mesh.points.len() as u32;
            mesh.points.extend(points.map(|p| moved(own, p)));
            let count = mesh.points.len() as u32 - first;
            match reader.read_colors(0) {
                Some(c) => {
                    colors = true;
                    mesh.colors.extend(c.into_rgb_f32().take(count as usize));
                }
                None => mesh
                    .colors
                    .extend(std::iter::repeat_n([1.0; 3], count as usize)),
            }
            let corners: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..count).collect(),
            };
            let paint = part.material().index().and_then(|i| u16::try_from(i).ok());
            let set = part
                .material()
                .pbr_metallic_roughness()
                .base_color_texture()
                .map_or(0, |t| t.tex_coord());
            let places: Vec<[f32; 2]> = reader
                .read_tex_coords(set)
                .map(|t| t.into_f32().collect())
                .unwrap_or_default();
            uvs |= !places.is_empty();
            let mut face = |a: u32, b: u32, c: u32| {
                mesh.faces.push([a, b, c].map(|i| first.saturating_add(i)));
                mesh.uvs
                    .push([a, b, c].map(|i| places.get(i as usize).copied().unwrap_or_default()));
                mesh.paint.push(paint);
            };
            use gltf::mesh::Mode;
            match part.mode() {
                Mode::Triangles => corners
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .for_each(|c| face(c[0], c[1], c[2])),
                Mode::TriangleStrip => {
                    for (i, c) in corners.windows(3).enumerate() {
                        if i % 2 == 0 {
                            face(c[0], c[1], c[2])
                        } else {
                            face(c[1], c[0], c[2])
                        }
                    }
                }
                Mode::TriangleFan => {
                    for c in corners.get(1..).unwrap_or_default().windows(2) {
                        face(corners[0], c[0], c[1]);
                    }
                }
                _ => {}
            }
            mesh.give(piece);
            if mesh.faces.len() > MAX_FACES {
                return Err(too_many());
            }
        }
    }
    if !uvs {
        mesh.uvs.clear();
    }
    if !colors {
        mesh.colors.clear();
    }
    Ok(mesh)
}

/// By columns, as glTF has them.
type Matrix = [[f32; 4]; 4];

fn times(a: Matrix, b: Matrix) -> Matrix {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn moved(m: Matrix, p: V3) -> V3 {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::tests::cube;

    fn binary_stl(mesh: &Mesh) -> Vec<u8> {
        let mut out = b"solid but binary".to_vec();
        out.resize(80, 0);
        out.extend((mesh.faces.len() as u32).to_le_bytes());
        for f in &mesh.faces {
            out.extend([0; 12]);
            for p in f.iter().flat_map(|i| mesh.points[*i as usize]) {
                out.extend(p.to_le_bytes());
            }
            out.extend([0; 2]);
        }
        out
    }

    fn is_the_box(mesh: Mesh) {
        let m = mesh.check().unwrap().measures();
        let mut size = m.size;
        size.sort_by(f64::total_cmp);
        assert_eq!(size, [10.0, 20.0, 30.0]);
        assert!((m.volume.unwrap() - 6000.0).abs() < 0.1);
    }

    #[test]
    fn stl_of_both_kinds() {
        let mesh = cube();
        is_the_box(stl(&binary_stl(&mesh)).unwrap());
        let mut text = String::from("solid box\n");
        for f in &mesh.faces {
            text.push_str("facet normal 0 0 0\nouter loop\n");
            for i in f {
                let [x, y, z] = mesh.points[*i as usize];
                text.push_str(&format!("vertex {x} {y:e} {z}\n"));
            }
            text.push_str("endloop\nendfacet\n");
        }
        is_the_box(stl(text.as_bytes()).unwrap());
        assert!(stl(b"solid x\nvertex 1 2").is_err());
        assert!(stl(b"").unwrap().check().is_err());
    }

    #[test]
    fn obj_with_squares_and_colors() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.mtl"),
            "newmtl red\nKd 1 0 0\nmap_Kd ../secret.png\n",
        )
        .unwrap();
        let mut text = String::from("mtllib a.mtl\n");
        for [x, y, z] in cube().points {
            text.push_str(&format!("v {x} {y} {z}\n"));
        }
        text.push_str("usemtl red\no Box\ng Ends\nf 1/1/1 3 4 2\nf 5 6 8 7\ng Sides\nf 1 2 6 5\nf 3 7 8 4\nf 1 5 7 3\ng Ends\nf -7 -5 -1 -3\n");
        let mesh = obj(&text, dir.path()).unwrap();
        assert_eq!(
            (mesh.faces.len(), mesh.materials[0].color, mesh.paint[0]),
            (12, [1.0, 0.0, 0.0], Some(0))
        );
        // A group that comes back is the same one.
        let parts: Vec<_> = mesh
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.parent))
            .collect();
        assert_eq!(
            parts,
            [("Box", None), ("Ends", Some(0)), ("Sides", Some(0))]
        );
        assert_eq!(mesh.part_of, [1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 1, 1]);
        is_the_box(mesh);
        assert!(
            beside(Path::new("/a"), "../b").is_none() && beside(Path::new("/a"), "/b").is_none()
        );
    }

    #[test]
    fn ply_text_and_binary() {
        let head = |format: &str| {
            format!(
                "ply\nformat {format} 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n"
            )
        };
        let text = format!(
            "{}0 0 0 255 0 0\n1 0 0 0 255 0\n0 1 0 0 0 255\n3 0 1 2\n",
            head("ascii")
        );
        let a = ply(text.as_bytes()).unwrap();
        assert_eq!((a.faces[0], a.colors[1]), ([0, 1, 2], [0.0, 1.0, 0.0]));
        for (format, big) in [("binary_little_endian", false), ("binary_big_endian", true)] {
            let mut bytes = head(format).into_bytes();
            for (p, c) in a.points.iter().zip(&a.colors) {
                bytes.extend(p.iter().flat_map(|n| {
                    if big {
                        n.to_be_bytes()
                    } else {
                        n.to_le_bytes()
                    }
                }));
                bytes.extend(c.map(|c| (c * 255.0) as u8));
            }
            bytes.push(3);
            bytes.extend([0i32, 1, 2].iter().flat_map(|n| {
                if big {
                    n.to_be_bytes()
                } else {
                    n.to_le_bytes()
                }
            }));
            let b = ply(&bytes).unwrap();
            assert_eq!(
                (&b.points, &b.faces, &b.colors),
                (&a.points, &a.faces, &a.colors)
            );
            assert!(ply(&bytes[..bytes.len() - 2]).is_err());
        }
    }

    #[test]
    fn gltf_moved_by_its_node() {
        let mesh = cube();
        let mut data: Vec<u8> = mesh
            .points
            .iter()
            .flatten()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        data.extend(
            mesh.faces
                .iter()
                .flatten()
                .flat_map(|i| (*i as u16).to_le_bytes()),
        );
        let uri = base64::engine::general_purpose::STANDARD.encode(&data);
        let json = |extra: &str| {
            format!(
                r#"{{"asset":{{"version":"2.0"}},{extra}"scenes":[{{"nodes":[0]}}],"nodes":[{{"name":"Arm","mesh":0,"translation":[5,0,0]}}],
                "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0,0,1]}}}}],
                "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
                "accessors":[{{"bufferView":0,"componentType":5126,"count":8,"type":"VEC3","min":[0,0,0],"max":[10,20,30]}},{{"bufferView":1,"componentType":5123,"count":36,"type":"SCALAR"}}],
                "bufferViews":[{{"buffer":0,"byteLength":96}},{{"buffer":0,"byteOffset":96,"byteLength":72}}],
                "buffers":[{{"byteLength":168,"uri":"data:application/octet-stream;base64,{uri}"}}]}}"#
            )
        };
        let read = scene(json("").as_bytes(), Path::new(".")).unwrap();
        assert_eq!(
            (read.points[0], read.materials[0].color),
            ([5.0, 0.0, 0.0], [1.0, 0.0, 0.0])
        );
        assert_eq!(
            (read.parts[0].name.as_str(), &read.part_of),
            ("Arm", &vec![0; 12])
        );
        is_the_box(read);
        let packed = json(
            r#""extensionsRequired":["KHR_draco_mesh_compression"],"extensionsUsed":["KHR_draco_mesh_compression"],"#,
        );
        let e = scene(packed.as_bytes(), Path::new(".")).err().unwrap();
        assert!(e.contains("KHR_draco"), "{e}");
        assert!(scene(b"glTF", Path::new(".")).is_err());
    }
}
