//! Signed distance field primitives and combinators.
//!
//! A [`Node`] is a small expression tree. Every node knows a bounding box, so
//! unions can skip children that are too far away to affect the result; that
//! is what keeps shapes with hundreds of strand segments fast to mesh.

use glam::{Vec2, Vec3};

use crate::combine::Combined;
use crate::cradle::Flank;
use crate::depth::Filled;
use crate::ends::{Extend, Skin};
use crate::headphones::{Flared, Saddle};
use crate::lattice::{Sheet, Struts};
use crate::limbs::{Curl, Limb};
use crate::local::Wrap;
use crate::model::Molded;
use crate::pose::Pose;
use crate::sculpture::{Blade, Grain, Plate, Prism, Shell, Strata, Tilted, Tube, Warp};
use crate::section::Profile;
use crate::solid::Soup;
use crate::solids::{Band, Facets, Foam, Gem, Lathe, Stone};
use crate::weathering::WeatherField;

/// Axis-aligned bounding box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const EMPTY: Aabb = Aabb {
        min: Vec3::INFINITY,
        max: Vec3::NEG_INFINITY,
    };

    pub fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn union(self, o: Aabb) -> Aabb {
        Aabb {
            min: self.min.min(o.min),
            max: self.max.max(o.max),
        }
    }

    pub fn expand(self, by: f32) -> Aabb {
        Aabb {
            min: self.min - Vec3::splat(by),
            max: self.max + Vec3::splat(by),
        }
    }

    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Distance from `p` to the box (0 inside). A lower bound on the distance
    /// to anything contained in the box.
    pub fn distance(&self, p: Vec3) -> f32 {
        let d = (self.min - p).max(p - self.max).max(Vec3::ZERO);
        d.length()
    }

    /// Whether something in the box can change a union at `p`, given how near
    /// (`limit`) it would have to come. Around `p` itself it always can: it may
    /// be deeper there than anything so far, and weathering goes by the depth.
    /// Without that it would eat into solid joints from the inside.
    pub(crate) fn matters(&self, p: Vec3, limit: f32) -> bool {
        let far = self.distance(p);
        far < limit || far <= 0.0
    }
}

