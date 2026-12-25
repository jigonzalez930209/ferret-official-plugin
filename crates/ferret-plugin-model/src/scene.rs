//! The model as triangles for a Ferret that draws it itself, to be turned by hand. The format
//! is described in `scene.rs` of `ferret-core`.
use std::io::{self, Write};

use crate::draw::PLAIN;
use crate::mesh::{Mesh, V3};

const MAX_TEXTURES: usize = 64;
/// Larger ones are made smaller: they are seen in a window.
const TEXTURE_SIDE: u32 = 1024;

/// `normals` are those of the corners of each face.
pub fn write(mesh: &Mesh, normals: &[[V3; 3]], out: &mut impl Write) -> io::Result<()> {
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
    for (i, (face, normals)) in mesh.faces.iter().zip(normals).enumerate() {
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
    Ok(())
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
        write(&mesh, &mesh.normals(), &mut out).unwrap();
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
        write(&mesh, &mesh.normals(), &mut out).unwrap();
        let start = 16 + 8 + 24;
        assert_eq!(out.len(), start + 12 * 82);
        assert_eq!(out[start + 45..start + 48], [255, 0, 0]);
        assert_eq!(out[start + 58..start + 62], [0; 4]);
        assert_eq!(out[start + 78..start + 82], [0; 4]);
    }
}
