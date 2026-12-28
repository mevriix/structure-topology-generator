//! Triangle meshes and SDF meshing with surface nets.
//!
//! Surface nets puts a vertex in every grid cell that the surface passes
//! through (one for each time, if it does so more than once) and joins the
//! four cells around each crossed grid edge with a quad. It gives smooth,
//! evenly sized, closed meshes with far less code than marching cubes. Dual
//! contouring then moves the vertices onto hard edges.

use std::sync::OnceLock;

use glam::Vec3;
use rayon::prelude::*;

use crate::blunt::{self, Crossing, Cuts, Samples};
use crate::local::Local;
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

    /// Centre of mass, taking the inside as solid.
    pub fn centroid(&self) -> Vec3 {
        let (sum, volume) = self
            .triangles
            .par_iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| self.vertices[i as usize].as_dvec3());
                let v = a.dot(b.cross(c));
                ((a + b + c) * v * 0.25, v)
            })
            .reduce(|| (glam::DVec3::ZERO, 0.0), |x, y| (x.0 + y.0, x.1 + y.1));
        (sum / volume.max(1e-9)).as_vec3()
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
        // List each edge under its lower vertex, as the other one times two,
        // plus one if it runs downwards.
        let edges = |t: &[u32; 3]| {
            [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
                .map(|(a, b)| (a.min(b), b.max(a) as u64 * 2 + (a > b) as u64))
        };
        let mut starts = vec![0u32; self.vertices.len() + 2];
        for (low, _) in self.triangles.iter().flat_map(edges) {
            starts[low as usize + 2] += 1;
        }
        for i in 2..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut listed = vec![0u64; self.triangles.len() * 3];
        for (low, edge) in self.triangles.iter().flat_map(edges) {
            let next = &mut starts[low as usize + 1];
            listed[*next as usize] = edge;
            *next += 1;
        }
        let bad = |list: &[u64]| {
            let count = |e: u64| list.iter().filter(|x| **x == e).count();
            // Look at each distinct edge once.
            (0..list.len())
                .filter(|&i| !list[..i].contains(&list[i]))
                .filter(|&i| count(list[i]) != 1 || count(list[i] ^ 1) != 1)
                .count()
        };
        starts[..self.vertices.len() + 1]
            .par_windows(2)
            .with_min_len(4096)
            .map(|w| bad(&listed[w[0] as usize..w[1] as usize]))
            .sum()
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
    /// out in several parts.
    pub fn components(&self) -> usize {
        self.piece_labels().1
    }

    /// Delete pieces smaller than `fraction` of the biggest one's volume, such
    /// as crumbs that weathering cracks cut loose. Returns how many went and
    /// how many are left.
    pub fn remove_crumbs(&mut self, fraction: f32) -> (usize, usize) {
        let (label, n) = self.piece_labels();
        if n <= 1 {
            return (0, n);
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
        if keep.iter().all(|k| *k) {
            return (0, n);
        }
        // Sealed air pockets have a negative volume. They get filled in, but
        // nothing has come loose.
        let removed = (0..n).filter(|i| !keep[*i] && vol[*i] > 0.0).count();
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
        (removed, keep.iter().filter(|k| **k).count())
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
    /// Trim points and edges that taper to less than this width, mm. 0 leaves
    /// them all.
    pub min_tip: f32,
}

impl Default for MeshSettings {
    fn default() -> Self {
        // 64M points = 256 MB of samples: 0.5 mm over a full P1S-sized part.
        Self {
            voxel: 1.0,
            max_points: 64_000_000,
            sharp: true,
            min_tip: 0.0,
        }
    }
}

/// Result of meshing, with the voxel size actually used.
pub struct MeshOutput {
    pub mesh: Mesh,
    pub voxel: f32,
}

/// Side of a block of grid points. Most blocks are empty or solid through and
/// through, and cost next to nothing.
const BLOCK: usize = 16;
const BLOCK_POINTS: usize = BLOCK * BLOCK * BLOCK;
/// Blocks near the surface are halved down to this size before every point is
/// worked out.
const LEAF: usize = 2;
/// A block plus the first points of the next ones, which its cells reach.
const PAD: usize = BLOCK + 1;

/// Says whether to give up on a job, as nobody is waiting for it any more.
/// Asked often, from many threads.
pub type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

pub fn mesh_sdf(shape: &Node, settings: MeshSettings) -> MeshOutput {
    mesh_sdf_unless(shape, settings, &|| false).expect("nothing stops it")
}

/// [`mesh_sdf`], but `None` soon after `stop` says so.
pub fn mesh_sdf_unless(shape: &Node, settings: MeshSettings, stop: Stop) -> Option<MeshOutput> {
    let grid = Grid::fit(shape, settings);
    let mut blocks = sample(shape, &grid, stop);
    // Every step leaves gaps once it's told to stop, so none may follow.
    if stop() {
        return None;
    }
    let mesh = surface_nets(&grid, &mut blocks, settings.sharp, settings.min_tip, stop)?;
    Some(MeshOutput {
        mesh,
        voxel: grid.voxel,
    })
}

struct Grid {
    origin: Vec3,
    voxel: f32,
    /// Grid points along each axis.
    dims: [usize; 3],
    /// Blocks along each axis.
    blocks: [usize; 3],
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
            blocks: dims.map(|d| d.div_ceil(BLOCK)),
        }
    }

    fn point(&self, [x, y, z]: [usize; 3]) -> Vec3 {
        self.origin + Vec3::new(x as f32, y as f32, z as f32) * self.voxel
    }

    fn block_count(&self) -> usize {
        self.blocks.iter().product()
    }

    /// Position of a block, counted in blocks.
    fn block_at(&self, i: usize) -> [usize; 3] {
        let [nx, ny, _] = self.blocks;
        [i % nx, i / nx % ny, i / nx / ny]
    }

    fn block_index(&self, [x, y, z]: [usize; 3]) -> usize {
        x + self.blocks[0] * (y + self.blocks[1] * z)
    }
}

