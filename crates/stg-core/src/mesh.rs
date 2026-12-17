//! Triangle meshes and SDF meshing with surface nets.
//!
//! Surface nets puts one vertex in every grid cell that the surface passes
//! through (at the average of the edge crossings) and joins the four cells
//! around each crossed grid edge with a quad. It gives smooth, evenly sized,
//! closed meshes with far less code than marching cubes. Hard brutalist edges
//! get softened by about one voxel; a sharper mesher can come later if needed.

use std::collections::HashMap;

use glam::Vec3;
use rayon::prelude::*;

use crate::sdf::{Aabb, Node};

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vec3>,
    /// Counter-clockwise when seen from outside.
    pub triangles: Vec<[u32; 3]>,
}

impl Mesh {
    pub fn bounds(&self) -> Aabb {
        self.vertices
            .iter()
            .fold(Aabb::EMPTY, |b, v| Aabb::new(b.min.min(*v), b.max.max(*v)))
    }

    /// Enclosed volume in mm³ (positive when triangles face outward).
    pub fn volume(&self) -> f32 {
        let v: f64 = self
            .triangles
            .par_iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.vertices[i as usize].as_dvec3());
                a.dot(b.cross(c)) / 6.0
            })
            .sum();
        v as f32
    }

    pub fn face_normal(&self, t: [u32; 3]) -> Vec3 {
        let [a, b, c] = t.map(|i| self.vertices[i as usize]);
        (b - a).cross(c - a).normalize_or_zero()
    }

    /// True when every edge is shared by exactly two triangles running in
    /// opposite directions: closed, consistently oriented, edge-manifold.
    pub fn is_watertight(&self) -> bool {
        self.bad_edges() == 0
    }

    /// Number of directed edges not matched by exactly one opposite edge.
    /// Surface nets can leave a few where two surfaces almost touch (a
    /// "pinch"); slicers repair these automatically.
    pub fn bad_edges(&self) -> usize {
        let mut directed: HashMap<(u32, u32), u32> =
            HashMap::with_capacity(self.triangles.len() * 3);
        for t in &self.triangles {
            for e in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *directed.entry(e).or_default() += 1;
            }
        }
        directed
            .iter()
            .filter(|&(&(a, b), &n)| n != 1 || directed.get(&(b, a)) != Some(&1))
            .count()
    }

    /// Smooth per-vertex normals (area-weighted average of face normals).
    pub fn vertex_normals(&self) -> Vec<Vec3> {
        let mut n = vec![Vec3::ZERO; self.vertices.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.vertices[i as usize]);
            let f = (b - a).cross(c - a); // length = 2 × area
            for &i in t {
                n[i as usize] += f;
            }
        }
        n.iter_mut().for_each(|v| *v = v.normalize_or(Vec3::Z));
        n
    }

    /// Label each vertex with its piece (connected component), 0-based.
    fn piece_labels(&self) -> (Vec<u32>, usize) {
        let mut parent: Vec<u32> = (0..self.vertices.len() as u32).collect();
        fn find(p: &mut [u32], mut x: u32) -> u32 {
            while p[x as usize] != x {
                p[x as usize] = p[p[x as usize] as usize];
                x = p[x as usize];
            }
            x
        }
        for t in &self.triangles {
            let a = find(&mut parent, t[0]);
            for &v in &t[1..] {
                let b = find(&mut parent, v);
                if a != b {
                    parent[b as usize] = a;
                }
            }
        }
        let mut label = vec![u32::MAX; self.vertices.len()];
        let mut root_label = vec![u32::MAX; self.vertices.len()];
        let mut n = 0;
        for t in &self.triangles {
            for &v in t {
                if label[v as usize] == u32::MAX {
                    let r = find(&mut parent, v) as usize;
                    if root_label[r] == u32::MAX {
                        root_label[r] = n;
                        n += 1;
                    }
                    label[v as usize] = root_label[r];
                }
            }
        }
        (label, n as usize)
    }

    /// Number of separate pieces. More than one means the casting would come
    /// out in several parts (or with a loose chunk floating in the mould).
    pub fn components(&self) -> usize {
        self.piece_labels().1
    }

    /// Delete pieces smaller than `fraction` of the biggest one's volume, such
    /// as crumbs that weathering cracks cut loose. Returns how many went.
    pub fn remove_crumbs(&mut self, fraction: f32) -> usize {
        let (label, n) = self.piece_labels();
        if n <= 1 {
            return 0;
        }
        let mut vol = vec![0.0f64; n];
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.vertices[i as usize].as_dvec3());
            vol[label[t[0] as usize] as usize] += a.dot(b.cross(c)) / 6.0;
        }
        let biggest = vol.iter().cloned().fold(0.0, f64::max);
        let keep: Vec<bool> = vol
            .iter()
            .map(|&v| v >= biggest * fraction as f64)
            .collect();
        let removed = keep.iter().filter(|k| !**k).count();
        if removed == 0 {
            return 0;
        }
        // Rebuild with only the kept pieces, renumbering vertices.
        let mut remap = vec![u32::MAX; self.vertices.len()];
        let mut vertices = Vec::with_capacity(self.vertices.len());
        let mut triangles = Vec::with_capacity(self.triangles.len());
        for t in &self.triangles {
            if !keep[label[t[0] as usize] as usize] {
                continue;
            }
            triangles.push(t.map(|i| {
                if remap[i as usize] == u32::MAX {
                    remap[i as usize] = vertices.len() as u32;
                    vertices.push(self.vertices[i as usize]);
                }
                remap[i as usize]
            }));
        }
        self.vertices = vertices;
        self.triangles = triangles;
        removed
    }

    /// Translate so the lowest point sits at Z = 0.
    pub fn drop_to_bed(&mut self) {
        let min_z = self.bounds().min.z;
        if min_z.is_finite() {
            self.vertices.iter_mut().for_each(|v| v.z -= min_z);
        }
    }
}

