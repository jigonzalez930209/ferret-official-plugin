//! Half of a model, to see how it is inside.
use crate::mesh::Mesh;

/// Leaves what is under the middle of an axis. The cut is left open, so that the inside of a
/// hollow piece is seen.
pub fn half(mesh: &Mesh, axis: usize) -> Mesh {
    let (low, high) = mesh.bounds();
    let middle = (low[axis] + high[axis]) / 2.0;
    let mut out = Mesh {
        points: mesh.points.clone(),
        colors: mesh.colors.clone(),
        materials: mesh.materials.clone(),
        parts: mesh.parts.clone(),
        unit_mm: mesh.unit_mm,
        ..Default::default()
    };
    for (i, face) in mesh.faces.iter().enumerate() {
        let uvs = mesh.uvs.get(i).copied().unwrap_or_default();
        let corners = [0, 1, 2].map(|k| (face[k], uvs[k]));
        let under = corners.map(|(p, _)| mesh.points[p as usize][axis] <= middle);
        let mut kept: Vec<(u32, [f32; 2])> = Vec::with_capacity(4);
        for k in 0..3 {
            let (here, next) = (corners[k], corners[(k + 1) % 3]);
            if under[k] {
                kept.push(here);
            }
            if under[k] == under[(k + 1) % 3] {
                continue;
            }
            // Where the side goes through the cut.
            let (a, b) = (here.0 as usize, next.0 as usize);
            let (from, to) = (mesh.points[a][axis], mesh.points[b][axis]);
            let part = (middle - from) / (to - from);
            let mut point = [0, 1, 2]
                .map(|c| mesh.points[a][c] + (mesh.points[b][c] - mesh.points[a][c]) * part);
            point[axis] = middle;
            out.points.push(point);
            if let (Some(x), Some(y)) = (mesh.colors.get(a), mesh.colors.get(b)) {
                out.colors
                    .push([0, 1, 2].map(|c| x[c] + (y[c] - x[c]) * part));
            }
            let uv = [0, 1].map(|c| here.1[c] + (next.1[c] - here.1[c]) * part);
            kept.push((out.points.len() as u32 - 1, uv));
        }
        for k in 2..kept.len() {
            let three = [kept[0], kept[k - 1], kept[k]];
            out.faces.push(three.map(|c| c.0));
            if !mesh.uvs.is_empty() {
                out.uvs.push(three.map(|c| c.1));
            }
            out.paint.extend(mesh.paint.get(i));
            out.part_of.extend(mesh.part_of.get(i));
        }
    }
    out
}
