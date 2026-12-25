//! Draws a mesh without a graphics card: a picture for each step of a turn.
use image::{Rgba, RgbaImage};

use crate::mesh::{Material, Mesh, V3, dot, unit};

/// Each pixel is the mean of these by these.
const SMOOTH: usize = 2;
/// The color of what has none.
pub const PLAIN: V3 = [0.52, 0.64, 0.80];
/// How far from above it is looked at.
const HEIGHT: f32 = 0.42;

pub struct View<'a> {
    mesh: &'a Mesh,
    normals: Vec<[V3; 3]>,
    centre: V3,
    /// Pixels in a unit.
    scale: f32,
    width: usize,
    height: usize,
}

impl<'a> View<'a> {
    pub fn new(mesh: &'a Mesh, width: u32, height: u32) -> Self {
        let (width, height) = (width as usize * SMOOTH, height as usize * SMOOTH);
        let (low, high) = mesh.bounds();
        let centre: V3 = std::array::from_fn(|c| (low[c] + high[c]) / 2.0);
        // It has to fit whichever way it is turned.
        let radius = mesh.faces.iter().flatten().fold(0f32, |r, i| {
            let p = mesh.points[*i as usize];
            r.max((p[0] - centre[0]).hypot(p[1] - centre[1]))
        });
        let tall = (high[2] - low[2]) / 2.0 * HEIGHT.cos() + radius * HEIGHT.sin();
        let fit =
            (width as f32 / 2.0 / radius.max(1e-30)).min(height as f32 / 2.0 / tall.max(1e-30));
        Self {
            normals: mesh.normals(),
            mesh,
            centre,
            scale: fit * 0.94,
            width,
            height,
        }
    }

    /// The solid turned `angle` radians.
    pub fn draw(&self, angle: f32) -> RgbaImage {
        let (sin, cos) = angle.sin_cos();
        let (up, along) = HEIGHT.sin_cos();
        // Right, down and towards who looks.
        let turn = |p: V3| {
            let (x, y) = (p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos);
            [x, -(p[2] * along + y * up), p[2] * up - y * along]
        };
        let (cx, cy) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        let place = |p: &V3| {
            let q = turn(crate::mesh::sub(*p, self.centre)).map(|c| c * self.scale);
            [q[0] + cx, q[1] + cy, q[2]]
        };
        let points: Vec<V3> = self.mesh.points.iter().map(place).collect();
        let mut near = vec![f32::MIN; self.width * self.height];
        let mut out: Vec<Option<V3>> = vec![None; near.len()];
        for (i, f) in self.mesh.faces.iter().enumerate() {
            let [a, b, c] = f.map(|k| points[k as usize]);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area == 0.0 || !area.is_finite() {
                continue;
            }
            let least = |k: usize| a[k].min(b[k]).min(c[k]).max(0.0) as usize;
            let most = |k: usize, end: usize| {
                (a[k].max(b[k]).max(c[k]).max(-1.0) + 1.0).min(end as f32) as usize
            };
            let normals = self.normals[i].map(turn);
            let paint = self.mesh.paint.get(i).copied().flatten();
            let paint = paint.and_then(|p| self.mesh.materials.get(usize::from(p)));
            for y in least(1)..most(1, self.height) {
                for x in least(0)..most(0, self.width) {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let u = ((c[0] - b[0]) * (py - b[1]) - (c[1] - b[1]) * (px - b[0])) / area;
                    let v = ((a[0] - c[0]) * (py - c[1]) - (a[1] - c[1]) * (px - c[0])) / area;
                    let w = 1.0 - u - v;
                    if u < 0.0 || v < 0.0 || w < 0.0 {
                        continue;
                    }
                    let z = a[2] * u + b[2] * v + c[2] * w;
                    let at = y * self.width + x;
                    if z <= near[at] {
                        continue;
                    }
                    let Some(color) = self.color(i, f, paint, [u, v, w]) else {
                        continue;
                    };
                    let [p, q, r] = normals;
                    let n = unit(std::array::from_fn(|k| p[k] * u + q[k] * v + r[k] * w));
                    near[at] = z;
                    out[at] = Some(light(color, n));
                }
            }
        }
        self.reduce(&out)
    }