/// Index of a point (or cell) within its block.
fn within([x, y, z]: [usize; 3]) -> usize {
    x + BLOCK * (y + BLOCK * z)
}

fn padded([x, y, z]: [usize; 3]) -> usize {
    x + PAD * (y + PAD * z)
}

/// Every `[x, y, z]` with each part in its range, x fastest.
fn every(range: [std::ops::Range<usize>; 3]) -> impl Iterator<Item = [usize; 3]> {
    let [xs, ys, zs] = range;
    zs.flat_map(move |z| {
        let xs = xs.clone();
        ys.clone()
            .flat_map(move |y| xs.clone().map(move |x| [x, y, z]))
    })
}

enum Block<'a> {
    /// The surface doesn't come near: every point is on the same side, and
    /// that's all the mesher needs to know.
    Far(f32),
    Near {
        /// What the shape comes down to around here.
        shape: Local<'a>,
        values: Box<[f32]>,
    },
}

/// Sample the field on the grid, skipping regions that are provably far from
/// the surface (their points only need the right sign, never a crossing).
fn sample<'a>(shape: &'a Node, g: &Grid, stop: Stop) -> Vec<Block<'a>> {
    let whole = Local::Whole(shape);
    (0..g.block_count())
        .into_par_iter()
        .map(|i| {
            if stop() {
                return Block::Far(f32::INFINITY);
            }
            let from = g.block_at(i).map(|b| b * BLOCK);
            // Reach across to the next blocks, for the edges that lead there.
            let r = BLOCK as f32 * 0.5 * g.voxel;
            let centre = g.point(from) + r;
            let r = (r + g.voxel * STEP) * 3f32.sqrt();
            let (shape, range) = whole.near(centre, r);
            if let Some(d) = far(range, r + 1.5 * g.voxel) {
                return Block::Far(d);
            }
            // Points past the end of the grid count as outside.
            let mut values = vec![f32::INFINITY; BLOCK_POINTS].into_boxed_slice();
            for half in every([0..2, 0..2, 0..2]) {
                fill(
                    &shape,
                    g,
                    from,
                    half.map(|h| h * BLOCK / 2),
                    BLOCK / 2,
                    &mut values,
                );
            }
            Block::Near { shape, values }
        })
        .collect()
}

/// Points of a grid, and which of them passed a test, x fastest.
pub(crate) struct GridPoints {
    pub origin: Vec3,
    pub spacing: f32,
    pub dims: [usize; 3],
    pub hits: Vec<bool>,
}

/// Test the distance to a shape on a grid of its own. Well away from the surface
/// it's only a rough one, but over two steps. The spacing grows if there would be
/// more than `max_points` otherwise. The outermost points are always outside.
pub(crate) fn grid_points(
    shape: &Node,
    spacing: f32,
    max_points: usize,
    test: impl Fn(f32) -> bool + Sync,
) -> GridPoints {
    let g = Grid::fit(
        shape,
        MeshSettings {
            voxel: spacing,
            max_points,
            ..Default::default()
        },
    );
    let blocks = sample(shape, &g, &|| false);
    let [nx, ny, nz] = g.dims;
    let test = &test;
    let hits = (0..ny * nz)
        .into_par_iter()
        .flat_map_iter(|row| {
            let (g, blocks) = (&g, &blocks);
            (0..nx).map(move |x| {
                let q = [x, row % ny, row / ny];
                let d = match &blocks[g.block_index(q.map(|i| i / BLOCK))] {
                    Block::Far(d) => *d,
                    Block::Near { values, .. } => values[within(q.map(|i| i % BLOCK))],
                };
                test(d)
            })
        })
        .collect();
    GridPoints {
        origin: g.origin,
        spacing: g.voxel,
        dims: g.dims,
        hits,
    }
}

/// Far outside or deep inside: every point within `margin` has the same sign.
fn far((lo, hi): (f32, f32), margin: f32) -> Option<f32> {
    if lo > margin {
        Some(lo)
    } else if hi < -margin {
        Some(hi)
    } else {
        None
    }
}

