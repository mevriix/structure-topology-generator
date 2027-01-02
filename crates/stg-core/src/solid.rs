//! A solid described by triangles, as read from a file, with quick distances.
//!
//! [`Solid::new`] first puts right what's commonly wrong with such files: loose
//! corners, faces that look the wrong way, holes, and parts pushed into each
//! other. Distances near the surface are exact, by looking for the closest
//! triangle; further off they come from a coarse grid.

use std::fmt;

use glam::Vec3;
use rayon::prelude::*;

use crate::Mesh;
use crate::depth::Distances;
use crate::mesh::{GridPoints, MeshSettings, mesh_sdf};
use crate::sdf::{Aabb, Node};

/// Triangles in each of the smallest groups.
const LEAF: usize = 4;
/// Steps of the distance grid along the longest side.
const STEPS: f32 = 96.0;
/// Detail left along the longest side when a shape has to be made anew.
const REMADE: f32 = 320.0;
/// The same where every point needs looking at, as there's no telling where the
/// surface is.
const REMADE_OPEN: f32 = 180.0;
/// How many spots to look at for overlaps.
const TRIES: usize = 4000;

/// What was wrong with a file, and was put right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Repairs {
    /// Holes that were closed.
    pub holes: usize,
    /// It was made anew from scratch, as parts of it overlapped or didn't fit
    /// together. Details smaller than about 1/300 of its size are lost.
    pub remade: bool,
}

pub struct Solid {
    mesh: Mesh,
    tree: Tree,
    /// Which way is out at each corner, and across each edge of each triangle.
    corner_out: Vec<Vec3>,
    edge_out: Vec<[Vec3; 3]>,
    grid: Grid,
    bounds: Aabb,
    pub repairs: Repairs,
}

impl fmt::Debug for Solid {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Solid({} triangles)", self.mesh.triangles.len())
    }
}

/// Signed distances on a grid.
struct Grid {
    origin: Vec3,
    step: f32,
    dims: [usize; 3],
    values: Vec<f32>,
}

