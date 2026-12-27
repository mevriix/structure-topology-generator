//! Solids that the geological and draped shapes are made of: cut gems, rounded
//! stones, folded sheets, bodies turned about an axis, and foam.

use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};

use crate::local::{Pieces, Set};
use crate::noise::{Perlin, floor};
use crate::rng::Rng;
use crate::sdf::{Aabb, Node, smin};

/// Everything behind a set of planes: a crystal, a column or a broken chunk.
#[derive(Clone, Debug)]
pub struct Gem {
    /// Outward direction and distance from the origin.
    planes: Vec<(Vec3, f32)>,
    corners: Vec<Vec3>,
    /// Planes from this one on are rough, as if torn.
    torn: Option<(usize, Rough)>,
    bounds: Aabb,
}

/// How uneven a torn face is.
#[derive(Clone, Debug)]
pub(crate) struct Rough {
    pub depth: f32,
    pub size: f32,
    pub noise: Perlin,
}

impl Rough {
    fn at(&self, p: Vec3) -> f32 {
        self.depth * self.noise.fbm(p / self.size, 2).clamp(-1.0, 1.0)
    }
}

impl Gem {
    /// `None` if nothing (or nothing finite) is left behind the planes.
    pub(crate) fn new(planes: Vec<(Vec3, f32)>) -> Option<Self> {
        let corners = corners(&planes);
        if corners.len() < 4 {
            return None;
        }
        let bounds = corners
            .iter()
            .fold(Aabb::EMPTY, |b, &c| b.union(Aabb::new(c, c)));
        Some(Self {
            planes,
            corners,
            torn: None,
            bounds,
        })
    }

    /// Cut every edge back by `by` mm.
    pub(crate) fn bevel(mut self, by: f32) -> Self {
        let on = |(n, d): (Vec3, f32), c: Vec3| (n.dot(c) - d).abs() < 0.02;
        let mut cuts = Vec::new();
        for i in 0..self.planes.len() {
            for j in 0..i {
                let (a, b) = (self.planes[i], self.planes[j]);
                let shared: Vec<Vec3> = self
                    .corners
                    .iter()
                    .copied()
                    .filter(|c| on(a, *c) && on(b, *c))
                    .collect();
                let long = shared.iter().any(|c| c.distance(shared[0]) > 0.5);
                if long && let Some(n) = (a.0 + b.0).try_normalize() {
                    cuts.push((n, n.dot(shared[0]) - by));
                }
            }
        }
        self.planes.extend(cuts);
        self
    }

    /// Turn about `pivot`, then move by `shift`.
    pub(crate) fn moved(mut self, pivot: Vec3, turn: Quat, shift: Vec3) -> Self {
        for (n, d) in &mut self.planes {
            let was = *n;
            *n = turn * was;
            *d += n.dot(pivot + shift) - was.dot(pivot);
        }
        self.bounds = Aabb::EMPTY;
        for c in &mut self.corners {
            *c = turn * (*c - pivot) + pivot + shift;
            self.bounds = self.bounds.union(Aabb::new(*c, *c));
        }
        self
    }

    /// Roughen the planes from number `from` on. Only ever cuts deeper.
    pub(crate) fn tear(mut self, from: usize, rough: Rough) -> Self {
        self.torn = Some((from, rough));
        self
    }

    /// Whether it reaches at least `deep` mm into a convex solid.
    pub(crate) fn bites(&self, other: &Node, deep: f32) -> bool {
        let mid = self.corners.iter().sum::<Vec3>() / self.corners.len() as f32;
        self.corners.iter().any(|c| {
            // Slightly in from the corner, where there is some thickness.
            [0.25, 0.5, 1.0]
                .iter()
                .any(|f| other.eval(c.lerp(mid, *f)) < -deep)
        })
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let far = |planes: &[(Vec3, f32)]| self::far(planes.iter(), p);
        let split = self.torn.as_ref().map_or(self.planes.len(), |t| t.0);
        let (whole, torn) = self.planes.split_at(split);
        self.roughen(p, far(whole), far(torn))
    }

