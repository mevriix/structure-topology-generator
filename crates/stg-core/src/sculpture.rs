//! Sculptural forms with the mood of expressive concrete architecture, but
//! none of its furniture: no floors, windows or doors, only mass, sweep,
//! rhythm and texture.
//!
//! All of them share one small set of settings ([`Sculpture`]); what each
//! setting does depends on the shape. Fine detail is part of every form:
//! secondary strands, folds, graded pores, thin ribs or lines cut in the skin.
//!
//! The first eight shapes are built here, the rest in [`crate::forms`].

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};
use std::ops::RangeInclusive;

use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::forms;
use crate::generator::Params;
use crate::lattice::spread;
use crate::local::{Pieces, Set, Wrap};
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sdf::{Aabb, Node, Turn, rotate2, smin};
use crate::section::Section;
use crate::styles::{cuboid, half_extents};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// Crossing limbs that web into each other, laced with fine strands.
    Sinew,
    /// Folded blades sweeping round a spine in overlapping wings.
    Blades,
    /// A billowing skin with tilted mouths and a drift of small holes.
    Pores,
    /// Twisting shells left between scooped hollows, lined with contours.
    Sweeps,
    /// A cage of thin ribs whose edge rolls like a wave.
    Ribs,
    /// A leaning monolith carved into ever smaller recesses and masses.
    Carved,
    /// Tilted blocks of all sizes wedged around a core.
    Stacked,
    /// Flowing layers, each with its own shoreline.
    Strata,
    /// A hard block forced apart by a soft mass welling up in the breaks.
    Rupture,
    /// A creased skin of flat facets, like folded paper.
    Fold,
    /// A burst of pointed crystals growing through each other.
    Shards,
    /// Heavy cloth, gathered at the waist and falling in folds.
    Drape,
    /// Six-sided columns stepping up from below and hanging from above.
    Basalt,
    /// A block shattered into chunks that have shifted apart.
    Fracture,
    /// Smooth stones of all sizes, piled up and pressed together.
    Pebbles,
    /// Irregular bubbles with only the bars between them left, like bone.
    Foam,
    /// Wax dripping down from above and building up from below.
    Drip,
    /// Wide flat bands sweeping round each other.
    Ribbon,
}

impl Shape {
    pub const ALL: [Shape; 18] = [
        Shape::Sinew,
        Shape::Blades,
        Shape::Pores,
        Shape::Sweeps,
        Shape::Ribs,
        Shape::Carved,
        Shape::Stacked,
        Shape::Strata,
        Shape::Rupture,
        Shape::Fold,
        Shape::Shards,
        Shape::Drape,
        Shape::Basalt,
        Shape::Fracture,
        Shape::Pebbles,
        Shape::Foam,
        Shape::Drip,
        Shape::Ribbon,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Shape::Sinew => "Sinew",
            Shape::Blades => "Blades",
            Shape::Pores => "Pores",
            Shape::Sweeps => "Sweeps",
            Shape::Ribs => "Ribs",
            Shape::Carved => "Carved",
            Shape::Stacked => "Stacked",
            Shape::Strata => "Strata",
            Shape::Rupture => "Rupture",
            Shape::Fold => "Fold",
            Shape::Shards => "Shards",
            Shape::Drape => "Drape",
            Shape::Basalt => "Basalt",
            Shape::Fracture => "Fracture",
            Shape::Pebbles => "Pebbles",
            Shape::Foam => "Foam",
            Shape::Drip => "Drip",
            Shape::Ribbon => "Ribbon",
        }
    }

    /// Whether the shape is built around one upright axis; see
    /// [`crate::pose`].
    pub(crate) fn is_upright(self) -> bool {
        !matches!(
            self,
            Shape::Sinew | Shape::Blades | Shape::Pores | Shape::Sweeps | Shape::Strata
        )
    }

    /// What `count` counts for this shape.
    pub fn count_label(self) -> &'static str {
        match self {
            Shape::Sinew => "limbs around",
            Shape::Blades => "blades",
            Shape::Pores => "mouths around",
            Shape::Sweeps => "hollows around",
            Shape::Ribs => "ribs",
            Shape::Carved => "carving passes",
            Shape::Stacked => "blocks",
            Shape::Strata => "layers",
            Shape::Rupture => "slabs",
            Shape::Fold => "facets around",
            Shape::Shards => "crystals",
            Shape::Drape => "folds",
            Shape::Basalt => "columns across",
            Shape::Fracture => "chunks",
            Shape::Pebbles => "big stones",
            Shape::Foam => "bubbles across",
            Shape::Drip => "drips",
            Shape::Ribbon => "bands",
        }
    }

    /// Counts that work for this shape. Others are clamped to this range.
    pub fn counts(self) -> RangeInclusive<u32> {
        match self {
            Shape::Sinew => 3..=7,
            Shape::Blades => 8..=48,
            Shape::Pores => 2..=6,
            Shape::Sweeps => 2..=7,
            Shape::Ribs => 12..=56,
            Shape::Carved => 2..=6,
            Shape::Stacked => 8..=48,
            Shape::Strata => 4..=16,
            Shape::Rupture => 2..=16,
            Shape::Fold => 5..=14,
            Shape::Shards => 8..=64,
            Shape::Drape => 6..=24,
            Shape::Basalt => 4..=12,
            Shape::Fracture => 8..=60,
            Shape::Pebbles => 12..=90,
            Shape::Foam => 3..=8,
            Shape::Drip => 10..=60,
            Shape::Ribbon => 2..=8,
        }
    }

    /// What `detail` adds to this shape.
    pub fn detail_hint(self) -> &'static str {
        match self {
            Shape::Sinew => "Fine strands between the limbs",
            Shape::Blades => "How sharply each blade is folded",
            Shape::Pores => "More and smaller holes",
            Shape::Sweeps => "Depth and closeness of the contour lines",
            Shape::Ribs => "Shelves threaded through, and finer ribs between",
            Shape::Carved => "Smaller panels and deeper board marks",
            Shape::Stacked => "Depth and closeness of the board marks",
            Shape::Strata => "How busy each layer's outline is",
            Shape::Rupture => "How torn the broken edges are",
            Shape::Fold => "Extra creases within the facets",
            Shape::Shards => "Small crystals between the big ones",
            Shape::Drape => "Finer pleats within the folds",
            Shape::Basalt => "Cracks across the columns, and worn edges",
            Shape::Fracture => "How rough the broken faces are",
            Shape::Pebbles => "Small stones between the big ones",
            Shape::Foam => "Thin skins stretched across some gaps",
            Shape::Drip => "Depth and closeness of the ripples",
            Shape::Ribbon => "Raised edges along the bands",
        }
    }
}

/// Settings shared by every shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sculpture {
    pub shape: Shape,
    /// Number of limbs, blades, layers and so on; see [`Shape::count_label`].
    pub count: u32,
    /// Typical thickness of limbs, skins, ribs and layers, mm.
    pub thickness: f32,
    /// Size of the gaps and openings, 0 (heavy) to 1 (airy).
    pub openness: f32,
    /// How far parts lean, twist, bulge or fling out, 0 to 1.
    pub reach: f32,
    /// How much the seed varies sizes and positions, 0 (regular) to 1.
    pub variation: f32,
    /// How much fine detail there is, 0 (plain) to 1; see
    /// [`Shape::detail_hint`].
    pub detail: f32,
    /// Fillet where parts meet, mm (0 = hard joints).
    pub blend: f32,
}

impl Default for Sculpture {
    fn default() -> Self {
        Self::new(Shape::Sinew)
    }
}

impl Sculpture {
    /// Default settings for a shape.
    pub fn new(shape: Shape) -> Self {
        let (count, thickness, blend) = match shape {
            Shape::Sinew => (4, 13.0, 11.0),
            Shape::Blades => (26, 5.0, 3.0),
            Shape::Pores => (3, 6.5, 7.0),
            Shape::Sweeps => (4, 8.0, 8.0),
            Shape::Ribs => (32, 5.0, 2.5),
            Shape::Carved => (4, 10.0, 0.0),
            Shape::Stacked => (24, 10.0, 0.0),
            Shape::Strata => (10, 6.0, 2.0),
            Shape::Rupture => (9, 10.0, 1.5),
            Shape::Fold => (9, 5.0, 0.0),
            Shape::Shards => (30, 12.0, 0.0),
            Shape::Drape => (13, 10.0, 3.0),
            Shape::Basalt => (8, 8.0, 0.0),
            Shape::Fracture => (32, 10.0, 0.0),
            Shape::Pebbles => (50, 8.0, 1.5),
            Shape::Foam => (5, 7.0, 4.0),
            Shape::Drip => (36, 15.0, 11.0),
            Shape::Ribbon => (4, 6.5, 2.0),
        };
        Self {
            shape,
            count,
            thickness,
            openness: 0.5,
            reach: 0.5,
            variation: 0.6,
            detail: 0.6,
            blend,
        }
    }

