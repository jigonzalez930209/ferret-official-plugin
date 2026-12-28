//! STEP, the format in which CAD programs give their solids: its curved surfaces are turned
//! into triangles, and its pieces keep their names and colors.
use std::collections::HashMap;

use oxideav_step::{Occurrence, StepModel, read_step};

use crate::files::too_many;
use crate::mesh::{MAX_FACES, Material, Mesh, V3};

/// A piece inside a piece inside a piece…
const DEEP: usize = 40;

struct Place {
    turn: [[f64; 3]; 3],
    at: [f64; 3],
}

impl Place {
    fn go(&self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| self.at[k] + (0..3).map(|c| self.turn[c][k] * p[c]).sum::<f64>())
    }

    /// What is placed by `inner`, itself placed by this one.
    fn then(&self, inner: &Place) -> Place {
        Place {
            turn: inner.turn.map(|side| {
                std::array::from_fn(|k| (0..3).map(|c| self.turn[c][k] * side[c]).sum())
            }),
            at: self.go(inner.at),
        }
    }
}

struct Build<'a> {
    model: &'a StepModel,
    mesh: Mesh,
    /// The material of each color.
    colors: HashMap<[u8; 3], u16>,
}

impl Build<'_> {
    fn material(&mut self, color: [f32; 3]) -> Option<u16> {
        let key = color.map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8);
        if let Some(n) = self.colors.get(&key) {
            return Some(*n);
        }
        let n = u16::try_from(self.mesh.materials.len()).ok()?;
        self.mesh.materials.push(Material {
            color,
            texture: None,
        });
        self.colors.insert(key, n);
        Some(n)
    }

    fn add(
        &mut self,
        what: &Occurrence,
        outer: &Place,
        parent: Option<u32>,
        deep: usize,
    ) -> Result<(), String> {
        let model = self.model;
        let Some(part) = model.parts.get(what.part).filter(|_| deep < DEEP) else {
            return Ok(());
        };
        let place = outer.then(&Place {
            turn: what.transform.cols,
            at: what.transform.translation,
        });
        let name = [&part.name, &what.name, &part.product_id];
        let name = name.into_iter().flatten().find(|n| !n.trim().is_empty());
        let own = self.mesh.begin(name.map_or("", String::as_str), parent);
        for shape in &part.shapes {
            if self.mesh.faces.len() + shape.mesh.triangles.len() > MAX_FACES {
                return Err(too_many());
            }
            let first = self.mesh.points.len() as u32;
            let points = shape.mesh.positions.iter();
            self.mesh
                .points
                .extend(points.map(|p| -> V3 { place.go(*p).map(|c| c as f32) }));
            for (i, face) in shape.mesh.triangles.iter().enumerate() {
                self.mesh.faces.push(face.map(|k| first + k));
                let color = shape.triangle_colours.get(i).copied().flatten();
                let color = color.or(shape.colour).map(|[r, g, b, _]| [r, g, b]);
                let paint = color.and_then(|c| self.material(c));
                self.mesh.paint.push(paint);
            }
        }
        self.mesh.give(own);
        for child in &part.children {
            self.add(child, &place, Some(own), deep + 1)?;
        }
        Ok(())
    }
}

pub fn load(bytes: &[u8]) -> Result<Mesh, String> {
    let model = read_step(bytes).map_err(|e| format!("The file cannot be read: {e}"))?;
    let mut build = Build {
        model: &model,
        mesh: Mesh {
            unit_mm: Some(model.length_unit_metres * 1000.0),
            ..Default::default()
        },
        colors: HashMap::new(),
    };
    let here = Place {
        turn: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        at: [0.0; 3],
    };
    for root in &model.roots {
        build.add(root, &here, None, 0)?;
    }
    let mut mesh = build.mesh;
    let lost = model.warnings.iter().filter(|w| w.starts_with("face"));
    let lost = lost.count();
    if lost > 0 {
        mesh.notes.push((
            "Faces that could not be read",
            "Caras que no se pudieron leer",
            lost.to_string(),
        ));
    }
    Ok(mesh)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &[u8] = include_bytes!("../../../e2e/fixtures/sample.step");

    #[test]
    fn pieces_in_their_place_with_their_color() {
        let mesh = load(TWO).unwrap().check().unwrap();
        let m = mesh.measures();
        assert_eq!((m.size, m.open_edges), ([50.0, 20.0, 30.0], 0));
        assert!((m.volume.unwrap() - 12_000.0).abs() < 0.1);
        assert_eq!(mesh.unit_mm, Some(1.0));
        let names: Vec<_> = mesh.parts.iter().map(|p| (&*p.name, p.parent)).collect();
        let (all, one) = ("kiwi boxes", "kiwi box");
        assert_eq!(names, [(all, None), (one, Some(0)), (one, Some(0))]);
        assert!(mesh.paint.iter().all(|p| *p == Some(0)));
        assert!((mesh.materials[0].color[0] - 0.8).abs() < 0.01);
    }

    #[test]
    fn a_damaged_one_does_not_break_it() {
        for n in (0..TWO.len()).step_by(97) {
            let _ = load(&TWO[..n]).and_then(Mesh::check);
        }
        assert!(load(b"hello").is_err());
    }
}
