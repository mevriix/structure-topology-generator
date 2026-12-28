//! Fewer triangles for the same shape.
//!
//! The mesher makes triangles of the same small size everywhere, though flat and
//! gently curved parts could do with far fewer. Here edges are shrunk to a point,
//! one after another, starting where it changes the least (quadric error
//! metrics, Garland and Heckbert 1997).
//!
//! Every vertex of the first mesh is kept in mind all the way, along with a
//! triangle that it's close to. An edge only goes if they all stay within the
//! tolerance of the surface, and the new triangles within the tolerance of the
//! first mesh, so errors can't add up over many steps.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use glam::{DVec3, Vec3};
use rayon::prelude::*;

use crate::mesh::Mesh;

/// Triangles in a part of the mesh that one thread works on, roughly.
const PART: f32 = 12_000.0;
/// Edges between parts can't change, so the parts are laid out differently each
/// time, shifted by this much of their size.
const SHIFTS: [f32; 3] = [0.0, 0.5, 0.25];
/// Least cosine of the turn a triangle may make in one step.
const MAX_TURN: f64 = 0.5;
/// What's less than this above the lowest point counts as lying on the bed, mm.
const ON_BED: f64 = 1e-3;
/// Triangles thinner than this (1 is equilateral) are avoided.
const THIN: f64 = 0.03;

/// How far an export may stray from the full mesh unless asked otherwise, mm. A
/// tenth of the finest layers, and usually less than the mesher's own error.
pub const DEFAULT_TOLERANCE: f32 = 0.02;

const NONE: u32 = u32::MAX;

/// Leave out triangles that aren't needed to stay within `tolerance` mm of
/// where the surface is now. A closed mesh stays closed, in as many pieces and
/// with as many holes through it.
pub fn simplify(mesh: &mut Mesh, tolerance: f32) {
    if tolerance.is_nan() || tolerance <= 0.0 || mesh.triangles.is_empty() {
        return;
    }
    let first = First::new(mesh);
    // A triangle near each of its vertices.
    let mut near = vec![NONE; first.vertices.len()];
    for (i, t) in mesh.triangles.iter().enumerate() {
        t.iter().for_each(|v| near[*v as usize] = i as u32);
    }
    // Added up in order, so that it's the same every time.
    let area: f64 = mesh
        .triangles
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| mesh.vertices[i as usize]);
            (b - a).cross(c - a).length() as f64 * 0.5
        })
        .sum();
    let size = (area as f32 / mesh.triangles.len() as f32 * PART)
        .sqrt()
        .max(1e-3);
    for shift in SHIFTS {
        round(mesh, &first, &mut near, size, shift, tolerance as f64);
    }
    drop_unused(mesh);
}

/// The mesh as it was at first.
struct First {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    /// Where the triangles of each vertex start in `around`.
    starts: Vec<u32>,
    around: Vec<u32>,
}

impl First {
    fn new(mesh: &Mesh) -> First {
        let mut starts = vec![0u32; mesh.vertices.len() + 2];
        for v in mesh.triangles.iter().flatten() {
            starts[*v as usize + 2] += 1;
        }
        for i in 2..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut around = vec![0; mesh.triangles.len() * 3];
        for (i, t) in mesh.triangles.iter().enumerate() {
            for v in t {
                let next = &mut starts[*v as usize + 1];
                around[*next as usize] = i as u32;
                *next += 1;
            }
        }
        First {
            vertices: mesh.vertices.clone(),
            triangles: mesh.triangles.clone(),
            starts,
            around,
        }
    }

    /// Whether `p` is within a distance of the triangles round a vertex.
    fn is_near(&self, p: DVec3, v: u32, squared: f64) -> bool {
        let [from, to] = [0, 1].map(|i| self.starts[v as usize + i] as usize);
        self.around[from..to].iter().any(|t| {
            let corners = self.triangles[*t as usize];
            let c = corners.map(|i| self.vertices[i as usize].as_dvec3());
            distance_squared(p, &c) <= squared
        })
    }
}

