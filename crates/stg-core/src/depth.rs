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
use crate::mesh::grid_points;
use crate::sdf::{Aabb, Node};

/// Spacing of the grid for depths, mm. The same at every export detail, so that previews
/// and exports are weathered alike.
const SPACING: f32 = 1.5;
/// Most grid points, 4 bytes each. Enough for a part that fills the printer at
/// this spacing; anything larger gets a coarser grid.
const MAX_POINTS: usize = 8_000_000;

/// How far each spot is from the nearest of a set of grid points.
#[derive(Clone, Debug)]
struct Distances {
    origin: Vec3,
    spacing: f32,
    dims: [usize; 3],
    /// At each grid point, x fastest.
    values: Vec<f32>,
}

impl Distances {
    /// To the grid points where the distance to `shape` passes `test`.
    fn to(shape: &Node, spacing: f32, test: impl Fn(f32) -> bool + Sync) -> Self {
        let grid = grid_points(shape, spacing, MAX_POINTS, test);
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

    /// 0 off the grid.
    fn at(&self, p: Vec3) -> f32 {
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

/// A shape with the narrow crevices deep inside it filled.
#[derive(Clone, Debug)]
pub struct Filled {
    base: Node,
    /// To where the middle of the ball fits.
    open: Distances,
}

impl Filled {
    pub(crate) fn new(base: Node) -> Self {
        let open = Distances::to(&base, AIR_SPACING, |d| d >= BALL);
        Self { base, open }
    }

    pub fn bounds(&self) -> Aabb {
        self.base.bounds()
    }

    /// Distance to what's out of reach of open air, all of which is solid.
    fn core(&self, p: Vec3) -> f32 {
        BALL + KEEP - self.open.at(p)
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
        let filled = (core - off).max(lo - BALL - off);
        (lo.min(filled), hi.min(core + off))
    }

    fn spread(&self, _: Vec3, r: f32) -> f32 {
        r
    }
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
        let filled = Node::Filled(Box::new(Filled::new(base.clone())));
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