/// Settings for [`mesh_sdf`].
#[derive(Clone, Copy, Debug)]
pub struct MeshSettings {
    /// Requested voxel size in mm. Smaller is finer and slower.
    pub voxel: f32,
    /// Cap on total grid points (4 bytes each), to bound memory and time.
    /// The voxel size grows if the shape would need more.
    pub max_points: usize,
    /// Place vertices with dual contouring so hard edges and corners stay
    /// sharp instead of being rounded by about a voxel.
    pub sharp: bool,
}

impl Default for MeshSettings {
    fn default() -> Self {
        // 64M points = 256 MB of samples: 0.5 mm over a full P1S-sized part.
        Self {
            voxel: 1.0,
            max_points: 64_000_000,
            sharp: true,
        }
    }
}

/// Result of meshing, with the voxel size actually used.
pub struct MeshOutput {
    pub mesh: Mesh,
    pub voxel: f32,
}

const BLOCK: usize = 8;

pub fn mesh_sdf(shape: &Node, settings: MeshSettings) -> MeshOutput {
    let grid = Grid::fit(shape, settings);
    let values = sample(shape, &grid);
    MeshOutput {
        mesh: surface_nets(&grid, &values, settings.sharp.then_some(shape)),
        voxel: grid.voxel,
    }
}

/// Volume of a solid in mm³, by counting grid samples inside it. Cheaper
/// than meshing; accurate to about a percent at a 1.5 mm voxel.
pub fn solid_volume(shape: &Node, voxel: f32) -> f32 {
    let grid = Grid::fit(
        shape,
        MeshSettings {
            voxel,
            max_points: 16_000_000,
            sharp: false,
        },
    );
    let inside = sample(shape, &grid)
        .par_iter()
        .filter(|&&d| d < 0.0)
        .count();
    inside as f32 * grid.voxel.powi(3)
}

struct Grid {
    origin: Vec3,
    voxel: f32,
    dims: [usize; 3],
}