    /// A random shape with random settings that suit it.
    pub fn random(seed: u64) -> Self {
        let mut r = Rng::new(seed).fork(0xA2C);
        let shape = Shape::ALL[(r.next_u64() % Shape::ALL.len() as u64) as usize];
        Self::random_settings(shape, r.next_u64())
    }

    /// Random settings for a given shape.
    pub fn random_settings(shape: Shape, seed: u64) -> Self {
        let mut r = Rng::new(seed);
        let base = Self::new(shape);
        // Stay near the default count: the extremes look sparse or cramped.
        let counts = shape.counts();
        let step = (base.count / 3).max(1) as i64;
        let count = base.count as i64 + (r.next_u64() % (2 * step as u64 + 1)) as i64 - step;
        Self {
            count: (count.max(0) as u32).clamp(*counts.start(), *counts.end()),
            thickness: base.thickness * r.range(0.9, 1.3),
            openness: r.range(0.2, 0.9),
            reach: r.range(0.2, 1.0),
            variation: r.range(0.35, 1.0),
            detail: r.range(0.35, 1.0),
            blend: base.blend * r.range(0.7, 1.3),
            shape,
        }
    }

    pub(crate) fn validate(&self, p: &Params) -> Result<(), String> {
        if !(2.0..=40.0).contains(&self.thickness) {
            return Err("thickness must be between 2 and 40 mm".into());
        }
        for (name, v) in [
            ("openness", self.openness),
            ("reach", self.reach),
            ("variation", self.variation),
            ("detail", self.detail),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} must be between 0 and 1"));
            }
        }
        if !(0.0..=60.0).contains(&self.blend) {
            return Err("blend must be between 0 and 60 mm".into());
        }
        let small = p.bottom.profile.inradius().min(p.top.profile.inradius());
        if small < self.thickness {
            return Err(format!(
                "the plates are too small for {} mm thick parts",
                self.thickness
            ));
        }
        Ok(())
    }

    pub(crate) fn count(&self) -> usize {
        let c = self.shape.counts();
        self.count.clamp(*c.start(), *c.end()) as usize
    }
}

/// How far parts sink into the plates (and each other) so they join firmly.
pub(crate) const BITE: f32 = 1.0;

pub(crate) fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Ease from 0 to 1.
pub(crate) fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

/// The space between the plates, in a frame turned with the bottom plate.
pub(crate) struct Site {
    offset: (Vec2, Vec2),
    half: (Vec2, Vec2),
    rotation: f32,
    /// Top of the bottom plate and underside of the top plate, mm.
    pub z0: f32,
    pub z1: f32,
}

impl Site {
    fn new(p: &Params) -> Self {
        Self {
            offset: (p.bottom.offset(), p.top.offset()),
            half: (
                half_extents(&p.bottom.profile),
                half_extents(&p.top.profile),
            ),
            rotation: p.bottom.rotation(),
            z0: p.bottom.thickness,
            z1: p.height - p.top.thickness,
        }
    }

    /// The same around an axis at the origin, whatever way the plates face.
    pub(crate) fn upright(p: &Params) -> Self {
        Self {
            offset: (Vec2::ZERO, Vec2::ZERO),
            rotation: 0.0,
            ..Self::new(p)
        }
    }

    fn span(&self) -> f32 {
        self.z1 - self.z0
    }

    fn z(&self, t: f32) -> f32 {
        lerp(self.z0, self.z1, t)
    }

    fn half(&self, t: f32) -> Vec2 {
        self.half.0.lerp(self.half.1, t)
    }

    /// World position of a point given in the site's frame, `t` of the way up.
    fn at(&self, t: f32, local: Vec2) -> Vec2 {
        self.offset.0.lerp(self.offset.1, t) + rotate2(local, self.rotation)
    }

    /// A box in the site's frame between two heights.
    fn block(&self, centre: Vec2, half: Vec2, z: (f32, f32), turn: f32, chamfer: f32) -> Node {
        let t = ((z.0 + z.1) * 0.5 - self.z0) / self.span();
        cuboid(
            self.at(t.clamp(0.0, 1.0), centre),
            half,
            z,
            self.rotation + turn,
            chamfer,
        )
    }

    /// A full-height box. When the plates are offset from each other it is
    /// built in overlapping lifts that step across.
    fn tower(&self, centre: Vec2, half: Vec2, chamfer: f32) -> Node {
        let shift = (self.offset.1 - self.offset.0).length();
        let lifts = (shift / (half.min_element() * 0.8)).ceil().max(1.0) as usize;
        Node::union(
            (0..lifts)
                .map(|i| {
                    let f = |i: usize| self.z(i as f32 / lifts as f32);
                    self.block(centre, half, (f(i) - BITE, f(i + 1) + BITE), 0.0, chamfer)
                })
                .collect(),
        )
    }
}

/// Distance from the centre of a rectangle to its edge along `angle`.
fn edge(half: Vec2, angle: f32) -> f32 {
    let d = Vec2::from_angle(angle).abs().max(Vec2::splat(1e-4));
    (half / d).min_element()
}

/// Point `fraction` of the way to the outline of a plate, at least `inset`
/// inside it. Angles of 45°, 135°… point at the corners of a rectangle.
fn on_plate(s: &Section, angle: f32, fraction: f32, inset: f32) -> Vec2 {
    let d = Vec2::from_angle(angle);
    let uv = d / d.abs().max_element() * fraction;
    s.offset() + rotate2(spread(s, uv, 0.0, inset), s.rotation())
}

/// Everything between the plates, as one node.
pub(crate) fn sculpture(p: &Params, a: &Sculpture, rng: &mut Rng) -> Node {
    let s = Site::new(p);
    let mut r = rng.fork(a.shape as u64 + 1);
    let r = &mut r;
    let form = match a.shape {
        Shape::Sinew => sinew(p, &s, a, r),
        Shape::Blades => blades(&s, a, r),
        Shape::Pores => pores(p, &s, a, r),
        Shape::Sweeps => sweeps(p, &s, a, r),
        Shape::Ribs => ribs(&s, a, r),
        Shape::Carved => carved(&s, a, r),
        Shape::Stacked => stacked(&s, a, r),
        Shape::Strata => strata(p, &s, a, r),
        _ => forms::form(p, a, r),
    };
    Node::intersect(
        form,
        Node::ZRange {
            z0: s.z0 - BITE,
            z1: s.z1 + BITE,
        },
    )
}

// ------------------------------------------------------------------ sinew

fn sinew(p: &Params, s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let n = a.count();
    let v = a.variation;
    let base = if n == 4 { PI / 4.0 } else { r.range(0.0, TAU) };
    let thick = a.thickness * 0.5;
    let inset = thick * 1.3 + a.blend * 0.75;
    let lean = r.signed() * 0.5 * v;

    // Rings of joints climb from foot to head. Each ring is turned half a
    // step from the last, so the limbs between them cross like tendons.
    let rings = if r.f32() < 0.6 { 2 } else { 4 };
    let mut joints: Vec<Vec<Vec3>> = Vec::new();
    for k in 0..=rings {
        let t = k as f32 / rings as f32;
        let ring = (0..n)
            .map(|i| {
                let angle = base
                    + lean * t
                    + TAU * (i as f32 + 0.5 * (k % 2) as f32 + 0.2 * v * r.signed()) / n as f32;
                if k == 0 {
                    let f = 0.98 - 0.25 * v * r.f32();
                    return on_plate(&p.bottom, angle, f, inset).extend(s.z0 - BITE);
                }
                if k == rings {
                    let f = 0.98 - 0.35 * v * r.f32();
                    return on_plate(&p.top, angle, f, inset).extend(s.z1 + BITE);
                }
                let t = t + 0.35 * v * r.signed() / rings as f32;
                let waist = 1.0 - lerp(0.12, 0.55, a.reach) * (PI * t).sin();
                let out = edge(s.half(t), angle).min(s.half(t).max_element()) - inset;
                let out = out * waist * (1.0 + 0.25 * v * r.signed());
                s.at(t, Vec2::from_angle(angle) * out).extend(s.z(t))
            })
            .collect();
        joints.push(ring);
    }

    let slim = lerp(1.05, 0.68, a.openness);
    let mut limbs = Vec::new();
    for k in 0..rings {
        for i in 0..n {
            // Every joint reaches for the two nearest above it.
            let other = if k % 2 == 0 {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            };
            for (m, j) in [i, other].into_iter().enumerate() {
                if m == 1 && r.f32() < 0.3 * v * a.openness {
                    continue;
                }
                let end = |k: usize| if k == 0 || k == rings { 1.3 } else { 0.75 };
                let mid = slim * r.range(1.0 - 0.35 * v, 1.0);
                limbs.push(limb(
                    joints[k][i],
                    joints[k + 1][j],
                    thick * end(k),
                    thick * mid,
                    thick * end(k + 1),
                    0.75,
                ));
            }
        }
    }
    // With a single ring, some corners get a long limb of their own.
    if rings == 2 {
        for i in 0..n {
            if r.f32() < 0.6 {
                let mid = thick * slim * r.range(0.7, 1.0);
                let (from, to) = (joints[0][i], joints[2][i]);
                limbs.push(limb(from, to, thick * 1.2, mid, thick * 1.2, 0.0));
            }
        }
    }
    // Fine strands stretch across the gaps between the limbs.
    let fine = (a.detail * 5.0 * n as f32).round() as usize;
    for _ in 0..fine {
        let k = r.next_u64() as usize % rings;
        let i = r.next_u64() as usize % n;
        let hop = 1 + r.next_u64() as usize % 2;
        let u = r.range(0.25, 0.75);
        let from = joints[k][i].lerp(joints[k + 1][i], u);
        let up = (k + 1).min(rings - 1);
        let to = joints[up][(i + hop) % n].lerp(joints[up + 1][(i + hop) % n], r.range(0.2, 0.8));
        let r0 = (thick * r.range(0.32, 0.5)).max(2.0);
        limbs.push(limb(from, to, r0 * 1.5, r0, r0 * 1.5, -0.15));
    }
    Node::smooth_union(limbs, a.blend)
}