/// Fill in the cube of `size` points at `at` within the block at `from`.
fn fill(
    shape: &Local,
    g: &Grid,
    from: [usize; 3],
    at: [usize; 3],
    size: usize,
    values: &mut [f32],
) {
    let start: [usize; 3] = std::array::from_fn(|i| from[i] + at[i]);
    if (0..3).any(|i| start[i] >= g.dims[i]) {
        return;
    }
    let inner = std::array::from_fn(|i| at[i]..at[i] + size.min(g.dims[i] - start[i]));
    let r = (size - 1) as f32 * 0.5 * g.voxel;
    let centre = g.point(start) + r;
    let r = r * 3f32.sqrt();
    let margin = r + 1.5 * g.voxel;
    if size > LEAF {
        let (shape, range) = shape.near(centre, r);
        match far(range, margin) {
            Some(d) => every(inner).for_each(|q| values[within(q)] = d),
            None => {
                let half = size / 2;
                for o in every([0..2, 0..2, 0..2]) {
                    let at = std::array::from_fn(|i| at[i] + o[i] * half);
                    fill(&shape, g, from, at, half, values);
                }
            }
        }
        return;
    }
    for q in every(inner) {
        let p = g.point(std::array::from_fn(|i| from[i] + q[i]));
        values[within(q)] = shape.eval(p);
    }
}

/// How far outside its cell a vertex may go, in voxels.
const OVERREACH: f32 = 1.0;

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
/// Corners at the ends of each edge, four along each axis in turn.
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

/// Tells apart the surfaces that pass through one cell, by which of its corners
/// are inside (a bit each). Gives how many there are, and which one each of the
/// cell's edges meets, two bits per edge.
///
/// With a vertex of its own for each, surfaces that nearly touch don't get
/// stuck together, which would leave spikes and gaps between them.
fn sheets(inside: u8) -> (u8, u32) {
    static TABLE: OnceLock<Vec<(u8, u32)>> = OnceLock::new();
    TABLE.get_or_init(|| (0..=255).map(trace_sheets).collect())[inside as usize]
}

fn trace_sheets(corners: u8) -> (u8, u32) {
    let inside = |c: usize| corners >> c & 1 == 1;
    let edge = |a: usize, b: usize| {
        let ends = [a.min(b), a.max(b)];
        EDGES.iter().position(|e| *e == ends).expect("an edge")
    };
    // Edges with the same label meet the same surface.
    let mut label: [usize; 12] = std::array::from_fn(|e| e);
    let mut join = |a: usize, b: usize| {
        let (from, to) = (label[a], label[b]);
        label
            .iter_mut()
            .filter(|l| **l == from)
            .for_each(|l| *l = to);
    };
    for axis in 0..3 {
        let (u, v) = (1 << ((axis + 1) % 3), 1 << ((axis + 2) % 3));
        for side in [0, 1 << axis] {
            // The corners round one face, and its edges, each from its corner.
            let round = [side, side + u, side + u + v, side + v];
            let edges: [usize; 4] = std::array::from_fn(|k| edge(round[k], round[(k + 1) % 4]));
            let crossed: Vec<usize> = (0..4)
                .filter(|&k| inside(round[k]) != inside(round[(k + 1) % 4]))
                .collect();
            match crossed[..] {
                [a, b] => join(edges[a], edges[b]),
                // Opposite corners are inside: keep them joined, so nothing
                // comes loose, and go round each outside corner.
                [_, _, _, _] => (0..4)
                    .filter(|&k| !inside(round[k]))
                    .for_each(|k| join(edges[k], edges[(k + 3) % 4])),
                _ => {}
            }
        }
    }
    let mut found: Vec<usize> = Vec::new();
    let mut which = 0;
    for (e, [a, b]) in EDGES.into_iter().enumerate() {
        if inside(a) == inside(b) {
            continue;
        }
        let n = found.iter().position(|l| *l == label[e]);
        let n = n.unwrap_or_else(|| {
            found.push(label[e]);
            found.len() - 1
        });
        which |= (n as u32) << (2 * e);
    }
    (found.len() as u8, which)
}

/// Where along a crossed edge the surface is, 0 to 1.
fn crossing(a: f32, b: f32) -> f32 {
    a / (a - b)
}

/// Where the surface crosses a grid edge.
#[derive(Clone, Copy)]
struct Cross {
    /// Three per point of the block, one for each axis.
    key: u16,
    /// How far along the edge, 0 to 1.
    along: f32,
    normal: Vec3,
}

/// Every crossed grid edge that starts in one block, in order of their keys.
type Normals = Vec<Cross>;

/// One block's share of the vertices.
#[derive(Default)]
struct Patch {
    /// Cells with a vertex, in order.
    cells: Vec<u16>,
    /// The first vertex of each cell, and which one after that belongs to
    /// each of its edges: see [`sheets`].
    first: Vec<(u32, u32)>,
    vertices: Vec<Vec3>,
}