/// Simplify the inside of every part.
fn round(mesh: &mut Mesh, first: &First, near: &mut [u32], size: f32, shift: f32, tol: f64) {
    let bounds = mesh.bounds();
    let origin = bounds.min - shift * size;
    let dims = ((bounds.max - origin) / size).as_uvec3() + 1;
    let count = (dims.x * dims.y * dims.z) as usize;
    let vertices = &mesh.vertices;
    let part_of: Vec<u32> = mesh
        .triangles
        .par_iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| vertices[i as usize]);
            let q = (((a + b + c) / 3.0 - origin) / size)
                .as_uvec3()
                .min(dims - 1);
            q.x + dims.x * (q.y + dims.y * q.z)
        })
        .collect();

    // Vertices that several parts share must stay.
    let mut owner = vec![NONE; vertices.len()];
    let mut shared = vec![false; vertices.len()];
    let mut triangles: Vec<Vec<u32>> = vec![Vec::new(); count];
    for (i, (t, p)) in mesh.triangles.iter().zip(&part_of).enumerate() {
        triangles[*p as usize].push(i as u32);
        for &v in t {
            let o = &mut owner[v as usize];
            shared[v as usize] |= *o != NONE && *o != *p;
            *o = *p;
        }
    }
    let mut nearby: Vec<Vec<u32>> = vec![Vec::new(); count];
    for (i, t) in near.iter().enumerate().filter(|(_, t)| **t != NONE) {
        nearby[part_of[*t as usize] as usize].push(i as u32);
    }

    let done: Vec<Done> = triangles
        .par_iter()
        .zip(&nearby)
        .map(|(ts, ps)| {
            let mut part = Part::new(mesh, &shared, ts, first, ps, near, bounds.min.z, tol);
            part.run();
            part.finish()
        })
        .collect();
    let mut all = Vec::with_capacity(done.iter().map(|d| d.triangles.len()).sum());
    for d in done {
        let start = all.len() as u32;
        all.extend(d.triangles);
        d.moved
            .iter()
            .for_each(|(v, p)| mesh.vertices[*v as usize] = *p);
        d.near
            .iter()
            .for_each(|(p, t)| near[*p as usize] = start + t);
    }
    mesh.triangles = all;
}

/// Renumber the vertices, leaving out those without triangles.
fn drop_unused(mesh: &mut Mesh) {
    let mut new = vec![NONE; mesh.vertices.len()];
    let mut vertices = Vec::new();
    for v in mesh.triangles.iter_mut().flatten() {
        let n = &mut new[*v as usize];
        if *n == NONE {
            *n = vertices.len() as u32;
            vertices.push(mesh.vertices[*v as usize]);
        }
        *v = *n;
    }
    mesh.vertices = vertices;
}

/// Sum of squared distances to some planes, weighted by area.
#[derive(Clone, Copy, Default)]
struct Quadric {
    /// xx, xy, xz, yy, yz, zz
    a: [f64; 6],
    b: DVec3,
    c: f64,
    weight: f64,
}

impl Quadric {
    fn plane(n: DVec3, at: DVec3, weight: f64) -> Quadric {
        let d = -n.dot(at);
        Quadric {
            a: [
                n.x * n.x,
                n.x * n.y,
                n.x * n.z,
                n.y * n.y,
                n.y * n.z,
                n.z * n.z,
            ]
            .map(|x| x * weight),
            b: n * d * weight,
            c: d * d * weight,
            weight,
        }
    }

    fn plus(&self, o: &Quadric) -> Quadric {
        Quadric {
            a: std::array::from_fn(|i| self.a[i] + o.a[i]),
            b: self.b + o.b,
            c: self.c + o.c,
            weight: self.weight + o.weight,
        }
    }

    fn times(&self, p: DVec3) -> DVec3 {
        let [xx, xy, xz, yy, yz, zz] = self.a;
        DVec3::new(
            xx * p.x + xy * p.y + xz * p.z,
            xy * p.x + yy * p.y + yz * p.z,
            xz * p.x + yz * p.y + zz * p.z,
        )
    }

    fn at(&self, p: DVec3) -> f64 {
        (p.dot(self.times(p)) + 2.0 * self.b.dot(p) + self.c).max(0.0)
    }

