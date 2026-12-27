//! The model as triangles for a Ferret that draws it itself, to be turned by hand. The format
//! is described in `scene.rs` of `ferret-core`.
use std::io::{self, Write};

use crate::draw::PLAIN;
use crate::mesh::{Mesh, V3};

const MAX_TEXTURES: usize = 64;
/// Larger ones are made smaller: they are seen in a window.
const TEXTURE_SIDE: u32 = 1024;

/// `normals` are those of the corners of each face. With `parts`, for a Ferret that knows
/// `scene-v2`, it says what a unit is and the pieces it has.
pub fn write(
    mesh: &Mesh,
    normals: &[[V3; 3]],
    parts: bool,
    out: &mut impl Write,
) -> io::Result<()> {
    let tree = if parts { tree(mesh) } else { Vec::new() };
    // One piece after another.
    let mut order: Vec<usize> = (0..mesh.faces.len()).collect();
    if tree.len() > 1 {
        order.sort_by_key(|i| mesh.part_of[*i]);
    }
    // Its number among those written, for each material with a texture.
    let mut number = vec![u32::MAX; mesh.materials.len()];
    let mut textures = Vec::new();
    if !mesh.uvs.is_empty() {
        for (n, m) in number.iter_mut().zip(&mesh.materials) {
            if let Some(t) = m
                .texture
                .as_ref()
                .filter(|t| t.width() > 0 && t.height() > 0)
                && textures.len() < MAX_TEXTURES
            {
                *n = textures.len() as u32;
                textures.push(t);
            }
        }
    }
    out.write_all(b"FERRET3D")?;
    out.write_all(&(mesh.faces.len() as u32).to_le_bytes())?;
    out.write_all(&(textures.len() as u32).to_le_bytes())?;
    for t in textures {
        let small = (t.width().max(t.height()) > TEXTURE_SIDE).then(|| {
            image::DynamicImage::ImageRgba8(t.clone())
                .thumbnail(TEXTURE_SIDE, TEXTURE_SIDE)
                .into_rgba8()
        });
        let t = small.as_ref().unwrap_or(t);
        out.write_all(&t.width().to_le_bytes())?;
        out.write_all(&t.height().to_le_bytes())?;
        out.write_all(t.as_raw())?;
    }
    for i in order {
        let (Some(face), Some(normals)) = (mesh.faces.get(i), normals.get(i)) else {
            continue;
        };
        let points = face.map(|k| mesh.points[k as usize]);
        floats(out, points.as_flattened())?;
        out.write_all(
            normals
                .map(|n| n.map(|c| (c * 127.0) as i8 as u8))
                .as_flattened(),
        )?;
        let paint = mesh.paint.get(i).copied().flatten().map(usize::from);
        let material = paint.and_then(|p| mesh.materials.get(p));
        let color = |k: u32| -> V3 {
            let own = mesh.colors.get(k as usize).copied();
            match material {
                Some(m) => std::array::from_fn(|c| m.color[c] * own.map_or(1.0, |o| o[c])),
                None => own.unwrap_or(PLAIN),
            }
        };
        let colors = face.map(|k| color(k).map(|c| (c * 255.0 + 0.5) as u8));
        out.write_all(colors.as_flattened())?;
        let uvs = mesh.uvs.get(i).copied().unwrap_or_default();
        // One that is not a number would be nowhere.
        floats(
            out,
            &uvs.as_flattened()
                .iter()
                .map(|c| if c.is_finite() { *c } else { 0.0 })
                .collect::<Vec<_>>(),
        )?;
        let texture = paint
            .and_then(|p| number.get(p))
            .copied()
            .unwrap_or(u32::MAX);
        out.write_all(&texture.to_le_bytes())?;
    }
    if parts {
        let unit = unit(mesh.unit_mm);
        out.write_all(b"PARTS-V2")?;
        out.write_all(&[unit.len() as u8])?;
        out.write_all(unit.as_bytes())?;
        out.write_all(&(tree.len() as u32).to_le_bytes())?;
        for part in tree {
            out.write_all(&part.parent.unwrap_or(u32::MAX).to_le_bytes())?;
            out.write_all(&part.faces.to_le_bytes())?;
            out.write_all(&(part.name.len() as u16).to_le_bytes())?;
            out.write_all(part.name.as_bytes())?;
        }
    }
    Ok(())
}

/// What Ferret reads, and no more.
const MAX_PARTS: usize = 20_000;
const MAX_DEPTH: usize = 64;

#[derive(Debug, PartialEq)]
struct Piece<'a> {
    name: &'a str,
    parent: Option<u32>,
    faces: u32,
}