    /// The distance from those to the planes that are whole and those that
    /// are torn.
    fn roughen(&self, p: Vec3, whole: f32, torn: f32) -> f32 {
        match &self.torn {
            None => whole,
            Some((_, rough)) => {
                // Too far off for the roughness to matter.
                if whole > torn + 2.0 * rough.depth || torn.max(whole) > 4.0 + 2.0 * rough.depth {
                    return whole.max(torn);
                }
                whole.max(torn + rough.depth + rough.at(p))
            }
        }
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        self.pad(far(self.planes.iter(), p))
    }

    fn pad(&self, d: f32) -> (f32, f32) {
        let pad = self.torn.as_ref().map_or(0.0, |t| t.1.depth * 2.0);
        (d, d + pad)
    }

    /// The planes that are whole, and those that are torn.
    fn sort(&self, some: Set) -> (Set, Set) {
        some.split(self.torn.as_ref().map_or(self.planes.len(), |t| t.0))
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Pieces for Gem {
    fn count(&self) -> usize {
        self.planes.len()
    }

    fn eval_some(&self, p: Vec3, some: Set) -> f32 {
        let (whole, torn) = self.sort(some);
        let far = |some: Set| far(some.map(|i| &self.planes[i]), p);
        self.roughen(p, far(whole), far(torn))
    }

    fn near(&self, p: Vec3, r: f32, some: Set) -> (Set, (f32, f32)) {
        // Here the furthest one counts.
        let (whole, torn) = self.sort(some);
        let left = |some: Set| {
            some.closest(2.0 * r, |i| {
                let (n, d) = self.planes[i];
                d - n.dot(p)
            })
        };
        let ((whole, a), (torn, b)) = (left(whole), left(torn));
        (whole.or(torn), self.pad(-a.min(b)))
    }
}

/// How far `p` is out past the planes.
#[inline]
fn far<'a>(planes: impl Iterator<Item = &'a (Vec3, f32)>, p: Vec3) -> f32 {
    planes
        .map(|(n, d)| n.dot(p) - d)
        .fold(f32::NEG_INFINITY, f32::max)
}

/// Corners of the solid behind all the planes.
fn corners(planes: &[(Vec3, f32)]) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = Vec::new();
    for (i, (a, da)) in planes.iter().enumerate() {
        for (j, (b, db)) in planes.iter().enumerate().take(i) {
            let ab = a.cross(*b);
            for (c, dc) in &planes[..j] {
                let det = ab.dot(*c);
                if det.abs() < 1e-5 {
                    continue;
                }
                let q = (b.cross(*c) * *da + c.cross(*a) * *db + ab * *dc) / det;
                if planes.iter().all(|(n, d)| n.dot(q) < d + 0.01)
                    && out.iter().all(|o| o.distance_squared(q) > 1e-4)
                {
                    out.push(q);
                }
            }
        }
    }
    out
}

/// A crystal: `sides` uneven faces around the line from `from` to `tip`,
/// coming to a point there.
pub(crate) fn crystal(from: Vec3, tip: Vec3, radius: f32, r: &mut Rng) -> Option<Node> {
    let axis = (tip - from).try_normalize()?;
    let (x, y) = axis.any_orthonormal_pair();
    let sides = 5 + (r.next_u64() % 3) as usize;
    let phase = r.range(0.0, TAU);
    let mut planes = vec![(-axis, -axis.dot(from))];
    for i in 0..sides {
        let a = phase + TAU * (i as f32 + 0.2 * r.signed()) / sides as f32;
        let out = x * a.cos() + y * a.sin();
        planes.push((out, out.dot(from) + radius * r.range(0.74, 1.0)));
        // Each face has its own slope to the point.
        let slope = (out + axis * r.range(0.28, 0.6)).normalize();
        planes.push((slope, slope.dot(tip)));
    }
    Gem::new(planes).map(|g| Node::Gem(Box::new(g)))
}