    /// The best place, pulled lightly towards `p`, which settles where to be
    /// along a flat face or a straight edge.
    fn best(&self, p: DVec3) -> DVec3 {
        let pull = 1e-3 * self.weight;
        let [xx, xy, xz, yy, yz, zz] = self.a;
        let m = glam::DMat3::from_cols(
            DVec3::new(xx + pull, xy, xz),
            DVec3::new(xy, yy + pull, yz),
            DVec3::new(xz, yz, zz + pull),
        );
        // Solved as a step from `p`, which keeps rounding errors small.
        p - m.inverse() * (self.times(p) + self.b)
    }
}

/// An edge that could go.
struct Edge {
    cost: f64,
    ends: [u32; 2],
    /// How often each end had changed when the cost was worked out.
    age: [u32; 2],
    to: DVec3,
}

impl Ord for Edge {
    /// Cheapest first, and always in the same order.
    fn cmp(&self, o: &Self) -> Ordering {
        o.cost.total_cmp(&self.cost).then(o.ends.cmp(&self.ends))
    }
}
impl PartialOrd for Edge {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl PartialEq for Edge {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o).is_eq()
    }
}
impl Eq for Edge {}

/// A piece of the mesh, with numbers of its own for vertices and triangles.
struct Part<'a> {
    first: &'a First,
    tol: f64,
    /// Height of the lowest point of the whole mesh.
    bed: f64,
    /// Numbers in the whole mesh.
    names: Vec<u32>,
    origin: DVec3,
    vertices: Vec<DVec3>,
    fixed: Vec<bool>,
    age: Vec<u32>,
    quadrics: Vec<Quadric>,
    triangles: Vec<[u32; 3]>,
    /// Triangles round each vertex. May still list some that are gone.
    around: Vec<Vec<u32>>,
    alive: Vec<bool>,
    /// Vertices of the first mesh, and their numbers there.
    points: Vec<DVec3>,
    point_names: &'a [u32],
    /// The points near each triangle, as linked lists.
    first_point: Vec<u32>,
    next_point: Vec<u32>,
    queue: BinaryHeap<Edge>,
    room: Room,
}

/// Lists that are used again for every edge.
#[derive(Default)]
struct Room {
    /// Triangles that change shape.
    changed: Vec<u32>,
    corners: Vec<[DVec3; 3]>,
    /// Points to look after, and the triangle each goes to.
    points: Vec<(u32, u32)>,
    ring: [Vec<u32>; 2],
}

struct Done {
    triangles: Vec<[u32; 3]>,
    moved: Vec<(u32, Vec3)>,
    near: Vec<(u32, u32)>,
}