/// A tapered bar bowed towards the vertical at both ends (or away from it,
/// for a negative `rise`).
fn limb(from: Vec3, to: Vec3, r0: f32, mid: f32, r1: f32, rise: f32) -> Node {
    let up = Vec3::Z * (to.z - from.z).abs().max(10.0) * rise;
    let (b, c) = (
        from.lerp(to, 0.33) + up * 0.5,
        from.lerp(to, 0.67) - up * 0.5,
    );
    let segs = 14;
    Node::Tube(Box::new(Tube::new(
        (0..=segs)
            .map(|k| {
                let u = k as f32 / segs as f32;
                let w = 1.0 - u;
                let at =
                    from * w * w * w + b * 3.0 * w * w * u + c * 3.0 * w * u * u + to * u * u * u;
                let ends = (2.0 * u - 1.0).powi(2);
                (at, lerp(mid, lerp(r0, r1, u), ends))
            })
            .collect(),
    )))
}

// ----------------------------------------------------------------- blades

fn blades(s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let half = s.half(0.5);
    let small = half.min_element();
    // A spine that flares into both plates.
    let girth = small * lerp(0.3, 0.17, a.openness);
    let sway = Vec2::from_angle(r.range(0.0, TAU)) * small * 0.16 * v;
    let spine = |t: f32| s.at(t, sway * (TAU * t).sin());
    let mut parts = vec![Node::Tube(Box::new(Tube::new(
        (0..=16)
            .map(|k| {
                let t = k as f32 / 16.0;
                let flare = 1.0 + 1.3 * (2.0 * t - 1.0).powi(4);
                (
                    spine(t).extend(lerp(s.z0 - BITE, s.z1 + BITE, t)),
                    girth * flare,
                )
            })
            .collect(),
    )))];

    // Wings of overlapping blades sweep round the spine as they climb.
    let wings = if r.f32() < 0.6 { 2 } else { 3 };
    let each = a.count().div_ceil(wings);
    let handed = if r.f32() < 0.5 { 1.0 } else { -1.0 };
    let sweep = handed * r.range(1.0, 1.0 + 1.8 * v.max(0.2));
    let base = r.range(0.0, TAU);
    for w in 0..wings {
        let swell = r.range(0.0, PI);
        for k in 0..each {
            let f = (k as f32 + 0.5) / each as f32;
            let t = lerp(0.14, 0.97, f) + 0.012 * v * r.signed();
            let az = base + TAU * w as f32 / wings as f32 + sweep * f + 0.06 * v * r.signed();
            let grow = 0.72 + 0.3 * (PI * f + swell).sin().abs() + 0.05 * v * r.signed();
            let length = edge(half, az).min(small * 1.2) * lerp(0.95, 1.4, a.reach) * grow;
            let thick = a.thickness * 0.5 * r.range(0.9, 1.1);
            let peak = s.z(t) - thick;
            let arch = (s.span() * lerp(0.12, 0.34, a.reach) * r.range(0.85, 1.15))
                .min((peak - s.z0) * 0.8);
            let width = small * lerp(0.36, 0.26, a.openness) * r.range(0.9, 1.1);
            let mut blade = Blade::new(spine(t), s.rotation + az, length, width, thick, peak, arch);
            blade.fold(width * lerp(0.0, 0.5, a.detail));
            parts.push(Node::Blade(Box::new(blade)));
        }
    }
    Node::smooth_union(parts, a.blend)
}

// ------------------------------------------------------- pores and sweeps

fn pores(p: &Params, s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let n = a.count();
    let v = a.variation;
    let half = s.half(0.5);
    let small = half.min_element();
    let bulge = small * lerp(-0.12, 0.2, a.reach);
    let mut shell = Shell::new(p, r.next_u64());
    shell.wall = a.thickness;
    shell.bulge = bulge;
    shell.round = 1.0;
    shell.waves = small * lerp(0.12, 0.42, v);
    shell.wavelength = small * 0.95;
    shell.lip = a.blend;

    // Big tilted mouths, jostled so that no two line up.
    let tiers = if s.span() > 75.0 { 2 } else { 1 };
    for k in 0..tiers {
        for i in 0..n {
            let az = TAU * (i as f32 + 0.5 * k as f32 + 0.35 * v * r.signed()) / n as f32;
            let t = (k as f32 + 0.5 + 0.22 * v * r.signed()) / tiers as f32;
            let size = lerp(0.45, 0.8, a.openness) * (1.0 - 0.6 * v * r.f32());
            let out = edge(half, az).min(small * 1.1) + bulge;
            shell.openings.push(Ellipsoid {
                centre: s.at(t, Vec2::from_angle(az) * out).extend(s.z(t)),
                turn: Turn::new(-(s.rotation + az)),
                roll: r.signed() * 1.1 * v,
                radii: Vec3::new(
                    out * 0.55,
                    out * (PI / n as f32).sin() * size,
                    s.span() / tiers as f32 * 0.52 * (size + 0.08),
                ),
            });
        }
    }
    let cell = a.thickness * lerp(2.3, 1.45, a.detail);
    shell.pores = (a.detail > 0.02).then(|| Pores {
        columns: (TAU * (half.element_sum() * 0.5 + bulge) / cell)
            .round()
            .max(6.0) as i32,
        row: cell,
        web: (a.thickness * 0.45).max(2.4),
        amount: a.detail,
        rim: a.thickness * 0.45,
        seed: r.next_u64(),
    });
    Node::Shell(Box::new(shell))
}

/// Tilted hollows scooped all the way round a body, in staggered tiers.
fn hollows(s: &Site, a: &Sculpture, n: usize, tiers: usize, r: &mut Rng) -> Vec<Ellipsoid> {
    let v = a.variation;
    let half = s.half(0.5);
    let phase = r.range(0.0, TAU);
    let mut out = Vec::new();
    for k in 0..tiers {
        for i in 0..n {
            let az = phase + TAU * (i as f32 + 0.5 * k as f32 + 0.3 * v * r.signed()) / n as f32;
            let t = (k as f32 + 0.5 + 0.2 * v * r.signed()) / tiers as f32;
            let reach = edge(half, az).min(half.max_element() * 1.1);
            let snug = if tiers > 1 { 0.86 } else { 1.0 };
            let size = snug * lerp(0.62, 0.98, a.openness) * (1.0 - 0.4 * v * r.f32());
            out.push(Ellipsoid {
                centre: s.at(t, Vec2::from_angle(az) * reach * 1.08).extend(s.z(t)),
                turn: Turn::new(-(s.rotation + az)),
                roll: r.signed() * 0.9 * v,
                radii: Vec3::new(
                    reach * lerp(0.6, 0.9, a.openness),
                    reach * (PI / n as f32).sin() * size,
                    s.span() / tiers as f32 * lerp(0.5, 0.62, size),
                ),
            });
        }
    }
    out
}