/// A water-worn stone: an ellipsoid turned any way.
#[derive(Clone, Debug)]
pub struct Stone {
    centre: Vec3,
    undo: Quat,
    radii: Vec3,
    bounds: Aabb,
}

impl Stone {
    pub(crate) fn new(centre: Vec3, turn: Quat, radii: Vec3) -> Self {
        // Half extents of a turned ellipsoid.
        let axes = [
            turn * Vec3::X * radii.x,
            turn * Vec3::Y * radii.y,
            turn * Vec3::Z * radii.z,
        ];
        let half = Vec3::from_array(std::array::from_fn(|i| {
            axes.iter().map(|a| a[i] * a[i]).sum::<f32>().sqrt()
        }));
        Self {
            centre,
            undo: turn.inverse(),
            radii,
            bounds: Aabb::new(centre - half, centre + half),
        }
    }

    pub(crate) fn node(centre: Vec3, turn: Quat, radii: Vec3) -> Node {
        Node::Stone(Box::new(Self::new(centre, turn, radii)))
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let q = self.undo * (p - self.centre);
        let k = (q / self.radii).length();
        if k < 0.3 {
            return (k - 1.0) * self.radii.min_element();
        }
        k * (k - 1.0) / (q / (self.radii * self.radii)).length().max(1e-6)
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let q = self.undo * (p - self.centre);
        let d = ((q / self.radii).length() - 1.0) * self.radii.min_element();
        let near = self.eval(p);
        (d.min(near), d.max(near))
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    /// Whether the two run into each other firmly enough to hold.
    fn meets(&self, o: &Stone) -> bool {
        self.bounds.min.cmple(o.bounds.max).all()
            && o.bounds.min.cmple(self.bounds.max).all()
            && (0..=12).any(|k| {
                let q = self.centre.lerp(o.centre, k as f32 / 12.0);
                self.eval(q) < -1.2 && o.eval(q) < -1.2
            })
    }

    /// Walks from the middle towards `base`, looking for a place well inside both.
    fn sits_in(&self, base: &Node) -> bool {
        let mut q = self.centre;
        for _ in 0..12 {
            if self.eval(q) > -1.2 {
                return false;
            }
            let d = base.eval(q);
            if d < -1.2 {
                return true;
            }
            let slope = Vec3::AXES.map(|e| base.eval(q + e * 0.2) - base.eval(q - e * 0.2));
            let way = Vec3::from_array(slope).normalize_or_zero();
            q -= way * (d + 1.5);
        }
        false
    }
}

/// Only the stones that hold on to `base`, directly or through each other.
pub(crate) fn held(stones: Vec<Stone>, base: &Node) -> Vec<Node> {
    let mut firm: Vec<bool> = stones.iter().map(|s| s.sits_in(base)).collect();
    let mut todo: Vec<usize> = (0..stones.len()).filter(|i| firm[*i]).collect();
    while let Some(i) = todo.pop() {
        for j in 0..stones.len() {
            if !firm[j] && stones[i].meets(&stones[j]) {
                firm[j] = true;
                todo.push(j);
            }
        }
    }
    stones
        .into_iter()
        .zip(firm)
        .filter(|(_, firm)| *firm)
        .map(|(s, _)| Node::Stone(Box::new(s)))
        .collect()
}

/// Flat triangles: either the skin of a solid, or a folded sheet.
#[derive(Clone, Debug)]
pub struct Facets {
    /// Corners, with a ball around each triangle to skip it quickly.
    faces: Vec<([Vec3; 3], Vec3, f32)>,
    /// Half thickness of a sheet; `None` for a closed solid.
    half: Option<f32>,
    bounds: Aabb,
}

impl Facets {
    fn new(faces: Vec<[Vec3; 3]>, half: Option<f32>) -> Self {
        let bounds = faces
            .iter()
            .flatten()
            .fold(Aabb::EMPTY, |b, &c| b.union(Aabb::new(c, c)))
            .expand(half.unwrap_or(0.0));
        let faces = faces
            .into_iter()
            .map(|f| {
                let mid = (f[0] + f[1] + f[2]) / 3.0;
                let far = f.iter().map(|c| c.distance(mid)).fold(0.0, f32::max);
                (f, mid, far)
            })
            .collect();
        Self {
            faces,
            half,
            bounds,
        }
    }