impl Solid {
    pub fn new(mesh: Mesh) -> Result<Self, String> {
        let mut repairs = Repairs::default();
        let mut mesh = weld(mesh);
        let size = mesh.bounds().size();
        if size.min_element() <= size.max_element() * 1e-4 {
            return Err("it is flat, with no inside".into());
        }
        align(&mut mesh);
        repairs.holes = close_holes(&mut mesh);
        if mesh.volume() < 0.0 {
            mesh.triangles.iter_mut().for_each(|t| t.swap(1, 2));
        }
        // A few edges where surfaces touch do no harm.
        let open = !is_closed(&mesh);
        let messy = open || mesh.bad_edges() * 2000 > mesh.triangles.len();
        let soup = Soup::new(mesh, open);
        if messy || soup.overlaps() {
            repairs.remade = true;
            mesh = soup.remake()?;
        } else {
            mesh = soup.mesh;
        }
        if mesh.volume() <= 0.0 {
            return Err("it has no inside".into());
        }

        let tree = Tree::new(&mesh);
        let (corner_out, edge_out) = outward(&mesh);
        let bounds = mesh.bounds();
        let step = bounds.size().max_element() / STEPS;
        let origin = bounds.min - 4.0 * step;
        let dims = (bounds.size() / step).ceil().to_array();
        let mut solid = Self {
            mesh,
            tree,
            corner_out,
            edge_out,
            grid: Grid {
                origin,
                step,
                dims: dims.map(|n| n as usize + 9),
                values: Vec::new(),
            },
            bounds,
            repairs,
        };
        let [nx, ny, nz] = solid.grid.dims;
        let rows = (0..ny * nz).into_par_iter().flat_map_iter(|row| {
            // Each is within a step of the one before.
            let mut last = f32::INFINITY;
            let solid = &solid;
            (0..nx).map(move |x| {
                let at = Vec3::new(x as f32, (row % ny) as f32, (row / ny) as f32);
                let d = solid.exact(origin + at * step, last + step * 1.01);
                last = d.abs();
                d
            })
        });
        solid.grid.values = rows.collect();
        Ok(solid)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    pub fn mesh(&self) -> &Mesh {
        &self.mesh
    }

    /// How far each spot is from parts too thin for a ball of `radius`, or of
    /// half the largest that fits anywhere if that's smaller. Also gives the
    /// radius that was used.
    pub(crate) fn thin(&self, radius: f32) -> (Distances, f32) {
        let g = &self.grid;
        let deepest = g.values.par_iter().copied().reduce(|| 0.0, f32::min);
        let radius = radius.min(-deepest * 0.5);
        let to = |hits: Vec<bool>| {
            Distances::from(&GridPoints {
                origin: g.origin,
                spacing: g.step,
                dims: g.dims,
                hits,
            })
        };
        let roomy = to(g.values.par_iter().map(|d| *d <= -radius).collect());
        // The balls don't reach into corners, which are 1.7 times as far off in
        // a cube.
        let thin = g.values.par_iter().zip(roomy.values());
        let thin = thin.map(|(d, far)| *d < 0.0 && *far > 1.8 * radius);
        (to(thin.collect()), radius)
    }

    /// The distance at `p`, and how far off it may be. Exact within `band` of
    /// the surface.
    pub fn eval(&self, p: Vec3, band: f32) -> (f32, f32) {
        let g = &self.grid;
        let last = Vec3::from_array(g.dims.map(|n| n as f32 - 1.001));
        let on = (p - g.origin) / g.step;
        let q = on.clamp(Vec3::ZERO, last);
        let beyond = on.distance(q) * g.step;
        let low = q.floor();
        let f = q - low;
        let [nx, ny, _] = g.dims;
        let i = low.x as usize + nx * (low.y as usize + ny * low.z as usize);
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let along = |i: usize| mix(g.values[i], g.values[i + 1], f.x);
        let across = |i: usize| mix(along(i), along(i + nx), f.y);
        let d = mix(across(i), across(i + nx * ny), f.z);
        if beyond > 0.0 {
            // Somewhere between these two.
            let (near, far) = (self.bounds.distance(p), d + g.step + beyond);
            return (near.max(d - g.step - beyond), (far - near).max(0.0));
        }
        if d.abs() > band.max(2.0 * g.step) {
            return (d, g.step);
        }
        (self.exact(p, d.abs() + g.step), 0.0)
    }

    /// The distance at `p`, which is known to be less than `within` from the
    /// surface.
    fn exact(&self, p: Vec3, within: f32) -> f32 {
        let hit = self
            .tree
            .closest(&self.mesh, p, within)
            .or_else(|| self.tree.closest(&self.mesh, p, f32::INFINITY));
        let Some((t, at, part)) = hit else {
            return f32::INFINITY;
        };
        let corners = self.mesh.triangles[t];
        let out = match part {
            Part::Face => self.mesh.face_normal(corners),
            Part::Edge(i) => self.edge_out[t][i],
            Part::Corner(i) => self.corner_out[corners[i] as usize],
        };
        let away = p - at;
        if away.dot(out) < 0.0 {
            -away.length()
        } else {
            away.length()
        }
    }
}

/// Triangles that aren't a proper solid yet.
#[derive(Clone)]
pub struct Soup {
    mesh: Mesh,
    tree: Tree,
    /// There are still gaps, so its inside can end where there's no triangle.
    open: bool,
}

impl fmt::Debug for Soup {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Soup({} triangles)", self.mesh.triangles.len())
    }
}

impl Soup {
    fn new(mesh: Mesh, open: bool) -> Self {
        Self {
            tree: Tree::new(&mesh),
            mesh,
            open,
        }
    }