fn sweeps(p: &Params, s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let half = s.half(0.5);
    let small = half.min_element();
    let v = a.variation;
    let mut shell = Shell::new(p, r.next_u64());
    shell.round = 0.9;
    shell.round_ends = 1.0;
    shell.bulge = small * 0.05;
    shell.waves = small * 0.25 * v;
    shell.wavelength = small * 1.1;
    shell.lip = a.blend;
    let tiers = if r.f32() < 0.5 && s.span() > 75.0 {
        2
    } else {
        1
    };
    shell.openings = hollows(s, a, a.count(), tiers, r);
    // A leaning void through the middle joins the hollows up.
    shell.openings.push(Ellipsoid {
        centre: s.at(0.5, Vec2::ZERO).extend(s.z(0.5)),
        turn: Turn::new(-r.range(0.0, TAU)),
        roll: r.signed() * 0.6 * v,
        radii: Vec3::new(
            small * lerp(0.25, 0.5, a.openness),
            small * lerp(0.2, 0.42, a.openness),
            s.span() * 0.42,
        ),
    });
    let twist = r.signed().signum() * lerp(0.15, 1.1, a.reach);
    let form = s.warp(Node::Shell(Box::new(shell)), twist, Vec2::ZERO);
    grain(form, s, a, Vec3::new(0.25, 0.1, 1.0), 14.0, false, r)
}

// ------------------------------------------------------------------- ribs

fn ribs(s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let n = a.count();
    let v = a.variation;
    let small = s.half(0.5).min_element();
    // Ribs crowd together towards the middle; start the core where they touch.
    let crowd = n as f32 * a.thickness * 1.25 / TAU;
    let core = (small * lerp(0.42, 0.24, a.openness)).max(crowd.min(small * 0.6));
    let mut parts = vec![Node::Tube(Box::new(Tube::new(
        (0..=16)
            .map(|k| {
                let t = k as f32 / 16.0;
                let flare = 1.0 + 0.7 * (2.0 * t - 1.0).powi(4);
                let z = lerp(s.z0 - BITE, s.z1 + BITE, t);
                (s.at(t, Vec2::ZERO).extend(z), core * flare)
            })
            .collect(),
    )))];

    // The outer edge of the ribs is a wave that travels round as it climbs.
    let lobes = 2.0 + (r.next_u64() % 2) as f32;
    let (phase, climb) = (r.range(0.0, TAU), r.signed() * 2.5);
    let belly = r.range(0.45, 0.8);
    let outer = |az: f32, t: f32| {
        let foot = edge(s.half.0, az).min(s.half.0.max_element()) * 0.94;
        let head = edge(s.half.1, az).min(s.half.1.max_element()) * 0.94;
        let wave = (lobes * az + phase + climb * t).sin();
        // Pinched low down, then flung outwards.
        let pinch = (PI * (t / belly).min(1.0)).sin().powi(2);
        let fling = (PI * ((t - 0.25) / 0.75).max(0.0)).sin();
        let out = lerp(foot, head, t)
            * (1.0 - lerp(0.25, 0.5, a.reach) * pinch * (1.0 - t)
                + 0.3 * a.reach * fling
                + 0.28 * v * wave * (PI * t).sin());
        out.max(core * 1.35)
    };
    for i in 0..n {
        let az = TAU * i as f32 / n as f32;
        // Every other rib is finer and stands back.
        let lesser = i % 2 == 1;
        let scale = if lesser {
            lerp(1.0, 0.8, a.detail)
        } else {
            1.0
        };
        let steps = 14;
        let mut outline = vec![
            Vec2::new(core * 0.3, s.z1 + BITE),
            Vec2::new(core * 0.3, s.z0 - BITE),
        ];
        outline.extend((0..=steps).map(|k| {
            let t = k as f32 / steps as f32;
            let z = lerp(s.z0 - BITE, s.z1 + BITE, t);
            Vec2::new(outer(az, t) * lerp(1.0, scale, (PI * t).sin()), z)
        }));
        parts.push(Node::Prism(Box::new(Prism {
            outline,
            origin: s.at(0.5, Vec2::ZERO),
            azimuth: s.rotation + az,
            turn: Turn::new(-(s.rotation + az)),
            half_width: a.thickness * if lesser { 0.38 } else { 0.5 },
            chamfer: a.thickness * 0.18,
        })));
    }
    // Thin shelves thread through the ribs and follow the same wave.
    let shelves = (a.detail * 6.0).round() as usize;
    for k in 0..shelves {
        let t = (k as f32 + 0.6 + 0.3 * v * r.signed()) / (shelves as f32 + 0.2);
        let depth = r.range(0.66, 0.86);
        let rim: Vec<Vec2> = (0..48)
            .map(|i| {
                let az = TAU * i as f32 / 48.0;
                Vec2::from_angle(az) * outer(az, t) * depth
            })
            .collect();
        parts.push(Node::Plate(Box::new(Plate::new(
            rim,
            s.at(t, Vec2::ZERO),
            s.rotation,
            s.z(t),
            a.thickness * 0.36,
        ))));
    }
    let twist = r.signed().signum() * lerp(0.1, 0.9, a.reach) * r.range(0.5, 1.0);
    s.warp(Node::smooth_union(parts, a.blend), twist, Vec2::ZERO)
}

/// A flat slab with any outline and softened edges.
#[derive(Clone, Debug)]
pub struct Plate {
    rim: Vec<Vec2>,
    origin: Vec2,
    /// Undoes the turn it's been given.
    turn: Turn,
    z: f32,
    half_thick: f32,
    reach: f32,
}

impl Plate {
    fn new(rim: Vec<Vec2>, origin: Vec2, rotation: f32, z: f32, half_thick: f32) -> Self {
        let reach = rim.iter().map(|q| q.length()).fold(0.0, f32::max);
        Self {
            rim,
            origin,
            turn: Turn::new(-rotation),
            z,
            half_thick,
            reach,
        }
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let dz = (p.z - self.z).abs() - self.half_thick;
        let d = polygon(&self.rim, self.turn.apply(p.truncate() - self.origin));
        smax(d, dz, self.half_thick)
    }

    pub fn bounds(&self) -> Aabb {
        Aabb::new(
            (self.origin - self.reach).extend(self.z - self.half_thick),
            (self.origin + self.reach).extend(self.z + self.half_thick),
        )
    }
}

// ----------------------------------------------------------------- carved

fn carved(s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let half = s.half(0.5) * lerp(0.84, 0.96, a.reach);
    let small = half.min_element();
    // Every panel starts and ends on a grid, so where cuts from two faces
    // meet at a corner they never leave a sliver between them.
    let pace = |length: f32| {
        length
            / (length / (a.thickness * lerp(1.1, 0.75, a.detail)))
                .round()
                .max(2.0)
    };
    let rise = pace(s.span());
    let snap = |x: f32, from: f32, pace: f32| from + ((x - from) / pace).round() * pace;
    let mut cuts = Vec::new();
    let mut proud = Vec::new();
    for side in 0..4 {
        let az = side as f32 * FRAC_PI_2;
        let (out, along) = if side % 2 == 0 {
            (half.x, half.y)
        } else {
            (half.y, half.x)
        };
        // Split the face again and again into ever smaller panels.
        let run = pace(2.0 * along);
        let mut panels = vec![(Vec2::new(-along, s.z0), Vec2::new(along, s.z1))];
        for depth in 0..a.count() {
            let mut next = Vec::new();
            for (lo, hi) in panels {
                let size = hi - lo;
                let wide = size.x > size.y;
                let stop = depth > 1 && r.f32() < 0.2 + 0.3 * v;
                if stop || size.x.max(size.y) < 1.9 * run.max(rise) {
                    next.push((lo, hi));
                    continue;
                }
                let f = 0.5 + 0.24 * v * r.signed();
                // Mostly across the longer side; sometimes not.
                if (wide != (r.f32() < 0.2 * v) || size.y < 1.9 * rise) && size.x > 1.9 * run {
                    let m = snap(lerp(lo.x, hi.x, f), -along, run)
                        .max(lo.x + run)
                        .min(hi.x - run);
                    next.push((lo, Vec2::new(m, hi.y)));
                    next.push((Vec2::new(m, lo.y), hi));
                } else {
                    let m = snap(lerp(lo.y, hi.y, f), s.z0, rise)
                        .max(lo.y + rise)
                        .min(hi.y - rise);
                    next.push((lo, Vec2::new(hi.x, m)));
                    next.push((Vec2::new(lo.x, m), hi));
                }
            }
            panels = next;
        }
        for (lo, hi) in panels {
            let c = (lo + hi) * 0.5;
            let h = (hi - lo) * 0.5;
            let pick = r.f32();
            let deep = lerp(0.12, 0.34, a.openness);
            if pick < 0.24 {
                // A mass that pushes out of the face.
                let d = small * lerp(0.05, 0.24, a.reach) * r.range(0.3, 1.0);
                let root = out * 0.3;
                proud.push(s.block(
                    rotate2(Vec2::new(out + (d - root) * 0.5, c.x), az),
                    Vec2::new((d + root) * 0.5, h.x),
                    (c.y - h.y, c.y + h.y),
                    az,
                    0.8,
                ));
            } else if pick < 0.24 + deep + 0.42 {
                let d = if pick < 0.24 + deep {
                    out * lerp(0.28, 0.52, a.openness) * r.range(0.75, 1.0)
                } else {
                    a.thickness * r.range(0.2, 1.1)
                };
                // Cuts that reach an edge run clean over it.
                let left = if lo.x <= -along + 0.1 { -5.0 } else { 0.0 };
                let right = if hi.x >= along - 0.1 { -5.0 } else { 0.0 };
                let c = c + Vec2::new((left - right) * 0.5, 0.0);
                let h = h - Vec2::new((left + right) * 0.5, 0.0);
                cuts.push(s.block(
                    rotate2(Vec2::new(out - d * 0.5 + 5.0, c.x), az),
                    Vec2::new(d * 0.5 + 5.0, h.x),
                    (c.y - h.y, c.y + h.y),
                    az,
                    0.0,
                ));
            }
        }
    }
    let body = s.block(Vec2::ZERO, half, (s.z0 - BITE, s.z1 + BITE), 0.0, 0.8);
    let mut parts = vec![if cuts.is_empty() {
        body
    } else {
        Node::subtract(body, Node::union(cuts))
    }];
    parts.append(&mut proud);
    let twist = r.signed().signum() * lerp(0.05, 0.5, a.reach);
    let sway = Vec2::from_angle(r.range(0.0, TAU)) * small * 0.16 * v;
    let form = s.warp(Node::smooth_union(parts, a.blend), twist, sway);
    let mut form = grain(form, s, a, Vec3::Z, 0.0, true, r);
    if let Node::Grain(g) = &mut form {
        // Lines fall between the edges of the panels, never on them.
        g.spacing = rise;
    }
    form
}

