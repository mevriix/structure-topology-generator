//! Feet, each made the way its style makes everything else: fins for
//! ribs, leaves for blades, layers for strata, trusses for lattices and so on.
//!
//! [`crate::ends`] decides where a limb runs, as a [`Spine`]; this module
//! gives it a body.

use std::f32::consts::{FRAC_1_SQRT_2, PI, TAU};

use glam::{Quat, Vec2, Vec3};

use crate::dressing;
use crate::generator::{Params, Style};
use crate::lattice::Pattern;
use crate::local::{Pieces, Set, Wrap};
use crate::rng::Rng;
use crate::sculpture::{Shape, Tilted, marks};
use crate::sdf::{Aabb, Node, smin};

/// The line a limb follows, starting inside the form.
pub(crate) struct Spine {
    points: Vec<Vec3>,
    /// How far along the points each one is, 0 to 1.
    along: Vec<f32>,
    /// Level direction across the limb's broad face, and out from it.
    pub side: Vec3,
    pub out: Vec3,
    /// Half thickness and half width where the limb is fullest, mm.
    pub thick: f32,
    pub broad: f32,
}

impl Spine {
    /// `out` is the level direction the limb heads in.
    pub fn new(points: Vec<Vec3>, out: Vec2, thick: f32, broad: f32) -> Self {
        let mut along = vec![0.0];
        for w in points.windows(2) {
            along.push(along[along.len() - 1] + w[0].distance(w[1]));
        }
        let total = along[along.len() - 1].max(1e-3);
        along.iter_mut().for_each(|a| *a /= total);
        Self {
            points,
            along,
            side: Vec3::new(-out.y, out.x, 0.0),
            out: out.extend(0.0),
            thick,
            broad,
        }
    }

    pub(crate) fn length(&self) -> f32 {
        self.points.windows(2).map(|w| w[0].distance(w[1])).sum()
    }