    /// Whether some of the surface is buried inside.
    fn overlaps(&self) -> bool {
        let n = self.mesh.triangles.len();
        let eps = self.mesh.bounds().size().max_element() * 1e-4;
        let every = n.div_ceil(TRIES);
        let wrong = (0..n)
            .into_par_iter()
            .step_by(every)
            .filter(|&i| {
                let t = self.mesh.triangles[i];
                let [a, b, c] = t.map(|i| self.mesh.vertices[i as usize]);
                let out = self.mesh.face_normal(t) * eps;
                let middle = (a + b + c) / 3.0;
                let w = |p| self.tree.winding(&self.mesh, p);
                // Once round inside, and not at all outside.
                out != Vec3::ZERO
                    && (w(middle + out).abs() > 0.5 || (w(middle - out) - 1.0).abs() > 0.5)
            })
            .count();
        wrong * 300 > n / every
    }

    /// The outside of it all, as one clean surface.
    fn remake(self) -> Result<Mesh, String> {
        let size = self.mesh.bounds().size().max_element();
        let steps = if self.open { REMADE_OPEN } else { REMADE };
        let settings = MeshSettings {
            voxel: size / steps,
            ..Default::default()
        };
        let mut mesh = mesh_sdf(&Node::Soup(Box::new(self)), settings).mesh;
        if mesh.triangles.is_empty() {
            return Err("it has no inside".into());
        }
        mesh.remove_crumbs(1e-4);
        Ok(mesh)
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let found = self.tree.closest(&self.mesh, p, f32::INFINITY);
        let d = found.map_or(f32::INFINITY, |(_, at, _)| p.distance(at));
        if self.tree.winding(&self.mesh, p) > 0.5 {
            -d
        } else {
            d
        }
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        if self.open {
            return (f32::NEG_INFINITY, f32::INFINITY);
        }
        let d = self.eval(p);
        (d, d)
    }

    pub fn bounds(&self) -> Aabb {
        self.mesh.bounds()
    }
}

/// Joins corners in the same place, and drops triangles without an area.
fn weld(mesh: Mesh) -> Mesh {
    let b = mesh.bounds();
    let fine = 1e6 / b.size().max_element().max(1e-12);
    let mut order: Vec<([i32; 3], u32)> = mesh
        .vertices
        .par_iter()
        .enumerate()
        .map(|(i, v)| {
            (
                ((*v - b.min) * fine).round().as_ivec3().to_array(),
                i as u32,
            )
        })
        .collect();
    order.par_sort_unstable();
    let mut to = vec![0; mesh.vertices.len()];
    let mut vertices = Vec::new();
    for (i, (at, v)) in order.iter().enumerate() {
        if i == 0 || order[i - 1].0 != *at {
            vertices.push(mesh.vertices[*v as usize]);
        }
        to[*v as usize] = vertices.len() as u32 - 1;
    }
    let triangles = mesh.triangles.iter().map(|t| t.map(|i| to[i as usize]));
    Mesh {
        triangles: triangles
            .filter(|[a, b, c]| a != b && b != c && a != c)
            .collect(),
        vertices,
    }
}

