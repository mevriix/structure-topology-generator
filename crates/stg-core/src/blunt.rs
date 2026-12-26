//! Blunts points and edges too thin to print.
//!
//! Where a shape tapers to nothing (the tip of a crystal, the rim of a hole
//! cut through a thin skin) the printer can't lay down a clean line, and leaves
//! blobs, strings or a tip that snaps off. This rolls a ball of the smallest
//! printable width round the inside of the surface and trims whatever sticks
//! out well past everywhere the ball fits.
//!
//! Right-angled edges and corners stay as they are, and so does anything thin
//! that joins two parts, such as a fine strand or a skin: losing those would
//! change the design or make it fall apart.

use std::collections::HashSet;

use glam::Vec3;
use rayon::prelude::*;

/// How far past the ball's centre material may reach, in ball radii. The edge
/// of a box is at √2.
const REACH: f32 = 1.5;
/// Leave tips alone that stick out less than this beyond that, in ball radii,
/// plus as much in voxels. The corner of a box is at √3, so it stays sharp.
const SPARE: f32 = 0.25;

/// A spot where the surface crosses the grid.
#[derive(Clone, Copy)]
pub(crate) struct Crossing {
    pub at: Vec3,
    /// Which way the surface faces; zero if there's no telling.
    pub normal: Vec3,
}

/// The grid of samples, as far as this needs to know it.
pub(crate) trait Samples: Sync {
    fn voxel(&self) -> f32;
    /// Points along each axis.
    fn dims(&self) -> [usize; 3];
    fn position(&self, p: Point) -> Vec3;
    /// Below zero inside. Only near the surface is it a distance.
    fn value(&self, p: Point) -> f32;

    fn inside(&self, p: Point) -> bool {
        self.value(p) < 0.0
    }
}

/// A grid point.
pub(crate) type Point = [i32; 3];

/// What has to go from a shape.
pub(crate) struct Cuts {
    /// The surface, and the centres of the balls that fit against it.
    surface: Buckets,
    centres: Buckets,
    r: f32,
    voxel: f32,
    origin: Vec3,
    /// Grid cells where something is cut, by their first corner. Thin parts
    /// elsewhere stay.
    cells: Marks,
}

impl Cuts {
    /// The distance at `p` after cutting, from the one before.
    pub fn apply(&self, p: Vec3, d: f32) -> f32 {
        if !self.reaches(p) {
            return d;
        }
        let past = self.past(p);
        // Deep inside there are no centres either, but there the ball fits.
        if past > d && (past < 0.0 || self.surface.any_within(p, self.r)) {
            past
        } else {
            d
        }
    }

    /// Whether anything is cut in the grid cell around `p`.
    pub fn reaches(&self, p: Vec3) -> bool {
        self.cells.has(below(p, self.origin, self.voxel))
    }

    /// The first corner of every cell something is cut in.
    pub fn cells(&self) -> impl Iterator<Item = Point> {
        self.cells.all()
    }

    /// How far `p` is out of reach of the ball.
    fn past(&self, p: Vec3) -> f32 {
        let reach = REACH * self.r;
        self.centres.nearest(p, reach + self.voxel) - reach
    }
}

