//! Tiny software renderer for PNG previews, so a shape can be checked
//! without opening a slicer. The desktop app (step 2) replaces this for
//! interactive viewing.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::Result;
use glam::{Mat3, Vec3};
use stg_core::Mesh;

/// Render a three-quarter view with simple lighting.
pub fn render_png(mesh: &Mesh, size: u32, path: &Path) -> Result<()> {
    let (w, h) = (size as usize, size as usize);
    let b = mesh.bounds();
    let centre = b.center();
    let radius = (b.size().length() * 0.5).max(1e-3);
    // Camera: rotate 35° about Z, tilt 20° down.
    let rot =
        Mat3::from_rotation_x(-70f32.to_radians()) * Mat3::from_rotation_z(-35f32.to_radians());
    let scale = 0.92 * (w.min(h) as f32 * 0.5) / radius;
    // In view space (x right, y up, z towards the viewer): a key light from
    // the upper left and a dim fill from the right, so side faces differ.
    let key = Vec3::new(-0.62, 0.62, 0.48).normalize();
    let fill = Vec3::new(0.8, 0.1, 0.6).normalize();

    let project = |p: Vec3| {
        let v = rot * (p - centre);
        Vec3::new(
            w as f32 * 0.5 + v.x * scale,
            h as f32 * 0.5 - v.y * scale,
            v.z,
        )
    };
    let screen: Vec<Vec3> = mesh.vertices.iter().map(|&p| project(p)).collect();
    let mut depth = vec![f32::NEG_INFINITY; w * h];
    let mut rgb = vec![0u8; w * h * 3];
    for px in rgb.chunks_mut(3) {
        px.copy_from_slice(&[238, 236, 232]);
    }

    for &t in &mesh.triangles {
        let n = rot * mesh.face_normal(t);
        if n.z <= 0.0 {
            continue; // back face
        }
        let shade = 0.14 + 0.78 * n.dot(key).max(0.0) + 0.24 * n.dot(fill).max(0.0);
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

    let mut enc = png::Encoder::new(BufWriter::new(File::create(path)?), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