/// Every edge with its triangle, as (lower corner, higher corner), sorted so
/// that the same ones are together. The flag says whether it runs downwards.
fn edges(mesh: &Mesh) -> Vec<(u32, u32, bool, u32)> {
    let mut all: Vec<_> = mesh
        .triangles
        .par_iter()
        .enumerate()
        .flat_map_iter(|(i, t)| {
            [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
                .map(|(a, b)| (a.min(b), a.max(b), a > b, i as u32))
        })
        .collect();
    all.par_sort_unstable();
    all
}

fn same_edge(a: &(u32, u32, bool, u32), b: &(u32, u32, bool, u32)) -> bool {
    (a.0, a.1) == (b.0, b.1)
}

/// Turns triangles so that neighbours look the same way, keeping the way most of
/// each connected part looks already.
fn align(mesh: &mut Mesh) {
    let all = edges(mesh);
    let pairs: Vec<(u32, u32, bool)> = all
        .chunk_by(same_edge)
        .filter(|e| e.len() == 2)
        .map(|e| (e[0].3, e[1].3, e[0].2 == e[1].2))
        .collect();
    if !pairs.iter().any(|(.., clash)| *clash) {
        return;
    }
    let n = mesh.triangles.len();
    let mut next = vec![Vec::new(); n];
    for (a, b, clash) in pairs {
        next[a as usize].push((b, clash));
        next[b as usize].push((a, clash));
    }
    let mut turn: Vec<Option<bool>> = vec![None; n];
    for start in 0..n {
        if turn[start].is_some() {
            continue;
        }
        turn[start] = Some(false);
        let mut part = vec![start as u32];
        let mut i = 0;
        while i < part.len() {
            let t = part[i] as usize;
            i += 1;
            for &(o, clash) in &next[t] {
                if turn[o as usize].is_none() {
                    turn[o as usize] = Some(turn[t] != Some(clash));
                    part.push(o);
                }
            }
        }
        let turned = part.iter().filter(|t| turn[**t as usize] == Some(true));
        let most = turned.count() * 2 > part.len();
        for t in part {
            if turn[t as usize] != Some(most) {
                mesh.triangles[t as usize].swap(1, 2);
            }
        }
    }
}

/// Fills each hole with a fan of triangles. Returns how many there were.
fn close_holes(mesh: &mut Mesh) -> usize {
    // Edges with nothing on the other side, turned round, by where they start.
    let mut rim: Vec<(u32, u32)> = edges(mesh)
        .chunk_by(same_edge)
        .filter(|e| e.len() == 1)
        .map(|e| {
            if e[0].2 {
                (e[0].0, e[0].1)
            } else {
                (e[0].1, e[0].0)
            }
        })
        .collect();
    rim.sort_unstable();
    let mut used = vec![false; rim.len()];
    let mut holes = 0;
    for first in 0..rim.len() {
        if used[first] {
            continue;
        }
        let mut ring = Vec::new();
        let mut at = first;
        let whole = loop {
            used[at] = true;
            let (from, to) = rim[at];
            ring.push(from);
            if to == rim[first].0 {
                break true;
            }
            let start = rim.partition_point(|e| e.0 < to);
            let mut ways = (start..rim.len()).take_while(|i| rim[*i].0 == to);
            match ways.find(|i| !used[*i]) {
                Some(i) => at = i,
                None => break false,
            }
        };
        if !whole || ring.len() < 3 {
            continue;
        }
        holes += 1;
        if let [a, b, c] = ring[..] {
            mesh.triangles.push([a, b, c]);
            continue;
        }
        let sum: Vec3 = ring.iter().map(|i| mesh.vertices[*i as usize]).sum();
        let middle = mesh.vertices.len() as u32;
        mesh.vertices.push(sum / ring.len() as f32);
        for (i, &a) in ring.iter().enumerate() {
            mesh.triangles.push([a, ring[(i + 1) % ring.len()], middle]);
        }
    }
    holes
}

/// Whether as many triangles run along each edge one way as the other.
fn is_closed(mesh: &Mesh) -> bool {
    edges(mesh)
        .chunk_by(same_edge)
        .all(|e| e.iter().filter(|e| e.2).count() * 2 == e.len())
}

/// Which way is out at corners and edges: the average of the faces there, by
/// their angle at a corner. The side of the closest point that this looks to is
/// outside (Bærentzen and Aanæs, 2005).
fn outward(mesh: &Mesh) -> (Vec<Vec3>, Vec<[Vec3; 3]>) {
    let mut corners = vec![Vec3::ZERO; mesh.vertices.len()];
    for &t in &mesh.triangles {
        let n = mesh.face_normal(t);
        let p = t.map(|i| mesh.vertices[i as usize]);
        for i in 0..3 {
            let (a, b) = (p[(i + 1) % 3] - p[i], p[(i + 2) % 3] - p[i]);
            corners[t[i] as usize] += n * a.angle_between(b);
        }
    }
    let mut across = vec![[Vec3::ZERO; 3]; mesh.triangles.len()];
    for e in edges(mesh).chunk_by(same_edge) {
        let out: Vec3 = e
            .iter()
            .map(|e| mesh.face_normal(mesh.triangles[e.3 as usize]))
            .sum();
        for (a, b, _, t) in e {
            let t = *t as usize;
            let c = mesh.triangles[t];
            // Edge 0 is from corner 0 to 1, and so on.
            let i = (0..3).find(|&i| {
                let (x, y) = (c[i], c[(i + 1) % 3]);
                (x.min(y), x.max(y)) == (*a, *b)
            });
            across[t][i.expect("its own edge")] = out;
        }
    }
    (corners, across)
}

/// Where on a triangle a point is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Face,
    /// From this corner to the next.
    Edge(usize),
    Corner(usize),
}

