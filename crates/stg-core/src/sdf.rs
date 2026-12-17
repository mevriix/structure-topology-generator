//! Signed distance field primitives and combinators.
//!
//! A [`Node`] is a small expression tree. Every node knows a bounding box, so
//! unions can skip children that are too far away to affect the result; that
//! is what keeps shapes with hundreds of strand segments fast to mesh.

use glam::{Vec2, Vec3};

use crate::section::Profile;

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
            Node::ZRange { z0, z1 } => (*z0 - p.z).max(p.z - *z1),
            Node::Union { children, bounds } => {
                let mut d = f32::INFINITY;
                for (c, b) in children.iter().zip(bounds) {
                    if b.distance(p) < d {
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
                    if b.distance(p) < d + k {
                        d = smin(d, c.eval(p), *k);
                    }
                }
                d
            }
            Node::Subtract { base, cut } => base.eval(p).max(-cut.eval(p)),
            Node::Intersect { a, b } => a.eval(p).max(b.eval(p)),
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
    let (s, c) = angle.sin_cos();
    Vec2::new(c * v.x - s * v.y, s * v.x + c * v.y)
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