    pub(crate) fn at(&self, u: f32) -> Vec3 {
        let k = self
            .along
            .partition_point(|a| *a < u)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.along[k - 1], self.along[k]);
        let f = ((u - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
        self.points[k - 1].lerp(self.points[k], f)
    }

    /// Direction the broad face looks in: up.
    pub(crate) fn face(&self, u: f32) -> Vec3 {
        let t = (self.at((u + 0.04).min(1.0)) - self.at((u - 0.04).max(0.0))).normalize_or(Vec3::Z);
        let n = self.side.cross(t);
        if n.dot(self.out + Vec3::Z * 0.2) < 0.0 {
            -n
        } else {
            n
        }
    }

    /// Fullness at `u`: greatest at the form, least at the tip.
    pub(crate) fn full(&self, u: f32) -> f32 {
        1.0 - 0.68 * u.max(0.0).powf(0.85)
    }

    /// A bar between two places on the limb, moved by `shift(u)`.
    pub(crate) fn bar(
        &self,
        (from, to): (f32, f32),
        steps: usize,
        aspect: Vec2,
        square: bool,
        shift: impl Fn(f32) -> Vec3,
        radius: impl Fn(f32) -> f32,
    ) -> Node {
        let points = (0..=steps)
            .map(|k| {
                let u = from + (to - from) * k as f32 / steps as f32;
                (self.at(u) + shift(u), radius(u))
            })
            .collect();
        Node::Limb(Box::new(Limb::facing(points, aspect, square, self.side)))
    }
}

/// Give a limb its body. Every part is joined to the rest of the limb, and the
/// limb to whatever its spine starts in.
pub(crate) fn dress(p: &Params, s: &Spine, r: &mut Rng) -> Vec<Node> {
    match &p.style {
        Style::Strands(_) => strands(s, r),
        Style::Brutalist(b) => piers(s, b.chamfer, r),
        Style::Lattice(l) => match l.pattern {
            Pattern::Gyroid | Pattern::Schwarz => sheet(s, l.pattern == Pattern::Schwarz, r),
            pattern => truss(s, pattern, l.thickness_top.min(l.thickness_bottom) * 0.5),
        },
        Style::Sculpture(a) => match a.shape {
            Shape::Sinew => sinew(s),
            Shape::Blades => leaves(s, a.thickness, r),
            Shape::Pores => pores(s, a.thickness, a.detail, r),
            Shape::Sweeps => swept(s, a.detail, r),
            Shape::Ribs => fins(s, a.thickness, r),
            Shape::Carved => panels(s, a.detail, r),
            Shape::Stacked => blocks(s, a.detail, r),
            Shape::Strata => layers(s, a.thickness, r),
            _ => dressing::foot(s, a, r),
        },
    }
}

/// One smooth tapering limb.
fn sinew(s: &Spine) -> Vec<Node> {
    vec![s.bar(
        (0.0, 1.0),
        16,
        Vec2::ONE,
        false,
        |_| Vec3::ZERO,
        |u| s.thick * 1.45 * s.full(u),
    )]
}

/// A loose twist of strands that let go of each other at different heights.
fn strands(s: &Spine, r: &mut Rng) -> Vec<Node> {
    let phase = r.range(0.0, TAU);
    let turn = r.signed().signum() * r.range(2.6, 4.2);
    (0..3)
        .map(|j| {
            let end = [1.0, 0.9, 0.8][j] - 0.05 * r.f32();
            let a = phase + TAU * j as f32 / 3.0;
            let wide = s.broad * r.range(0.45, 0.65);
            s.bar(
                (0.0, end),
                18,
                Vec2::ONE,
                false,
                |u| {
                    let angle = a + turn * u;
                    // Together in the form, loosest just outside it.
                    let open = (u * 4.0).min(1.0) * s.full(u);
                    (s.side * angle.cos() + s.face(u) * angle.sin() * 0.45) * wide * open
                },
                |u| s.thick * (0.95 - 0.4 * u),
            )
        })
        .collect()
}

/// Bars in the same pattern as the lattice, narrowing to the tip.
fn truss(s: &Spine, pattern: Pattern, radius: f32) -> Vec<Node> {
    let radius = radius.min(s.thick).max(1.8);
    let bays = (s.length() / (s.broad * 1.5)).round().clamp(3.0, 9.0) as usize;
    let node = |k: usize, way: f32| {
        let u = k as f32 / bays as f32;
        let w = s.broad * 1.1 * s.full(u);
        s.at(u) + s.side * way * (w - radius).max(0.0)
    };
    let mut out = Vec::new();
    let mut add = |a: Vec3, b: Vec3| {
        out.push(Node::Capsule {
            a,
            b,
            ra: radius,
            rb: radius,
        });
    };
    // Everything starts from the one point that is sure to be in the form.
    add(node(0, -1.0), node(0, 1.0));
    for k in 0..bays {
        let (l0, r0, l1, r1) = (
            node(k, -1.0),
            node(k, 1.0),
            node(k + 1, -1.0),
            node(k + 1, 1.0),
        );
        match pattern {
            Pattern::Cubic => {
                add(l0, l1);
                add(r0, r1);
                add(l1, r1);
            }
            Pattern::Octet => {
                add(l0, l1);
                add(r0, r1);
                add(l1, r1);
                if k % 2 == 0 { add(l0, r1) } else { add(r0, l1) }
            }
            Pattern::Diamond => {
                let (c0, c1) = (node(k, 0.0), node(k + 1, 0.0));
                if k % 2 == 0 {
                    add(c0, l1);
                    add(c0, r1);
                } else {
                    add(l0, c1);
                    add(r0, c1);
                }
            }
            _ => {
                add(l0, r1);
                add(r0, l1);
            }
        }
    }
    out
}

/// The same curving sheet, showing in the shape of a limb.
fn sheet(s: &Spine, schwarz: bool, r: &mut Rng) -> Vec<Node> {
    let body = s.bar(
        (0.0, 1.0),
        14,
        Vec2::new(1.0, 0.7),
        false,
        |_| Vec3::ZERO,
        |u| s.broad * 1.25 * s.full(u).max(0.5),
    );
    let cell = s.broad * 2.0;
    let wave = Vec3::new(r.range(0.0, TAU), r.range(0.0, TAU), r.range(0.0, TAU));
    vec![
        Node::Curl(Box::new(Curl::new(
            body,
            cell,
            s.thick * 0.65,
            wave,
            schwarz,
        ))),
        // A slim stem, so no scrap of sheet is left on its own.
        s.bar(
            (0.0, 0.97),
            14,
            Vec2::ONE,
            false,
            |_| Vec3::ZERO,
            |u| s.thick * 0.75 * s.full(u),
        ),
    ]
}

/// Overlapping leaves up a stem.
fn leaves(s: &Spine, thickness: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = vec![s.bar(
        (0.0, 0.96),
        14,
        Vec2::ONE,
        false,
        |_| Vec3::ZERO,
        |u| s.thick * 0.85 * s.full(u),
    )];
    let n = 6;
    for k in 0..n {
        let from = 0.08 + 0.66 * k as f32 / (n - 1) as f32;
        let long = 0.36;
        let wide = s.broad * 1.25 * s.full(from) * r.range(0.9, 1.1);
        // Leaves fold to alternate sides and curl away from the stem.
        let way = if k % 2 == 0 { 1.0 } else { -1.0 };
        let curl = s.broad * r.range(0.5, 0.8);
        let flat = (thickness * 0.75 / wide).clamp(0.16, 0.6);
        let to = (from + long).min(1.0);
        let part = move |u: f32| ((u - from) / (to - from)).clamp(0.0, 1.0);
        out.push(s.bar(
            (from, to),
            12,
            Vec2::new(1.0, flat),
            false,
            |u| {
                let v = part(u);
                s.face(u) * (curl * v * v) + s.side * way * wide * 0.55 * (PI * v * 0.8).sin()
            },
            |u| wide * (PI * (0.12 + 0.84 * part(u))).sin().powf(0.8),
        ));
    }
    out
}

/// A broad skin with a drift of holes, smaller towards its edges.
fn pores(s: &Spine, wall: f32, detail: f32, r: &mut Rng) -> Vec<Node> {
    let wide = |u: f32| s.broad * 1.45 * s.full(u);
    let flat = (wall * 0.6 / (s.broad * 1.45)).clamp(0.2, 0.5);
    let skin = s.bar(
        (0.0, 1.0),
        16,
        Vec2::new(1.0, flat),
        false,
        |_| Vec3::ZERO,
        wide,
    );
    let pitch = wall * (2.3 - 0.6 * detail);
    let rows = (s.length() / (pitch * 0.87)).round().max(2.0) as usize;
    let mut holes = Vec::new();
    for k in 1..rows {
        let u = k as f32 / rows as f32;
        let w = wide(u) * 0.9;
        let shift = if k % 2 == 0 { 0.0 } else { 0.5 };
        let n = (w / pitch).ceil() as i32;
        for i in -n..=n {
            let x = (i as f32 + shift) * pitch;
            let size = pitch * 0.36 * r.range(0.75, 1.1);
            // Always leave a rim to hold the skin together.
            let room = w - x.abs() - wall * 0.35;
            let size = size.min(room);
            if size < 1.3 {
                continue;
            }
            let c = s.at(u) + s.side * x;
            let through = s.face(u) * s.broad;
            holes.push(Node::Capsule {
                a: c - through,
                b: c + through,
                ra: size,
                rb: size,
            });
        }
    }
    if holes.is_empty() {
        return vec![skin];
    }
    vec![Node::subtract(skin, Node::union(holes))]
}

/// A leaning, scooped shell with contour lines.
fn swept(s: &Spine, detail: f32, r: &mut Rng) -> Vec<Node> {
    let lean = r.signed().signum() * s.broad * 0.55;
    let body = s.bar(
        (0.0, 1.0),
        18,
        Vec2::new(1.0, 0.5),
        false,
        |u| s.side * lean * (PI * u).sin() * u,
        |u| s.broad * 1.25 * s.full(u),
    );
    let along = Vec3::new(0.25, 0.1, 1.0).normalize();
    let depth = 0.5 + 0.9 * detail;
    vec![marks(body, along, 7.0, depth, 0.0, false, r)]
}

/// A row of thin upright fins whose ends follow a wave.
fn fins(s: &Spine, thickness: f32, r: &mut Rng) -> Vec<Node> {
    let pitch = thickness * 1.9;
    let each = ((s.broad * 1.3 / pitch).round() as i32).clamp(1, 4);
    let peak = r.signed() * 0.6;
    let mut out = Vec::new();
    let mut ends = Vec::new();
    for j in -each..=each {
        let x = j as f32;
        let off = (x - peak).abs() / (each as f32 + 0.6);
        let end = 1.0 - 0.62 * off * off;
        ends.push(end);
        let spread = move |u: f32| {
            // They fan out from the form.
            x * pitch * (0.75 + 0.6 * u)
        };
        let deep = s.thick * 1.7;
        let thin = (thickness * 0.5 / deep).clamp(0.15, 0.6);
        // `radius` tapers the depth; the width follows but never gets frail.
        out.push(s.bar(
            (0.0, end),
            14,
            Vec2::new(thin, 1.0),
            true,
            |u| s.side * spread(u),
            |u| deep * s.full(u).max(0.5),
        ));
    }
    // Thin shelves thread through them, like those in the form.
    let least = ends.iter().copied().fold(1.0, f32::min);
    let low = 0.12;
    for f in [0.0, 0.5, 0.9] {
        let u = low + (least - low) * f;
        let reach = each as f32 * pitch * (0.75 + 0.6 * u);
        let c = s.at(u);
        out.push(Node::Limb(Box::new(Limb::facing(
            vec![
                (c - s.side * reach, thickness * 0.45),
                (c + s.side * reach, thickness * 0.45),
            ],
            Vec2::ONE,
            false,
            Vec3::Z,
        ))));
    }
    out
}

/// Boxes along the spine, each covering one step of it so they always meet.
/// Returns (centre, half size), sized (out, across, up).
pub(crate) fn steps(
    s: &Spine,
    u: (f32, f32),
    n: usize,
    wide: impl Fn(f32) -> f32,
) -> Vec<(Vec3, Vec3)> {
    (0..n)
        .map(|k| {
            let f = |k: usize| u.0 + (u.1 - u.0) * k as f32 / n as f32;
            let (a, b) = (s.at(f(k)), s.at(f(k + 1)));
            let d = b - a;
            let half = Vec3::new(
                d.dot(s.out).abs() * 0.5 + s.thick,
                wide(f(k)).max(s.thick * 0.8),
                d.z.abs() * 0.5 + s.thick * 0.6,
            );
            // Solid down to the floor.
            let mut c = (a + b) * 0.5;
            let top = c.z + half.z;
            let half = half.with_z(top * 0.5);
            c.z = top * 0.5;
            (c, half)
        })
        .collect()
}

pub(crate) fn yaw(s: &Spine) -> f32 {
    s.out.y.atan2(s.out.x)
}

pub(crate) fn slab(s: &Spine, center: Vec3, half: Vec3, chamfer: f32) -> Node {
    Node::Cuboid {
        center,
        half,
        rotation: yaw(s),
        chamfer: chamfer.min(half.min_element() * 0.4),
    }
}

/// Stepped buttresses, each step narrower than the one it leans on.
fn piers(s: &Spine, chamfer: f32, r: &mut Rng) -> Vec<Node> {
    let n = 2 + (r.next_u64() % 3) as usize;
    steps(s, (0.0, 1.0), n, |u| s.broad * (1.0 - 0.55 * u))
        .into_iter()
        .map(|(c, h)| slab(s, c, h, chamfer))
        .collect()
}

/// Stepped panels of all depths, with board marks.
fn panels(s: &Spine, detail: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    for (c, mut h) in steps(s, (0.0, 1.0), 6, |u| s.broad * 1.3 * s.full(u)) {
        h.y *= r.range(0.6, 1.25);
        out.push(slab(s, c, h, 0.6));
    }
    let body = Node::union(out);
    vec![marks(body, Vec3::Z, 7.0, 0.5 + 0.5 * detail, 1.5, true, r)]
}

/// Tilted blocks of all sizes, piled along the spine.
fn blocks(s: &Spine, detail: f32, r: &mut Rng) -> Vec<Node> {
    let n = (s.length() / (s.broad * 0.95)).round().clamp(4.0, 10.0) as usize;
    let mut out = vec![s.bar(
        (0.0, 0.94),
        5,
        Vec2::ONE,
        true,
        |_| Vec3::ZERO,
        |u| s.thick * 0.75 * s.full(u),
    )];
    for k in 0..n {
        let u = (k as f32 + 0.4) / n as f32;
        let big = s.broad * s.full(u).max(0.6) * if k % 3 == 1 { 0.65 } else { 1.0 };
        let half = Vec3::new(
            (s.thick * 1.1).min(big),
            big * r.range(0.75, 1.1),
            (s.length() / n as f32 * r.range(0.5, 0.8)).max(3.0),
        );
        let turn = Quat::from_rotation_z(yaw(s) + r.signed() * 0.3)
            * Quat::from_rotation_x(r.signed() * 0.35)
            * Quat::from_rotation_y(r.signed() * 0.2);
        let block = Node::Cuboid {
            center: Vec3::ZERO,
            half,
            rotation: 0.0,
            chamfer: 0.8,
        };
        let axis = if r.f32() < 0.5 { 2 } else { 1 };
        // Whole boards across the block.
        let boards = (2.0 * half[axis] / 8.0).round().max(1.0);
        let block = marks(
            block,
            Vec3::AXES[axis],
            2.0 * half[axis] / boards,
            0.5 + 0.5 * detail,
            -half[axis],
            true,
            r,
        );
        let c = s.at(u) + s.side * r.signed() * s.broad * 0.35 * s.full(u);
        out.push(Node::Tilted(Box::new(Tilted::new(block, c, turn))));
    }
    out
}

/// Level layers, stepping in as they go up like the lines on a map.
fn layers(s: &Spine, thickness: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = vec![s.bar(
        (0.0, 0.97),
        14,
        Vec2::ONE,
        false,
        |_| Vec3::ZERO,
        |u| s.thick * 0.8 * s.full(u),
    )];
    let pitch = thickness * 1.55;
    let (root, tip) = (s.at(0.0), s.at(1.0));
    let (lo, hi) = (root.z.min(tip.z), root.z.max(tip.z));
    let n = ((hi - lo) / pitch).round().max(1.0) as usize;
    let phase = r.range(0.0, TAU);
    for k in 0..=n {
        let z = lo + (hi - lo) * k as f32 / n as f32;
        // Where the spine passes this height.
        let u = (0..=60)
            .map(|i| i as f32 / 60.0)
            .min_by(|a, b| {
                let d = |u: f32| (s.at(u).z - z).abs();
                d(*a).total_cmp(&d(*b))
            })
            .unwrap_or(0.0);
        let c = s.at(u).with_z(z);
        let wavy = 1.0 + 0.22 * (phase + k as f32 * 1.9).sin();
        let wide = s.broad * 1.2 * s.full(u) * wavy;
        // Reach out from the form as far as the spine has got.
        let (a, b, radius) = (root.with_z(z), c, wide.max(s.thick) * 1.35);
        let flat = (pitch * 0.36 / radius).min(1.0);
        out.push(Node::Limb(Box::new(Limb::level(a, b, radius, flat))));
    }
    out
}

/// A bent, tapering bar with an oval or square section.
#[derive(Clone, Debug)]
pub struct Limb {
    pieces: Vec<Piece>,
    /// Half width and height relative to the radius.
    aspect: Vec2,
    square: bool,
    /// Half extents across, over and along, relative to the radius.
    section: Vec3,
    /// Fastest the distance can change.
    steepest: f32,
    /// The same for a single piece, without leaving anything out.
    piece_steepest: f32,
    bounds: Aabb,
}

/// One straight stretch of a [`Limb`].
#[derive(Clone, Debug)]
struct Piece {
    from: Vec3,
    /// From one end to the other, and that length squared.
    along: Vec3,
    length2: f32,
    /// Radius at the start, and how much it grows by the end.
    radius: (f32, f32),
    /// Directions across, over and along the piece.
    axes: [Vec3; 3],
}

impl Limb {
    /// A bar whose width lies level.
    pub(crate) fn new(points: Vec<(Vec3, f32)>, aspect: Vec2, square: bool) -> Self {
        let (first, last) = (points[0].0, points[points.len() - 1].0);
        // Upright pieces face the way the limb as a whole leans.
        let lean = (last - first).cross(Vec3::Z).normalize_or(Vec3::X);
        let sides = points
            .windows(2)
            .map(|w| {
                let t = (w[1].0 - w[0].0).normalize_or(Vec3::Z);
                let level = t.cross(Vec3::Z);
                if level.length() > 0.2 {
                    level.normalize()
                } else {
                    (lean - t * lean.dot(t)).normalize_or(Vec3::X)
                }
            })
            .collect();
        Self::build(points, sides, aspect, square, false)
    }