fn surface_nets(
    g: &Grid,
    blocks: &mut [Block],
    sharp: bool,
    min_tip: f32,
    stop: Stop,
) -> Option<Mesh> {
    // Only blocks where something changes sign take part.
    let mut active = active_blocks(g, blocks);

    // 1. The surface normal at every crossed grid edge. Up to four cells share
    // an edge, so these are worked out once, up front.
    let mut normals: Vec<Normals> = if sharp || min_tip > 0.0 {
        active
            .par_iter()
            .map(|(i, v)| match &blocks[*i] {
                Block::Near { shape, .. } if !stop() => {
                    edge_normals(g, shape, None, g.block_at(*i), v)
                }
                _ => Vec::new(),
            })
            .collect()
    } else {
        Vec::new()
    };
    if stop() {
        return None;
    }
    let cuts = (min_tip > 0.0)
        .then(|| find_cuts(g, blocks, &active, &normals, min_tip))
        .flatten();
    // Whether anything is cut in each block.
    let mut is_cut = vec![false; blocks.len()];
    if let Some(cuts) = &cuts {
        cut_blocks(g, blocks, cuts, &mut is_cut);
        let mut old: Vec<Normals> = vec![Vec::new(); blocks.len()];
        for ((i, _), n) in active.iter().zip(normals) {
            old[*i] = n;
        }
        active = active_blocks(g, blocks);
        normals = active
            .par_iter()
            .map(|(i, v)| match &blocks[*i] {
                Block::Near { shape, .. } if !stop() => {
                    edge_normals(g, shape, Some((cuts, &old[*i])), g.block_at(*i), v)
                }
                _ => Vec::new(),
            })
            .collect();
    }
    if stop() {
        return None;
    }
    // The shape in a block after cutting.
    let blocks = &*blocks;
    let shape_in = |i: usize| match &blocks[i] {
        Block::Near { shape, .. } => Some(Cut {
            shape,
            cuts: cuts.as_ref().filter(|_| is_cut[i]),
        }),
        Block::Far(_) => None,
    };
    let mut slot = vec![usize::MAX; blocks.len()];
    for (k, (i, _)) in active.iter().enumerate() {
        slot[*i] = k;
    }

    // 2. A vertex in every cell for each surface that crosses it.
    let patches: Vec<Patch> = active
        .par_iter()
        .map(|(i, v)| {
            if stop() {
                return Patch::default();
            }
            let at = g.block_at(*i);
            // Normals of this block and those after it, by corner.
            let near = CORNERS.map(|o| {
                let b: [usize; 3] = std::array::from_fn(|k| at[k] + o[k]);
                let k = (0..3)
                    .all(|k| b[k] < g.blocks[k])
                    .then(|| slot[g.block_index(b)])?;
                normals.get(k).map(Vec::as_slice)
            });
            place_vertices(g, at, v, sharp.then_some(&near), shape_in(*i))
        })
        .collect();

    if stop() {
        return None;
    }
    let mut starts = Vec::with_capacity(patches.len());
    let mut total = 0;
    for p in &patches {
        starts.push(total);
        total += p.vertices.len();
    }
    let mut vertices = Vec::with_capacity(total);
    for p in &patches {
        vertices.extend_from_slice(&p.vertices);
    }

    // 3. A quad around every crossed grid edge, wound so normals face outward.
    let vertex = |cell: [usize; 3], edge: usize| -> u32 {
        let k = slot[g.block_index(cell.map(|c| c / BLOCK))];
        let key = within(cell.map(|c| c % BLOCK)) as u16;
        let n = patches[k].cells.binary_search(&key);
        let n = n.expect("a crossed edge has vertices around it");
        let (first, which) = patches[k].first[n];
        starts[k] as u32 + first + (which >> (2 * edge) & 3)
    };
    let quads: Vec<Vec<[u32; 3]>> = active
        .par_iter()
        .map(|(i, v)| {
            let mut out = Vec::new();
            if stop() {
                return out;
            }
            let from = g.block_at(*i).map(|b| b * BLOCK);
            let shape = shape_in(*i).filter(|_| sharp);
            crossed_edges(g, from, v, |q, axis, d0, _| {
                let [x, y, z] = std::array::from_fn(|k| from[k] + q[k]);
                // Cells all the way round, except at the border of the grid.
                let inner = |c: usize, k: usize| c > 0 && c < g.dims[k] - 1;
                let around = match axis {
                    0 if inner(y, 1) && inner(z, 2) => {
                        [[x, y - 1, z - 1], [x, y, z - 1], [x, y, z], [x, y - 1, z]]
                    }
                    1 if inner(x, 0) && inner(z, 2) => {
                        [[x - 1, y, z - 1], [x - 1, y, z], [x, y, z], [x, y, z - 1]]
                    }
                    2 if inner(x, 0) && inner(y, 1) => {
                        [[x - 1, y - 1, z], [x, y - 1, z], [x, y, z], [x - 1, y, z]]
                    }
                    _ => return,
                };
                // Which edge of each cell this is, in the order of `EDGES`.
                let (u, w) = [(1, 2), (0, 2), (0, 1)][axis];
                let mut c = around.map(|cell| {
                    let over = |k: usize| from[k] + q[k] - cell[k];
                    vertex(cell, 4 * axis + over(u) + 2 * over(w))
                });
                if d0 >= 0.0 {
                    c.reverse();
                }
                let p = c.map(|i| vertices[i as usize]);
                if first_diagonal(&p, shape.as_ref(), g.voxel) {
                    out.push([c[0], c[1], c[2]]);
                    out.push([c[0], c[2], c[3]]);
                } else {
                    out.push([c[0], c[1], c[3]]);
                    out.push([c[1], c[2], c[3]]);
                }
            });
            out
        })
        .collect();

    if stop() {
        return None;
    }
    Some(Mesh {
        vertices,
        triangles: quads.concat(),
    })
}

