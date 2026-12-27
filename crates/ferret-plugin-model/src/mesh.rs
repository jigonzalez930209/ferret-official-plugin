//! A solid as triangles, and what can be measured in it.
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use image::RgbaImage;

pub type V3 = [f32; 3];

/// More than this takes too long to show.
pub const MAX_FACES: usize = 8_000_000;

/// Much faster than the usual one with the millions of small keys of a large model.
#[derive(Default)]
pub struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        let mixed = u128::from(self.0 ^ n ^ 0x9e37_79b9_7f4a_7c15) * 0xd6e8_feb8_6659_fd93;
        self.0 = mixed as u64 ^ (mixed >> 64) as u64;
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

pub type Hashed = BuildHasherDefault<Quick>;

#[derive(Clone, Debug)]
pub struct Material {
    pub color: V3,
    pub texture: Option<RgbaImage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub parent: Option<u32>,
}

#[derive(Default)]
pub struct Mesh {
    pub points: Vec<V3>,
    pub faces: Vec<[u32; 3]>,
    /// The color of each point, when they have one.
    pub colors: Vec<V3>,
    /// The place of each corner in the texture, when they have one.
    pub uvs: Vec<[[f32; 2]; 3]>,
    pub materials: Vec<Material>,
    /// The material of each face; none is the usual one.
    pub paint: Vec<Option<u16>>,
    /// The pieces with a name, each one after the one it is in.
    pub parts: Vec<Part>,
    /// The piece of each face, when there are.
    pub part_of: Vec<u32>,
    /// Millimetres in a unit, when it is known.
    pub unit_mm: Option<f64>,
    /// The Y axis goes up, not the Z.
    pub y_up: bool,
    /// What the file says besides its shape.
    pub notes: Vec<(&'static str, &'static str, String)>,
}

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 { a.map(|c| c / l) } else { a }
}

pub struct Measures {
    pub size: [f64; 3],
    /// In cubic units; only of a closed surface.
    pub volume: Option<f64>,
    pub open_edges: usize,
}

impl Mesh {
    /// Begins a piece: the faces added from now on are of it.
    pub fn begin(&mut self, name: &str, parent: Option<u32>) -> u32 {
        let name = name.trim().chars().take(120).collect();
        self.parts.push(Part { name, parent });
        self.parts.len() as u32 - 1
    }

    /// The faces without a piece yet are of this one.
    pub fn give(&mut self, part: u32) {
        self.part_of.resize(self.faces.len(), part);
    }

    /// Takes away what cannot be drawn, and says so when nothing is left.
    pub fn check(mut self) -> Result<Self, String> {
        let n = self.points.len() as u32;
        let good = |f: &[u32; 3]| {
            f.iter().all(|i| *i < n)
                && f.iter()
                    .all(|i| self.points[*i as usize].iter().all(|c| c.is_finite()))
        };
        let keep: Vec<bool> = self.faces.iter().map(good).collect();
        fn only<T>(list: &mut Vec<T>, keep: &[bool]) {
            if list.len() == keep.len() {
                let mut k = keep.iter();
                list.retain(|_| k.next().copied().unwrap_or(false));
            } else {
                list.clear();
            }
        }
        only(&mut self.uvs, &keep);
        only(&mut self.paint, &keep);
        only(&mut self.part_of, &keep);
        only(&mut self.faces, &keep);
        if self.colors.len() != self.points.len() {
            self.colors.clear();
        }
        if self.faces.is_empty() {
            return Err("There is no surface in this file".into());
        }
        if self.y_up {
            for p in &mut self.points {
                *p = [p[0], -p[2], p[1]];
            }
        }
        Ok(self)
    }

    /// Points in the same place are the same one: many formats repeat them in each face.
    fn welded(&self) -> Vec<u32> {
        let mut places: HashMap<(u32, u32, u32), u32, Hashed> =
            HashMap::with_capacity_and_hasher(self.points.len() / 2, Hashed::default());
        self.points
            .iter()
            .map(|p| {
                let next = places.len() as u32;
                // `0.0` and `-0.0` are the same place.
                let [x, y, z] = p.map(|c| (c + 0.0).to_bits());
                *places.entry((x, y, z)).or_insert(next)
            })
            .collect()
    }