    /// A bar whose width lies along `side`.
    pub(crate) fn facing(points: Vec<(Vec3, f32)>, aspect: Vec2, square: bool, side: Vec3) -> Self {
        let sides = points
            .windows(2)
            .map(|w| {
                let t = (w[1].0 - w[0].0).normalize_or(Vec3::Z);
                (side - t * side.dot(t)).normalize_or(t.any_orthonormal_vector())
            })
            .collect();
        Self::build(points, sides, aspect, square, false)
    }

    /// A level lozenge from `a` to `b` with rounded ends.
    fn level(a: Vec3, b: Vec3, radius: f32, flat: f32) -> Self {
        let b = if a.distance(b) < 0.1 {
            a + Vec3::X * 0.1
        } else {
            b
        };
        let side = (b - a).cross(Vec3::Z).normalize_or(Vec3::Y);
        let points = vec![(a, radius), (b, radius)];
        Self::build(points, vec![side], Vec2::new(1.0, flat), false, true)
    }

    fn build(
        points: Vec<(Vec3, f32)>,
        sides: Vec<Vec3>,
        aspect: Vec2,
        square: bool,
        full_ends: bool,
    ) -> Self {
        let taper = points
            .windows(2)
            .map(|w| (w[1].1 - w[0].1).abs() / w[0].0.distance(w[1].0).max(1e-3))
            .fold(0.0, f32::max);
        // Corners of a square section stick out furthest.
        let grow = aspect.max_element() * if square { 1.75 } else { 1.0 };
        let mut bounds = points.iter().fold(Aabb::EMPTY, |b, &(p, r)| {
            b.union(Aabb::new(p, p).expand(r * grow))
        });
        if full_ends {
            let up = points[0].1 * aspect.y;
            bounds.min.z = points[0].0.z.min(points[1].0.z) - up;
            bounds.max.z = points[0].0.z.max(points[1].0.z) + up;
        }
        let pieces = points
            .windows(2)
            .zip(sides)
            .map(|(w, side)| {
                let ((a, ra), (b, rb)) = (w[0], w[1]);
                let along = b - a;
                let t = along.normalize_or(Vec3::Z);
                Piece {
                    from: a,
                    along,
                    length2: along.length_squared().max(1e-9),
                    radius: (ra, rb - ra),
                    axes: [side, t.cross(side), t],
                }
            })
            .collect();
        // Ends are as thin as the bar is flat, unless they're full.
        let end = if full_ends { 1.0 } else { aspect.min_element() };
        let section = aspect.extend(end);
        let corner = (0.95 * (aspect.x + aspect.y) + 0.25 * section.min_element()) * FRAC_1_SQRT_2;
        let growth = if square {
            section.length().max(corner)
        } else {
            section.max_element()
        };
        Self {
            pieces,
            aspect,
            square,
            section,
            piece_steepest: 1.0 + taper * growth,
            steepest: 1.0 + taper * aspect.max_element(),
            bounds,
        }
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        self.nearest(p, 0..self.pieces.len())
    }