/// Whether to split a quad from corner 0 to 2 rather than from 1 to 3.
fn first_diagonal(p: &[Vec3; 4], shape: Option<&Cut>, voxel: f32) -> bool {
    let mid = [p[0].midpoint(p[2]), p[1].midpoint(p[3])];
    if let Some(shape) = shape
        && mid[0].distance_squared(mid[1]) > (0.1 * voxel).powi(2)
    {
        // The quad is bent. Along a hard edge, only one way follows the edge;
        // the other cuts a notch in it or bridges it with a tooth.
        let [a, b] = mid.map(|m| shape.eval(m).abs());
        if (a - b).abs() > 0.01 * voxel {
            return a < b;
        }
    }
    // Otherwise along the shorter diagonal.
    p[0].distance_squared(p[2]) <= p[1].distance_squared(p[3])
}

/// The blocks the surface passes through, with their values.
fn active_blocks(g: &Grid, blocks: &[Block]) -> Vec<(usize, Box<[f32]>)> {
    (0..blocks.len())
        .into_par_iter()
        .filter_map(|i| Some((i, gather(g, blocks, i)?)))
        .collect()
}

/// A shape after trimming what's too thin.
struct Cut<'a, 'b> {
    shape: &'a Local<'b>,
    cuts: Option<&'a Cuts>,
}

impl Cut<'_, '_> {
    fn eval(&self, p: Vec3) -> f32 {
        let d = self.shape.eval(p);
        self.cuts.map_or(d, |c| c.apply(p, d))
    }
}

/// What's too thin to print.
fn find_cuts(
    g: &Grid,
    blocks: &[Block],
    active: &[(usize, Box<[f32]>)],
    normals: &[Normals],
    width: f32,
) -> Option<Cuts> {
    let surface: Vec<Vec<Crossing>> = active
        .par_iter()
        .zip(normals)
        .map(|((i, v), normals)| {
            let from = g.block_at(*i).map(|b| b * BLOCK);
            let mut normals = normals.iter();
            let mut out = Vec::with_capacity(normals.len());
            crossed_edges(g, from, v, |q, axis, _, _| {
                let mut at = g.point(std::array::from_fn(|k| from[k] + q[k]));
                let x = normals.next().expect("one for every crossed edge");
                at[axis] += x.along * g.voxel;
                out.push(Crossing {
                    at,
                    normal: x.normal,
                });
            });
            out
        })
        .collect();
    blunt::blunt(&Sampled { g, blocks }, &surface.concat(), width)
}

/// Cut the samples, and mark the blocks where something changes.
fn cut_blocks(g: &Grid, blocks: &mut [Block], cuts: &Cuts, is_cut: &mut [bool]) {
    // Nothing solid touches the border of the grid.
    let cells: Vec<[usize; 3]> = cuts
        .cells()
        .map(|cell| cell.map(|c| c as usize))
        .filter(|cell| cell.iter().all(|c| *c > 0))
        .collect();
    let place = |p: [usize; 3]| {
        (
            g.block_index(p.map(|c| c / BLOCK)),
            within(p.map(|c| c % BLOCK)),
        )
    };
    let after: Vec<Option<f32>> = cells
        .par_iter()
        .with_min_len(256)
        .map(|&p| {
            let (i, at) = place(p);
            let Block::Near { values, .. } = &blocks[i] else {
                return None;
            };
            let d = cuts.apply(g.point(p), values[at]);
            (d != values[at]).then_some(d)
        })
        .collect();
    for (p, d) in cells.into_iter().zip(after) {
        let (i, at) = place(p);
        is_cut[i] = true;
        // Edges that end here can start in the block before.
        for k in 0..3 {
            let mut before = p;
            before[k] -= 1;
            is_cut[place(before).0] = true;
        }
        if let (Block::Near { values, .. }, Some(d)) = (&mut blocks[i], d) {
            values[at] = d;
        }
    }
}

struct Sampled<'a, 'b> {
    g: &'a Grid,
    blocks: &'a [Block<'b>],
}

impl Samples for Sampled<'_, '_> {
    fn voxel(&self) -> f32 {
        self.g.voxel
    }

    fn dims(&self) -> [usize; 3] {
        self.g.dims
    }

    fn position(&self, p: blunt::Point) -> Vec3 {
        self.g.origin + Vec3::from_array(p.map(|c| c as f32)) * self.g.voxel
    }

    fn value(&self, p: blunt::Point) -> f32 {
        if (0..3).any(|k| p[k] < 0 || p[k] as usize >= self.g.dims[k]) {
            return f32::INFINITY;
        }
        let p = p.map(|c| c as usize);
        match &self.blocks[self.g.block_index(p.map(|c| c / BLOCK))] {
            Block::Far(d) => *d,
            Block::Near { values, .. } => values[within(p.map(|c| c % BLOCK))],
        }
    }
}