/// The pieces that have something, or whose pieces do. One without a name when it is all the
/// same, or when there are too many to choose from.
fn tree(mesh: &Mesh) -> Vec<Piece<'_>> {
    let whole = || {
        vec![Piece {
            name: "",
            parent: None,
            faces: mesh.faces.len() as u32,
        }]
    };
    let count = mesh.parts.len();
    if mesh.part_of.len() != mesh.faces.len() || count < 2 {
        return whole();
    }
    let mut faces = vec![0u32; count];
    for p in &mesh.part_of {
        match faces.get_mut(*p as usize) {
            Some(n) => *n += 1,
            None => return whole(),
        }
    }
    let mut kept: Vec<bool> = faces.iter().map(|n| *n > 0).collect();
    let mut depth = vec![0usize; count];
    for (i, part) in mesh.parts.iter().enumerate() {
        if let Some(p) = part.parent.map(|p| p as usize) {
            // Each one goes after the one it is in.
            if p >= i {
                return whole();
            }
            depth[i] = depth[p] + 1;
        }
    }
    for i in (0..count).rev() {
        if let (true, Some(p)) = (kept[i], mesh.parts[i].parent) {
            kept[p as usize] = true;
        }
    }
    let mut number = vec![0u32; count];
    let mut out = Vec::new();
    for (i, part) in mesh.parts.iter().enumerate().filter(|(i, _)| kept[*i]) {
        number[i] = out.len() as u32;
        out.push(Piece {
            name: &part.name,
            parent: part.parent.map(|p| number[p as usize]),
            faces: faces[i],
        });
    }
    let named = faces.iter().filter(|n| **n > 0).count();
    if named < 2 || out.len() > MAX_PARTS || depth.iter().any(|d| *d > MAX_DEPTH) {
        return whole();
    }
    out
}

fn unit(mm: Option<f64>) -> &'static str {
    const UNITS: [(f64, &str); 6] = [
        (0.001, "µm"),
        (1.0, "mm"),
        (10.0, "cm"),
        (25.4, "in"),
        (304.8, "ft"),
        (1000.0, "m"),
    ];
    let found = UNITS.iter().find(|(size, _)| Some(*size) == mm);
    found.map_or("", |(_, name)| name)
}

fn floats(out: &mut impl Write, list: &[f32]) -> io::Result<()> {
    list.iter()
        .try_for_each(|f| out.write_all(&f.to_le_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{Material, tests::cube};
    use image::{Rgba, RgbaImage};

    #[test]
    fn as_ferret_reads_it() {
        let mut mesh = cube();
        let mut out = Vec::new();
        write(&mesh, &mesh.normals(), false, &mut out).unwrap();
        assert_eq!(out.len(), 16 + 12 * 82);
        assert_eq!(&out[..16], b"FERRET3D\x0c\0\0\0\0\0\0\0");
        // The usual color, and no texture.
        assert_eq!(out[16 + 45..16 + 48], [133, 163, 204]);
        assert_eq!(out[16 + 78..16 + 82], [255; 4]);
        mesh.materials = vec![Material {
            color: [1.0, 0.0, 0.0],
            texture: Some(RgbaImage::from_pixel(2, 3, Rgba([9; 4]))),
        }];
        mesh.paint = vec![Some(0); 12];
        mesh.uvs = vec![[[0.5, f32::NAN]; 3]; 12];
        out.clear();
        write(&mesh, &mesh.normals(), false, &mut out).unwrap();
        let start = 16 + 8 + 24;
        assert_eq!(out.len(), start + 12 * 82);
        assert_eq!(out[start + 45..start + 48], [255, 0, 0]);
        assert_eq!(out[start + 58..start + 62], [0; 4]);
        assert_eq!(out[start + 78..start + 82], [0; 4]);
    }
    #[test]
    fn its_pieces_go_at_the_end() {
        let mut mesh = cube();
        // Alone, it only says what a unit is.
        mesh.unit_mm = Some(1.0);
        let mut out = Vec::new();
        write(&mesh, &mesh.normals(), true, &mut out).unwrap();
        let alone = out.split_off(16 + 12 * 82);
        assert_eq!(alone[..11], *b"PARTS-V2\x02mm");
        assert_eq!(alone.len(), 8 + 3 + 4 + 10);
        // The faces of each piece go together, and a group with nothing is left out.
        let all = mesh.begin("All", None);
        mesh.begin("Empty", Some(all));
        let (a, b) = (mesh.begin("Odd", Some(all)), mesh.begin("Even", Some(all)));
        mesh.part_of = (0..12).map(|i| if i % 2 == 0 { b } else { a }).collect();
        let pieces: Vec<_> = tree(&mesh)
            .iter()
            .map(|p| (p.name, p.parent, p.faces))
            .collect();
        assert_eq!(
            pieces,
            [("All", None, 0), ("Odd", Some(0), 6), ("Even", Some(0), 6)]
        );
        out.clear();
        write(&mesh, &mesh.normals(), true, &mut out).unwrap();
        let first = f32::from_le_bytes(out[16..20].try_into().unwrap());
        assert_eq!(first, mesh.points[mesh.faces[1][0] as usize][0]);
        // One that says it is inside itself.
        mesh.parts[0].parent = Some(0);
        assert_eq!(tree(&mesh).len(), 1);
    }
}
