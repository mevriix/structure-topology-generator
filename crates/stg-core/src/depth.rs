//! Distances measured on a coarse grid, worked out once per shape: how deep
//! inside a shape each spot really is, and how far it is from open air.
//!
//! A joined shape only knows how deep a point is in each of its parts. Where
//! two parts merely touch, or overlap by little, a point between them is just
//! under the surface of both, though it may be in the middle of solid material.
//! [`DepthMap`] measures the distance to the nearest empty spot instead.
//!
//! [`Filled`] closes the crevices left inside a shape where its parts don't
//! quite meet. Nobody sees them, but a slicer runs walls round every one.

use glam::Vec3;
use rayon::prelude::*;

use crate::local::Wrap;
use crate::mesh::{GridPoints, grid_points};
use crate::sdf::{Aabb, Node};

/// Spacing of the grid for depths, mm. The same at every export detail, so that previews
/// and exports are weathered alike.
const SPACING: f32 = 1.5;
/// Most grid points, 4 bytes each. Enough for a part that fills the printer at
/// this spacing; anything larger gets a coarser grid.
const MAX_POINTS: usize = 8_000_000;

/// How far each spot is from the nearest of a set of grid points.
#[derive(Clone, Debug)]
pub(crate) struct Distances {
    origin: Vec3,
    spacing: f32,
    dims: [usize; 3],
    /// At each grid point, x fastest.
    values: Vec<f32>,
}

impl Distances {
    /// To the grid points where the distance to `shape` passes `test`.
    fn to(shape: &Node, spacing: f32, test: impl Fn(f32) -> bool + Sync) -> Self {
        Self::from(&grid_points(shape, spacing, MAX_POINTS, test))
    }

    /// To the points that are hits.
    pub fn from(grid: &GridPoints) -> Self {
        let [nx, ny, nz] = grid.dims;
        let far = (nx * nx + ny * ny + nz * nz) as f32;
        // Squared distances, in grid steps: along x first, then y, then z.
        let mut d: Vec<f32> = grid
            .hits
            .par_iter()
            .map(|hit| if *hit { 0.0 } else { far })
            .collect();
        d.par_chunks_mut(nx).for_each(spread);
        d.par_chunks_mut(nx * ny).for_each(|layer| {
            let mut line = vec![0.0; ny];
            for x in 0..nx {
                (0..ny).for_each(|y| line[y] = layer[x + nx * y]);
                spread(&mut line);
                (0..ny).for_each(|y| layer[x + nx * y] = line[y]);
            }
        });
        let columns: Vec<Vec<f32>> = (0..nx * ny)
            .into_par_iter()
            .map(|i| {
                let mut line: Vec<f32> = (0..nz).map(|z| d[i + nx * ny * z]).collect();
                spread(&mut line);
                line
            })
            .collect();
        d.par_chunks_mut(nx * ny)
            .enumerate()
            .for_each(|(z, layer)| {
                for (v, column) in layer.iter_mut().zip(&columns) {
                    *v = column[z].sqrt() * grid.spacing;
                }
            });
        Self {
            origin: grid.origin,
            spacing: grid.spacing,
            dims: grid.dims,
            values: d,
        }
    }