    /// Distance to the nearest of some of the pieces.
    #[inline]
    fn nearest(&self, p: Vec3, pieces: impl Iterator<Item = usize>) -> f32 {
        // Which kind it is gets settled just once, outside the loop.
        if self.square {
            pieces.fold(f32::INFINITY, |d, i| d.min(self.square(i, p)))
        } else if self.aspect == Vec2::ONE {
            pieces.fold(f32::INFINITY, |d, i| d.min(self.round(i, p)))
        } else {
            pieces.fold(f32::INFINITY, |d, i| d.min(self.oval(i, p)))
        }
    }

    /// Position relative to the nearest point on a piece's line, and the
    /// radius there.
    #[inline(always)]
    fn off_line(&self, i: usize, p: Vec3) -> (Vec3, f32) {
        let piece = &self.pieces[i];
        let from = p - piece.from;
        let h = (from.dot(piece.along) / piece.length2).clamp(0.0, 1.0);
        (from - piece.along * h, piece.radius.0 + piece.radius.1 * h)
    }

    #[inline(always)]
    fn round(&self, i: usize, p: Vec3) -> f32 {
        let (v, r) = self.off_line(i, p);
        v.length() - r
    }

    #[inline(always)]
    fn oval(&self, i: usize, p: Vec3) -> f32 {
        let (v, r) = self.off_line(i, p);
        let half = self.section * r;
        ((self.across(i, v) / half).length() - 1.0) * half.min_element()
    }