/// Find everything thinner than `width` that has to go, if there is anything.
pub(crate) fn blunt(grid: &impl Samples, surface: &[Crossing], width: f32) -> Option<Cuts> {
    // What's left reaches a little past the ball, so it has to be larger for the
    // end to come out about as wide as asked.
    let r = 0.65 * width;
    let (voxel, origin) = (grid.voxel(), grid.position([0; 3]));

    // Where the ball fits when pushed up against the surface from inside.
    let points = Buckets::new(surface.iter().map(|c| c.at).collect(), r);
    let clear = 0.9 * r - 0.1 * voxel;
    let fits: Vec<Option<Vec3>> = surface
        .par_iter()
        .with_min_len(1024)
        .map(|c| {
            let centre = c.at - c.normal * r;
            // Pushed into something thinner than itself, it comes out the other
            // side, and might fit there.
            let fits = c.normal != Vec3::ZERO
                && !points.any_within(centre, clear)
                && between(grid, centre) < 0.0;
            fits.then_some(centre)
        })
        .collect();
    if fits.iter().all(Option::is_some) {
        return None;
    }
    // Next to an edge the ball can't sit straight behind the surface. Roll it
    // away from whatever it runs into, to find how far into the edge it goes.
    let rolled: Vec<Vec3> = surface
        .par_iter()
        .zip(&fits)
        .filter(|(c, fit)| fit.is_none() && c.normal != Vec3::ZERO)
        .filter_map(|(c, _)| {
            let mut centre = c.at - c.normal * r;
            for _ in 0..12 {
                let Some(hit) = points.nearest_point(centre, r) else {
                    break;
                };
                let away = centre - hit;
                if away.length() > 0.97 * r {
                    break;
                }
                centre += away.normalize_or_zero() * (r - away.length());
            }
            let fits = !points.any_within(centre, clear) && between(grid, centre) < 0.0;
            fits.then_some(centre)
        })
        .collect();
    let centres = fits.iter().flatten().copied().chain(rolled).collect();
    let mut cuts = Cuts {
        surface: points,
        centres: Buckets::new(centres, REACH * r + voxel),
        r,
        voxel,
        origin,
        cells: Marks::new(grid.dims()),
    };

    // The surface out of reach of the ball, and the grid points around it:
    // those just outside too, as a sharp rim can run between grid points.
    let bare: Vec<(Vec3, f32)> = surface
        .par_iter()
        .zip(&fits)
        .filter(|(_, fit)| fit.is_none())
        .map(|(c, _)| (c.at, cuts.past(c.at)))
        .filter(|(_, past)| *past > 0.0)
        .collect();
    let steps = (r / voxel).ceil() as i32;
    let near = r.max(1.8 * voxel);
    let found: Vec<Vec<(Point, bool)>> = bare
        .par_iter()
        .with_min_len(64)
        .map(|&(at, past)| {
            let from = below(at, origin, voxel);
            cube(-steps, steps + 1)
                .filter_map(|o| {
                    let p = add(from, o);
                    let q = grid.position(p);
                    let corner = o.iter().all(|c| (0..=1).contains(c));
                    let close = q.distance(at) <= near && (corner || grid.inside(p));
                    (close && cuts.past(q) > 0.0)
                        .then_some((p, corner && past > SPARE * (r + voxel)))
                })
                .collect()
        })
        .collect();
    let (mut thin, mut long) = (Marks::new(grid.dims()), Marks::new(grid.dims()));
    let mut order = Vec::new();
    for (p, sticks_out) in found.into_iter().flatten() {
        if thin.add(p) {
            order.push(p);
        }
        if sticks_out {
            long.add(p);
        }
    }

    let mut any = false;
    for start in order {
        // Taken off the marks as they're dealt with.
        if !thin.remove(start) {
            continue;
        }
        // One thin bit, and the solid points around it that stay.
        let mut bit = vec![start];
        let mut near = Vec::new();
        let mut i = 0;
        while i < bit.len() {
            let p = bit[i];
            for q in cube(-1, 1).map(|o| add(p, o)) {
                if thin.remove(q) {
                    bit.push(q);
                } else if grid.inside(q) {
                    near.push(q);
                }
            }
            i += 1;
        }
        if !bit.iter().any(|p| long.has(*p)) {
            continue;
        }
        let bits: HashSet<Point> = bit.iter().copied().collect();
        let roots = near.into_iter().filter(|q| !bits.contains(q)).collect();
        if in_one_place(roots) {
            any = true;
            for p in bit {
                cube(-2, 1).for_each(|o| {
                    cuts.cells.add(add(p, o));
                });
            }
        }
    }
    any.then_some(cuts)
}

/// A yes or no for every grid point.
struct Marks {
    dims: [usize; 3],
    bits: Vec<u64>,
}

impl Marks {
    fn new(dims: [usize; 3]) -> Self {
        let n: usize = dims.iter().product();
        Self {
            dims,
            bits: vec![0; n.div_ceil(64)],
        }
    }

    /// Nothing for points past the end of the grid.
    fn place(&self, p: Point) -> Option<(usize, u64)> {
        let [x, y, z] = p.map(|c| c as usize);
        // Below zero wraps round to far past the end.
        let [nx, ny, nz] = self.dims;
        let i = (x < nx && y < ny && z < nz).then(|| x + nx * (y + ny * z))?;
        Some((i / 64, 1 << (i % 64)))
    }

    fn has(&self, p: Point) -> bool {
        self.place(p).is_some_and(|(i, b)| self.bits[i] & b != 0)
    }

    /// Whether it wasn't there yet.
    fn add(&mut self, p: Point) -> bool {
        let Some((i, b)) = self.place(p) else {
            return false;
        };
        let new = self.bits[i] & b == 0;
        self.bits[i] |= b;
        new
    }

    /// Whether it was there.
    fn remove(&mut self, p: Point) -> bool {
        let Some((i, b)) = self.place(p) else {
            return false;
        };
        let had = self.bits[i] & b != 0;
        self.bits[i] &= !b;
        had
    }