    /// Evens out the steps of the grid, so that they don't show as teeth: each
    /// value becomes a bell-shaped average of those up to 6 steps away.
    pub fn smooth(mut self) -> Self {
        // Row 12 of Pascal's triangle, from the middle out.
        const BELL: [f32; 7] = [924.0, 792.0, 495.0, 220.0, 66.0, 12.0, 1.0];
        let [nx, ny, nz] = self.dims;
        for (step, n) in [(1, nx), (nx, ny), (nx * ny, nz)] {
            let old = &self.values;
            // A row at a time, as that is how they are laid out.
            let rows = (0..ny * nz).into_par_iter().flat_map_iter(|row| {
                let start = row * nx;
                let mut sum = vec![0.0; nx];
                for (away, share) in BELL.iter().enumerate() {
                    let share = share / 4096.0;
                    if step == 1 {
                        for (x, sum) in sum.iter_mut().enumerate() {
                            let before = old[start + x.saturating_sub(away)];
                            let after = old[start + (x + away).min(n - 1)];
                            *sum += share * if away == 0 { before } else { before + after };
                        }
                        continue;
                    }
                    let at = start / step % n;
                    let line = |to: usize| &old[start + to * step - at * step..][..nx];
                    let before = line(at.saturating_sub(away));
                    let after = line((at + away).min(n - 1));
                    for ((sum, a), b) in sum.iter_mut().zip(before).zip(after) {
                        *sum += share * if away == 0 { *a } else { a + b };
                    }
                }
                sum
            });
            self.values = rows.collect();
        }
        self
    }

    /// At each grid point, x fastest.
    pub fn values(&self) -> &[f32] {
        &self.values
    }

    /// 0 off the grid.
    pub fn at(&self, p: Vec3) -> f32 {
        let q = (p - self.origin) / self.spacing;
        let last = Vec3::from_array(self.dims.map(|n| n as f32 - 1.0));
        if !(q.cmpge(Vec3::ZERO).all() && q.cmplt(last).all()) {
            return 0.0;
        }
        let low = q.floor();
        let f = q - low;
        let [nx, ny, _] = self.dims;
        let i = low.x as usize + nx * (low.y as usize + ny * low.z as usize);
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let along_x = |i: usize| mix(self.values[i], self.values[i + 1], f.x);
        let across = |i: usize| mix(along_x(i), along_x(i + nx), f.y);
        mix(across(i), across(i + nx * ny), f.z)
    }
}

/// Real depths inside a shape.
#[derive(Clone, Debug)]
pub(crate) struct DepthMap(Distances);

impl DepthMap {
    pub fn new(shape: &Node) -> Self {
        Self(Distances::to(shape, SPACING, |d| d >= 0.0))
    }

    /// The distance at `p`, given the one the parts make of it: lower where `p`
    /// is certainly deeper inside than that.
    pub fn deepen(&self, d: f32, p: Vec3) -> f32 {
        if d >= 0.0 {
            return d;
        }
        // The nearest grid point outside can be about a step past the surface.
        d.min(self.0.spacing - self.0.at(p))
    }
}

/// Spacing of the grid used to find open air, mm.
const AIR_SPACING: f32 = 1.0;
/// Air counts as open where a ball of this radius fits, mm.
const BALL: f32 = 1.25;
/// Narrower gaps are kept this far in from open air, mm, so that grooves and
/// joints still show on the outside.
const KEEP: f32 = 3.5;

/// Hidden air counts as open where a ball of this radius fits, mm: a hollow that
/// size is part of the design, and slices cleanly.
const HOLLOW: f32 = 1.5;
/// Hidden air is kept this far in from what can be seen, mm.
const EDGE: f32 = 3.0;

/// Air counts as seen when it is from this many of the 96 directions tried, so
/// that a glimpse down a long crack doesn't count.
const VIEWS: u64 = 12;

/// A shape with the crevices inside it filled.
#[derive(Clone, Debug)]
pub struct Filled {
    base: Node,
    /// To the nearest open air.
    open: Distances,
    /// Everything further than this from open air is solid.
    keep: f32,
    /// No air further than this from the shape gets filled.
    reach: f32,
}

impl Filled {
    /// Fills narrow gaps well away from open air, whether or not they show.
    pub(crate) fn narrow(base: Node) -> Self {
        let open = Distances::to(&base, AIR_SPACING, |d| d >= BALL);
        Self {
            reach: BALL + open.spacing,
            base,
            open,
            keep: BALL + KEEP,
        }
    }