impl Grid {
    fn fit(shape: &Node, settings: MeshSettings) -> Grid {
        let raw = shape.bounds();
        let mut voxel = settings.voxel.max(1e-3);
        // Two voxels of padding each side keeps the grid border outside the solid.
        let points = |v: f32| {
            let n = ((raw.size() + 4.0 * v) / v).ceil() + 1.0;
            n.x as f64 * n.y as f64 * n.z as f64
        };
        while points(voxel) > settings.max_points as f64 {
            voxel *= 1.05;
        }
        // Nudge the grid off round numbers so flat faces at whole millimetres
        // (plate tops, slab faces) never land exactly on grid points, where a
        // distance of exactly zero makes contacts between parts ambiguous.
        let nudge = Vec3::new(0.137, 0.291, 0.173) * voxel;
        let bounds = raw.expand(2.0 * voxel);
        let origin = bounds.min - nudge;
        let dims = (((bounds.max - origin) / voxel).ceil().as_uvec3() + 1)
            .to_array()
            .map(|d| d as usize);
        Grid {
            origin,
            voxel,
            dims,
        }
    }

    fn point(&self, x: usize, y: usize, z: usize) -> Vec3 {
        self.origin + Vec3::new(x as f32, y as f32, z as f32) * self.voxel
    }
    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.dims[0] * (y + self.dims[1] * z)
    }
}

/// Sample the field on the grid, skipping 8³ blocks that are provably far from
/// the surface (their points only need the right sign, never a crossing).
fn sample(shape: &Node, g: &Grid) -> Vec<f32> {
    let [nx, ny, nz] = g.dims;
    let mut values = vec![0.0f32; nx * ny * nz];
    let slab = nx * ny * BLOCK;
    let half_diag = (BLOCK as f32 * g.voxel) * 0.5 * 3f32.sqrt();
    values
        .par_chunks_mut(slab)
        .enumerate()
        .for_each(|(bz, chunk)| {
            let z0 = bz * BLOCK;
            let z1 = (z0 + BLOCK).min(nz);
            for by in (0..ny).step_by(BLOCK) {
                for bx in (0..nx).step_by(BLOCK) {
                    let (x1, y1) = ((bx + BLOCK).min(nx), (by + BLOCK).min(ny));
                    let centre = g.origin
                        + Vec3::new(
                            (bx + x1 - 1) as f32,
                            (by + y1 - 1) as f32,
                            (z0 + z1 - 1) as f32,
                        ) * 0.5
                            * g.voxel;
                    let (lo, hi) = shape.bound_range(centre);
                    let margin = half_diag + 1.5 * g.voxel;
                    // Far outside or deep inside: every point in the block has
                    // the same sign, and that's all the mesher needs from it.
                    let far = lo > margin || hi < -margin;
                    let d = if lo > margin { lo } else { hi };
                    for z in z0..z1 {
                        for y in by..y1 {
                            for x in bx..x1 {
                                let i = x + nx * (y + ny * (z - z0));
                                chunk[i] = if far { d } else { shape.eval(g.point(x, y, z)) };
                            }
                        }
                    }
                }
            }
        });
    values
}