/// Values at the points of a block and the first ones of the next, or `None`
/// if they all have the same sign.
fn gather(g: &Grid, blocks: &[Block], i: usize) -> Option<Box<[f32]>> {
    let at = g.block_at(i);
    let around = CORNERS.map(|o| {
        let b: [usize; 3] = std::array::from_fn(|k| at[k] + o[k]);
        (0..3)
            .all(|k| b[k] < g.blocks[k])
            .then(|| &blocks[g.block_index(b)])
    });
    let side = |b: &Option<&Block>| match b {
        None => Some(false),
        Some(Block::Far(d)) => Some(*d < 0.0),
        Some(Block::Near { .. }) => None,
    };
    let first = side(&around[0]);
    if first.is_some() && around.iter().all(|b| side(b) == first) {
        return None;
    }
    let mut out = vec![f32::INFINITY; PAD * PAD * PAD].into_boxed_slice();
    let span = |o: usize| if o == 0 { 0..BLOCK } else { BLOCK..PAD };
    for (o, block) in CORNERS.iter().zip(around) {
        for q in every(o.map(span)) {
            out[padded(q)] = match block {
                None => f32::INFINITY,
                Some(Block::Far(d)) => *d,
                Some(Block::Near { values, .. }) => values[within(q.map(|c| c % BLOCK))],
            };
        }
    }
    let inside = out[0] < 0.0;
    out.iter().any(|d| (*d < 0.0) != inside).then_some(out)
}

/// Call `f` with the start (within the block), axis and end values of every
/// crossed grid edge that starts in the block, in order of their keys.
fn crossed_edges(
    g: &Grid,
    from: [usize; 3],
    v: &[f32],
    mut f: impl FnMut([usize; 3], usize, f32, f32),
) {
    for q in every(std::array::from_fn(|k| 0..BLOCK.min(g.dims[k] - from[k]))) {
        let i = padded(q);
        let d0 = v[i];
        for (axis, step) in [1, PAD, PAD * PAD].into_iter().enumerate() {
            let d1 = v[i + step];
            if (d0 < 0.0) != (d1 < 0.0) && from[axis] + q[axis] + 1 < g.dims[axis] {
                f(q, axis, d0, d1);
            }
        }
    }
}

/// How far from a crossing to look for the surface normal, in voxels. Next to
/// a hard edge, looking further would mix up the faces on either side.
const STEP: f32 = 0.02;

/// [`crossing`], but also right next to a hard edge, where the distances don't
/// change evenly. Starts from a first try and the distance there.
fn find_crossing(
    d0: f32,
    d1: f32,
    first: (f32, f32),
    eval: impl Fn(f32) -> f32,
    close: f32,
) -> f32 {
    let (mut a, mut b) = ((0.0, d0), (1.0, d1));
    let (mut t, mut d) = first;
    for _ in 0..4 {
        if (d < 0.0) == (a.1 < 0.0) {
            a = (t, d);
        } else {
            b = (t, d);
        }
        t = a.0 + (b.0 - a.0) * crossing(a.1, b.1);
        d = eval(t);
        if d.abs() < close {
            break;
        }
    }
    t
}

/// `cuts` comes with what this gave before cutting, to use again elsewhere.
fn edge_normals(
    g: &Grid,
    shape: &Local,
    cuts: Option<(&Cuts, &[Cross])>,
    block: [usize; 3],
    v: &[f32],
) -> Normals {
    /// Side of the regions to cut the shape down to.
    const PART: usize = 4;
    const PARTS: usize = BLOCK / PART;
    let from = block.map(|b| b * BLOCK);
    let mut parts: Vec<Option<Local>> = vec![None; PARTS * PARTS * PARTS];
    let mut out = Vec::new();
    crossed_edges(g, from, v, |q, axis, d0, d1| {
        let key = (within(q) * 3 + axis) as u16;
        if let Some((cuts, before)) = cuts
            && let Ok(k) = before.binary_search_by_key(&key, |x| x.key)
        {
            let mut p = g.point(std::array::from_fn(|k| from[k] + q[k]));
            p[axis] += before[k].along * g.voxel;
            if !cuts.reaches(p) {
                out.push(before[k]);
                return;
            }
        }
        let part = q.map(|c| c / PART);
        let local = parts[part[0] + PARTS * (part[1] + PARTS * part[2])].get_or_insert_with(|| {
            let r = PART as f32 * 0.5 * g.voxel;
            let corner = g.point(std::array::from_fn(|k| from[k] + part[k] * PART));
            shape.near(corner + r, (r + g.voxel * STEP) * 3f32.sqrt()).0
        });
        let local = &Cut {
            shape: local,
            cuts: cuts.map(|c| c.0),
        };
        let start = g.point(std::array::from_fn(|k| from[k] + q[k]));
        let at = |along: f32| {
            let mut p = start;
            p[axis] += along * g.voxel;
            p
        };
        let mut along = crossing(d0, d1);
        let (mut normal, d) = probe(local, at(along), g.voxel * STEP);
        if d.abs() > 0.03 * g.voxel {
            along = find_crossing(d0, d1, (along, d), |t| local.eval(at(t)), 0.01 * g.voxel);
            normal = probe(local, at(along), g.voxel * STEP).0;
        }
        out.push(Cross { key, along, normal });
    });
    out
}

