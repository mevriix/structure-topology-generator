//! Turns a mesh into what the graphics card draws: smooth shading across
//! curves, but a crisp break wherever two faces meet at a hard edge.

use glam::Vec3;
use rayon::prelude::*;
use stg_core::Mesh;

/// Faces that meet at more than this angle are shaded separately (cos 40°).
const CREASE: f32 = 0.766;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct MeshVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
}

/// A mesh made ready for the graphics card. That takes a while for a big one,
/// so do it off the UI thread.
pub struct Drawable {
    pub(crate) vertices: Vec<MeshVertex>,
    pub(crate) triangles: Vec<[u32; 3]>,
    /// Centre and radius of a ball that holds the whole mesh.
    pub(crate) ball: (Vec3, f32),
}

impl Drawable {
    pub fn new(mesh: &Mesh) -> Self {
        let bounds = mesh.bounds();
        let ball = if mesh.vertices.is_empty() {
            (Vec3::ZERO, 1.0)
        } else {
            (bounds.center(), (bounds.size().length() * 0.5).max(1.0))
        };

        // Length = 2 × area, so that sums are weighted by area.
        let faces: Vec<Vec3> = mesh
            .triangles
            .par_iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| mesh.vertices[i as usize]);
                (b - a).cross(c - a)
            })
            .collect();

        // The triangle corners at each vertex, listed vertex by vertex.
        let mut starts = vec![0u32; mesh.vertices.len() + 1];
        for &v in mesh.triangles.iter().flatten() {
            starts[v as usize + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut corners = vec![0u32; mesh.triangles.len() * 3];
        for (corner, &v) in mesh.triangles.iter().flatten().enumerate() {
            let slot = &mut next[v as usize];
            corners[*slot as usize] = corner as u32;
            *slot += 1;
        }

        // Each part of the vertices becomes some of the new ones, and tells which
        // of those every corner there gets.
        const PART: usize = 4096;
        let parts: Vec<(Vec<MeshVertex>, Vec<u32>)> = mesh
            .vertices
            .par_chunks(PART)
            .enumerate()
            .map(|(k, part)| {
                let mut out = Vec::with_capacity(part.len() * 5 / 4);
                let mut which = Vec::with_capacity(part.len() * 6);
                for (v, &pos) in (k * PART..).zip(part) {
                    let around = &corners[starts[v] as usize..starts[v + 1] as usize];
                    split(pos, around, &faces, &mut out, &mut which);
                }
                (out, which)
            })
            .collect();
        let mut vertices = Vec::with_capacity(parts.iter().map(|p| p.0.len()).sum());
        let mut triangles = mesh.triangles.clone();
        let mut corners = corners.iter();
        for (part, which) in &parts {
            let first = vertices.len() as u32;
            for (index, &c) in which.iter().zip(&mut corners) {
                triangles[c as usize / 3][c as usize % 3] = first + index;
            }
            vertices.extend_from_slice(part);
        }
        Self {
            vertices,
            triangles,
            ball,
        }
    }
}

/// Add a vertex to `out` for each side of the creases that run through one, and
/// to `which` the one that each corner around it gets.
fn split(
    pos: Vec3,
    around: &[u32],
    faces: &[Vec3],
    out: &mut Vec<MeshVertex>,
    which: &mut Vec<u32>,
) {
    let face = |corner: u32| faces[corner as usize / 3];
    let first = out.len();
    let average = around.iter().map(|&c| face(c)).sum::<Vec3>();
    let smooth = average.normalize_or(Vec3::Z);
    // Half the angle either side of the average can't add up to a crease.
    let half = ((1.0 + CREASE) * 0.5).sqrt();
    let flat = around
        .iter()
        .all(|&c| face(c).dot(smooth) >= half * face(c).length());
    for &c in around {
        let normal = if flat {
            smooth
        } else {
            let own = face(c);
            around
                .iter()
                .map(|&o| face(o))
                .filter(|f| f.dot(own) >= CREASE * f.length() * own.length())
                .sum::<Vec3>()
                .normalize_or(smooth)
        };
        let same = out[first..]
            .iter()
            .position(|w| Vec3::from(w.normal).dot(normal) > 0.9999);
        let index = same.map_or(out.len(), |i| first + i);
        if same.is_none() {
            out.push(MeshVertex {
                pos: pos.to_array(),
                normal: normal.to_array(),
            });
        }
        which.push(index as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two unit squares sharing an edge, the second folded up by `angle`.
    fn fold(angle: f32) -> Drawable {
        let (s, c) = angle.to_radians().sin_cos();
        Drawable::new(&Mesh {
            vertices: vec![
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(-1.0, 1.0, 0.0),
                Vec3::new(c, 0.0, s),
                Vec3::new(c, 1.0, s),
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]],
        })
    }

    #[test]
    fn hard_edges_are_split_and_gentle_ones_are_not() {
        assert_eq!(fold(20.0).vertices.len(), 6);
        let sharp = fold(90.0);
        assert_eq!(sharp.vertices.len(), 8);
        for t in &sharp.triangles[..2] {
            for &i in t {
                let n = Vec3::from(sharp.vertices[i as usize].normal);
                assert!(n.distance(Vec3::Z) < 1e-5, "{n}");
            }
        }
    }

    #[test]
    fn splitting_keeps_every_triangle_in_place() {
        let mesh = stg_core::generate(&stg_core::Params {
            resolution: 4.0,
            ..Default::default()
        })
        .unwrap()
        .mesh;
        let d = Drawable::new(&mesh);
        assert_eq!(d.triangles.len(), mesh.triangles.len());
        for (a, b) in d.triangles.iter().zip(&mesh.triangles) {
            for (&i, &j) in a.iter().zip(b) {
                let p = Vec3::from(d.vertices[i as usize].pos);
                assert_eq!(p, mesh.vertices[j as usize]);
            }
        }
    }
}