    #[inline(always)]
    fn square(&self, i: usize, p: Vec3) -> f32 {
        let (v, r) = self.off_line(i, p);
        let half = self.section * r;
        let e = self.across(i, v) - half * 0.95;
        let flat = e.max(Vec3::ZERO).length() + e.max_element().min(0.0);
        // Knock the long edges off.
        let bevel = half.min_element() * 0.25;
        flat.max((e.x + e.y + bevel) * FRAC_1_SQRT_2)
    }

    /// `v` along each of a piece's own directions.
    #[inline(always)]
    fn across(&self, i: usize, v: Vec3) -> Vec3 {
        let [x, y, z] = self.pieces[i].axes;
        Vec3::new(v.dot(x), v.dot(y), v.dot(z)).abs()
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval(p) / self.steepest;
        (d, d)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Pieces for Limb {
    fn count(&self) -> usize {
        self.pieces.len()
    }

    fn eval_some(&self, p: Vec3, some: Set) -> f32 {
        self.nearest(p, some)
    }

    fn near(&self, p: Vec3, r: f32, some: Set) -> (Set, (f32, f32)) {
        let slack = 2.0 * r * self.piece_steepest;
        let (left, d) = some.closest(slack, |i| self.nearest(p, i..i + 1));
        let d = d / self.steepest;
        (left, (d, d))
    }
}

/// A body filled with a thin, endlessly curving sheet.
#[derive(Clone, Debug)]
pub struct Curl {
    body: Node,
    cell: f32,
    /// Half thickness of the sheet, mm.
    wall: f32,
    wave: Vec3,
    schwarz: bool,
    bounds: Aabb,
}

impl Curl {
    pub(crate) fn new(body: Node, cell: f32, wall: f32, wave: Vec3, schwarz: bool) -> Self {
        let bounds = body.bounds();
        Self {
            body,
            cell,
            wall,
            wave,
            schwarz,
            bounds,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Wrap for Curl {
    fn base(&self) -> &Node {
        &self.body
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        let k = TAU / self.cell;
        let q = p * k + self.wave;
        let (s, c) = (q.map(f32::sin), q.map(f32::cos));
        let (g, slope) = if self.schwarz {
            (c.element_sum(), s)
        } else {
            let grad = Vec3::new(
                c.x * c.y - s.z * s.x,
                c.y * c.z - s.x * s.y,
                c.z * c.x - s.y * s.z,
            );
            (s.x * c.y + s.y * c.z + s.z * c.x, grad)
        };
        // The slope vanishes midway between sheets; keep it sensible there.
        let steep = (slope.length_squared() + (0.7 * g).powi(2))
            .sqrt()
            .max(1e-3);
        let sheet = g.abs() / (steep * k) - self.wall;
        // Round the edges: knife edges mesh badly and chip.
        -smin(-base(p), -sheet, self.wall * 1.5)
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        // Only the body is a dependable distance.
        let (lo, _) = base(p);
        (lo, 1e6)
    }

    fn spread(&self, _: Vec3, r: f32) -> f32 {
        r
    }
}