const CORNERS: [[usize; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [0, 1, 0],
    [1, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [0, 1, 1],
    [1, 1, 1],
];
const EDGES: [[usize; 2]; 12] = [
    [0, 1],
    [2, 3],
    [4, 5],
    [6, 7], // along x
    [0, 2],
    [1, 3],
    [4, 6],
    [5, 7], // along y
    [0, 4],
    [1, 5],
    [2, 6],
    [3, 7], // along z
];

fn surface_nets(g: &Grid, v: &[f32], sharp: Option<&Node>) -> Mesh {
    let [nx, ny, nz] = g.dims;
    let (cx, cy, cz) = (nx - 1, ny - 1, nz - 1);
    let cell = |x: usize, y: usize, z: usize| x + cx * (y + cy * z);

    // 1. One vertex per surface-crossing cell.
    let per_slice: Vec<Vec<(usize, Vec3)>> = (0..cz)
        .into_par_iter()
        .map(|z| {
            let mut out = Vec::new();
            for y in 0..cy {
                for x in 0..cx {
                    let c = CORNERS.map(|o| v[g.idx(x + o[0], y + o[1], z + o[2])]);
                    let inside = c.iter().filter(|&&d| d < 0.0).count();
                    if inside == 0 || inside == 8 {
                        continue;
                    }
                    let mut crossings = [Vec3::ZERO; 12];
                    let mut n = 0;
                    for [a, b] in EDGES {
                        if (c[a] < 0.0) != (c[b] < 0.0) {
                            let t = c[a] / (c[a] - c[b]);
                            let pa = Vec3::from_array(CORNERS[a].map(|u| u as f32));
                            let pb = Vec3::from_array(CORNERS[b].map(|u| u as f32));
                            crossings[n] = pa.lerp(pb, t);
                            n += 1;
                        }
                    }
                    let crossings = &crossings[..n];
                    let mass = crossings.iter().sum::<Vec3>() / n as f32;
                    let origin = g.point(x, y, z);
                    let local = match sharp {
                        Some(shape) => dual_contour(shape, origin, g.voxel, crossings, mass),
                        None => mass,
                    };
                    out.push((cell(x, y, z), origin + local * g.voxel));
                }
            }
            out
        })
        .collect();

    let mut cell_vertex = vec![u32::MAX; cx * cy * cz];
    let mut vertices = Vec::new();
    for (c, p) in per_slice.into_iter().flatten() {
        cell_vertex[c] = vertices.len() as u32;
        vertices.push(p);
    }

    // 2. A quad around every crossed grid edge, wound so normals face outward.
    let triangles: Vec<[u32; 3]> = (0..nz)
        .into_par_iter()
        .map(|z| {
            let mut tris = Vec::new();
            let mut quad = |q: [usize; 4], flip: bool| {
                let mut q = q.map(|c| cell_vertex[c]);
                debug_assert!(q.iter().all(|&i| i != u32::MAX));
                if flip {
                    q.reverse();
                }
                let p = q.map(|i| vertices[i as usize]);
                if p[0].distance_squared(p[2]) <= p[1].distance_squared(p[3]) {
                    tris.push([q[0], q[1], q[2]]);
                    tris.push([q[0], q[2], q[3]]);
                } else {
                    tris.push([q[0], q[1], q[3]]);
                    tris.push([q[1], q[2], q[3]]);
                }
            };
            for y in 0..ny {
                for x in 0..nx {
                    let d0 = v[g.idx(x, y, z)];
                    let in0 = d0 < 0.0;
                    // Edge along +x: cells around it in the (y, z) plane.
                    if x < cx
                        && y > 0
                        && z > 0
                        && y < ny - 1
                        && z < nz - 1
                        && in0 != (v[g.idx(x + 1, y, z)] < 0.0)
                    {
                        quad(
                            [
                                cell(x, y - 1, z - 1),
                                cell(x, y, z - 1),
                                cell(x, y, z),
                                cell(x, y - 1, z),
                            ],
                            !in0,
                        );
                    }
                    // Edge along +y: cells in the (z, x) plane.
                    if y < cy
                        && x > 0
                        && z > 0
                        && x < nx - 1
                        && z < nz - 1
                        && in0 != (v[g.idx(x, y + 1, z)] < 0.0)
                    {
                        quad(
                            [
                                cell(x - 1, y, z - 1),
                                cell(x - 1, y, z),
                                cell(x, y, z),
                                cell(x, y, z - 1),
                            ],
                            !in0,
                        );
                    }
                    // Edge along +z: cells in the (x, y) plane.
                    if z < cz
                        && x > 0
                        && y > 0
                        && x < nx - 1
                        && y < ny - 1
                        && in0 != (v[g.idx(x, y, z + 1)] < 0.0)
                    {
                        quad(
                            [
                                cell(x - 1, y - 1, z),
                                cell(x, y - 1, z),
                                cell(x, y, z),
                                cell(x - 1, y, z),
                            ],
                            !in0,
                        );
                    }
                }
            }
            tris
        })
        .flatten()
        .collect();

    Mesh {
        vertices,
        triangles,
    }
}

/// Dual contouring: put the vertex where the planes through each edge
/// crossing (with the surface normal there) best meet, so corners and edges
/// are reproduced. Works in cell-local units (0..1); falls back towards the
/// mass point along directions the planes don't pin down.
fn dual_contour(shape: &Node, origin: Vec3, voxel: f32, crossings: &[Vec3], mass: Vec3) -> Vec3 {
    let h = voxel * 0.1;
    let mut ata = [[0.0f32; 3]; 3];
    let mut atb = Vec3::ZERO;
    for &c in crossings {
        let p = origin + c * voxel;
        // Tetrahedral finite-difference gradient: 4 evaluations.
        let k = [
            Vec3::new(1.0, -1.0, -1.0),
            Vec3::new(-1.0, -1.0, 1.0),
            Vec3::new(-1.0, 1.0, -1.0),
            Vec3::new(1.0, 1.0, 1.0),
        ];
        let grad: Vec3 = k.iter().map(|&d| d * shape.eval(p + d * h)).sum();
        let Some(n) = grad.try_normalize() else {
            continue;
        };
        let na = n.to_array();
        for i in 0..3 {
            for j in 0..3 {
                ata[i][j] += na[i] * na[j];
            }
        }
        atb += n * n.dot(c - mass);
    }
    // Solve ata · x = atb with a truncated pseudo-inverse.
    let (vals, vecs) = sym_eigen(ata);
    let max = vals.iter().cloned().fold(0.0f32, f32::max);
    let mut x = Vec3::ZERO;
    for i in 0..3 {
        if vals[i] > 0.1 * max.max(1e-6) {
            let v = vecs[i];
            x += v * (v.dot(atb) / vals[i]);
        }
    }
    (mass + x).clamp(Vec3::ZERO, Vec3::ONE)
}

/// Eigen-decomposition of a symmetric 3×3 matrix by Jacobi rotations.
#[allow(clippy::needless_range_loop)]
fn sym_eigen(mut a: [[f32; 3]; 3]) -> ([f32; 3], [Vec3; 3]) {
    let mut v = [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..12 {
        let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
        if off < 1e-9 {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-12 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let t = if theta == 0.0 { 1.0 } else { t };
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in v.iter_mut() {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    let col = |i: usize| Vec3::new(v[0][i], v[1][i], v[2][i]);
    ([a[0][0], a[1][1], a[2][2]], [col(0), col(1), col(2)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn sphere_mesh(voxel: f32) -> Mesh {
        let s = Node::Sphere {
            center: Vec3::new(3.0, -2.0, 10.0),
            radius: 10.0,
        };
        mesh_sdf(
            &s,
            MeshSettings {
                voxel,
                ..Default::default()
            },
        )
        .mesh
    }

    #[test]
    fn sphere_volume_is_close() {
        let m = sphere_mesh(0.5);
        let expected = 4.0 / 3.0 * PI * 1000.0;
        let err = (m.volume() - expected).abs() / expected;
        assert!(err < 0.02, "volume {} vs {expected}", m.volume());
    }

    #[test]
    fn sphere_is_watertight_and_outward() {
        let m = sphere_mesh(1.0);
        assert!(m.is_watertight());
        assert!(m.volume() > 0.0);
    }

    #[test]
    fn vertices_lie_near_surface() {
        let m = sphere_mesh(0.5);
        let c = Vec3::new(3.0, -2.0, 10.0);
        for v in &m.vertices {
            assert!(((*v - c).length() - 10.0).abs() < 0.5);
        }
    }

    #[test]
    fn vertex_normals_point_outward() {
        let m = sphere_mesh(1.0);
        let c = Vec3::new(3.0, -2.0, 10.0);
        for (v, n) in m.vertices.iter().zip(m.vertex_normals()) {
            assert!(n.dot((*v - c).normalize()) > 0.9);
        }
    }

    #[test]
    fn solid_volume_estimate() {
        let s = Node::Sphere {
            center: Vec3::ZERO,
            radius: 20.0,
        };
        let v = solid_volume(&s, 1.0);
        let exact = 4.0 / 3.0 * PI * 8000.0;
        assert!((v - exact).abs() / exact < 0.02, "{v} vs {exact}");
    }

    #[test]
    fn counts_separate_pieces() {
        let two = Node::union(vec![
            Node::Sphere {
                center: Vec3::ZERO,
                radius: 5.0,
            },
            Node::Sphere {
                center: Vec3::X * 20.0,
                radius: 5.0,
            },
        ]);
        let m = mesh_sdf(&two, MeshSettings::default()).mesh;
        assert_eq!(m.components(), 2);
        assert_eq!(sphere_mesh(1.0).components(), 1);
    }

    #[test]
    fn crumbs_are_removed() {
        let big_and_crumb = Node::union(vec![
            Node::Sphere {
                center: Vec3::ZERO,
                radius: 10.0,
            },
            Node::Sphere {
                center: Vec3::X * 20.0,
                radius: 1.5,
            },
        ]);
        let mut m = mesh_sdf(
            &big_and_crumb,
            MeshSettings {
                voxel: 0.5,
                ..Default::default()
            },
        )
        .mesh;
        assert_eq!(m.components(), 2);
        assert_eq!(m.remove_crumbs(0.01), 1);
        assert_eq!(m.components(), 1);
        assert!(m.is_watertight());
        assert!(m.vertices.iter().all(|v| v.x < 12.0));
    }

    #[test]
    fn eigen_reconstructs_matrix() {
        let m = [[4.0, 1.0, 0.5], [1.0, 3.0, 0.2], [0.5, 0.2, 1.0]];
        let (vals, vecs) = sym_eigen(m);
        for i in 0..3 {
            let mv = Vec3::new(
                m[0][0] * vecs[i].x + m[0][1] * vecs[i].y + m[0][2] * vecs[i].z,
                m[1][0] * vecs[i].x + m[1][1] * vecs[i].y + m[1][2] * vecs[i].z,
                m[2][0] * vecs[i].x + m[2][1] * vecs[i].y + m[2][2] * vecs[i].z,
            );
            assert!((mv - vecs[i] * vals[i]).length() < 1e-4);
        }
    }

    #[test]
    fn sharp_mode_keeps_cube_corners() {
        let cube = Node::Cuboid {
            center: Vec3::new(0.3, 0.2, 0.1),
            half: Vec3::splat(10.0),
            rotation: 0.3,
            chamfer: 0.0,
        };
        let corner_reach = |sharp| {
            let m = mesh_sdf(
                &cube,
                MeshSettings {
                    voxel: 1.0,
                    sharp,
                    ..Default::default()
                },
            )
            .mesh;
            assert!(m.is_watertight());
            let c = Vec3::new(0.3, 0.2, 0.1);
            m.vertices
                .iter()
                .map(|v| (*v - c).length())
                .fold(0.0, f32::max)
        };
        let true_corner = 10.0 * 3f32.sqrt();
        let (soft, sharp) = (corner_reach(false), corner_reach(true));
        assert!(
            true_corner - sharp < 0.15,
            "sharp reaches {sharp} of {true_corner}"
        );
        assert!(sharp > soft + 0.1, "soft {soft} sharp {sharp}");
    }

    #[test]
    fn grid_cap_coarsens_voxel() {
        let s = Node::Sphere {
            center: Vec3::ZERO,
            radius: 100.0,
        };
        let out = mesh_sdf(
            &s,
            MeshSettings {
                voxel: 0.1,
                max_points: 64 * 64 * 64,
                sharp: false,
            },
        );
        assert!(out.voxel > 3.0);
        assert!(out.mesh.is_watertight());
    }
}