/// Quadratic polynomial smooth minimum. `k` is the blend radius in mm.
pub fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.0 {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

#[derive(Clone, Debug)]
pub enum Node {
    Sphere {
        center: Vec3,
        radius: f32,
    },
    /// Line segment with a radius that tapers linearly from `ra` at `a` to
    /// `rb` at `b`. Not an exact distance when tapered, but sign-correct and
    /// close enough for meshing gentle tapers.
    Capsule {
        a: Vec3,
        b: Vec3,
        ra: f32,
        rb: f32,
    },
    /// A 2D profile extruded between `z0` and `z1`, centred on `offset`,
    /// rotated by `rotation` radians about Z.
    Extrusion {
        profile: Profile,
        offset: Vec2,
        rotation: f32,
        z0: f32,
        z1: f32,
    },
    /// Box with half-extents `half`, rotated `rotation` radians about Z, with
    /// every edge chamfered by `chamfer` mm.
    Cuboid {
        center: Vec3,
        half: Vec3,
        rotation: f32,
        chamfer: f32,
    },
    /// A network of round bars (see [`crate::lattice`]).
    Struts(Box<Struts>),
    /// A thickened periodic surface (see [`crate::lattice`]).
    Sheet(Box<Sheet>),
    /// A lofted body with oval openings (see [`crate::sculpture`]).
    Shell(Box<Shell>),
    /// A long arched leaf (see [`crate::sculpture`]).
    Blade(Box<Blade>),
    /// A slab of any outline (see [`crate::sculpture`]).
    Plate(Box<Plate>),
    /// A body sliced into layers (see [`crate::sculpture`]).
    Strata(Box<Strata>),
    /// A rigidly turned and moved shape (see [`crate::sculpture`]).
    Tilted(Box<Tilted>),
    /// A twisted, swaying shape (see [`crate::sculpture`]).
    Warp(Box<Warp>),
    /// Fine lines cut into a shape (see [`crate::sculpture`]).
    Grain(Box<Grain>),
    /// A bent round bar (see [`crate::sculpture`]).
    Tube(Box<Tube>),
    /// A vertical outline with a width (see [`crate::sculpture`]).
    Prism(Box<Prism>),
    /// A cut solid with flat faces (see [`crate::solids`]).
    Gem(Box<Gem>),
    /// A smooth stone (see [`crate::solids`]).
    Stone(Box<Stone>),
    /// Flat facets, as a solid or a sheet (see [`crate::solids`]).
    Facets(Box<Facets>),
    /// A body turned about an upright axis (see [`crate::solids`]).
    Lathe(Box<Lathe>),
    /// Bars between bubbles, filling a body (see [`crate::solids`]).
    Foam(Box<Foam>),
    /// A flat, twisting band (see [`crate::solids`]).
    Band(Box<Band>),
    /// Weathering applied to `base` (only ever removes material).
    Weather {
        base: Box<Node>,
        field: Box<WeatherField>,
    },
    /// A shape without crevices inside (see `depth.rs`).
    Filled(Box<Filled>),
    /// A shape bent so its top plate is tilted or slid across (see [`crate::pose`]).
    Pose(Box<Pose>),
    /// Two styles in one shape (see [`crate::combine`]).
    Combined(Box<Combined>),
    /// A form carried on past its ends (see [`crate::ends`]).
    Extend(Box<Extend>),
    /// A column that widens towards its ends (see [`crate::headphones`]).
    Flared(Box<Flared>),
    /// A rest for a headband (see [`crate::headphones`]).
    Saddle(Box<Saddle>),
    /// A plate with openings (see [`crate::ends`]).
    Skin(Box<Skin>),
    /// A body filled with a curving sheet (see [`crate::limbs`]).
    Curl(Box<Curl>),
    /// A curved sheet cut to an outline.
    Flank(Box<Flank>),
    /// A bent bar of any section (see [`crate::limbs`]).
    Limb(Box<Limb>),
    /// An imported shape with a style applied to it (see [`crate::model`]).
    Molded(Box<Molded>),
    /// Loose triangles (see [`crate::solid`]).
    Soup(Box<Soup>),
    /// Infinite slab between two heights; used to trim parts flat.
    ZRange {
        z0: f32,
        z1: f32,
    },
    Union {
        children: Vec<Node>,
        bounds: Vec<Aabb>,
    },
    SmoothUnion {
        children: Vec<Node>,
        bounds: Vec<Aabb>,
        k: f32,
    },
    Subtract {
        base: Box<Node>,
        cut: Box<Node>,
    },
    Intersect {
        a: Box<Node>,
        b: Box<Node>,
    },
}

impl Node {
    pub fn union(children: Vec<Node>) -> Node {
        let bounds = children.iter().map(Node::bounds).collect();
        Node::Union { children, bounds }
    }

    pub fn smooth_union(children: Vec<Node>, k: f32) -> Node {
        let bounds = children.iter().map(Node::bounds).collect();
        Node::SmoothUnion {
            children,
            bounds,
            k,
        }
    }

    pub fn subtract(base: Node, cut: Node) -> Node {
        Node::Subtract {
            base: Box::new(base),
            cut: Box::new(cut),
        }
    }

    pub fn intersect(a: Node, b: Node) -> Node {
        Node::Intersect {
            a: Box::new(a),
            b: Box::new(b),
        }
    }

    /// Signed distance at `p`: negative inside, positive outside.
    pub fn eval(&self, p: Vec3) -> f32 {
        match self {
            Node::Sphere { center, radius } => (p - *center).length() - radius,
            Node::Capsule { a, b, ra, rb } => {
                let pa = p - *a;
                let ba = *b - *a;
                let len2 = ba.length_squared();
                let h = if len2 > 0.0 {
                    (pa.dot(ba) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (pa - ba * h).length() - (ra + (rb - ra) * h)
            }
            Node::Extrusion {
                profile,
                offset,
                rotation,
                z0,
                z1,
            } => {
                let q = rotate2(Vec2::new(p.x, p.y) - *offset, -*rotation);
                let d2 = profile.sdf(q);
                let dz = (*z0 - p.z).max(p.z - *z1);
                // Exact extrusion of a 2D SDF.
                let w = Vec2::new(d2, dz);
                w.max(Vec2::ZERO).length() + w.x.max(w.y).min(0.0)
            }
            Node::Cuboid {
                center,
                half,
                rotation,
                chamfer,
            } => {
                let l = p - *center;
                let xy = rotate2(Vec2::new(l.x, l.y), -*rotation);
                let q = Vec3::new(xy.x, xy.y, l.z).abs() - *half;
                let mut d = q.max(Vec3::ZERO).length() + q.max_element().min(0.0);
                if *chamfer > 0.0 {
                    // Cut each edge with a 45° plane.
                    let c = *chamfer;
                    let k = std::f32::consts::FRAC_1_SQRT_2;
                    d = d
                        .max((q.x + q.y + c) * k)
                        .max((q.y + q.z + c) * k)
                        .max((q.x + q.z + c) * k);
                }
                d
            }
            Node::Struts(s) => s.eval(p),
            Node::Sheet(s) => s.eval(p),
            Node::Shell(s) => s.eval(p),
            Node::Blade(b) => b.eval(p),
            Node::Prism(q) => q.eval(p),
            Node::Tube(t) => t.eval(p),
            Node::Plate(n) => n.eval(p),
            Node::Strata(n) => n.eval(p),
            Node::Tilted(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Warp(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Grain(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Pose(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Filled(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Extend(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Flared(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Saddle(n) => n.eval(p),
            Node::Combined(n) => n.eval(p),
            Node::Limb(n) => n.eval(p),
            Node::Skin(n) => n.eval(p),
            Node::Curl(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Flank(n) => n.eval(p),
            Node::Molded(n) => n.eval_on(p, &|q| n.base().eval(q)),
            Node::Soup(n) => n.eval(p),
            Node::Band(n) => n.eval(p),
            Node::Gem(n) => n.eval(p),
            Node::Stone(n) => n.eval(p),
            Node::Facets(n) => n.eval(p),
            Node::Lathe(n) => n.eval(p),
            Node::Foam(n) => n.eval(p),
            Node::Weather { base, field } => field.apply(base.eval(p), p),
            Node::ZRange { z0, z1 } => (*z0 - p.z).max(p.z - *z1),
            Node::Union { children, bounds } => {
                let mut d = f32::INFINITY;
                for (c, b) in children.iter().zip(bounds) {
                    if b.matters(p, d) {
                        d = d.min(c.eval(p));
                    }
                }
                d
            }
            Node::SmoothUnion {
                children,
                bounds,
                k,
            } => {
                let mut d = f32::INFINITY;
                for (c, b) in children.iter().zip(bounds) {
                    // A child further than d + k can't change the blend.
                    if b.matters(p, d + k) {
                        d = smin(d, c.eval(p), *k);
                    }
                }
                d
            }
            Node::Subtract { base, cut } => base.eval(p).max(-cut.eval(p)),
            Node::Intersect { a, b } => a.eval(p).max(b.eval(p)),
        }
    }

    /// Bounds `(lo, hi)` on the distance at `p` that are safe for skipping
    /// empty space: both change no faster than distance does, and the true
    /// value lies between them. They equal `eval` except around weathering,
    /// whose noise changes quickly but only within `max_depth` under the
    /// surface, lattice sheets, and anything built on top of them.
    pub fn bound_range(&self, p: Vec3) -> (f32, f32) {
        match self {
            Node::Weather { base, field } => {
                let (lo, hi) = base.bound_range(p);
                (lo, hi + field.range_pad())
            }
            Node::Intersect { a, b } => {
                let (a, b) = (a.bound_range(p), b.bound_range(p));
                (a.0.max(b.0), a.1.max(b.1))
            }
            Node::Subtract { base, cut } => {
                let (b, c) = (base.bound_range(p), cut.bound_range(p));
                (b.0.max(-c.1), b.1.max(-c.0))
            }
            Node::Sheet(s) => s.range(p),
            Node::Shell(s) => s.range(p),
            Node::Blade(b) => b.range(p),
            Node::Tube(t) => t.range(p),
            Node::Strata(n) => n.range(p),
            Node::Tilted(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Warp(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Grain(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Pose(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Filled(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Extend(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Flared(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Saddle(n) => n.range(p),
            Node::Combined(n) => n.range(p),
            Node::Limb(n) => n.range(p),
            Node::Curl(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Flank(n) => n.range(p),
            Node::Molded(n) => n.range_on(p, &mut |q| n.base().bound_range(q)),
            Node::Soup(n) => n.range(p),
            Node::Band(n) => n.range(p),
            Node::Gem(n) => n.range(p),
            Node::Stone(n) => n.range(p),
            Node::Lathe(n) => n.range(p),
            Node::Foam(n) => n.range(p),
            Node::Union { children, bounds } => {
                let (mut lo, mut hi) = (f32::INFINITY, f32::INFINITY);
                for (c, b) in children.iter().zip(bounds) {
                    if b.matters(p, hi) {
                        let r = c.bound_range(p);
                        (lo, hi) = (lo.min(r.0), hi.min(r.1));
                    }
                }
                (lo, hi)
            }
            Node::SmoothUnion {
                children,
                bounds,
                k,
            } => {
                let (mut lo, mut hi) = (f32::INFINITY, f32::INFINITY);
                for (c, b) in children.iter().zip(bounds) {
                    if b.matters(p, hi + k) {
                        let r = c.bound_range(p);
                        (lo, hi) = (smin(lo, r.0, *k), smin(hi, r.1, *k));
                    }
                }
                (lo, hi)
            }
            _ => {
                let d = self.eval(p);
                (d, d)
            }
        }
    }

    /// Conservative bounding box of the solid.
    pub fn bounds(&self) -> Aabb {
        match self {
            Node::Sphere { center, radius } => Aabb::new(*center - *radius, *center + *radius),
            Node::Capsule { a, b, ra, rb } => {
                let r = ra.max(*rb);
                Aabb::new(a.min(*b) - r, a.max(*b) + r)
            }
            Node::Extrusion {
                profile,
                offset,
                z0,
                z1,
                ..
            } => {
                let r = profile.circumradius();
                Aabb::new(
                    Vec3::new(offset.x - r, offset.y - r, *z0),
                    Vec3::new(offset.x + r, offset.y + r, *z1),
                )
            }
            Node::Cuboid { center, half, .. } => {
                // Rotation about Z can swing corners out to the XY diagonal.
                let r = Vec2::new(half.x, half.y).length();
                Aabb::new(
                    *center - Vec3::new(r, r, half.z),
                    *center + Vec3::new(r, r, half.z),
                )
            }
            Node::Struts(s) => s.bounds(),
            Node::Sheet(s) => s.bounds(),
            Node::Shell(s) => s.bounds(),
            Node::Blade(b) => b.bounds(),
            Node::Prism(q) => q.bounds(),
            Node::Tube(t) => t.bounds(),
            Node::Plate(n) => n.bounds(),
            Node::Strata(n) => n.bounds(),
            Node::Tilted(n) => n.bounds(),
            Node::Warp(n) => n.bounds(),
            Node::Grain(n) => n.bounds(),
            Node::Pose(n) => n.bounds(),
            Node::Filled(n) => n.bounds(),
            Node::Combined(n) => n.bounds(),
            Node::Extend(n) => n.bounds(),
            Node::Flared(n) => n.bounds(),
            Node::Saddle(n) => n.bounds(),
            Node::Limb(n) => n.bounds(),
            Node::Skin(n) => n.bounds(),
            Node::Curl(n) => n.bounds(),
            Node::Flank(n) => n.bounds(),
            Node::Molded(n) => n.bounds(),
            Node::Soup(n) => n.bounds(),
            Node::Band(n) => n.bounds(),
            Node::Gem(n) => n.bounds(),
            Node::Stone(n) => n.bounds(),
            Node::Facets(n) => n.bounds(),
            Node::Lathe(n) => n.bounds(),
            Node::Foam(n) => n.bounds(),
            Node::Weather { base, .. } => base.bounds(),
            Node::ZRange { z0, z1 } => {
                Aabb::new(Vec3::new(-1e6, -1e6, *z0), Vec3::new(1e6, 1e6, *z1))
            }
            Node::Union { bounds, .. } => bounds.iter().fold(Aabb::EMPTY, |a, b| a.union(*b)),
            Node::SmoothUnion { bounds, k, .. } => {
                // Blending can add up to k/4 of material between children.
                bounds
                    .iter()
                    .fold(Aabb::EMPTY, |a, b| a.union(*b))
                    .expand(k * 0.25)
            }
            Node::Subtract { base, .. } => base.bounds(),
            Node::Intersect { a, b } => {
                let (a, b) = (a.bounds(), b.bounds());
                Aabb::new(a.min.max(b.min), a.max.min(b.max))
            }
        }
    }
}

pub fn rotate2(v: Vec2, angle: f32) -> Vec2 {
    if angle == 0.0 {
        return v;
    }
    Turn::new(angle).apply(v)
}

/// [`rotate2`] by an angle that stays the same.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn {
    sin: f32,
    cos: f32,
}

impl Turn {
    pub fn new(angle: f32) -> Self {
        let (sin, cos) = angle.sin_cos();
        Self { sin, cos }
    }

    #[inline]
    pub fn apply(self, v: Vec2) -> Vec2 {
        let Self { sin: s, cos: c } = self;
        Vec2::new(c * v.x - s * v.y, s * v.x + c * v.y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn sphere_distance() {
        let s = Node::Sphere {
            center: Vec3::ZERO,
            radius: 2.0,
        };
        assert!(close(s.eval(Vec3::new(5.0, 0.0, 0.0)), 3.0));
        assert!(close(s.eval(Vec3::ZERO), -2.0));
    }

    #[test]
    fn capsule_distance() {
        let c = Node::Capsule {
            a: Vec3::ZERO,
            b: Vec3::Z * 10.0,
            ra: 1.0,
            rb: 1.0,
        };
        assert!(close(c.eval(Vec3::new(3.0, 0.0, 5.0)), 2.0));
        assert!(close(c.eval(Vec3::new(0.0, 0.0, 13.0)), 2.0));
    }

    #[test]
    fn extrusion_box() {
        let e = Node::Extrusion {
            profile: Profile::Rect {
                width: 10.0,
                depth: 4.0,
                corner_radius: 0.0,
            },
            offset: Vec2::ZERO,
            rotation: 0.0,
            z0: 0.0,
            z1: 2.0,
        };
        assert!(close(e.eval(Vec3::new(8.0, 0.0, 1.0)), 3.0));
        assert!(close(e.eval(Vec3::new(0.0, 0.0, 5.0)), 3.0));
        assert!(e.eval(Vec3::new(0.0, 0.0, 1.0)) < 0.0);
    }

    #[test]
    fn cuboid_distance_and_rotation() {
        let b = Node::Cuboid {
            center: Vec3::ZERO,
            half: Vec3::new(10.0, 2.0, 5.0),
            rotation: 0.0,
            chamfer: 0.0,
        };
        assert!(close(b.eval(Vec3::new(12.0, 0.0, 0.0)), 2.0));
        let r = Node::Cuboid {
            center: Vec3::ZERO,
            half: Vec3::new(10.0, 2.0, 5.0),
            rotation: std::f32::consts::FRAC_PI_2,
            chamfer: 0.0,
        };
        // Rotated 90°, the long side runs along Y.
        assert!(r.eval(Vec3::new(0.0, 9.0, 0.0)) < 0.0);
        assert!(r.eval(Vec3::new(9.0, 0.0, 0.0)) > 0.0);
    }

    #[test]
    fn chamfer_cuts_corners_only() {
        let c = Node::Cuboid {
            center: Vec3::ZERO,
            half: Vec3::splat(5.0),
            rotation: 0.0,
            chamfer: 2.0,
        };
        assert!(
            c.eval(Vec3::new(4.5, 4.5, 0.0)) > 0.0,
            "edge should be cut away"
        );
        assert!(c.eval(Vec3::new(4.5, 0.0, 0.0)) < 0.0, "face centre stays");
    }

    #[test]
    fn union_culling_matches_brute_force() {
        let kids: Vec<Node> = (0..20)
            .map(|i| Node::Sphere {
                center: Vec3::new(i as f32 * 3.0, 0.0, 0.0),
                radius: 1.0,
            })
            .collect();
        let u = Node::smooth_union(kids.clone(), 2.0);
        for i in 0..200 {
            let p = Vec3::new(i as f32 * 0.37 - 5.0, (i % 7) as f32 - 3.0, 0.5);
            let brute = kids
                .iter()
                .fold(f32::INFINITY, |d, c| smin(d, c.eval(p), 2.0));
            assert!(close(u.eval(p), brute), "at {p}");
        }
    }

    #[test]
    fn unions_are_as_deep_as_their_deepest_part() {
        let ball = |x: f32, radius: f32| Node::Sphere {
            center: Vec3::X * x,
            radius,
        };
        // Just inside the small ball, but at the heart of the big one.
        let parts = [ball(4.0, 5.0), ball(0.0, 20.0)];
        for order in [[0, 1], [1, 0]] {
            let parts = order.map(|i| parts[i].clone()).to_vec();
            for u in [
                Node::union(parts.clone()),
                Node::smooth_union(parts.clone(), 2.0),
            ] {
                assert!(close(u.eval(Vec3::ZERO), -20.0), "{order:?}");
                assert!(close(u.bound_range(Vec3::ZERO).1, -20.0), "{order:?}");
            }
        }
    }

    #[test]
    fn bounds_contain_surface() {
        let c = Node::Capsule {
            a: Vec3::ZERO,
            b: Vec3::new(4.0, 2.0, 9.0),
            ra: 1.0,
            rb: 2.0,
        };
        let b = c.bounds();
        assert!(b.min.cmple(Vec3::splat(-1.0)).all());
        assert!(b.max.cmpge(Vec3::new(6.0, 4.0, 11.0)).all());
    }
}