impl<'a> Part<'a> {
    fn new(
        mesh: &Mesh,
        shared: &[bool],
        ts: &[u32],
        first: &'a First,
        ps: &'a [u32],
        near: &[u32],
        bed: f32,
        tol: f64,
    ) -> Part<'a> {
        let mut names: Vec<u32> = ts
            .iter()
            .flat_map(|t| mesh.triangles[*t as usize])
            .collect();
        names.sort_unstable();
        names.dedup();
        let origin = names
            .first()
            .map_or(DVec3::ZERO, |v| mesh.vertices[*v as usize].as_dvec3());
        let own = |v: u32| names.binary_search(&v).expect("listed above") as u32;
        let triangles: Vec<[u32; 3]> = ts
            .iter()
            .map(|t| mesh.triangles[*t as usize].map(own))
            .collect();
        let vertices: Vec<DVec3> = names
            .iter()
            .map(|v| mesh.vertices[*v as usize].as_dvec3() - origin)
            .collect();
        let mut quadrics = vec![Quadric::default(); vertices.len()];
        let mut around = vec![Vec::new(); vertices.len()];
        for (i, t) in triangles.iter().enumerate() {
            let [a, b, c] = t.map(|v| vertices[v as usize]);
            let n = (b - a).cross(c - a);
            let q = Quadric::plane(n.normalize_or_zero(), a, n.length() / 6.0);
            for &v in t {
                quadrics[v as usize] = quadrics[v as usize].plus(&q);
                around[v as usize].push(i as u32);
            }
        }
        let mut first_point = vec![NONE; triangles.len()];
        let mut next_point = vec![NONE; ps.len()];
        for (i, p) in ps.iter().enumerate() {
            let t = ts.binary_search(&near[*p as usize]).expect("in this part");
            next_point[i] = std::mem::replace(&mut first_point[t], i as u32);
        }
        Part {
            first,
            tol,
            bed: bed as f64 - origin.z,
            fixed: names.iter().map(|v| shared[*v as usize]).collect(),
            age: vec![0; names.len()],
            names,
            origin,
            vertices,
            quadrics,
            alive: vec![true; triangles.len()],
            triangles,
            around,
            points: ps
                .iter()
                .map(|p| first.vertices[*p as usize].as_dvec3() - origin)
                .collect(),
            point_names: ps,
            first_point,
            next_point,
            queue: BinaryHeap::new(),
            room: Room::default(),
        }
    }

    fn run(&mut self) {
        for i in 0..self.triangles.len() {
            let [a, b, c] = self.triangles[i];
            for (a, b) in [(a, b), (b, c), (c, a)] {
                // The triangle on the other side has it the other way round.
                if a < b {
                    self.consider(a, b);
                }
            }
        }
        let mut room = std::mem::take(&mut self.room);
        while let Some(e) = self.queue.pop() {
            let fresh = (0..2).all(|i| self.age[e.ends[i] as usize] == e.age[i]);
            if fresh && self.may_go(&e, &mut room) {
                self.shrink(&e, &room);
            }
        }
    }

    fn consider(&mut self, a: u32, b: u32) {
        let ends = [a.min(b), a.max(b)];
        let [i, j] = ends.map(|v| v as usize);
        if self.fixed[i] || self.fixed[j] {
            return;
        }
        let q = self.quadrics[i].plus(&self.quadrics[j]);
        let (p, r) = (self.vertices[i], self.vertices[j]);
        let length = p.distance_squared(r);
        let mid = p.midpoint(r);
        let mut to = q.best(mid);
        if !to.is_finite() || to.distance_squared(mid) > length {
            to = mid;
        }
        // What stands on the print bed stays flat on it.
        if p.z.min(r.z) < self.bed + ON_BED {
            to.z = self.bed;
        }
        to.z = to.z.max(self.bed);
        let error = q.at(to);
        if error > self.tol * self.tol * q.weight {
            return;
        }
        self.queue.push(Edge {
            // Where nothing would change, short edges go first, which keeps
            // triangles even.
            cost: error + 1e-6 * q.weight * length,
            ends,
            age: ends.map(|v| self.age[v as usize]),
            to,
        });
    }

    /// Whether the edge can go without harm. Leaves what would change in `room`.
    fn may_go(&self, e: &Edge, room: &mut Room) -> bool {
        let [a, b] = e.ends;
        room.changed.clear();
        room.corners.clear();
        room.points.clear();
        room.ring.iter_mut().for_each(Vec::clear);

        // The surface must look the same all round the edge: two triangles go,
        // and the ends have no neighbours in common but the tips of those.
        let mut gone = 0;
        for (end, other, ring) in [(a, b, 0), (b, a, 1)] {
            for &t in &self.around[end as usize] {
                if !self.alive[t as usize] {
                    continue;
                }
                let corners = self.triangles[t as usize];
                room.ring[ring].extend(corners.iter().filter(|v| **v != end && **v != other));
                if corners.contains(&other) {
                    gone += 1;
                } else {
                    room.changed.push(t);
                }
            }
            room.ring[ring].sort_unstable();
            room.ring[ring].dedup();
        }
        let [ring, other] = &room.ring;
        let common = |v: &u32| ring.binary_search(v).is_ok() && other.binary_search(v).is_ok();
        if gone != 4 || ring.iter().filter(|v| common(v)).count() != 2 {
            return false;
        }

        for &t in &room.changed {
            let corners = self.triangles[t as usize];
            if corners.iter().filter(|v| common(v)).count() == 2 {
                return false;
            }
            let old = corners.map(|v| self.vertices[v as usize]);
            let new: [DVec3; 3] = std::array::from_fn(|i| {
                if corners[i] == a || corners[i] == b {
                    e.to
                } else {
                    old[i]
                }
            });
            let normal = |[a, b, c]: [DVec3; 3]| (b - a).cross(c - a);
            let (n, m) = (normal(old), normal(new));
            if n.dot(m) <= MAX_TURN * n.length() * m.length() {
                return false;
            }
            let shape = |[a, b, c]: [DVec3; 3], n: DVec3| {
                let long = a.distance_squared(b).max(b.distance_squared(c));
                n.length() / long.max(c.distance_squared(a)) / 0.75f64.sqrt()
            };
            let after = shape(new, m);
            if after < THIN && after < shape(old, n) {
                return false;
            }
            room.corners.push(new);
        }

        // Every point there needs a place within the tolerance.
        let limit = self.tol * self.tol;
        let ends = [a, b].map(|v| &self.around[v as usize]);
        for (i, list) in ends.into_iter().enumerate() {
            for &t in list.iter().filter(|t| self.alive[**t as usize]) {
                // Those along the edge are listed at both ends.
                if i == 1 && self.triangles[t as usize].contains(&a) {
                    continue;
                }
                let mut p = self.first_point[t as usize];
                while p != NONE {
                    let at = self.points[p as usize];
                    let mut best = (f64::INFINITY, NONE);
                    for (k, c) in room.corners.iter().enumerate() {
                        let d = distance_squared(at, c);
                        if d < best.0 {
                            best = (d, room.changed[k]);
                            if d < limit * 0.01 {
                                break;
                            }
                        }
                    }
                    if best.0 > limit {
                        return false;
                    }
                    room.points.push((p, best.1));
                    p = self.next_point[p as usize];
                }
            }
        }

        // And the new surface mustn't stick out from the first one either: not
        // at the vertex, nor halfway along the new edges or in the triangles.
        self.stays_near(e.to, room)
            && room.changed.iter().zip(&room.corners).all(|(t, c)| {
                let corners = self.triangles[*t as usize];
                let i = (0..3).find(|i| corners[*i] == a || corners[*i] == b);
                let next = c[(i.unwrap_or(0) + 1) % 3];
                self.stays_near((c[0] + c[1] + c[2]) / 3.0, room)
                    && self.stays_near(e.to.midpoint(next), room)
            })
    }

    /// Whether a place on the new surface is within the tolerance of the first
    /// mesh, going by the triangles round its closest vertex.
    fn stays_near(&self, at: DVec3, room: &Room) -> bool {
        let mut best = (f64::INFINITY, NONE);
        for (p, _) in &room.points {
            let d = at.distance_squared(self.points[*p as usize]);
            if d < best.0 {
                best = (d, *p);
            }
        }
        let limit = self.tol * self.tol;
        best.0 <= limit
            || best.1 != NONE
                && self
                    .first
                    .is_near(at + self.origin, self.point_names[best.1 as usize], limit)
    }

    /// Shrink an edge to a point.
    fn shrink(&mut self, e: &Edge, room: &Room) {
        let [a, b] = e.ends;
        for v in [a, b] {
            for &t in &self.around[v as usize] {
                self.alive[t as usize] = false;
                self.first_point[t as usize] = NONE;
            }
        }
        for &t in &room.changed {
            self.alive[t as usize] = true;
            for v in &mut self.triangles[t as usize] {
                if *v == b {
                    *v = a;
                }
            }
        }
        for &(p, t) in &room.points {
            self.next_point[p as usize] = std::mem::replace(&mut self.first_point[t as usize], p);
        }
        self.around[b as usize] = Vec::new();
        self.around[a as usize].clear();
        self.around[a as usize].extend(&room.changed);
        self.vertices[a as usize] = e.to;
        self.quadrics[a as usize] = self.quadrics[a as usize].plus(&self.quadrics[b as usize]);
        for v in [a, b] {
            self.age[v as usize] += 1;
        }
        let [ring, other] = &room.ring;
        for &v in ring {
            self.consider(a, v);
        }
        for &v in other.iter().filter(|v| ring.binary_search(v).is_err()) {
            self.consider(a, v);
        }
    }

    fn finish(self) -> Done {
        let mut done = Done {
            triangles: Vec::new(),
            moved: Vec::new(),
            near: Vec::with_capacity(self.points.len()),
        };
        for (i, t) in self.triangles.iter().enumerate() {
            if !self.alive[i] {
                continue;
            }
            let mut p = self.first_point[i];
            while p != NONE {
                done.near
                    .push((self.point_names[p as usize], done.triangles.len() as u32));
                p = self.next_point[p as usize];
            }
            done.triangles.push(t.map(|v| self.names[v as usize]));
        }
        for (i, age) in self.age.iter().enumerate() {
            if *age > 0 {
                let at = (self.vertices[i] + self.origin).as_vec3();
                done.moved.push((self.names[i], at));
            }
        }
        done
    }
}