// ---------------------------------------------------------------- stacked

fn stacked(s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let n = a.count();
    let v = a.variation;
    let half = s.half(0.5);
    let small = half.min_element();
    let core = small * lerp(0.4, 0.22, a.openness);
    let mut parts = vec![s.tower(Vec2::ZERO, Vec2::splat(core), 0.8)];
    let mut az = r.range(0.0, TAU);
    for k in 0..n {
        // Big masses alternate with small ones wedged between them.
        let big = 0.55 + 0.45 * r.f32() - if k % 3 == 2 { 0.3 } else { 0.0 };
        let t = (k as f32 + 0.5 + 0.4 * v * r.signed()) / n as f32;
        az += 2.4 + 0.5 * v * r.signed();
        let size = Vec3::new(
            small * lerp(0.62, 0.78, a.reach) * big,
            small * r.range(0.26, 0.52) * big.max(0.5),
            (s.span() * r.range(0.09, 0.24) * (0.6 + 0.5 * big)).max(a.thickness * 0.6),
        );
        // Far enough out to overhang, but always biting into the core.
        let out = (size.x + core * 0.5).min(small * lerp(0.4, 0.75, a.reach));
        let out = out.min(size.x + core * 0.6);
        let centre = s.at(t, Vec2::from_angle(az) * out).extend(s.z(t));
        let skew = az + r.signed() * 0.45 * v;
        let tilt = Vec2::new(r.signed(), r.signed()) * 0.24 * v;
        let turn = Quat::from_rotation_z(s.rotation + skew)
            * Quat::from_rotation_x(tilt.x)
            * Quat::from_rotation_y(tilt.y);
        let slab = Node::Cuboid {
            center: Vec3::ZERO,
            half: size,
            rotation: 0.0,
            chamfer: 0.8,
        };
        // Each block carries its own boards, so the marks change direction
        // from one to the next.
        let k = if r.f32() < 0.5 { 2 } else { 1 };
        let mut slab = grain(slab, s, a, Vec3::AXES[k], 0.0, true, r);
        if let Node::Grain(g) = &mut slab {
            // Whole boards across the block, so no line lands on a face.
            let wide = 2.0 * size[k];
            g.spacing = wide / (wide / g.spacing).round().max(1.0);
            g.start = -size[k];
            g.z = None;
        }
        parts.push(Node::Tilted(Box::new(Tilted::new(slab, centre, turn))));
    }
    Node::smooth_union(parts, a.blend)
}

/// A shape turned any way up and moved into place.
#[derive(Clone, Debug)]
pub struct Tilted {
    base: Node,
    centre: Vec3,
    undo: Quat,
    bounds: Aabb,
}