/// Which way the surface faces at `p` (zero if there's no telling), and about
/// how far off it is.
fn probe(shape: &Cut, p: Vec3, h: f32) -> (Vec3, f32) {
    // Tetrahedral finite differences: 4 evaluations.
    let k = [
        Vec3::new(1.0, -1.0, -1.0),
        Vec3::new(-1.0, -1.0, 1.0),
        Vec3::new(-1.0, 1.0, -1.0),
        Vec3::new(1.0, 1.0, 1.0),
    ];
    let d = k.map(|k| shape.eval(p + k * h));
    let grad: Vec3 = k.iter().zip(d).map(|(&k, d)| k * d).sum();
    (grad.normalize_or_zero(), d.iter().sum::<f32>() * 0.25)
}

/// A vertex for every cell of a block that the surface passes through. With
/// `normals`, hard edges stay sharp.
fn place_vertices(
    g: &Grid,
    block: [usize; 3],
    v: &[f32],
    normals: Option<&[Option<&[Cross]>; 8]>,
    shape: Option<Cut>,
) -> Patch {
    let from = block.map(|b| b * BLOCK);
    let steps = CORNERS.map(padded);
    let mut out = Patch::default();
    // The last points of the grid have no cell after them.
    for q in every(std::array::from_fn(|k| {
        0..BLOCK.min((g.dims[k] - 1).saturating_sub(from[k]))
    })) {
        let i = padded(q);
        let c = steps.map(|s| v[i + s]);
        let inside = (0..8).fold(0, |all, i| all | ((c[i] < 0.0) as u8) << i);
        if inside == 0 || inside == 255 {
            continue;
        }
        let (count, which) = sheets(inside);
        out.cells.push(within(q) as u16);
        out.first.push((out.vertices.len() as u32, which));
        let mut all = [[(Vec3::ZERO, Vec3::ZERO); 12]; 4];
        let mut sizes = [0; 4];
        for (e, [a, b]) in EDGES.into_iter().enumerate() {
            if (c[a] < 0.0) == (c[b] < 0.0) {
                continue;
            }
            let axis = e / 4;
            let mut at = Vec3::from_array(CORNERS[a].map(|u| u as f32));
            at[axis] = crossing(c[a], c[b]);
            let exact = normals.and_then(|near| {
                let start: [usize; 3] = std::array::from_fn(|k| q[k] + CORNERS[a][k]);
                let over = start.map(|s| s / BLOCK);
                let list = near[over[0] + 2 * over[1] + 4 * over[2]]?;
                let key = (within(start.map(|s| s % BLOCK)) * 3 + axis) as u16;
                let k = list.binary_search_by_key(&key, |x| x.key).ok()?;
                Some(list[k])
            });
            if let Some(x) = exact {
                at[axis] = x.along;
            }
            let sheet = (which >> (2 * e) & 3) as usize;
            all[sheet][sizes[sheet]] = (at, exact.map_or(Vec3::ZERO, |x| x.normal));
            sizes[sheet] += 1;
        }
        for (crossings, &n) in all.iter().zip(&sizes[..count as usize]) {
            let crossings = &crossings[..n];
            let mass = crossings.iter().map(|c| c.0).sum::<Vec3>() / n as f32;
            let origin = g.point(std::array::from_fn(|k| from[k] + q[k]));
            let local = match normals {
                Some(_) => {
                    let corner = dual_contour(crossings, mass);
                    let first = crossings[0].1;
                    match &shape {
                        // Where the surface is about flat this is always right.
                        Some(shape) if crossings.iter().any(|c| c.1.dot(first) < 0.8) => {
                            settle(shape, g.voxel, origin, corner, mass)
                        }
                        _ => corner.clamp(Vec3::ZERO, Vec3::ONE),
                    }
                }
                None => mass,
            };
            out.vertices.push(origin + local * g.voxel);
        }
    }
    out
}

/// Make sure the vertex for a cell, supposedly at a hard edge or corner, is
/// really on the surface. All in units of the cell.
fn settle(shape: &Cut, voxel: f32, origin: Vec3, corner: Vec3, mass: Vec3) -> Vec3 {
    let eval = |x: Vec3| shape.eval(origin + x * voxel) / voxel;
    // A narrow edge can slip through the next cell without crossing any of its
    // grid edges. If it's really there, reach out to it; stopping short would
    // leave a notch.
    let there = |x: Vec3| {
        let over = x.distance(x.clamp(Vec3::ZERO, Vec3::ONE));
        over < OVERREACH && eval(x).abs() < 0.05
    };
    if there(corner) {
        return corner;
    }
    // More than one edge can share a cell. What suits them all can lie well off
    // each, and stick out as a tooth. So only go towards it as far as the
    // surface lets us.
    let way = corner - mass;
    let far = way.abs().max_element().max(1.0);
    let (mut from, mut to) = (mass, mass + way / far);
    let side = eval(mass) < 0.0;
    if (eval(to) < 0.0) == side {
        return to.clamp(Vec3::ZERO, Vec3::ONE);
    }
    for _ in 0..5 {
        let x = from.midpoint(to);
        if (eval(x) < 0.0) == side {
            from = x;
        } else {
            to = x;
        }
    }
    from.midpoint(to)
}