/// Squared distance from a point to a triangle (Ericson, Real-Time Collision
/// Detection).
fn distance_squared(p: DVec3, &[a, b, c]: &[DVec3; 3]) -> f64 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length_squared();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length_squared();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (ap - ab * (d1 / (d1 - d3))).length_squared();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length_squared();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (ap - ac * (d2 / (d2 - d6))).length_squared();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (bp - (c - b) * w).length_squared();
    }
    let n = ab.cross(ac);
    n.dot(ap).powi(2) / n.length_squared()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Params;
    use crate::generator::{Brutalist, Lattice, Pattern, Style, generate};

    fn made(style: Style) -> Mesh {
        let p = Params {
            style,
            resolution: 2.0,
            ..Default::default()
        };
        generate(&p).unwrap().mesh
    }

    fn furthest(from: &Mesh, to: &Mesh) -> f64 {
        let to: Vec<_> = to
            .triangles
            .iter()
            .map(|t| t.map(|i| to.vertices[i as usize].as_dvec3()))
            .collect();
        from.vertices
            .par_iter()
            .step_by(7)
            .map(|p| {
                let d = to.iter().map(|t| distance_squared(p.as_dvec3(), t));
                d.fold(f64::INFINITY, f64::min).sqrt()
            })
            .reduce(|| 0.0, f64::max)
    }

    #[test]
    fn stays_close_and_closed() {
        for style in [
            Style::default(),
            Style::Brutalist(Brutalist::default()),
            Style::Lattice(Lattice::new(Pattern::Gyroid)),
        ] {
            let name = style.name();
            let full = made(style);
            let mut few = full.clone();
            simplify(&mut few, 0.05);
            let (n, m) = (full.triangles.len(), few.triangles.len());
            assert!(m * 2 < n, "{name}: {m} of {n} left");
            assert!(few.bad_edges() <= full.bad_edges(), "{name}");
            assert_eq!(few.components(), full.components(), "{name}");
            // As many holes through it.
            let holes = |m: &Mesh| m.vertices.len() as i64 - m.triangles.len() as i64 / 2;
            assert_eq!(holes(&few), holes(&full), "{name}");
            for (a, b) in [(&full, &few), (&few, &full)] {
                let d = furthest(a, b);
                assert!(d < 0.0501, "{name}: {d} mm off");
            }
        }
    }

    #[test]
    fn the_base_stays_flat() {
        for style in [Style::default(), Style::Brutalist(Brutalist::default())] {
            let full = made(style);
            let mut few = full.clone();
            simplify(&mut few, 0.05);
            let base = |m: &Mesh| -> f32 {
                m.triangles
                    .iter()
                    .map(|t| t.map(|i| m.vertices[i as usize]))
                    .filter(|t| t.iter().all(|p| (p.z as f64) < ON_BED))
                    .map(|[a, b, c]| (b - a).cross(c - a).length() * 0.5)
                    .sum()
            };
            assert!(few.bounds().min.z > -1e-4);
            let (a, b) = (base(&full), base(&few));
            // Corners of the rim that sat a little higher may take some along.
            assert!((a - b).abs() < 0.01 * a, "{b} of {a} mm² on the bed");
        }
    }

    #[test]
    fn same_every_time() {
        let full = made(Style::default());
        let [a, b] = [0, 1].map(|_| {
            let mut m = full.clone();
            simplify(&mut m, 0.02);
            m
        });
        assert_eq!(a.vertices, b.vertices);
        assert_eq!(a.triangles, b.triangles);
    }

    #[test]
    fn zero_keeps_everything() {
        let full = made(Style::default());
        for tolerance in [0.0, -1.0, f32::NAN] {
            let mut m = full.clone();
            simplify(&mut m, tolerance);
            assert_eq!(m.triangles, full.triangles);
        }
        simplify(&mut Mesh::default(), 0.1);
    }

    #[test]
    fn a_tiny_or_wild_mesh_survives() {
        let mut m = made(Style::Brutalist(Brutalist::default()));
        simplify(&mut m, 1e6);
        assert_eq!(m.bad_edges(), 0);
        assert!(m.volume() > 0.0);
    }
}
