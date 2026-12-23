//! Feet and arms, each made the way its style makes everything else: fins for
//! ribs, leaves for blades, layers for strata, trusses for lattices and so on.
//!
//! [`crate::ends`] decides where a limb runs, as a [`Spine`]; this module
//! gives it a body.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec2, Vec3};

use crate::generator::{Params, Style};
use crate::lattice::Pattern;
use crate::rng::Rng;
use crate::sculpture::{Shape, Tilted, marks};
use crate::sdf::{Aabb, Node, smin};

/// The line a limb follows, starting inside the form.
pub(crate) struct Spine {
    points: Vec<Vec3>,
    /// How far along the points each one is, 0 to 1.
    along: Vec<f32>,
    /// Level direction across the limb's broad face, and out from it.
    side: Vec3,
    out: Vec3,
    /// Half thickness and half width where the limb is fullest, mm.
    pub thick: f32,
    pub broad: f32,
    /// Where an arm passes the rim, 0 to 1. Zero for feet, which are fullest
    /// at the form.
    rim: f32,
}

impl Spine {
    /// `out` is the level direction the limb heads in. `rim` is the index of
    /// the point where an arm passes the rim.
    pub fn new(points: Vec<Vec3>, out: Vec2, rim: Option<usize>, thick: f32, broad: f32) -> Self {
        let mut along = vec![0.0];
        for w in points.windows(2) {
            along.push(along[along.len() - 1] + w[0].distance(w[1]));
        }
        let total = along[along.len() - 1].max(1e-3);
        along.iter_mut().for_each(|a| *a /= total);
        Self {
            rim: rim.map_or(0.0, |i| along[i]),
            points,
            along,
            side: Vec3::new(-out.y, out.x, 0.0),
            out: out.extend(0.0),
            thick,
            broad,
        }
    }

    fn is_arm(&self) -> bool {
        self.rim > 0.0
    }

    fn length(&self) -> f32 {
        self.points.windows(2).map(|w| w[0].distance(w[1])).sum()
    }