/// The point of triangle `abc` closest to `p` (Ericson, Real-Time Collision
/// Detection).
fn closest_on([a, b, c]: [Vec3; 3], p: Vec3) -> (Vec3, Part) {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, Part::Corner(0));
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, Part::Corner(1));
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (a + ab * (d1 / (d1 - d3)), Part::Edge(0));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, Part::Corner(2));
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (a + ac * (d2 / (d2 - d6)), Part::Edge(2));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (b + (c - b) * w, Part::Edge(1));
    }
    let all = va + vb + vc;
    (a + ab * (vb / all) + ac * (vc / all), Part::Face)
}

/// Groups of triangles within groups, to find the closest without looking at
/// them all.
#[derive(Clone, Debug)]
struct Tree {
    groups: Vec<Group>,
    /// The triangles, in the order of the groups.
    order: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct Group {
    bounds: Aabb,
    /// Sum of the faces' normals, by area, and the middle of them.
    face: Vec3,
    middle: Vec3,
    /// No triangle reaches further than this from the middle.
    radius: f32,
    /// Its triangles are these in the order.
    first: u32,
    count: u32,
}

/// How many groups there are for `n` triangles: two for every split.
fn groups_for(n: usize) -> usize {
    2 * n.div_ceil(LEAF) - 1
}

/// How many of `n` triangles go to the first half, which comes straight after
/// its group. The other half comes after all of that.
fn half_of(n: usize) -> usize {
    n.div_ceil(LEAF) / 2 * LEAF
}

impl Tree {
    /// `mesh` must have triangles.
    fn new(mesh: &Mesh) -> Self {
        let n = mesh.triangles.len();
        let mut order: Vec<u32> = (0..n as u32).collect();
        let none = Group {
            bounds: Aabb::EMPTY,
            face: Vec3::ZERO,
            middle: Vec3::ZERO,
            radius: 0.0,
            first: 0,
            count: 0,
        };
        let mut groups = vec![none; groups_for(n)];
        let middles: Vec<Vec3> = mesh
            .triangles
            .par_iter()
            .map(|t| t.map(|i| mesh.vertices[i as usize]).iter().sum::<Vec3>() / 3.0)
            .collect();
        split(mesh, &middles, 0, &mut order, &mut groups);
        Self { groups, order }
    }

    fn corners(&self, mesh: &Mesh, i: usize) -> [Vec3; 3] {
        mesh.triangles[self.order[i] as usize].map(|i| mesh.vertices[i as usize])
    }

    /// The closest triangle to `p`, the point on it, and which part that is.
    /// `None` if nothing is closer than `within`.
    fn closest(&self, mesh: &Mesh, p: Vec3, within: f32) -> Option<(usize, Vec3, Part)> {
        let mut best = within * within;
        let mut found = None;
        let apart = |g: &Group| {
            let out = (g.bounds.min - p).max(p - g.bounds.max).max(Vec3::ZERO);
            out.length_squared()
        };
        let mut todo = [(0u32, 0f32); 64];
        todo[0] = (0, apart(&self.groups[0]));
        let mut left = 1;
        while left > 0 {
            left -= 1;
            let (at, far) = todo[left];
            if far >= best {
                continue;
            }
            let g = &self.groups[at as usize];
            let (first, count) = (g.first as usize, g.count as usize);
            if count <= LEAF {
                for i in first..first + count {
                    let (q, part) = closest_on(self.corners(mesh, i), p);
                    let d = q.distance_squared(p);
                    if d < best {
                        best = d;
                        found = Some((self.order[i] as usize, q, part));
                    }
                }
                continue;
            }
            let a = at as usize + 1;
            let b = a + groups_for(half_of(count));
            let mut next = [a, b].map(|i| (i as u32, apart(&self.groups[i])));
            // The closer one first, so it goes on last.
            if next[0].1 < next[1].1 {
                next.swap(0, 1);
            }
            todo[left..left + 2].copy_from_slice(&next);
            left += 2;
        }
        found
    }