    pub(crate) fn sheet(faces: Vec<[Vec3; 3]>, half: f32) -> Node {
        Node::Facets(Box::new(Self::new(faces, Some(half))))
    }

    /// `faces` must close up completely.
    pub(crate) fn solid(faces: Vec<[Vec3; 3]>) -> Node {
        Node::Facets(Box::new(Self::new(faces, None)))
    }

    /// Whether a point is inside, by counting faces on the way out along X.
    fn holds(&self, p: Vec3) -> bool {
        let mut inside = false;
        for (f, mid, far) in &self.faces {
            if (p.z - mid.z).abs() > *far || (p.y - mid.y).abs() > *far || p.x > mid.x + far {
                continue;
            }
            let mut hit = false;
            for i in 0..3 {
                let (mut a, mut b) = (f[i], f[(i + 1) % 3]);
                if (a.z > p.z) == (b.z > p.z) {
                    continue;
                }
                // Always worked out the same way round, so that neighbours
                // agree on their shared edge.
                if a.z > b.z {
                    std::mem::swap(&mut a, &mut b);
                }
                hit ^= p.y < a.y + (p.z - a.z) / (b.z - a.z) * (b.y - a.y);
            }
            if hit {
                let n = (f[1] - f[0]).cross(f[2] - f[0]);
                let ahead = n.dot(f[0] - p) * n.x;
                inside ^= ahead > 0.0;
            }
        }
        inside
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let mut best = f32::INFINITY;
        for (f, mid, far) in &self.faces {
            let room = p.distance(*mid) - far;
            if room < best {
                best = best.min(triangle(p, f));
            }
        }
        match self.half {
            Some(half) => best - half,
            None if self.holds(p) => -best,
            None => best,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

/// Distance to a triangle.
fn triangle(p: Vec3, &[a, b, c]: &[Vec3; 3]) -> f32 {
    let n = (b - a).cross(c - a);
    let over = [(a, b), (b, c), (c, a)]
        .iter()
        .all(|&(u, v)| n.dot((v - u).cross(p - u)) >= 0.0);
    if over && n != Vec3::ZERO {
        return (n.dot(p - a) / n.length()).abs();
    }
    [(a, b), (b, c), (c, a)]
        .iter()
        .map(|&(u, v)| {
            let (w, e) = (p - u, v - u);
            let t = (w.dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
            (w - e * t).length_squared()
        })
        .fold(f32::INFINITY, f32::min)
        .sqrt()
}

/// Triangles between rows of points; `closed` joins each row's end to its
/// start. `flip` says which way to cut each cell.
pub(crate) fn mesh_rows(
    rows: &[Vec<Vec3>],
    closed: bool,
    mut flip: impl FnMut(usize, usize) -> bool,
) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for (j, w) in rows.windows(2).enumerate() {
        let n = w[0].len();
        for i in 0..if closed { n } else { n - 1 } {
            let k = (i + 1) % n;
            let (a, b, c, d) = (w[0][i], w[0][k], w[1][k], w[1][i]);
            if flip(j, i) {
                out.extend([[a, b, c], [a, c, d]]);
            } else {
                out.extend([[a, b, d], [b, c, d]]);
            }
        }
    }
    out
}

/// A flat band along a curving line, twisting as it goes.
#[derive(Clone, Debug)]
pub struct Band {
    line: Vec<Station>,
    half: f32,
    /// How much thicker the edges are, relative to `half`.
    rolled: f32,
    /// Widest half width, plus half of the longest step.
    far: f32,
    bounds: Aabb,
}

/// A place along a [`Band`].
#[derive(Clone, Debug)]
struct Station {
    at: Vec3,
    along: Vec3,
    side: Vec3,
    wide: f32,
}

impl Band {
    /// `line` gives each place and the way across to the band's edge there.
    pub(crate) fn node(line: &[(Vec3, Vec3)], half: f32, rolled: f32) -> Node {
        let n = line.len();
        let line: Vec<Station> = (0..n)
            .map(|i| {
                let (a, b) = (line[i.saturating_sub(1)].0, line[(i + 1).min(n - 1)].0);
                let along = (b - a).normalize_or(Vec3::Z);
                let (at, across) = line[i];
                let side = across - along * across.dot(along);
                Station {
                    at,
                    along,
                    side: side.normalize_or(along.any_orthonormal_vector()),
                    wide: across.length(),
                }
            })
            .collect();
        let step = line
            .windows(2)
            .map(|w| w[0].at.distance(w[1].at))
            .fold(0.0, f32::max);
        let thick = half * (1.0 + rolled);
        let far = line.iter().map(|q| q.wide).fold(0.0, f32::max) + thick + step * 0.5;
        let bounds = line.iter().fold(Aabb::EMPTY, |b, q| {
            let (l, h) = (q.at - q.side * q.wide, q.at + q.side * q.wide);
            b.union(Aabb::new(l.min(h), l.max(h)))
        });
        Node::Band(Box::new(Self {
            line,
            half,
            rolled,
            far,
            bounds: bounds.expand(thick + step * 0.5),
        }))
    }

    /// Never more than the distance to the band.
    fn clearance(&self, p: Vec3) -> f32 {
        let near = self
            .line
            .iter()
            .map(|q| q.at.distance_squared(p))
            .fold(f32::INFINITY, f32::min);
        near.sqrt() - self.far
    }

    /// Distance within the section halfway (`h`) between two places.
    fn section(&self, p: Vec3, a: &Station, b: &Station, h: f32) -> f32 {
        let v = p - a.at.lerp(b.at, h);
        let side = a.side.lerp(b.side, h).normalize_or(a.side);
        let along = a.along.lerp(b.along, h).normalize_or(a.along);
        let wide = a.wide + (b.wide - a.wide) * h;
        let (x, y) = (v.dot(side).abs(), v.dot(along.cross(side)).abs());
        let near = ((x - wide) / (self.half * 2.0) + 1.6).clamp(0.0, 1.0);
        let thick = self.half * (1.0 + self.rolled * near * near * (3.0 - 2.0 * near));
        // Slightly rounded edges.
        let round = self.half * 0.3;
        let q = Vec2::new(x - wide, y - thick) + round;
        let slope = 1.0 + self.rolled * 0.35;
        (q.max(Vec2::ZERO).length() + q.max_element().min(0.0) - round) / slope
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let clear = self.clearance(p);
        if clear > 3.0 {
            return clear;
        }
        let mut best = f32::INFINITY;
        let last = self.line.len() - 2;
        for (i, w) in self.line.windows(2).enumerate() {
            let (a, b) = (&w[0], &w[1]);
            // Between the planes across the band at either end of this piece.
            let (da, db) = ((p - a.at).dot(a.along), (p - b.at).dot(b.along));
            let d = if da >= 0.0 && db <= 0.0 {
                self.section(p, a, b, da / (da - db).max(1e-9))
            } else if i == 0 && da < 0.0 {
                self.section(p, a, b, 0.0).max(-da)
            } else if i == last && db > 0.0 {
                self.section(p, a, b, 1.0).max(db)
            } else {
                continue;
            };
            best = best.min(d);
        }
        if best.is_finite() {
            best
        } else {
            clear.max(1.0)
        }
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        (self.clearance(p), 1e6)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

/// A body whose radius varies around and along an upright axis at the origin.
#[derive(Clone, Debug)]
pub struct Lathe {
    /// Radii, a row for each height.
    radii: Vec<f32>,
    around: usize,
    up: usize,
    z: (f32, f32),
    least: f32,
    most: f32,
    /// Fastest the radius changes per radian and per mm of height.
    steep: Vec2,
}

impl Lathe {
    /// `radius` is given the angle and the height.
    pub(crate) fn new(z: (f32, f32), radius: impl Fn(f32, f32) -> f32) -> Self {
        let around = 512;
        let up = ((z.1 - z.0) / 0.8).ceil().clamp(8.0, 400.0) as usize;
        let mut radii = Vec::with_capacity(around * (up + 1));
        for k in 0..=up {
            let h = z.0 + (z.1 - z.0) * k as f32 / up as f32;
            radii.extend((0..around).map(|i| radius(TAU * i as f32 / around as f32, h).max(1.0)));
        }
        let mut body = Self {
            around,
            up,
            z,
            least: radii.iter().copied().fold(f32::INFINITY, f32::min),
            most: radii.iter().copied().fold(0.0, f32::max),
            steep: Vec2::ZERO,
            radii,
        };
        for k in 0..up {
            for i in 0..around {
                body.steep = body.steep.max(body.cell(i, k, Vec2::ZERO).1.abs());
                body.steep = body.steep.max(body.cell(i, k, Vec2::ONE).1.abs());
            }
        }
        body
    }

    pub(crate) fn node(z: (f32, f32), radius: impl Fn(f32, f32) -> f32) -> Node {
        Node::Lathe(Box::new(Self::new(z, radius)))
    }

    /// Radius part of the way across a cell, and its slopes there.
    fn cell(&self, i: usize, k: usize, f: Vec2) -> (f32, Vec2) {
        let at = |i: usize, k: usize| self.radii[i % self.around + k * self.around];
        let (a, b, c, d) = (at(i, k), at(i + 1, k), at(i, k + 1), at(i + 1, k + 1));
        let (low, high) = (a + (b - a) * f.x, c + (d - c) * f.x);
        let turn = (b - a) + ((d - c) - (b - a)) * f.y;
        let step = Vec2::new(
            TAU / self.around as f32,
            (self.z.1 - self.z.0) / self.up as f32,
        );
        (low + (high - low) * f.y, Vec2::new(turn, high - low) / step)
    }

    fn at(&self, p: Vec3) -> (f32, Vec2) {
        let a = (p.y.atan2(p.x) / TAU).rem_euclid(1.0) * self.around as f32;
        let h = ((p.z - self.z.0) / (self.z.1 - self.z.0)).clamp(0.0, 1.0) * self.up as f32;
        let (i, k) = (a as usize, (h as usize).min(self.up - 1));
        self.cell(i, k, Vec2::new(a - i as f32, h - k as f32))
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let r = p.truncate().length();
        let (radius, slope) = self.at(p);
        let around = slope.x / r.max(radius * 0.5);
        let d = (r - radius) / (1.0 + around * around + slope.y * slope.y).sqrt();
        d.max(self.z.0 - p.z).max(p.z - self.z.1)
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let r = p.truncate().length();
        let gap = r - self.at(p).0;
        let ends = (self.z.0 - p.z).max(p.z - self.z.1);
        // Slopes matter more nearer the axis, so allow for the nearest that
        // the surface could be.
        let slope = |near: f32| {
            let around = self.steep.x / near.max(0.1);
            (1.0 + around * around + self.steep.y * self.steep.y).sqrt()
        };
        let d = if gap > 0.0 {
            (gap / slope(self.least)).max(r - self.most)
        } else {
            -((-gap / slope(r * 0.5)).min(r * 0.5).max(self.least - r))
        };
        let (d, near) = (d.max(ends), self.eval(p));
        (d.min(near), d.max(near))
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::new(
            Vec2::splat(-self.most).extend(self.z.0),
            Vec2::splat(self.most).extend(self.z.1),
        )
    }
}

/// Bone-like foam filling a body: bars where three bubbles meet, and a net
/// over the outside so it ends cleanly.
#[derive(Clone, Debug)]
pub struct Foam {
    body: Node,
    cell: f32,
    /// Half thickness of the bars.
    half: f32,
    /// Share of the gaps between bubbles closed by a thin skin, 0 to 1.
    skins: f32,
    first: Vec3,
    dims: [usize; 3],
    /// Middle of the bubble in every cell, and a random number for it.
    bubbles: Vec<(Vec3, f32)>,
}

impl Foam {
    /// Depth of the net on the outside, relative to the bars.
    const NET: f32 = 1.1;
    const BLEND: f32 = 3.0;

    pub(crate) fn new(
        body: Node,
        cell: f32,
        half: f32,
        skins: f32,
        jitter: f32,
        r: &mut Rng,
    ) -> Self {
        let b = body.bounds();
        let first = b.min - cell * 3.0;
        let dims = ((b.size() / cell).ceil().as_uvec3() + 6)
            .to_array()
            .map(|d| d as usize);
        let mut bubbles = Vec::with_capacity(dims.iter().product());
        for z in 0..dims[2] {
            for y in 0..dims[1] {
                for x in 0..dims[0] {
                    let j = Vec3::new(r.signed(), r.signed(), r.signed()) * 0.5 * jitter + 0.5;
                    let at = Vec3::new(x as f32, y as f32, z as f32) + j;
                    bubbles.push((first + at * cell, r.f32()));
                }
            }
        }
        Self {
            body,
            cell,
            half,
            skins,
            first,
            dims,
            bubbles,
        }
    }

    /// Distances to the three nearest bubbles, and whether a skin closes the
    /// gap between the first two.
    fn nearest(&self, p: Vec3) -> ([f32; 3], bool) {
        let q = (p - self.first) / self.cell;
        let (cell, base) = floor(q);
        // How far off the cells from two before to two after are along each
        // axis, squared.
        let gaps: [[f32; 5]; 3] = std::array::from_fn(|k| {
            std::array::from_fn(|i| {
                let c = base[k] + (i as f32 - 2.0);
                let off = (c - q[k]).max(q[k] - c - 1.0).max(0.0) * self.cell;
                off * off
            })
        });
        let mut near = [(f32::INFINITY, 0.0); 3];
        for ring in 0..3i32 {
            let gap = |k: usize, o: i32| gaps[k][(o + 2) as usize];
            // The nearest cells of the ring are straight along the axes.
            if (0..3).all(|k| gap(k, -ring).min(gap(k, ring)) >= near[2].0) {
                break;
            }
            for z in -ring..=ring {
                for y in -ring..=ring {
                    // Those in between are in the rings before.
                    let inner = z.abs().max(y.abs()) < ring;
                    let step = if inner { 2 * ring as usize } else { 1 };
                    for x in (-ring..=ring).step_by(step) {
                        if gap(0, x) + gap(1, y) + gap(2, z) >= near[2].0 {
                            continue;
                        }
                        let at = [cell[0] + x, cell[1] + y, cell[2] + z];
                        let i: [usize; 3] =
                            std::array::from_fn(|k| (at[k].max(0) as usize).min(self.dims[k] - 1));
                        let (at, id) =
                            self.bubbles[i[0] + self.dims[0] * (i[1] + self.dims[1] * i[2])];
                        let d = at.distance_squared(p);
                        if near[..].iter().any(|n| n.0 == d) {
                            continue;
                        }
                        if d < near[2].0 {
                            near[2] = (d, id);
                            near.sort_by(|a, b| a.0.total_cmp(&b.0));
                        }
                    }
                }
            }
        }
        let pair = (near[0].1 + near[1].1).fract();
        (near.map(|n| n.0.sqrt()), pair < self.skins)
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let body = self.body.eval(p);
        if body > 4.0 {
            return body;
        }
        let ([a, b, c], skin) = self.nearest(p);
        let bars = (c - a) * 0.75 - self.half;
        let depth = self.half * Self::NET;
        let net = ((b - a) * 0.62 - self.half).max((body + depth).abs() - depth);
        let mut d = smin(bars.max(body), net, Self::BLEND);
        if skin {
            d = smin(
                d,
                ((b - a) * 0.6 - 0.9).max(body + depth * 0.5),
                Self::BLEND,
            );
        }
        d.max(body)
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let (lo, _) = self.body.bound_range(p);
        if lo > self.cell {
            return (lo, 1e6);
        }
        // Everything solid lies near a wall between two bubbles.
        let ([a, b, _], _) = self.nearest(p);
        let wall = (b - a - (self.half + Self::BLEND * 0.5) / 0.6) * 0.5;
        (lo.max(wall), 1e6)
    }

    pub fn bounds(&self) -> Aabb {
        self.body.bounds()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(half: f32) -> Vec<(Vec3, f32)> {
        Vec3::AXES
            .into_iter()
            .flat_map(|a| [(a, half), (-a, half)])
            .collect()
    }

    #[test]
    fn gems_find_their_corners_and_move() {
        let g = Gem::new(cube(5.0)).unwrap();
        assert_eq!(g.corners.len(), 8);
        assert_eq!(g.bounds(), Aabb::new(Vec3::splat(-5.0), Vec3::splat(5.0)));
        let g = g.bevel(1.0);
        assert!(g.eval(Vec3::new(4.9, 4.9, 0.0)) > 0.0);
        assert!(g.eval(Vec3::new(4.9, 0.0, 0.0)) < 0.0);
        let turn = Quat::from_rotation_z(0.7);
        let to = Vec3::new(20.0, 3.0, -8.0);
        let m = g.clone().moved(Vec3::ONE, turn, to);
        for q in [Vec3::ZERO, Vec3::new(4.0, -3.0, 6.0), Vec3::splat(9.0)] {
            let at = turn * (q - Vec3::ONE) + Vec3::ONE + to;
            assert!((g.eval(q) - m.eval(at)).abs() < 1e-3);
        }
        // Nothing lies behind two planes facing away from each other.
        let mut none = cube(5.0);
        none.push((Vec3::X, -6.0));
        assert!(Gem::new(none).is_none());
    }

    #[test]
    fn closed_facets_know_their_inside() {
        // An octahedron.
        let ring = |z: f32, s: f32| -> Vec<Vec3> {
            (0..4)
                .map(|i| (Vec2::from_angle(TAU * i as f32 / 4.0) * s).extend(z))
                .collect()
        };
        let rows = [ring(-10.0, 0.0), ring(0.0, 10.0), ring(10.0, 0.0)];
        let f = Facets::solid(mesh_rows(&rows, true, |_, _| true));
        let mut r = Rng::new(4);
        for _ in 0..3000 {
            let p = Vec3::new(r.signed(), r.signed(), r.signed()) * 12.0;
            let exact = p.abs().element_sum() < 10.0;
            assert_eq!(f.eval(p) < 0.0, exact, "{p}");
        }
    }

    #[test]
    fn lathes_measure_plain_cylinders() {
        let c = Lathe::new((0.0, 50.0), |_, _| 20.0);
        assert!((c.eval(Vec3::new(30.0, 0.0, 25.0)) - 10.0).abs() < 1e-3);
        assert!((c.eval(Vec3::new(0.0, 15.0, 25.0)) + 5.0).abs() < 1e-3);
    }
}