    /// The color at a point of a face; none where its texture is see-through.
    fn color(&self, i: usize, f: &[u32; 3], paint: Option<&Material>, at: V3) -> Option<V3> {
        let mix = |a: V3, b: V3, c: V3| -> V3 {
            std::array::from_fn(|k| a[k] * at[0] + b[k] * at[1] + c[k] * at[2])
        };
        let mut color = match self.mesh.colors.is_empty() {
            true => [1.0; 3],
            false => {
                let [a, b, c] = f.map(|k| self.mesh.colors[k as usize]);
                mix(a, b, c)
            }
        };
        let Some(m) = paint else {
            return Some(if self.mesh.colors.is_empty() {
                PLAIN
            } else {
                color
            });
        };
        color = std::array::from_fn(|k| color[k] * m.color[k]);
        if let (Some(t), Some(uv)) = (&m.texture, self.mesh.uvs.get(i)) {
            let place = |k: usize, side: u32| {
                let c = uv[0][k] * at[0] + uv[1][k] * at[1] + uv[2][k] * at[2];
                // It repeats.
                ((c.rem_euclid(1.0) * side as f32) as u32).min(side - 1)
            };
            let Rgba([r, g, b, a]) = *t.get_pixel(place(0, t.width()), place(1, t.height()));
            if a < 90 {
                return None;
            }
            let texel = [r, g, b].map(|c| f32::from(c) / 255.0);
            color = std::array::from_fn(|k| color[k] * texel[k]);
        }
        Some(color)
    }

    fn reduce(&self, big: &[Option<V3>]) -> RgbaImage {
        let (w, h) = (self.width / SMOOTH, self.height / SMOOTH);
        RgbaImage::from_fn(w as u32, h as u32, |x, y| {
            let (mut sum, mut count) = ([0f32; 3], 0f32);
            for j in 0..SMOOTH {
                for i in 0..SMOOTH {
                    let at = (y as usize * SMOOTH + j) * self.width + x as usize * SMOOTH + i;
                    if let Some(c) = big[at] {
                        sum = std::array::from_fn(|k| sum[k] + c[k]);
                        count += 1.0;
                    }
                }
            }
            if count == 0.0 {
                return Rgba([0; 4]);
            }
            let [r, g, b] = sum.map(|c| (c / count * 255.0) as u8);
            Rgba([r, g, b, (count * 255.0 / (SMOOTH * SMOOTH) as f32) as u8])
        })
    }
}

/// A lamp over the left shoulder, the light of the sky and a little shine.
fn light(color: V3, n: V3) -> V3 {
    // A surface seen from behind is lit as from the front.
    let n = if n[2] < 0.0 { n.map(|c| -c) } else { n };
    let lamp = unit([-0.45, -0.65, 0.75]);
    let sky = 0.36 + 0.10 * -n[1];
    let lit = sky + 0.62 * dot(n, lamp).max(0.0);
    let half = unit([lamp[0], lamp[1], lamp[2] + 1.0]);
    let shine = 0.16 * dot(n, half).max(0.0).powi(40);
    color.map(|c| (c * lit + shine).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::tests::cube;

    #[test]
    fn a_box_from_a_corner() {
        let mesh = cube();
        let view = View::new(&mesh, 200, 160);
        let img = view.draw(0.6);
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        let centre = img.get_pixel(100, 80).0;
        assert_eq!(centre[3], 255);
        // Blue, and with the top lighter than the sides.
        assert!(centre[2] > centre[0]);
        let top = (0..160)
            .find(|y| img.get_pixel(100, *y).0[3] == 255)
            .unwrap();
        let bright = |p: &Rgba<u8>| p.0[..3].iter().map(|c| u32::from(*c)).sum::<u32>();
        assert!(bright(img.get_pixel(100, top + 6)) > bright(img.get_pixel(100, 130)));
        // It is never cut, whichever way it is turned.
        for step in 0..12 {
            let img = view.draw(step as f32 / 12.0 * std::f32::consts::TAU);
            assert!(
                (0..200).all(|x| img.get_pixel(x, 0).0[3] == 0 && img.get_pixel(x, 159).0[3] == 0)
            );
            assert!(
                (0..160).all(|y| img.get_pixel(0, y).0[3] == 0 && img.get_pixel(199, y).0[3] == 0)
            );
        }
    }

    #[test]
    fn a_texture_with_holes() {
        let mut mesh = Mesh {
            points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            faces: vec![[0, 1, 2]],
            uvs: vec![[[0.1, 0.1]; 3]],
            paint: vec![Some(0)],
            ..Default::default()
        };
        let texture = |a| Some(RgbaImage::from_pixel(2, 2, Rgba([255, 0, 0, a])));
        mesh.materials = vec![Material {
            color: [1.0; 3],
            texture: texture(255),
        }];
        let seen = |m: &Mesh| {
            View::new(m, 40, 40)
                .draw(0.0)
                .pixels()
                .filter(|p| p.0[3] > 0)
                .max_by_key(|p| p.0[0])
                .copied()
        };
        let red = seen(&mesh).unwrap();
        assert!(red.0[0] > 60 && red.0[1] < red.0[0] / 2);
        mesh.materials[0].texture = texture(0);
        assert_eq!(seen(&mesh), None);
    }
}