    /// How many times the surface goes round `p`: 0 outside, 1 inside. In between
    /// near holes. Groups far away count as one big face (Barill et al., 2018).
    fn winding(&self, mesh: &Mesh, p: Vec3) -> f32 {
        let mut sum = 0.0;
        let mut todo = vec![0];
        while let Some(at) = todo.pop() {
            let g = &self.groups[at];
            let to = g.middle - p;
            let far = to.length();
            if far > 2.0 * g.radius && far > 0.0 {
                sum += g.face.dot(to) / (far * far * far);
                continue;
            }
            let (first, count) = (g.first as usize, g.count as usize);
            if count > LEAF {
                todo.extend([at + 1, at + 1 + groups_for(half_of(count))]);
                continue;
            }
            for i in first..first + count {
                // The solid angle that a triangle takes up, seen from `p`.
                let [a, b, c] = self.corners(mesh, i).map(|v| (v - p).as_dvec3());
                let (la, lb, lc) = (a.length(), b.length(), c.length());
                let up = a.dot(b.cross(c));
                let down = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
                sum += 2.0 * up.atan2(down) as f32;
            }
        }
        sum / (4.0 * std::f32::consts::PI)
    }
}

/// Sorts triangles into groups, the first of which holds them all.
fn split(mesh: &Mesh, middles: &[Vec3], first: usize, order: &mut [u32], groups: &mut [Group]) {
    let n = order.len();
    if n > LEAF {
        let b = order.iter().fold(Aabb::EMPTY, |b, i| {
            let m = middles[*i as usize];
            Aabb::new(b.min.min(m), b.max.max(m))
        });
        let axis = b.size().max_position();
        let half = half_of(n);
        order.select_nth_unstable_by(half, |a, b| {
            middles[*a as usize][axis].total_cmp(&middles[*b as usize][axis])
        });
        let (a, b) = order.split_at_mut(half);
        let (ga, gb) = groups[1..].split_at_mut(groups_for(half));
        let (mut one, mut other) = (
            || split(mesh, middles, first, a, ga),
            || split(mesh, middles, first + half, b, gb),
        );
        if n > 4096 {
            rayon::join(one, other);
        } else {
            one();
            other();
        }
    }
    let corners = || {
        let all = order.iter().map(|i| mesh.triangles[*i as usize]);
        all.map(|t| t.map(|i| mesh.vertices[i as usize]))
    };
    let halves = (n > LEAF).then(|| [groups[1], groups[1 + groups_for(half_of(n))]]);
    let (bounds, face) = match &halves {
        Some([a, b]) => (a.bounds.union(b.bounds), a.face + b.face),
        None => corners().fold((Aabb::EMPTY, Vec3::ZERO), |(bounds, face), [a, b, c]| {
            let own = Aabb::new(a.min(b).min(c), a.max(b).max(c));
            (bounds.union(own), face + (b - a).cross(c - a) * 0.5)
        }),
    };
    let middle = bounds.center();
    groups[0] = Group {
        bounds,
        face,
        middle,
        radius: bounds.size().length() * 0.5,
        first: first as u32,
        count: n as u32,
    };
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rng::Rng;

    /// A box from `min` to `max`, as separate triangles like in an STL file.
    pub fn cuboid(min: Vec3, max: Vec3) -> Mesh {
        let corner = |i: u32| {
            let pick = |bit: u32| if i >> bit & 1 == 1 { 1.0 } else { 0.0 };
            min + (max - min) * Vec3::new(pick(0), pick(1), pick(2))
        };
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let corners = faces
            .iter()
            .flat_map(|f| [f[0], f[1], f[2], f[0], f[2], f[3]]);
        let vertices: Vec<Vec3> = corners.map(corner).collect();
        Mesh {
            triangles: (0..12).map(|i| [i * 3, i * 3 + 1, i * 3 + 2]).collect(),
            vertices,
        }
    }

    fn both(mut a: Mesh, b: Mesh) -> Mesh {
        let n = a.vertices.len() as u32;
        a.vertices.extend(b.vertices);
        a.triangles
            .extend(b.triangles.iter().map(|t| t.map(|i| i + n)));
        a
    }

    fn cube() -> Mesh {
        cuboid(Vec3::splat(-10.0), Vec3::splat(10.0))
    }

    /// Distances must match the box they came from.
    fn check(s: &Solid, slack: f32) {
        let real = Node::Cuboid {
            center: Vec3::ZERO,
            half: Vec3::splat(10.0),
            rotation: 0.0,
            chamfer: 0.0,
        };
        let mut r = Rng::new(3);
        for _ in 0..5000 {
            let p = Vec3::new(r.signed(), r.signed(), r.signed()) * 18.0;
            let (d, off) = s.eval(p, 1.0);
            let real = real.eval(p);
            assert!((d - real).abs() <= off + slack, "{p}: {d} not {real}");
            assert!(d * real > 0.0 || real.abs() < slack, "{p}: {d} not {real}");
        }
    }

    #[test]
    fn distances_to_a_box_are_right() {
        let s = Solid::new(cube()).unwrap();
        assert_eq!(s.repairs, Repairs::default());
        check(&s, 1e-3);
    }

    #[test]
    fn closes_holes_and_turns_faces_round() {
        let mut m = cube();
        m.triangles.remove(5);
        m.triangles[2].swap(0, 1);
        m.triangles[8].swap(0, 1);
        let s = Solid::new(m).unwrap();
        assert_eq!(
            s.repairs,
            Repairs {
                holes: 1,
                remade: false
            }
        );
        check(&s, 1e-3);
        // Inside out altogether.
        let mut m = cube();
        m.triangles.iter_mut().for_each(|t| t.swap(0, 1));
        check(&Solid::new(m).unwrap(), 1e-3);
        // A whole side missing.
        let mut m = cube();
        m.triangles.drain(2..4);
        let s = Solid::new(m).unwrap();
        assert_eq!(
            s.repairs,
            Repairs {
                holes: 1,
                remade: false
            }
        );
        check(&s, 1e-3);
    }

    #[test]
    fn overlapping_parts_become_one() {
        let m = both(
            cuboid(Vec3::splat(-10.0), Vec3::new(3.0, 10.0, 10.0)),
            cuboid(Vec3::new(-4.0, -10.0, -10.0), Vec3::splat(10.0)),
        );
        let s = Solid::new(m).unwrap();
        assert!(s.repairs.remade);
        check(&s, 0.05);
    }

    #[test]
    fn hollows_stay() {
        let mut hollow = cuboid(Vec3::splat(-5.0), Vec3::splat(5.0));
        hollow.triangles.iter_mut().for_each(|t| t.swap(0, 1));
        let s = Solid::new(both(cube(), hollow)).unwrap();
        assert_eq!(s.repairs, Repairs::default());
        assert!(s.eval(Vec3::ZERO, 1.0).0 > 4.0);
        assert!(s.eval(Vec3::X * 7.0, 1.0).0 < -1.9);
    }

    #[test]
    fn shapes_without_an_inside_are_refused() {
        let flat = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 0.0));
        assert!(Solid::new(flat).is_err());
        assert!(
            Solid::new(Mesh {
                vertices: vec![Vec3::ONE; 3],
                triangles: vec![[0, 1, 2]],
            })
            .is_err()
        );
    }
}