impl Tilted {
    pub(crate) fn new(base: Node, centre: Vec3, turn: Quat) -> Self {
        let b = base.bounds();
        let bounds = (0..8).fold(Aabb::EMPTY, |out, i| {
            let pick = |bit: usize, k: usize| {
                if i >> bit & 1 == 0 {
                    b.min[k]
                } else {
                    b.max[k]
                }
            };
            let q = centre + turn * Vec3::new(pick(0, 0), pick(1, 1), pick(2, 2));
            out.union(Aabb::new(q, q))
        });
        Self {
            base,
            centre,
            undo: turn.inverse(),
            bounds,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Wrap for Tilted {
    fn base(&self) -> &Node {
        &self.base
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        base(self.undo * (p - self.centre))
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        base(self.undo * (p - self.centre))
    }

    fn spread(&self, _: Vec3, r: f32) -> f32 {
        r
    }
}

// ----------------------------------------------------------------- strata

fn strata(p: &Params, s: &Site, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let small = s.half(0.5).min_element();
    let mut shell = Shell::new(p, r.next_u64());
    shell.round = 0.85;
    shell.round_ends = 1.0;
    shell.bulge = small * lerp(-0.3, 0.12, a.reach);
    shell.waves = small * lerp(0.2, 0.62, v);
    shell.wavelength = small * lerp(1.15, 0.75, a.detail);
    shell.lip = 2.0;
    let holes = lerp(2.0, 4.0, a.openness).round() as usize;
    shell.openings = hollows(s, a, holes, 1, r);
    for o in &mut shell.openings {
        o.radii *= Vec3::new(0.8, 0.62, 0.72);
    }
    let pitch = s.span() / a.count() as f32;
    let layers = Strata {
        shell,
        pitch,
        half_thick: (a.thickness * 0.5).min(pitch * 0.4),
        recess: small * lerp(0.1, 0.32, a.openness),
    };
    let twist = r.signed().signum() * lerp(0.0, 0.8, a.reach);
    s.warp(Node::Strata(Box::new(layers)), twist, Vec2::ZERO)
}

/// A swelling body sliced into layers, each with an outline of its own, and
/// a recessed core holding them together.
#[derive(Clone, Debug)]
pub struct Strata {
    shell: Shell,
    pitch: f32,
    half_thick: f32,
    /// How far the core stands back from the layers, mm.
    recess: f32,
}

impl Strata {
    /// Outline of the body at height `z`, measured level at `p`.
    fn level(&self, p: Vec3, z: f32) -> f32 {
        const H: f32 = 0.05;
        let q = p.truncate().extend(z);
        let e = self.shell.outline(q);
        let dx = (self.shell.outline(q + Vec3::X * H) - e) / H;
        let dy = (self.shell.outline(q + Vec3::Y * H) - e) / H;
        e / Vec2::new(dx, dy).length().max(0.75)
    }

    fn eval_with(&self, p: Vec3, safe: bool) -> f32 {
        let s = &self.shell;
        let k = ((p.z - s.z0) / self.pitch).floor();
        let layer = |k: f32| {
            let z = s.z0 + (k + 0.5) * self.pitch;
            if z < s.z0 || z > s.z1 {
                return f32::INFINITY;
            }
            smax(
                self.level(p, z),
                (p.z - z).abs() - self.half_thick,
                self.half_thick,
            )
        };
        let near = if (p.z - s.z0) / self.pitch - k < 0.5 {
            k - 1.0
        } else {
            k + 1.0
        };
        let core = self.level(p, p.z.clamp(s.z0, s.z1)) + self.recess;
        // The core's outline drifts with height, so it isn't quite level.
        let mut d = layer(k).min(layer(near));
        d = smin(d, core * 0.8, 3.0);
        for o in &s.openings {
            d = smax(d, -o.eval(p, safe), s.lip);
        }
        d.max(s.z0 - BITE - p.z).max(p.z - s.z1 - BITE)
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        self.eval_with(p, false)
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval_with(p, true);
        (d.min(d * 0.5), d.max(d * 0.5))
    }

    pub fn bounds(&self) -> Aabb {
        self.shell.bounds()
    }
}

// ------------------------------------------------------- warp and texture

impl Site {
    /// Twist a form as it rises, and sway it off its axis at mid height.
    pub(crate) fn warp(&self, base: Node, twist: f32, sway: Vec2) -> Node {
        let sway = rotate2(sway, self.rotation);
        let mut warp = Warp {
            centre: self.offset,
            z: (self.z0, self.z1),
            twist,
            sway,
            bounds: Aabb::EMPTY,
            base,
        };
        // Follow the corners of the box up through the warp.
        let b = warp.base.bounds();
        for k in 0..=24 {
            let z = lerp(b.min.z, b.max.z, k as f32 / 24.0);
            let (centre, angle) = warp.frame(z);
            let axis = warp.axis(z);
            for (x, y) in [
                (b.min.x, b.min.y),
                (b.min.x, b.max.y),
                (b.max.x, b.min.y),
                (b.max.x, b.max.y),
            ] {
                let q = (rotate2(Vec2::new(x, y) - axis, angle) + centre).extend(z);
                warp.bounds = warp.bounds.union(Aabb::new(q, q));
            }
        }
        warp.bounds = warp.bounds.expand(1.0);
        Node::Warp(Box::new(warp))
    }
}

/// Space twisted and swayed around a form.
#[derive(Clone, Debug)]
pub struct Warp {
    base: Node,
    centre: (Vec2, Vec2),
    z: (f32, f32),
    twist: f32,
    sway: Vec2,
    bounds: Aabb,
}

impl Warp {
    fn rise(&self, z: f32) -> f32 {
        ((z - self.z.0) / (self.z.1 - self.z.0)).clamp(0.0, 1.0)
    }

    fn axis(&self, z: f32) -> Vec2 {
        self.centre.0.lerp(self.centre.1, self.rise(z))
    }

    /// Where the axis has moved to at height `z`, and the turn there.
    fn frame(&self, z: f32) -> (Vec2, f32) {
        let t = self.rise(z);
        let ease = t * t * (3.0 - 2.0 * t);
        let push = (PI * t).sin().powi(2);
        // Half the twist each way, so both ends still sit on their plates.
        (self.axis(z) + self.sway * push, self.twist * (ease - 0.5))
    }

    /// The point of the unwarped form that ends up at `p`, and how much
    /// distances can be stretched there.
    fn undo(&self, p: Vec3) -> (Vec3, f32) {
        let (centre, angle) = self.frame(p.z);
        let from = p.truncate() - centre;
        let q = rotate2(from, -angle) + self.axis(p.z);
        let span = self.z.1 - self.z.0;
        let shear = (from.length() * self.twist.abs() * 1.5 + self.sway.length() * PI) / span;
        let stretch = shear * 0.5 + (1.0 + shear * shear * 0.25).sqrt();
        (q.extend(p.z), stretch)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Wrap for Warp {
    fn base(&self) -> &Node {
        &self.base
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        let (q, stretch) = self.undo(p);
        base(q) / stretch
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        let (q, stretch) = self.undo(p);
        let (lo, hi) = base(q);
        // Further from the axis the stretch is greater still.
        let k = 0.7 / stretch;
        (
            if lo > 0.0 { lo * k } else { lo },
            if hi < 0.0 { hi * k } else { hi },
        )
    }

    fn spread(&self, p: Vec3, r: f32) -> f32 {
        r * self.undo(p).1 / 0.7
    }
}

/// Cut fine lines into a form: contours that drift with `wander`, or the
/// straight marks that timber boards leave in concrete.
pub(crate) fn grain(
    base: Node,
    s: &Site,
    a: &Sculpture,
    along: Vec3,
    wander: f32,
    boards: bool,
    r: &mut Rng,
) -> Node {
    if a.detail <= 0.02 {
        return base;
    }
    Node::Grain(Box::new(Grain {
        base,
        along: along.normalize(),
        spacing: if boards {
            lerp(14.0, 8.0, a.detail)
        } else {
            lerp(10.0, 5.5, a.detail)
        },
        depth: lerp(0.5, if boards { 1.1 } else { 1.4 }, a.detail),
        start: s.z0,
        z: Some((s.z0, s.z1)),
        wander,
        scale: s.span() * 0.6,
        boards,
        noise: Perlin::new(r.next_u64()),
    }))
}

/// Contours or board marks on something outside the form itself.
pub(crate) fn marks(
    base: Node,
    along: Vec3,
    spacing: f32,
    depth: f32,
    start: f32,
    boards: bool,
    r: &mut Rng,
) -> Node {
    Node::Grain(Box::new(Grain {
        base,
        along,
        spacing,
        depth,
        start,
        z: None,
        wander: if boards { 0.0 } else { 9.0 },
        scale: 60.0,
        boards,
        noise: Perlin::new(r.next_u64()),
    }))
}

#[derive(Clone, Debug)]
pub struct Grain {
    base: Node,
    along: Vec3,
    spacing: f32,
    depth: f32,
    /// Where the first line sits along `along`, mm.
    start: f32,
    /// Heights between which the marks fade in, so joints stay clean.
    z: Option<(f32, f32)>,
    wander: f32,
    scale: f32,
    boards: bool,
    noise: Perlin,
}

impl Grain {
    pub fn bounds(&self) -> Aabb {
        self.base.bounds()
    }
}

impl Wrap for Grain {
    fn base(&self) -> &Node {
        &self.base
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        let d = base(p);
        // Only the skin is marked.
        if d > 2.0 || d < -self.depth - 1.0 {
            return d;
        }
        let mut at = p.dot(self.along) - self.start;
        if self.wander > 0.0 {
            at += self.wander * self.noise.noise(p / self.scale);
        }
        let f = at / self.spacing;
        let f = f - f.floor();
        let groove = if self.boards {
            // A V about 2 mm wide between boards.
            (1.0 - (f - 0.5).abs() * self.spacing).max(0.0)
        } else {
            0.5 + 0.5 * (TAU * f).cos()
        };
        let fade = match self.z {
            Some((z0, z1)) => ((p.z - z0).min(z1 - p.z) / 4.0 - 0.25).clamp(0.0, 1.0),
            None => 1.0,
        };
        d + self.depth * groove * fade
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        let (lo, hi) = base(p);
        (lo, hi + self.depth)
    }

    fn spread(&self, _: Vec3, r: f32) -> f32 {
        r
    }
}

// ------------------------------------------------------------ primitives

/// A round bar along a bent line. The radius follows the nearest point on the
/// whole line, so there are no seams where its segments join.
#[derive(Clone, Debug)]
pub struct Tube {
    segments: Vec<Segment>,
    /// Fastest the distance can change, given how quickly the radius does.
    steepest: f32,
    bounds: Aabb,
}

/// One straight stretch of a [`Tube`].
#[derive(Clone, Debug)]
struct Segment {
    from: Vec3,
    /// From one end to the other, and that length squared.
    along: Vec3,
    length2: f32,
    /// Radius at either end.
    radii: (f32, f32),
}

impl Tube {
    pub(crate) fn new(points: Vec<(Vec3, f32)>) -> Self {
        let bounds = points
            .iter()
            .fold(Aabb::EMPTY, |b, &(p, r)| b.union(Aabb::new(p, p).expand(r)));
        let taper = points
            .windows(2)
            .map(|w| (w[1].1 - w[0].1).abs() / w[0].0.distance(w[1].0).max(1e-3))
            .fold(0.0, f32::max);
        let segments = points.windows(2).map(|w| {
            let ((from, a), (to, b)) = (w[0], w[1]);
            let along = to - from;
            Segment {
                from,
                along,
                length2: along.length_squared().max(1e-9),
                radii: (a, b),
            }
        });
        Self {
            segments: segments.collect(),
            steepest: (1.0 + taper * taper).sqrt(),
            bounds,
        }
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        self.nearest(p, 0..self.segments.len())
    }

    /// Distance squared to the middle of a segment, and the radius there.
    #[inline]
    fn segment(&self, i: usize, p: Vec3) -> (f32, f32) {
        let s = &self.segments[i];
        let from = p - s.from;
        let h = (from.dot(s.along) / s.length2).clamp(0.0, 1.0);
        let d = (from - s.along * h).length_squared();
        (d, lerp(s.radii.0, s.radii.1, h))
    }

    #[inline]
    fn nearest(&self, p: Vec3, segments: impl Iterator<Item = usize>) -> f32 {
        let (mut best, mut radius) = (f32::INFINITY, 0.0);
        for i in segments {
            let (d, r) = self.segment(i, p);
            if d < best {
                (best, radius) = (d, r);
            }
        }
        best.sqrt() - radius
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval(p) / self.steepest;
        (d, d)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Pieces for Tube {
    fn count(&self) -> usize {
        self.segments.len()
    }

    fn eval_some(&self, p: Vec3, some: Set) -> f32 {
        self.nearest(p, some)
    }

    fn near(&self, p: Vec3, r: f32, some: Set) -> (Set, (f32, f32)) {
        let (left, _) = some.closest(2.0 * r, |i| self.segment(i, p).0.sqrt());
        let d = self.nearest(p, left) / self.steepest;
        (left, (d, d))
    }
}

/// A long, thin, arched leaf.
#[derive(Clone, Debug)]
pub struct Blade {
    origin: Vec2,
    /// Undoes the turn it's been given.
    turn: Turn,
    length: f32,
    half_width: f32,
    half_thick: f32,
    /// Highest point of the centre surface, mm.
    peak: f32,
    /// How far the tip hangs below the peak, mm.
    arch: f32,
    /// How far the edges drop below the spine, mm.
    drop: f32,
    /// Fastest the vertical distance can change, for a safe distance.
    steepest: f32,
}

impl Blade {
    /// Where along the blade the peak is.
    const CREST: f32 = 0.42;

    fn new(
        origin: Vec2,
        azimuth: f32,
        length: f32,
        half_width: f32,
        half_thick: f32,
        peak: f32,
        arch: f32,
    ) -> Self {
        let mut blade = Self {
            origin,
            turn: Turn::new(-azimuth),
            length,
            half_width,
            half_thick,
            peak,
            arch,
            drop: 0.0,
            steepest: 1.0,
        };
        blade.fold(0.0);
        blade
    }

    /// Fold the blade along its spine so its edges hang `drop` mm lower.
    fn fold(&mut self, drop: f32) {
        self.drop = drop;
        // Slope at the tip, plus a margin for the taper.
        let along = 2.0 * self.arch / (self.length * (1.0 - Self::CREST))
            + self.half_thick * 0.5 / self.length;
        let across = drop / self.half_width;
        self.steepest = (1.0 + along * along + across * across).sqrt();
    }

    /// Height of the centre surface `u` mm out from the origin.
    fn height(&self, u: f32) -> f32 {
        let f = (u / self.length).clamp(0.0, 1.0);
        let x = (f - Self::CREST) / (1.0 - Self::CREST);
        self.peak - self.arch * x * x
    }

    fn eval_with(&self, p: Vec3, safe: bool) -> f32 {
        let q = self.turn.apply(p.truncate() - self.origin);
        // The plan is an ellipse from just behind the origin to the tip.
        let radii = Vec2::new(self.length * 0.55, self.half_width);
        let e = (q - Vec2::new(self.length * 0.45, 0.0)) / radii;
        let k = e.length();
        let plan = if safe || k < 0.5 {
            (k - 1.0) * radii.min_element()
        } else {
            k * (k - 1.0) / (e / radii).length().max(1e-6)
        };
        let f = (q.x / self.length).clamp(0.0, 1.0);
        let thick = self.half_thick * (1.0 - 0.35 * f);
        let fold = self.drop * (q.y / self.half_width).abs();
        let flat = ((p.z - self.height(q.x) + fold).abs() - thick) / self.steepest;
        smax(plan, flat, self.half_thick * 1.5)
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        self.eval_with(p, false)
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval_with(p, true);
        (d, d)
    }

    pub fn bounds(&self) -> Aabb {
        let r = self.length.max(self.half_width);
        let low = self.height(0.0).min(self.height(self.length));
        Aabb::new(
            (self.origin - r).extend(low - self.drop - self.half_thick),
            (self.origin + r).extend(self.peak + self.half_thick),
        )
    }
}

/// An outline drawn in a vertical plane and given a width.
#[derive(Clone, Debug)]
pub struct Prism {
    /// Corners as (distance out from `origin` along `azimuth`, height).
    outline: Vec<Vec2>,
    origin: Vec2,
    azimuth: f32,
    /// Undoes the turn to `azimuth`.
    turn: Turn,
    half_width: f32,
    chamfer: f32,
}

impl Prism {
    pub fn eval(&self, p: Vec3) -> f32 {
        let q = self.turn.apply(p.truncate() - self.origin);
        let d = polygon(&self.outline, Vec2::new(q.x, p.z));
        let w = q.y.abs() - self.half_width;
        let box_like = Vec2::new(d, w).max(Vec2::ZERO).length() + d.max(w).min(0.0);
        box_like.max((d + w + self.chamfer) * FRAC_1_SQRT_2)
    }

    pub fn bounds(&self) -> Aabb {
        let dir = Vec2::from_angle(self.azimuth);
        let side = dir.perp() * self.half_width;
        self.outline.iter().fold(Aabb::EMPTY, |b, c| {
            let at = self.origin + dir * c.x;
            let (l, h) = ((at + side).min(at - side), (at + side).max(at - side));
            b.union(Aabb::new(l.extend(c.y), h.extend(c.y)))
        })
    }
}

/// Exact signed distance to a simple polygon.
fn polygon(v: &[Vec2], p: Vec2) -> f32 {
    let mut d = f32::INFINITY;
    let mut inside = false;
    let mut b = v[v.len() - 1];
    for &a in v {
        let (e, w) = (b - a, p - a);
        let t = (w.dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
        d = d.min((w - e * t).length_squared());
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + e.x * (p.y - a.y) / e.y {
            inside = !inside;
        }
        b = a;
    }
    if inside { -d.sqrt() } else { d.sqrt() }
}

#[derive(Clone, Debug)]
struct Ellipsoid {
    centre: Vec3,
    /// Undoes the turn it's been given about the vertical.
    turn: Turn,
    /// Tilt about the outward direction, radians.
    roll: f32,
    /// Outward, sideways and vertical.
    radii: Vec3,
}

impl Ellipsoid {
    /// `safe` gives a value that never exceeds the true distance; otherwise
    /// it's a closer estimate near the surface, which blends better.
    fn eval(&self, p: Vec3, safe: bool) -> f32 {
        let q = p - self.centre;
        let q = self.turn.apply(q.truncate()).extend(q.z);
        let tilted = rotate2(Vec2::new(q.y, q.z), -self.roll);
        let q = Vec3::new(q.x, tilted.x, tilted.y);
        let k0 = (q / self.radii).length();
        let low = (k0 - 1.0) * self.radii.min_element();
        if safe || k0 < 0.3 {
            return low;
        }
        k0 * (k0 - 1.0) / (q / (self.radii * self.radii)).length().max(1e-6)
    }
}

/// Small rounded holes scattered over a skin, always leaving a web between.
/// They sit on a jittered grid wrapped around the vertical axis and run
/// straight through the skin.
#[derive(Clone, Debug)]
struct Pores {
    columns: i32,
    /// Row height, mm.
    row: f32,
    /// Least material between two holes, mm.
    web: f32,
    /// Share of cells that get a hole, and how big they are, 0 to 1.
    amount: f32,
    /// Solid band left around the large openings, mm.
    rim: f32,
    seed: u64,
}

impl Pores {
    /// Centre of cell `(column, row)` as (columns, rows), and its stream.
    fn point(&self, c: i32, row: i32) -> (Vec2, Rng) {
        let id = c.rem_euclid(self.columns) as u64 | (row as u64 & 0xFFFF) << 32;
        let mut r = Rng::new(self.seed).fork(id);
        let stagger = 0.5 * row.rem_euclid(2) as f32;
        let j = Vec2::new(r.signed(), r.signed()) * 0.24 + 0.5;
        (Vec2::new(c as f32 + stagger, row as f32) + j, r)
    }

    /// Negative inside a hole. `q` is relative to the vertical axis.
    fn eval(&self, q: Vec2, z: f32, drift: f32) -> f32 {
        let at = Vec2::new(
            (q.y.atan2(q.x) / TAU + 0.5) * self.columns as f32,
            z / self.row,
        );
        // Size of a cell here, mm.
        let scale = Vec2::new(q.length() * TAU / self.columns as f32, self.row);
        let (c, w) = (at.x.floor() as i32, at.y.floor() as i32);
        let cells: [(Vec2, Rng); 15] = std::array::from_fn(|i| {
            let (p, r) = self.point(c + i as i32 % 5 - 2, w + i as i32 / 5 - 1);
            ((p - at) * scale, r)
        });
        let (mut best, mut d1) = (0, f32::INFINITY);
        for (i, (p, _)) in cells.iter().enumerate() {
            if p.length_squared() < d1 {
                (best, d1) = (i, p.length_squared());
            }
        }
        let (p, mut r) = cells[best].clone();
        // Holes swell and shrink in drifts, and close up here and there.
        let swell = (0.62 + 0.75 * drift).clamp(0.0, 1.0);
        if swell < 0.22 || r.f32() > 0.75 + 0.25 * self.amount {
            return self.row;
        }
        // Distance to the boundary with the neighbouring cells.
        let mut wall = f32::INFINITY;
        for (i, (o, _)) in cells.iter().enumerate() {
            if i != best {
                let d = ((p + *o) * 0.5).dot((*o - p).normalize_or(Vec2::X));
                wall = smin(wall.min(1e3), d, self.row * 0.3);
            }
        }
        let radius = self.row * r.range(0.8, 1.1) * lerp(0.16, 0.5, swell);
        smax(d1.sqrt() - radius, self.web * 0.5 - wall, self.row * 0.25)
    }
}

/// A body lofted from plate to plate, solid or hollow, with oval openings.
#[derive(Clone, Debug)]
pub struct Shell {
    bottom: Section,
    top: Section,
    z0: f32,
    z1: f32,
    /// Skin thickness, mm; 0 = solid.
    wall: f32,
    /// How far the middle swells out (or in, if negative), mm.
    bulge: f32,
    /// How far the plan rounds off towards an oval at mid height, 0 to 1.
    round: f32,
    /// The same where it meets the plates. Twisted bodies need 1 here, or
    /// their corners would swing out past the plates.
    round_ends: f32,
    /// Size and spacing of random swells, mm.
    waves: f32,
    wavelength: f32,
    noise: Perlin,
    openings: Vec<Ellipsoid>,
    /// Rounding on the edges of the openings, mm.
    lip: f32,
    pores: Option<Pores>,
}

impl Shell {
    fn new(p: &Params, seed: u64) -> Self {
        Self {
            bottom: p.bottom.clone(),
            top: p.top.clone(),
            z0: p.bottom.thickness,
            z1: p.height - p.top.thickness,
            wall: 0.0,
            bulge: 0.0,
            round: 0.0,
            round_ends: 0.0,
            waves: 0.0,
            wavelength: 1.0,
            noise: Perlin::new(seed),
            openings: Vec::new(),
            lip: 0.0,
            pores: None,
        }
    }

    /// `p` in the frame of the plates at its height, and how far up it is.
    fn local(&self, p: Vec3) -> (Vec2, f32) {
        let t = ((p.z - self.z0) / (self.z1 - self.z0)).clamp(0.0, 1.0);
        let xy = p.truncate() - self.bottom.offset().lerp(self.top.offset(), t);
        let turn = lerp(self.bottom.rotation(), self.top.rotation(), t);
        (rotate2(xy, -turn), t)
    }

    /// Distance outside the body's outline, ignoring how it slopes.
    fn outline(&self, p: Vec3) -> f32 {
        let (q, t) = self.local(p);
        let mut flat = lerp(self.bottom.profile.sdf(q), self.top.profile.sdf(q), t);
        if self.round > 0.0 || self.round_ends > 0.0 {
            let half = half_extents(&self.bottom.profile).lerp(half_extents(&self.top.profile), t);
            let oval = ((q / half).length() - 1.0) * half.min_element() + 3.0;
            let round = lerp(self.round_ends, self.round, (PI * t).sin());
            flat = lerp(flat, oval, round);
        }
        let mut swell = self.bulge;
        if self.waves > 0.0 {
            swell += self.waves * self.noise.noise(p / self.wavelength);
        }
        // Stay inside the plates so fillets don't push their sides out.
        flat + 0.5 + self.lip * 0.35 - swell * (PI * t).sin()
    }

    fn eval_with(&self, p: Vec3, safe: bool) -> f32 {
        const H: f32 = 0.05;
        let e = self.outline(p);
        let mut slope = Vec3::ZERO;
        for i in 0..3 {
            let mut q = p;
            let h = if i == 2 && p.z > self.z1 - 1.0 { -H } else { H };
            q[i] += h;
            slope[i] = (self.outline(q) - e) / h;
        }
        let e = e / slope.length().max(0.75);
        let mut d = if self.wall > 0.0 {
            (e + self.wall * 0.5).abs() - self.wall * 0.5
        } else {
            e
        };
        let mut hole = f32::INFINITY;
        for o in &self.openings {
            hole = smin(hole, o.eval(p, safe), self.lip * 0.5);
        }
        d = smax(d, -hole, self.lip);
        if let Some(pores) = &self.pores
            && d < 2.0
        {
            // Keep holes clear of the plates and the big openings.
            let keep = (self.z0 + pores.rim - p.z)
                .max(p.z - self.z1 + pores.rim)
                .max(pores.rim - hole);
            if keep < pores.row * 0.5 {
                d = smax(
                    d,
                    -smax(
                        {
                            let drift = self.noise.noise(p / (pores.row * 4.0) + 7.3);
                            pores.eval(self.local(p).0, p.z, drift)
                        },
                        keep,
                        2.0,
                    ),
                    1.5,
                );
            }
        }
        d.max(self.z0 - BITE - p.z).max(p.z - self.z1 - BITE)
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        self.eval_with(p, false)
    }

    /// Safe bounds for skipping empty space; the outline is only roughly a
    /// distance away from the surface.
    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval_with(p, true);
        (d.min(d * 0.6), d.max(d * 0.6))
    }

    pub fn bounds(&self) -> Aabb {
        let swell = self.bulge.max(0.0) + self.waves;
        let r = |s: &Section| s.profile.circumradius() + swell;
        let (a, b) = (&self.bottom, &self.top);
        Aabb::new(
            (a.offset() - r(a))
                .min(b.offset() - r(b))
                .extend(self.z0 - BITE),
            (a.offset() + r(a))
                .max(b.offset() + r(b))
                .extend(self.z1 + BITE),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::{Style, generate};
    use crate::section::Profile;

    fn params(a: Sculpture, seed: u64) -> Params {
        Params {
            style: Style::Sculpture(a),
            seed,
            resolution: 2.0,
            ..Default::default()
        }
    }

    fn check(p: &Params) {
        let s = generate(p).unwrap().stats;
        let what = format!("seed {} {:?}", p.seed, p.style);
        assert_eq!(s.pieces, 1, "{what}");
        assert!(s.fit.fits, "{} {what}", s.fit.size);
        assert!((s.bounds.size().z - p.height).abs() < 1.0, "{what}");
    }

    #[test]
    fn random_settings_are_printable_in_one_piece() {
        for shape in Shape::ALL {
            for seed in 0..8 {
                check(&params(Sculpture::random_settings(shape, seed), seed));
            }
        }
    }

    #[test]
    fn slider_extremes_stay_in_one_piece() {
        for shape in Shape::ALL {
            for (i, end) in [(0, 0.0), (1, 1.0)] {
                let counts = shape.counts();
                let a = Sculpture {
                    count: [*counts.start(), *counts.end()][i],
                    openness: end,
                    reach: end,
                    variation: end,
                    detail: end,
                    ..Sculpture::new(shape)
                };
                check(&params(a, 3));
            }
        }
    }

    #[test]
    fn odd_plates_work() {
        for shape in Shape::ALL {
            let mut p = params(Sculpture::new(shape), 5);
            p.height = 170.0;
            p.bottom.profile = Profile::Circle { radius: 70.0 };
            p.top.profile = Profile::Polygon {
                sides: 6,
                radius: 60.0,
            };
            p.top.offset = [18.0, -10.0];
            p.bottom.rotation_deg = 20.0;
            check(&p);
        }
    }

    #[test]
    fn every_seed_differs_and_repeats() {
        for shape in Shape::ALL {
            let mesh = |seed| {
                let mut p = params(Sculpture::new(shape), seed);
                p.resolution = 4.0;
                generate(&p).unwrap().mesh.vertices
            };
            assert_eq!(mesh(1), mesh(1), "{shape:?}");
            assert_ne!(mesh(1), mesh(2), "{shape:?}");
        }
    }

    #[test]
    fn random_reaches_every_shape() {
        for shape in Shape::ALL {
            assert!(
                (0..200).any(|s| Sculpture::random(s).shape == shape),
                "{shape:?}"
            );
        }
    }

    /// The mesher skips blocks using `bound_range`, so it must never claim to
    /// be much further from the surface than it is.
    #[test]
    fn skipping_empty_space_loses_nothing() {
        let mut r = Rng::new(9);
        for shape in Shape::ALL {
            let node = params(Sculpture::new(shape), 2).build().unwrap();
            for _ in 0..20_000 {
                let p = Vec3::new(r.signed() * 110.0, r.signed() * 110.0, r.range(0.0, 120.0));
                let (lo, hi) = node.bound_range(p);
                let reach = lo.max(-hi);
                // Even at the finest voxels, only claims beyond 2 mm are used.
                if reach < 2.0 {
                    continue;
                }
                let dir = Vec3::new(r.signed(), r.signed(), r.signed()).normalize_or(Vec3::X);
                let q = p + dir * reach * r.f32() * 0.98;
                assert_eq!(
                    node.eval(q) < 0.0,
                    hi < 0.0,
                    "{shape:?}: {p} claims {lo} to {hi}, but {q} differs"
                );
            }
        }
    }

    #[test]
    fn unusable_settings_are_rejected() {
        let base = Sculpture::default();
        for a in [
            Sculpture {
                thickness: 0.0,
                ..base.clone()
            },
            Sculpture {
                openness: 2.0,
                ..base.clone()
            },
            Sculpture {
                blend: -1.0,
                ..base
            },
        ] {
            assert!(params(a.clone(), 1).validate().is_err(), "{a:?}");
        }
    }
}