/// Dual contouring: put the vertex where the planes through each edge
/// crossing (with the surface normal there) best meet, so corners and edges
/// are reproduced. Works in cell-local units (0..1); falls back towards the
/// mass point along directions the planes don't pin down.
fn dual_contour(crossings: &[(Vec3, Vec3)], mass: Vec3) -> Vec3 {
    let mut ata = [[0.0f32; 3]; 3];
    let mut atb = Vec3::ZERO;
    for &(c, n) in crossings {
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
    mass + x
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
    use crate::section::Profile;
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

    fn slab(min: Vec3, max: Vec3) -> Node {
        let size = max - min;
        Node::Extrusion {
            profile: Profile::Rect {
                width: size.x,
                depth: size.y,
                corner_radius: 0.0,
            },
            offset: min.midpoint(max).truncate(),
            rotation: 0.0,
            z0: min.z,
            z1: max.z,
        }
    }

    /// A pointed cone, base at the origin.
    fn spike(height: f32) -> Node {
        Node::Capsule {
            a: Vec3::ZERO,
            b: Vec3::Z * height,
            ra: 4.0,
            rb: 0.01,
        }
    }

    fn mesh(shape: &Node, min_tip: f32) -> Mesh {
        let settings = MeshSettings {
            voxel: 0.5,
            min_tip,
            ..Default::default()
        };
        mesh_sdf(shape, settings).mesh
    }

    #[test]
    fn hard_edges_have_no_teeth() {
        // Turned, so its edges run across the grid at an angle.
        let turned = Node::Extrusion {
            profile: Profile::Rect {
                width: 20.0,
                depth: 14.0,
                corner_radius: 0.0,
            },
            offset: glam::Vec2::ZERO,
            rotation: 0.4,
            z0: 0.0,
            z1: 10.0,
        };
        let m = mesh(&turned, 0.0);
        assert!(m.is_watertight());
        for t in &m.triangles {
            let middle = t.iter().map(|i| m.vertices[*i as usize]).sum::<Vec3>() / 3.0;
            let off = turned.eval(middle).abs();
            assert!(off < 0.05, "{off} mm off at {middle}");
        }
    }

    #[test]
    fn nearly_touching_surfaces_stay_apart() {
        // Corner to corner, a hair apart: this used to pinch.
        let a = slab(Vec3::ZERO, Vec3::splat(5.0));
        let b = slab(Vec3::new(5.1, 5.1, 0.0), Vec3::new(10.0, 10.0, 5.0));
        assert_eq!(mesh(&Node::union(vec![a, b]), 0.0).bad_edges(), 0);
    }

    #[test]
    fn every_crossed_edge_has_a_sheet() {
        for inside in 0..=255u8 {
            let (n, which) = sheets(inside);
            assert!(n <= 4);
            for (e, [a, b]) in EDGES.into_iter().enumerate() {
                if (inside >> a & 1) != (inside >> b & 1) {
                    assert!((which >> (2 * e) & 3) < n as u32);
                }
            }
        }
    }

    #[test]
    fn spikes_are_blunted() {
        let top = |min_tip| mesh(&spike(30.0), min_tip).bounds().max.z;
        let (sharp, blunt) = (top(0.0), top(1.5));
        // It's 1.5 mm across about 5.6 mm below the point.
        assert!(sharp > 27.0, "{sharp}");
        assert!((22.0..26.0).contains(&blunt), "{blunt}");
    }

    #[test]
    fn square_corners_stay_sharp() {
        let cube = slab(Vec3::ZERO, Vec3::splat(12.0));
        let (sharp, blunt) = (mesh(&cube, 0.0), mesh(&cube, 1.5));
        assert!(sharp.vertices == blunt.vertices, "something was cut");
    }

    #[test]
    fn thin_struts_that_join_parts_stay() {
        let parts = vec![
            slab(Vec3::ZERO, Vec3::splat(8.0)),
            slab(Vec3::new(20.0, 0.0, 0.0), Vec3::new(28.0, 8.0, 8.0)),
            slab(Vec3::new(7.0, 3.5, 3.5), Vec3::new(21.0, 4.5, 4.5)),
        ];
        let m = mesh(&Node::union(parts), 1.5);
        assert_eq!(m.components(), 1);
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
    fn bad_edges_are_counted() {
        let mut m = sphere_mesh(1.0);
        assert_eq!(m.bad_edges(), 0);
        // A hole leaves its three neighbours without a partner.
        let t = m.triangles.pop().unwrap();
        assert_eq!(m.bad_edges(), 3);
        // Put back the wrong way round, it doubles their edges.
        m.triangles.push([t[0], t[2], t[1]]);
        assert_eq!(m.bad_edges(), 3);
        // Listed twice, both directions of all three are wrong.
        m.triangles.pop();
        m.triangles.extend([t, t]);
        assert_eq!(m.bad_edges(), 6);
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
        assert_eq!(m.remove_crumbs(0.01), (1, 1));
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
                min_tip: 0.0,
                voxel: 0.1,
                max_points: 64 * 64 * 64,
                sharp: false,
            },
        );
        assert!(out.voxel > 3.0);
        assert!(out.mesh.is_watertight());
    }
}