    /// The direction of the surface at each corner: smooth over a curve, sharp at an edge.
    pub fn normals(&self) -> Vec<[V3; 3]> {
        /// The cosine of the turn from which there is an edge.
        const EDGE: f32 = 0.78;
        /// The tip of a cone can have thousands of faces: these are enough.
        const MOST: usize = 48;
        let weld = self.welded();
        let faces: Vec<(V3, V3)> = self
            .faces
            .iter()
            .map(|f| {
                let [a, b, c] = f.map(|i| self.points[i as usize]);
                let n = cross(sub(b, a), sub(c, a));
                (n, unit(n))
            })
            .collect();
        // The faces around each point, one point after another.
        let mut ends = vec![0u32; self.points.len() + 1];
        for i in self.faces.iter().flatten() {
            ends[weld[*i as usize] as usize + 1] += 1;
        }
        for i in 1..ends.len() {
            ends[i] += ends[i - 1];
        }
        let mut next = ends.clone();
        let mut around = vec![0u32; self.faces.len() * 3];
        for (f, corners) in self.faces.iter().enumerate() {
            for i in corners {
                let at = &mut next[weld[*i as usize] as usize];
                around[*at as usize] = f as u32;
                *at += 1;
            }
        }
        let corner = |(f, (_, n)): (&[u32; 3], &(V3, V3))| {
            f.map(|i| {
                let point = weld[i as usize] as usize;
                let near = &around[ends[point] as usize..ends[point + 1] as usize];
                let mut sum = [0.0; 3];
                for g in near.iter().take(MOST) {
                    let (large, other) = faces[*g as usize];
                    if dot(other, *n) > EDGE {
                        sum = std::array::from_fn(|c| sum[c] + large[c]);
                    }
                }
                let smooth = unit(sum);
                if dot(smooth, *n) > 0.5 { smooth } else { *n }
            })
        };
        self.faces.iter().zip(&faces).map(corner).collect()
    }

    /// The lowest and the highest of each side.
    pub fn bounds(&self) -> (V3, V3) {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for i in self.faces.iter().flatten() {
            let p = self.points[*i as usize];
            for c in 0..3 {
                low[c] = low[c].min(p[c]);
                high[c] = high[c].max(p[c]);
            }
        }
        (low, high)
    }

    pub fn measures(&self) -> Measures {
        let (low, high) = self.bounds();
        let weld = self.welded();
        // In a closed surface, each edge is walked as many times each way.
        let mut edges: HashMap<(u32, u32), i32, Hashed> =
            HashMap::with_capacity_and_hasher(self.faces.len() * 3 / 2, Hashed::default());
        let mut volume = 0.0;
        for f in &self.faces {
            let w = f.map(|i| weld[i as usize]);
            // One without area joins nothing.
            if w[0] == w[1] || w[1] == w[2] || w[2] == w[0] {
                continue;
            }
            for (a, b) in [(w[0], w[1]), (w[1], w[2]), (w[2], w[0])] {
                let (key, way) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                *edges.entry(key).or_insert(0) += way;
            }
            let [a, b, c] = f.map(|i| sub(self.points[i as usize], low).map(f64::from));
            volume += a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]);
        }
        let open_edges = edges.values().filter(|n| **n != 0).count();
        Measures {
            size: std::array::from_fn(|c| f64::from(high[c]) - f64::from(low[c])),
            volume: (open_edges == 0 && volume != 0.0).then_some(volume.abs() / 6.0),
            open_edges,
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A box of 10 × 20 × 30.
    pub fn cube() -> Mesh {
        let points = (0..8)
            .map(|i| {
                [
                    (i & 1) as f32 * 10.0,
                    (i >> 1 & 1) as f32 * 20.0,
                    (i >> 2) as f32 * 30.0,
                ]
            })
            .collect();
        let sides = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let faces = sides
            .iter()
            .flat_map(|s| [[s[0], s[1], s[2]], [s[0], s[2], s[3]]]);
        Mesh {
            points,
            faces: faces.collect(),
            ..Default::default()
        }
    }

    #[test]
    fn measures_of_a_box() {
        let m = cube().measures();
        assert_eq!((m.size, m.open_edges), ([10.0, 20.0, 30.0], 0));
        assert!((m.volume.unwrap() - 6000.0).abs() < 0.01);
        let mut open = cube();
        open.faces.pop();
        let m = open.measures();
        assert_eq!((m.volume, m.open_edges), (None, 3));
    }

    #[test]
    fn edges_are_sharp_and_damage_is_left_out() {
        for (f, n) in cube().faces.iter().zip(cube().normals()) {
            assert!(
                n.iter()
                    .flatten()
                    .all(|c| c.abs() < 1e-6 || (c.abs() - 1.0).abs() < 1e-6),
                "{f:?} {n:?}"
            );
        }
        let mut bad = cube();
        bad.faces.push([0, 1, 99]);
        bad.points[7][0] = f32::NAN;
        let good = bad.check().unwrap();
        assert!(good.faces.len() < 12 && good.faces.iter().flatten().all(|i| *i < 7));
        assert!(Mesh::default().check().is_err());
    }
}