    fn at(&self, u: f32) -> Vec3 {
        let k = self
            .along
            .partition_point(|a| *a < u)
            .clamp(1, self.points.len() - 1);
        let (a, b) = (self.along[k - 1], self.along[k]);
        let f = ((u - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
        self.points[k - 1].lerp(self.points[k], f)
    }

    /// Direction the broad face looks in: away from the speaker for arms, up
    /// for feet.
    fn face(&self, u: f32) -> Vec3 {
        let t = (self.at((u + 0.04).min(1.0)) - self.at((u - 0.04).max(0.0))).normalize_or(Vec3::Z);
        let n = self.side.cross(t);
        if n.dot(self.out + Vec3::Z * 0.2) < 0.0 {
            -n
        } else {
            n
        }
    }

    /// Fullness at `u`: greatest at the rim (or the form), least at the tip.
    fn full(&self, u: f32) -> f32 {
        if u < self.rim {
            return 0.55 + 0.45 * u / self.rim;
        }
        let v = (u - self.rim) / (1.0 - self.rim).max(1e-3);
        1.0 - 0.68 * v.powf(0.85)
    }

    /// A bar between two places on the limb, moved by `shift(u)`.
    fn bar(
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
                    // Together in the form, loosest around the rim.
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
    let bounds = body.bounds();
    vec![
        Node::Curl(Box::new(Curl {
            body,
            cell,
            wall: s.thick * 0.65,
            wave,
            schwarz,
            bounds,
        })),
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
        |u| s.side * lean * (PI * u).sin() * (u - s.rim * 0.6),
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
    let arm = s.is_arm();
    let mut out = Vec::new();
    let mut ends = Vec::new();
    for j in -each..=each {
        let x = j as f32;
        let off = (x - peak).abs() / (each as f32 + 0.6);
        let end = 1.0 - (1.0 - s.rim) * 0.62 * off * off;
        ends.push(end);
        let spread = move |u: f32| {
            // Feet fan out from the form; arms gather a little as they rise.
            x * pitch * if arm { 1.0 - 0.12 * u } else { 0.75 + 0.6 * u }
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
    let low = if arm { s.rim * 0.5 } else { 0.12 };
    for f in [0.0, 0.5, 0.9] {
        let u = low + (least - low) * f;
        let reach = each as f32 * pitch * if arm { 1.0 } else { 0.75 + 0.6 * u };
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
fn steps(s: &Spine, u: (f32, f32), n: usize, wide: impl Fn(f32) -> f32) -> Vec<(Vec3, Vec3)> {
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
            let mut c = (a + b) * 0.5;
            let mut half = half;
            if !s.is_arm() {
                // Feet are solid down to the floor.
                let top = c.z + half.z;
                half.z = top * 0.5;
                c.z = top * 0.5;
            }
            (c, half)
        })
        .collect()
}

fn yaw(s: &Spine) -> f32 {
    s.out.y.atan2(s.out.x)
}

fn slab(s: &Spine, center: Vec3, half: Vec3, chamfer: f32) -> Node {
    Node::Cuboid {
        center,
        half,
        rotation: yaw(s),
        chamfer: chamfer.min(half.min_element() * 0.4),
    }
}

/// Clean piers on corbels, and stepped buttresses.
fn piers(s: &Spine, chamfer: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    if !s.is_arm() {
        // Three big steps, each narrower than the one it leans on.
        for (c, h) in steps(s, (0.0, 1.0), 3, |u| s.broad * (1.0 - 0.55 * u)) {
            out.push(slab(s, c, h, chamfer));
        }
        return out;
    }
    for (c, h) in steps(s, (0.0, s.rim), 3, |u| s.broad * (0.7 + 0.5 * u / s.rim)) {
        out.push(slab(s, c, h, chamfer));
    }
    let (foot, tip) = (s.at(s.rim), s.at(1.0));
    let rise = tip.z - foot.z;
    // A tall pier with a shorter one against it, and a slab across both.
    let way = r.signed().signum();
    for (x, wide, high) in [(0.35, 0.5, 1.0), (-0.45, 0.42, r.range(0.45, 0.65))] {
        let half = Vec3::new(s.thick, s.broad * wide, rise * high * 0.5 + s.thick * 0.5);
        let c = foot + s.side * way * x * s.broad + Vec3::Z * (rise * high * 0.5);
        out.push(slab(s, c, half, chamfer));
    }
    let c = foot + Vec3::Z * rise * 0.3 + s.out * s.thick * 0.5;
    let half = Vec3::new(s.thick * 1.2, s.broad * 1.25, (rise * 0.06).max(2.0));
    out.push(slab(s, c, half, chamfer));
    out
}

/// Stepped panels of all depths, with board marks.
fn panels(s: &Spine, detail: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    let (to, n) = if s.is_arm() { (s.rim, 4) } else { (1.0, 6) };
    for (c, mut h) in steps(s, (0.0, to), n, |u| s.broad * 1.3 * s.full(u)) {
        h.y *= r.range(0.75, 1.15);
        out.push(slab(s, c, h, 0.6));
    }
    if s.is_arm() {
        let (foot, tip) = (s.at(s.rim), s.at(1.0));
        let rise = tip.z - foot.z;
        let columns = 5;
        let wide = s.broad * 2.9 / columns as f32;
        let peak = 1 + (r.next_u64() % 3) as i32;
        for i in 0..columns {
            let away = (i - peak).abs() as f32 / 3.0;
            // Heights land on whole boards.
            let high = rise * (1.0 - 0.8 * away.min(1.0) - 0.1 * r.f32() * away);
            let high = (high / 7.0).round().max(1.0) * 7.0;
            let high = high.min(rise);
            let deep = s.thick * r.range(0.75, 1.35);
            let x = (i as f32 + 0.5 - columns as f32 * 0.5) * wide;
            let half = Vec3::new(deep, wide * 0.5 + 0.4, (high + s.thick) * 0.5);
            let c = foot + s.side * x + s.out * (deep - s.thick) + Vec3::Z * (half.z - s.thick);
            out.push(slab(s, c, half, 0.6));
        }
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
        let (a, b, radius) = if s.is_arm() && u >= s.rim {
            let deep = s.thick * 1.25;
            let w = s.side * (wide - deep * 0.5).max(0.0);
            (c - w, c + w, deep)
        } else {
            // Reach out from the form as far as the spine has got.
            (
                root.with_z(z),
                c,
                wide.max(s.thick) * if s.is_arm() { 0.8 } else { 1.35 },
            )
        };
        let flat = (pitch * 0.36 / radius).min(1.0);
        out.push(Node::Limb(Box::new(Limb::level(a, b, radius, flat))));
    }
    out
}

/// A bent, tapering bar with an oval or square section.
#[derive(Clone, Debug)]
pub struct Limb {
    points: Vec<(Vec3, f32)>,
    /// Direction across each piece.
    sides: Vec<Vec3>,
    /// Half width and height relative to the radius.
    aspect: Vec2,
    square: bool,
    /// Ends are as wide as the bar, rather than as thin as it is flat.
    full_ends: bool,
    /// Fastest the distance can change.
    steepest: f32,
    bounds: Aabb,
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
    fn facing(points: Vec<(Vec3, f32)>, aspect: Vec2, square: bool, side: Vec3) -> Self {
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
        Self {
            sides,
            aspect,
            square,
            full_ends,
            steepest: 1.0 + taper * aspect.max_element(),
            bounds,
            points,
        }
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let mut best = f32::INFINITY;
        for (w, side) in self.points.windows(2).zip(&self.sides) {
            let ((a, ra), (b, rb)) = (w[0], w[1]);
            let (pa, ba) = (p - a, b - a);
            let h = (pa.dot(ba) / ba.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let r = ra + (rb - ra) * h;
            let v = pa - ba * h;
            let t = ba.normalize_or(Vec3::Z);
            let q = Vec3::new(v.dot(*side), v.dot(t.cross(*side)), v.dot(t)).abs();
            let end = if self.full_ends {
                1.0
            } else {
                self.aspect.min_element()
            };
            let half = Vec3::new(self.aspect.x, self.aspect.y, end) * r;
            let d = if self.square {
                let e = q - half * 0.95;
                let flat = e.max(Vec3::ZERO).length() + e.max_element().min(0.0);
                // Knock the long edges off.
                let bevel = half.min_element() * 0.25;
                flat.max((e.x + e.y + bevel) * std::f32::consts::FRAC_1_SQRT_2)
            } else if self.aspect == Vec2::ONE {
                v.length() - r
            } else {
                ((q / half).length() - 1.0) * half.min_element()
            };
            best = best.min(d);
        }
        best
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval(p) / self.steepest;
        (d, d)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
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
    pub fn eval(&self, p: Vec3) -> f32 {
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
        -smin(-self.body.eval(p), -sheet, self.wall * 1.5)
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        // Only the body is a dependable distance.
        let (lo, _) = self.body.bound_range(p);
        (lo, 1e6)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}
