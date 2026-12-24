//! Tiny software renderer for still pictures: the command line's PNG previews
//! and the app's preset thumbnails. The app's 3D view has its own renderer.

use glam::{Mat3, Vec3};

use crate::Mesh;

const BACKGROUND: [u8; 3] = [238, 236, 232];

/// A square three-quarter view with simple lighting, as rows of RGB bytes.
/// Shapes of the same size come out at the same scale, unless `fill` zooms in
/// until the shape reaches the edges.
pub fn render(mesh: &Mesh, size: usize, fill: bool) -> Vec<u8> {
    let (w, h) = (size, size);
    let b = mesh.bounds();
    let centre = b.center();
    let radius = (b.size().length() * 0.5).max(1e-3);
    // Camera: rotate 35° about Z, tilt 20° down.
    let rot =
        Mat3::from_rotation_x(-70f32.to_radians()) * Mat3::from_rotation_z(-35f32.to_radians());
    let half = size as f32 * 0.5;
    let mut middle = Vec3::ZERO;
    let mut scale = 0.92 * half / radius;
    if fill && !mesh.vertices.is_empty() {
        let (lo, hi) = mesh
            .vertices
            .iter()
            .map(|&p| rot * (p - centre))
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            });
        middle = (lo + hi) * 0.5;
        scale = 0.92 * size as f32 / (hi - lo).truncate().max_element().max(1e-3);
    }
    // In view space (x right, y up, z towards the viewer): a key light from
    // the upper left and a dim fill from the right, so side faces differ.
    let key = Vec3::new(-0.62, 0.62, 0.48).normalize();
    let side = Vec3::new(0.8, 0.1, 0.6).normalize();

    let project = |p: Vec3| {
        let v = rot * (p - centre) - middle;
        Vec3::new(half + v.x * scale, half - v.y * scale, v.z)
    };
    let screen: Vec<Vec3> = mesh.vertices.iter().map(|&p| project(p)).collect();
    let mut depth = vec![f32::NEG_INFINITY; w * h];
    let mut rgb = vec![0u8; w * h * 3];
    for px in rgb.chunks_mut(3) {
        px.copy_from_slice(&BACKGROUND);
    }

    for &t in &mesh.triangles {
        let n = rot * mesh.face_normal(t);
        if n.z <= 0.0 {
            continue; // back face
        }
        let shade = 0.14 + 0.78 * n.dot(key).max(0.0) + 0.24 * n.dot(side).max(0.0);
        let colour = [
            (205.0 * shade + 12.0) as u8,
            (202.0 * shade + 11.0) as u8,
            (192.0 * shade + 10.0) as u8,
        ];
        let [a, b, c] = t.map(|i| screen[i as usize]);
        let min_x = a.x.min(b.x).min(c.x).floor().max(0.0) as usize;
        let max_x = (a.x.max(b.x).max(c.x).ceil() as usize).min(w - 1);
        let min_y = a.y.min(b.y).min(c.y).floor().max(0.0) as usize;
        let max_y = (a.y.max(b.y).max(c.y).ceil() as usize).min(h - 1);
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area.abs() < 1e-9 {
            continue;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = ((b.x - px) * (c.y - py) - (b.y - py) * (c.x - px)) / area;
                let w1 = ((c.x - px) * (a.y - py) - (c.y - py) * (a.x - px)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a.z + w1 * b.z + w2 * c.z;
                let i = y * w + x;
                if z > depth[i] {
                    depth[i] = z;
                    rgb[i * 3..i * 3 + 3].copy_from_slice(&colour);
                }
            }
        }
    }

    rgb
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Params, generate};

    /// First and last row and column with any shape in them.
    fn extent(rgb: &[u8], size: usize) -> [usize; 4] {
        let hit = (0..size * size).filter(|i| rgb[i * 3..i * 3 + 3] != BACKGROUND);
        hit.fold([size, 0, size, 0], |[x0, x1, y0, y1], i| {
            let (x, y) = (i % size, i / size);
            [x0.min(x), x1.max(x), y0.min(y), y1.max(y)]
        })
    }

    #[test]
    fn filling_the_picture_leaves_an_even_margin() {
        let p = Params {
            resolution: 4.0,
            ..Default::default()
        };
        let mesh = generate(&p).unwrap().mesh;
        let [x0, x1, y0, y1] = extent(&render(&mesh, 100, true), 100);
        assert!((x1 - x0).max(y1 - y0) >= 88, "too small");
        assert!(x0 > 0 && y0 > 0 && x1 < 99 && y1 < 99, "cut off");
        assert!(x0.abs_diff(99 - x1) <= 2 && y0.abs_diff(99 - y1) <= 2);
    }
}