    fn all(&self) -> impl Iterator<Item = Point> {
        let [nx, ny, _] = self.dims;
        let words = self.bits.iter().enumerate().filter(|(_, w)| **w != 0);
        words.flat_map(move |(i, w)| {
            (0..64).filter(move |b| w >> b & 1 == 1).map(move |b| {
                let i = i * 64 + b;
                [i % nx, i / nx % ny, i / nx / ny].map(|c| c as i32)
            })
        })
    }
}

/// The value at `p`, from the grid points around it.
fn between(grid: &impl Samples, p: Vec3) -> f32 {
    let voxel = grid.voxel();
    let from = below(p, grid.position([0; 3]), voxel);
    let t = ((p - grid.position(from)) / voxel).to_array();
    cube(0, 1)
        .map(|o| {
            let part = |k: usize| if o[k] == 1 { t[k] } else { 1.0 - t[k] };
            grid.value(add(from, o)).clamp(-voxel, voxel) * part(0) * part(1) * part(2)
        })
        .sum()
}

fn below(p: Vec3, origin: Vec3, voxel: f32) -> Point {
    ((p - origin) / voxel).floor().as_ivec3().to_array()
}

/// Whether the points are all together, give or take small gaps. If not,
/// they're the two ends of something that joins them.
fn in_one_place(mut points: HashSet<Point>) -> bool {
    let Some(&first) = points.iter().next() else {
        return true;
    };
    points.remove(&first);
    let mut todo = vec![first];
    while let Some(p) = todo.pop() {
        if points.is_empty() {
            break;
        }
        for q in cube(-2, 2).map(|o| add(p, o)) {
            if points.remove(&q) {
                todo.push(q);
            }
        }
    }
    points.is_empty()
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Every offset with each part from `lo` to `hi`.
fn cube(lo: i32, hi: i32) -> impl Iterator<Item = Point> {
    (lo..=hi).flat_map(move |z| (lo..=hi).flat_map(move |y| (lo..=hi).map(move |x| [x, y, z])))
}

/// Points sorted by where they are, to find those near a spot quickly.
struct Buckets {
    points: Vec<Vec3>,
    /// Where each bucket starts in `points`. Cells share buckets at random,
    /// which only costs a little time.
    starts: Vec<u32>,
    size: f32,
}

impl Buckets {
    /// `size` is the furthest that will be looked for.
    fn new(points: Vec<Vec3>, size: f32) -> Self {
        let n = points.len().next_power_of_two();
        let keys: Vec<u32> = points
            .par_iter()
            .map(|p| bucket(cell(*p, size), n) as u32)
            .collect();
        let mut starts = vec![0u32; n + 2];
        for k in &keys {
            starts[*k as usize + 2] += 1;
        }
        for i in 2..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut sorted = vec![Vec3::ZERO; points.len()];
        for (k, p) in keys.iter().zip(&points) {
            let next = &mut starts[*k as usize + 1];
            sorted[*next as usize] = *p;
            *next += 1;
        }
        starts.pop();
        Self {
            points: sorted,
            starts,
            size,
        }
    }

    fn around(&self, p: Vec3, r: f32) -> impl Iterator<Item = &Vec3> {
        let (lo, hi) = (cell(p - r, self.size), cell(p + r, self.size));
        let n = self.starts.len() - 1;
        (lo[2]..=hi[2])
            .flat_map(move |z| {
                (lo[1]..=hi[1]).flat_map(move |y| (lo[0]..=hi[0]).map(move |x| [x, y, z]))
            })
            .flat_map(move |c| {
                let b = bucket(c, n);
                &self.points[self.starts[b] as usize..self.starts[b + 1] as usize]
            })
    }

    fn any_within(&self, p: Vec3, r: f32) -> bool {
        self.around(p, r).any(|q| q.distance_squared(p) < r * r)
    }

    /// The nearest point closer than `r`.
    fn nearest_point(&self, p: Vec3, r: f32) -> Option<Vec3> {
        self.around(p, r)
            .map(|q| (q.distance_squared(p), *q))
            .filter(|(d, _)| *d < r * r)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, q)| q)
    }

    /// Distance to the nearest point, or `r` if none is closer.
    fn nearest(&self, p: Vec3, r: f32) -> f32 {
        self.around(p, r)
            .map(|q| q.distance_squared(p))
            .fold(r * r, f32::min)
            .sqrt()
    }
}

fn cell(p: Vec3, size: f32) -> Point {
    (p / size).floor().as_ivec3().to_array()
}

fn bucket([x, y, z]: Point, n: usize) -> usize {
    let h = (x as u32).wrapping_mul(0x8DA6_B343)
        ^ (y as u32).wrapping_mul(0xD816_3841)
        ^ (z as u32).wrapping_mul(0xCB1A_B31F);
    (h ^ h >> 15) as usize & (n - 1)
}
