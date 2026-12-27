//! Fewer triangles for a model with too many to be turned by hand. The points that share a
//! small box become one; the light still falls as on the original.
use std::collections::{HashMap, HashSet};

use crate::mesh::{Hashed, Mesh, V3};

/// Boxes in the longest side: with the most, two points are hardly ever in the same one.
const FINEST: f32 = 8192.0;
const COARSEST: f32 = 16.0;

struct Boxes {
    low: V3,
    side: f32,
}

impl Boxes {
    fn of(&self, p: V3) -> u64 {
        let [x, y, z] = std::array::from_fn(|c| ((p[c] - self.low[c]) / self.side) as u64);
        x << 42 | y << 21 | z
    }
}

/// Leaves `most` triangles or fewer, and gives the direction of the surface at the corners of
/// each one. None, and nothing changed, when it cannot be done without spoiling it.
pub fn simplify(mesh: &mut Mesh, most: usize) -> Option<Vec<[V3; 3]>> {
    let (low, high) = mesh.bounds();
    let longest = (0..3).map(|c| high[c] - low[c]).fold(0f32, f32::max);
    if !longest.is_finite() || longest <= 0.0 {
        return None;
    }
    let boxes = |count: f32| Boxes {
        low,
        side: longest / count,
    };
    let left = |count: f32| {
        let boxes = boxes(count);
        let of: Vec<u64> = mesh.points.iter().map(|p| boxes.of(*p)).collect();
        let whole = |f: &&[u32; 3]| {
            let [a, b, c] = f.map(|i| of[i as usize]);
            a != b && b != c && c != a
        };
        mesh.faces.iter().filter(whole).count()
    };
    // As many boxes as possible.
    let (mut good, mut bad) = (COARSEST, FINEST);
    let fits = |n: usize| n > 0 && n <= most;
    if !fits(left(good)) {
        return None;
    }
    while bad / good > 1.03 {
        let middle = (good * bad).sqrt();
        if fits(left(middle)) {
            good = middle;
        } else {
            bad = middle;
        }
    }

    let boxes = boxes(good);
    let mut number: HashMap<u64, u32, Hashed> = HashMap::default();
    // The sum of the points of each box, of their colors, and how many they are.
    let mut sums: Vec<([f64; 3], V3, f64)> = Vec::new();
    let mut place = vec![u32::MAX; mesh.points.len()];
    for i in mesh.faces.iter().flatten().map(|i| *i as usize) {
        if place[i] != u32::MAX {
            continue;
        }
        let p = mesh.points[i];
        let at = *number.entry(boxes.of(p)).or_insert_with(|| {
            sums.push(Default::default());
            sums.len() as u32 - 1
        });
        place[i] = at;
        let (sum, color, count) = &mut sums[at as usize];
        *sum = std::array::from_fn(|c| sum[c] + f64::from(p[c]));
        if let Some(own) = mesh.colors.get(i) {
            *color = std::array::from_fn(|c| color[c] + own[c]);
        }
        *count += 1.0;
    }
    let normals = mesh.normals();
    let mut seen: HashSet<(u32, u32, u32), Hashed> = HashSet::default();
    let mut kept = Vec::new();
    let mut faces = Vec::new();
    for (i, f) in mesh.faces.iter().enumerate() {
        let f = f.map(|k| place[k as usize]);
        if f[0] == f[1] || f[1] == f[2] || f[2] == f[0] {
            continue;
        }
        // The same one, whichever corner it begins at.
        let first = (0..3).min_by_key(|k| f[*k]).unwrap_or(0);
        if seen.insert((f[first], f[(first + 1) % 3], f[(first + 2) % 3])) {
            kept.push(i);
            faces.push(f);
        }
    }
    fn only<T: Copy>(list: &mut Vec<T>, kept: &[usize]) {
        *list = kept.iter().filter_map(|i| list.get(*i).copied()).collect();
    }
    only(&mut mesh.uvs, &kept);
    only(&mut mesh.paint, &kept);
    only(&mut mesh.part_of, &kept);
    if !mesh.colors.is_empty() {
        mesh.colors = sums
            .iter()
            .map(|(_, color, n)| color.map(|c| c / *n as f32))
            .collect();
    }
    mesh.points = sums
        .iter()
        .map(|(sum, _, n)| sum.map(|c| (c / n) as f32))
        .collect();
    mesh.faces = faces;
    Some(kept.iter().map(|i| normals[*i]).collect())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::mesh::Material;

    /// A ball of radius 10, red above and blue below, with `n` × 2`n` × 2 triangles.
    pub fn ball(n: u32) -> Mesh {
        let around = 2 * n;
        let point = |i: u32| {
            let (up, turn) = ((i / around) as f32, (i % around) as f32);
            let (s, c) = (up / n as f32 * std::f32::consts::PI).sin_cos();
            let (y, x) = (turn / n as f32 * std::f32::consts::PI).sin_cos();
            [x * s * 10.0, y * s * 10.0, c * 10.0]
        };
        let mut mesh = Mesh {
            points: (0..(n + 1) * around).map(point).collect(),
            materials: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]
                .map(|color| Material {
                    color,
                    texture: None,
                })
                .into(),
            ..Default::default()
        };
        for row in 0..n {
            for k in 0..around {
                let (a, b) = (row * around + k, row * around + (k + 1) % around);
                mesh.faces.push([a, a + around, b]);
                mesh.faces.push([b, a + around, b + around]);
                mesh.paint.extend([Some(u16::from(row >= n / 2)); 2]);
            }
        }
        mesh
    }

    #[test]
    fn a_ball_is_still_that_ball() {
        let mut mesh = ball(200);
        let normals = simplify(&mut mesh, 20_000).unwrap();
        let count = mesh.faces.len();
        assert!((8_000..=20_000).contains(&count), "{count}");
        assert_eq!((normals.len(), mesh.paint.len()), (count, count));
        for (i, f) in mesh.faces.iter().enumerate() {
            for (p, n) in f.map(|k| mesh.points[k as usize]).iter().zip(normals[i]) {
                let far = p.iter().map(|c| c * c).sum::<f32>().sqrt();
                assert!((far - 10.0).abs() < 0.2, "{p:?}");
                let out: f32 = p.iter().zip(n).map(|(a, b)| a * b / far).sum();
                assert!(out > 0.95, "{p:?} {n:?}");
            }
            let height: f32 = f.iter().map(|k| mesh.points[*k as usize][2]).sum();
            if height.abs() > 2.0 {
                assert_eq!(mesh.paint[i], Some(u16::from(height < 0.0)));
            }
        }
    }

    #[test]
    fn what_cannot_be_simplified_is_left_as_it_was() {
        let mut mesh = crate::mesh::tests::cube();
        assert!(simplify(&mut mesh, 5).is_none());
        assert_eq!((mesh.faces.len(), mesh.points.len()), (12, 8));
        // The colors of the points go with them.
        let mut mesh = ball(100);
        mesh.colors = vec![[0.5, 0.25, 1.0]; mesh.points.len()];
        simplify(&mut mesh, 5_000).unwrap();
        assert_eq!(mesh.colors.len(), mesh.points.len());
        assert!(mesh.colors.iter().all(|c| (c[1] - 0.25).abs() < 1e-3));
    }
}
