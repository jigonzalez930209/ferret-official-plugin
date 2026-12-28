//! The model as another kind of file.
use std::io::Cursor;

use image::ImageFormat;
use serde_json::{Value, json};

use crate::mesh::{Mesh, cross, sub, unit};

/// In millimetres, as printers want it.
pub fn stl(mesh: &Mesh) -> Vec<u8> {
    let scale = mesh.unit_mm.unwrap_or(1.0) as f32;
    let mut out = Vec::with_capacity(84 + mesh.faces.len() * 50);
    out.extend([0; 80]);
    out.extend((mesh.faces.len() as u32).to_le_bytes());
    for face in &mesh.faces {
        let [a, b, c] = face.map(|i| mesh.points[i as usize].map(|v| v * scale));
        let normal = unit(cross(sub(b, a), sub(c, a)));
        for v in [normal, a, b, c].as_flattened() {
            out.extend(v.to_le_bytes());
        }
        out.extend([0, 0]);
    }
    out
}

/// The light of a color of the screen, as GLB says them.
fn light(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// In metres and with the Y axis up, as the format says, with colors and textures.
pub fn glb(mesh: &Mesh) -> Result<Vec<u8>, String> {
    let scale = (mesh.unit_mm.unwrap_or(1.0) / 1000.0) as f32;
    let mut data: Vec<u8> = Vec::new();
    let (mut views, mut accessors) = (Vec::new(), Vec::new());
    let mut list = |data: &mut Vec<u8>, values: &[f32], wide: usize| -> usize {
        let start = data.len();
        for v in values {
            data.extend(v.to_le_bytes());
        }
        views.push(json!({"buffer": 0, "byteOffset": start, "byteLength": data.len() - start}));
        let mut about = json!({"bufferView": views.len() - 1, "componentType": 5126,
            "count": values.len() / wide, "type": format!("VEC{wide}")});
        if wide == 3 {
            let end = |f: fn(f32, f32) -> f32, from: f32| -> Vec<f32> {
                let side = |k: usize| values.iter().skip(k).step_by(3).copied().fold(from, f);
                (0..3).map(side).collect()
            };
            about["min"] = json!(end(f32::min, f32::INFINITY));
            about["max"] = json!(end(f32::max, f32::NEG_INFINITY));
        }
        accessors.push(about);
        accessors.len() - 1
    };
    let mut kinds: Vec<Option<u16>> = mesh.paint.clone();
    kinds.resize(mesh.faces.len(), None);
    let mut order = kinds.clone();
    order.sort_unstable();
    order.dedup();
    let (mut parts, mut materials) = (Vec::<Value>::new(), Vec::<Value>::new());
    let mut pictures: Vec<Vec<u8>> = Vec::new();
    for kind in order {
        let faces = || (0..mesh.faces.len()).filter(|i| kinds[*i] == kind);
        let corners = || faces().flat_map(|i| mesh.faces[i]);
        let points: Vec<f32> = corners()
            .flat_map(|p| {
                let [x, y, z] = mesh.points[p as usize].map(|v| v * scale);
                [x, z, -y]
            })
            .collect();
        let mut has = json!({"POSITION": list(&mut data, &points, 3)});
        if !mesh.colors.is_empty() {
            let colors: Vec<f32> = corners()
                .flat_map(|p| mesh.colors[p as usize].map(light))
                .collect();
            has["COLOR_0"] = json!(list(&mut data, &colors, 3));
        }
        let mut one = json!({"attributes": has});
        if let Some(material) = kind.and_then(|k| mesh.materials.get(usize::from(k))) {
            let [r, g, b] = material.color.map(light);
            let mut look = json!({"baseColorFactor": [r, g, b, 1.0], "metallicFactor": 0.0});
            if let Some(texture) = material.texture.as_ref().filter(|_| !mesh.uvs.is_empty()) {
                let uvs: Vec<f32> = faces().flat_map(|i| mesh.uvs[i]).flatten().collect();
                one["attributes"]["TEXCOORD_0"] = json!(list(&mut data, &uvs, 2));
                let mut png = Cursor::new(Vec::new());
                texture
                    .write_to(&mut png, ImageFormat::Png)
                    .map_err(|e| e.to_string())?;
                look["baseColorTexture"] = json!({"index": pictures.len()});
                pictures.push(png.into_inner());
            }
            one["material"] = json!(materials.len());
            materials.push(json!({"pbrMetallicRoughness": look, "doubleSided": true}));
        }
        parts.push(one);
    }
    let mut doc = json!({
        "asset": {"version": "2.0", "generator": "Ferret"},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": parts}],
    });
    let mut images = Vec::new();
    for png in pictures {
        images.push(json!({"bufferView": views.len(), "mimeType": "image/png"}));
        views.push(json!({"buffer": 0, "byteOffset": data.len(), "byteLength": png.len()}));
        data.extend(png);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    // An empty list is not allowed.
    if !materials.is_empty() {
        doc["materials"] = json!(materials);
    }
    if !images.is_empty() {
        let each = (0..images.len()).map(|i| json!({"source": i}));
        doc["textures"] = json!(each.collect::<Vec<_>>());
        doc["images"] = json!(images);
    }
    doc["bufferViews"] = json!(views);
    doc["accessors"] = json!(accessors);
    doc["buffers"] = json!([{"byteLength": data.len()}]);
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let whole = 12 + 8 + text.len() + 8 + data.len();
    let whole = u32::try_from(whole).map_err(|_| "The model is too large for a GLB")?;
    let mut out = Vec::with_capacity(whole as usize);
    out.extend(b"glTF\x02\0\0\0");
    out.extend(whole.to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(text);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(data);
    Ok(out)
}