    /// Fills narrow gaps that can't be seen from any side.
    pub(crate) fn hidden(base: Node) -> Self {
        let mut grid = grid_points(&base, AIR_SPACING, MAX_POINTS, |d| d >= 0.0);
        let seen = in_sight(&grid);
        let roomy = has_room(&grid);
        grid.hits = seen
            .into_par_iter()
            .zip(roomy)
            .map(|(seen, roomy)| seen || roomy)
            .collect();
        Self {
            reach: HOLLOW + 4.0 * grid.spacing,
            open: Distances::from(&grid).smooth(),
            base,
            keep: EDGE,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.base.bounds()
    }

    /// Distance to what's out of reach of open air, all of which is solid.
    fn core(&self, p: Vec3) -> f32 {
        self.keep - self.open.at(p)
    }
}

impl Wrap for Filled {
    fn base(&self) -> &Node {
        &self.base
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        base(p).min(self.core(p))
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        let (lo, hi) = base(p);
        // Reading between grid points can be off by up to a step.
        let (core, off) = (self.core(p), self.open.spacing);
        // Only air close to the shape gets filled, so there's none far from it.
        let filled = (core - off).max(lo - self.reach);
        (lo.min(filled), hi.min(core + off))
    }

    fn spread(&self, _: Vec3, r: f32) -> f32 {
        r
    }
}

/// Which points of a grid of air have no solid point within [`HOLLOW`]. Measured
/// on the grid, as the shape's own distances can be too low between its parts.
fn has_room(air: &GridPoints) -> Vec<bool> {
    let [nx, ny, nz] = air.dims.map(|n| n as i32);
    let far = (HOLLOW / air.spacing) as i32;
    let near: Vec<[i32; 3]> = (-far..=far)
        .flat_map(|z| (-far..=far).flat_map(move |y| (-far..=far).map(move |x| [x, y, z])))
        .filter(|d| ((d.iter().map(|v| v * v).sum::<i32>() as f32).sqrt() * air.spacing) < HOLLOW)
        .collect();
    (0..air.hits.len() as i32)
        .into_par_iter()
        .map(|i| {
            let (x, y, z) = (i % nx, i / nx % ny, i / nx / ny);
            near.iter().all(|[dx, dy, dz]| {
                let (x, y, z) = (x + dx, y + dy, z + dz);
                let on = (0..nx).contains(&x) && (0..ny).contains(&y) && (0..nz).contains(&z);
                !on || air.hits[(x + nx * (y + ny * z)) as usize]
            })
        })
        .collect()
}

/// Which points of a grid of air can be seen from outside, looking along the
/// lines through the grid that go one or two steps along each axis at a time.
fn in_sight(air: &GridPoints) -> Vec<bool> {
    let [nx, ny, nz] = air.dims;
    // One bit per point, in rows along x: a row is looked at in one go.
    let words = nx.div_ceil(64);
    let mut rows = vec![0u64; words * ny * nz];
    rows.par_chunks_mut(words)
        .zip(air.hits.par_chunks(nx))
        .for_each(|(row, hits)| {
            // Past the end counts as air.
            row.fill(!0);
            for (x, hit) in hits.iter().enumerate() {
                row[x / 64] ^= (!*hit as u64) << (x % 64);
            }
        });
    let rows = &rows;
    // A row moved by `by` points, with air coming in at the end.
    let moved = |row: &[u64], by: i32, i: usize| -> u64 {
        let next = |j: Option<usize>| j.and_then(|j| row.get(j)).copied().unwrap_or(!0);
        match by {
            0 => row[i],
            1.. => row[i] << by | next(i.checked_sub(1)) >> (64 - by),
            _ => row[i] >> -by | next(Some(i + 1)) << (64 + by),
        }
    };
    let look = |[dx, dy, dz]: [i32; 3]| -> Vec<u64> {
        let mut seen = vec![0u64; rows.len()];
        let mut line = vec![0u64; words];
        // In order, so that whatever is one step back is done first.
        for k in 0..nz as i32 {
            let z = if dz < 0 { nz as i32 - 1 - k } else { k };
            for m in 0..ny as i32 {
                let y = if dy < 0 { ny as i32 - 1 - m } else { m };
                let at = |y: i32, z: i32| {
                    let on = y >= 0 && z >= 0 && y < ny as i32 && z < nz as i32;
                    on.then(|| words * (y as usize + ny * z as usize))
                };
                let here = at(y, z).expect("on the grid");
                let back = at(y - dy, z - dz);
                // Long steps mustn't jump over anything.
                let half = at(y - dy / 2, z - dz / 2);
                for i in 0..words {
                    let before = back.map_or(!0, |b| moved(&seen[b..b + words], dx, i));
                    let between = half.map_or(!0, |h| moved(&rows[h..h + words], dx / 2, i));
                    line[i] = rows[here + i] & before & between;
                }
                seen[here..here + words].copy_from_slice(&line);
            }
        }
        seen
    };
    let ways: Vec<[i32; 3]> = (0..125)
        .map(|i| [i % 5 - 2, i / 5 % 5 - 2, i / 25 - 2])
        // Along x is within a row; twice a shorter step is the same line.
        .filter(|d| (d[1], d[2]) != (0, 0) && d.iter().any(|v| v % 2 != 0))
        .collect();
    // Counted in binary, a word per digit, up to 15.
    type Count = [u64; 4];
    let add = |count: &mut Count, more: Count| {
        let mut carry = 0;
        for (a, b) in count.iter_mut().zip(more) {
            let sum = *a ^ b ^ carry;
            carry = (*a & b) | (carry & (*a ^ b));
            *a = sum;
        }
        count.iter_mut().for_each(|a| *a |= carry);
    };
    let none = || vec![[0; 4]; rows.len()];
    let counts: Vec<Count> = ways
        .into_par_iter()
        .fold(none, |mut all, way| {
            let seen = look(way);
            all.iter_mut()
                .zip(seen)
                .for_each(|(c, s)| add(c, [s, 0, 0, 0]));
            all
        })
        .reduce(none, |mut all, more| {
            all.iter_mut().zip(more).for_each(|(c, m)| add(c, m));
            all
        });
    (0..air.hits.len())
        .into_par_iter()
        .map(|i| {
            let (row, x) = (i / nx * words, i % nx);
            let digits = counts[row + x / 64].map(|w| w >> (x % 64) & 1);
            let count = digits.iter().rev().fold(0, |n, d| 2 * n + d);
            count >= VIEWS
        })
        .collect()
}

/// One line of a squared distance transform (Felzenszwalb and Huttenlocher): each
/// value becomes the least of all values plus the squared distance to them.
fn spread(line: &mut [f32]) {
    let height = line.to_vec();
    // The parabolas that make up the lower outline, and where each begins.
    let mut lowest: Vec<(usize, f32)> = Vec::with_capacity(line.len());
    for (q, h) in height.iter().enumerate() {
        let mut from = f32::NEG_INFINITY;
        while let Some(&(v, start)) = lowest.last() {
            let (a, b) = (q as f32, v as f32);
            from = ((h + a * a) - (height[v] + b * b)) / (2.0 * (a - b));
            if from > start {
                break;
            }
            lowest.pop();
            from = f32::NEG_INFINITY;
        }
        lowest.push((q, from));
    }
    let mut k = 0;
    for (q, out) in line.iter_mut().enumerate() {
        while lowest
            .get(k + 1)
            .is_some_and(|(_, start)| *start < q as f32)
        {
            k += 1;
        }
        let (v, _) = lowest[k];
        let apart = q as f32 - v as f32;
        *out = apart * apart + height[v];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slab(z0: f32, z1: f32) -> Node {
        Node::Cuboid {
            center: Vec3::Z * (z0 + z1) * 0.5,
            half: Vec3::new(30.0, 30.0, (z1 - z0) * 0.5),
            rotation: 0.0,
            chamfer: 0.0,
        }
    }

    #[test]
    fn sees_through_a_seam() {
        // Two slabs that only just overlap make one block, 40 mm high.
        let block = Node::union(vec![slab(-20.0, 0.1), slab(0.0, 20.0)]);
        assert!(block.eval(Vec3::ZERO) > -0.2);
        let d = DepthMap::new(&block).deepen(block.eval(Vec3::ZERO), Vec3::ZERO);
        assert!((-20.0..-17.0).contains(&d), "{d}");
    }

    #[test]
    fn fills_shafts_but_not_their_mouths() {
        // Four posts with a 1 mm gap between them.
        let post = |x: f32, y: f32| Node::Cuboid {
            center: Vec3::new(x, y, 0.0) * 10.5,
            half: Vec3::new(10.0, 10.0, 30.0),
            rotation: 0.0,
            chamfer: 0.0,
        };
        let base = Node::union(vec![
            post(1.0, 1.0),
            post(-1.0, 1.0),
            post(1.0, -1.0),
            post(-1.0, -1.0),
        ]);
        let filled = Node::Filled(Box::new(Filled::narrow(base.clone())));
        assert!(base.eval(Vec3::ZERO) > 0.0 && filled.eval(Vec3::ZERO) < 0.0);
        let mouth = Vec3::Z * 29.0;
        assert_eq!(filled.eval(mouth), base.eval(mouth));
        // Nothing is added on the outside.
        for i in 0..2000 {
            let t = i as f32;
            let p = Vec3::new(t * 0.37 % 60.0 - 30.0, 20.6, t * 0.73 % 70.0 - 35.0);
            assert_eq!(filled.eval(p) > 0.0, base.eval(p) > 0.0, "at {p}");
        }
    }

    #[test]
    fn fills_what_cannot_be_seen() {
        // A lid on a box, with a gap between them that is closed at the sides
        // but for a small hole.
        let block = |center: Vec3, half: Vec3| Node::Cuboid {
            center,
            half,
            rotation: 0.0,
            chamfer: 0.0,
        };
        let halves = |gap: f32| {
            let half = Vec3::new(30.0, 30.0, 10.0);
            let mut parts = vec![
                block(Vec3::Z * (10.0 + gap * 0.5), half),
                block(-Vec3::Z * (10.0 + gap * 0.5), half),
            ];
            for i in 0..4 {
                let side = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y][i];
                let short = if i == 0 { 28.0 } else { 30.0 };
                let along = Vec3::new(side.y.abs(), side.x.abs(), 0.0) * short;
                parts.push(block(side * 28.0, side.abs() * 2.0 + along + Vec3::Z * gap));
            }
            Node::union(parts)
        };
        let filled = |shape: &Node| Node::Filled(Box::new(Filled::hidden(shape.clone())));
        let slit = halves(1.5);
        assert!(slit.eval(Vec3::ZERO) > 0.0 && filled(&slit).eval(Vec3::ZERO) < 0.0);
        // A room of a good size is meant to be there.
        let room = halves(8.0);
        assert!(room.eval(Vec3::ZERO) > 0.0 && filled(&room).eval(Vec3::ZERO) > 0.0);
        // As is the mouth of a gap that shows.
        let apart = Node::union(vec![slab(0.8, 20.0), slab(-20.0, -0.8)]);
        assert!(apart.eval(Vec3::X * 28.0) > 0.0 && filled(&apart).eval(Vec3::X * 28.0) > 0.0);
    }

    #[test]
    fn leaves_true_depths_alone() {
        let ball = Node::Sphere {
            center: Vec3::ZERO,
            radius: 20.0,
        };
        for shape in [ball, slab(-15.0, 15.0)] {
            let map = DepthMap::new(&shape);
            for i in 0..4000 {
                let t = i as f32;
                let p = Vec3::new(t * 0.37 % 60.0, t * 0.73 % 60.0, t * 1.31 % 40.0);
                let p = p - Vec3::new(30.0, 30.0, 20.0);
                let d = shape.eval(p);
                assert!(map.deepen(d, p) > d - 0.35, "at {p}: {d}");
            }
        }
    }
}
