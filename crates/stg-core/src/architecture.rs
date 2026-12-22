//! Forms in the spirit of concrete architecture: eight building types, each
//! laid out afresh by the seed and stretched to fit between the plates.
//!
//! They share one small set of settings ([`Architecture`]); what each setting
//! does depends on the type. Hard-edged types are built from boxes and
//! prisms, smooth ones from [`Shell`]s, [`Blade`]s and blended tubes.

use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI, TAU};
use std::ops::RangeInclusive;

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::generator::Params;
use crate::lattice::spread;
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sdf::{Aabb, Node, rotate2, smin};
use crate::section::{Profile, Section};
use crate::styles::{cuboid, half_extents};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Building {
    /// Smooth legs that pinch together and web into each other.
    WebbedLegs,
    /// Long arched roof blades fanning out over radial walls.
    RoofBlades,
    /// A hollow bulging skin with big oval openings and many small holes.
    PorousSkin,
    /// Sweeping arches that leave flared columns between them.
    Vaults,
    /// Stepped floors carried on bent, outward-leaning ribs.
    RibbedFloors,
    /// A heavy block with deep square cuts and projecting masses.
    CarvedBlock,
    /// Long boxes stacked crosswise, cantilevering past their towers.
    StackedBoxes,
    /// Rounded balcony trays sweeping out from a tower.
    CurvedBalconies,
}

impl Building {
    pub const ALL: [Building; 8] = [
        Building::WebbedLegs,
        Building::RoofBlades,
        Building::PorousSkin,
        Building::Vaults,
        Building::RibbedFloors,
        Building::CarvedBlock,
        Building::StackedBoxes,
        Building::CurvedBalconies,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Building::WebbedLegs => "Webbed legs",
            Building::RoofBlades => "Roof blades",
            Building::PorousSkin => "Porous skin",
            Building::Vaults => "Vaults",
            Building::RibbedFloors => "Ribbed floors",
            Building::CarvedBlock => "Carved block",
            Building::StackedBoxes => "Stacked boxes",
            Building::CurvedBalconies => "Curved balconies",
        }
    }

    /// What `count` counts for this type.
    pub fn count_label(self) -> &'static str {
        match self {
            Building::WebbedLegs => "legs",
            Building::RoofBlades => "blades",
            Building::PorousSkin => "openings per tier",
            Building::Vaults => "arches",
            Building::RibbedFloors => "ribs per side",
            Building::CarvedBlock => "rows of cuts",
            Building::StackedBoxes => "layers",
            Building::CurvedBalconies => "balconies",
        }
    }

    /// Counts that work for this type. Others are clamped to this range.
    pub fn counts(self) -> RangeInclusive<u32> {
        match self {
            Building::WebbedLegs => 3..=8,
            Building::RoofBlades => 4..=16,
            Building::PorousSkin => 3..=7,
            Building::Vaults => 3..=8,
            Building::RibbedFloors => 2..=6,
            Building::CarvedBlock => 2..=5,
            Building::StackedBoxes => 2..=7,
            Building::CurvedBalconies => 2..=7,
        }
    }

    /// Whether the `detail` setting does anything for this type.
    pub fn has_detail(self) -> bool {
        matches!(self, Building::PorousSkin | Building::StackedBoxes)
    }
}

/// Settings shared by every building type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Architecture {
    pub building: Building,
    /// Number of legs, blades, layers and so on; see [`Building::count_label`].
    pub count: u32,
    /// Typical thickness of walls, slabs and legs, mm.
    pub thickness: f32,
    /// Size of the gaps and openings, 0 (heavy) to 1 (airy).
    pub openness: f32,
    /// How far parts lean, bulge or cantilever out, 0 to 1.
    pub reach: f32,
    /// How much the seed varies sizes and positions, 0 (regular) to 1.
    pub variation: f32,
    /// Small holes in the porous skin, window bands on stacked boxes:
    /// 0 = none, 1 = most.
    pub detail: f32,
    /// Fillet where parts meet, mm (0 = hard joints).
    pub blend: f32,
}

impl Default for Architecture {
    fn default() -> Self {
        Self::new(Building::WebbedLegs)
    }
}

impl Architecture {
    /// Default settings for a building type.
    pub fn new(building: Building) -> Self {
        let (count, thickness, blend) = match building {
            Building::WebbedLegs => (4, 15.0, 20.0),
            Building::RoofBlades => (10, 7.0, 4.0),
            Building::PorousSkin => (4, 8.0, 8.0),
            Building::Vaults => (4, 9.0, 8.0),
            Building::RibbedFloors => (4, 8.0, 1.5),
            Building::CarvedBlock => (3, 12.0, 0.0),
            Building::StackedBoxes => (4, 10.0, 0.0),
            Building::CurvedBalconies => (4, 7.0, 0.0),
        };
        Self {
            building,
            count,
            thickness,
            openness: 0.5,
            reach: 0.5,
            variation: 0.5,
            detail: 0.5,
            blend,
        }
    }

    /// A random building type with random settings that suit it.
    pub fn random(seed: u64) -> Self {
        let mut r = Rng::new(seed).fork(0xA2C);
        let building = Building::ALL[(r.next_u64() % Building::ALL.len() as u64) as usize];
        Self::random_settings(building, r.next_u64())
    }

    /// Random settings for a given building type.
    pub fn random_settings(building: Building, seed: u64) -> Self {
        let mut r = Rng::new(seed);
        let base = Self::new(building);
        // Stay near the default count: the extremes look sparse or cramped.
        let counts = building.counts();
        let step = (base.count / 3).max(1) as i64;
        let count = base.count as i64 + (r.next_u64() % (2 * step as u64 + 1)) as i64 - step;
        Self {
            count: (count.max(0) as u32).clamp(*counts.start(), *counts.end()),
            thickness: base.thickness * r.range(0.85, 1.3),
            openness: r.range(0.2, 0.9),
            reach: r.range(0.15, 1.0),
            variation: r.range(0.2, 1.0),
            detail: r.range(0.0, 1.0),
            blend: base.blend * r.range(0.7, 1.3),
            building,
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

    fn count(&self) -> usize {
        let c = self.building.counts();
        self.count.clamp(*c.start(), *c.end()) as usize
    }
}

/// Everything between the plates, as one node.
pub(crate) fn architecture(p: &Params, a: &Architecture, rng: &mut Rng) -> Node {
    let s = Site::new(p);
    match a.building {
        Building::WebbedLegs => webbed_legs(p, &s, a, rng),
        Building::RoofBlades => roof_blades(&s, a, rng),
        Building::PorousSkin => porous_skin(p, &s, a, rng),
        Building::Vaults => vaults(p, &s, a, rng),
        Building::RibbedFloors => ribbed_floors(&s, a, rng),
        Building::CarvedBlock => carved_block(&s, a, rng),
        Building::StackedBoxes => stacked_boxes(&s, a, rng),
        Building::CurvedBalconies => curved_balconies(&s, a, rng),
    }
}

/// How far parts sink into the plates (and each other) so they join firmly.
const BITE: f32 = 1.0;

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

/// The space between the plates, in a frame turned with the bottom plate.
struct Site {
    offset: (Vec2, Vec2),
    half: (Vec2, Vec2),
    rotation: f32,
    /// Top of the bottom plate and underside of the top plate, mm.
    z0: f32,
    z1: f32,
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

// ------------------------------------------------------------ webbed legs

fn webbed_legs(p: &Params, s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let n = a.count();
    let mut r = rng.fork(1);
    let v = a.variation;
    let base = if n == 4 { PI / 4.0 } else { r.range(0.0, TAU) };
    let angle = |i: usize| base + TAU * i as f32 / n as f32;
    let thick = a.thickness * 0.5;
    let slim = thick * lerp(1.15, 0.7, a.openness);
    // Fillets spread sideways, so stand back from the plate edges.
    let inset = thick * 1.15 + a.blend * 0.75;
    let (z0, z1) = (s.z0 - BITE, s.z1 + BITE);

    let feet: Vec<Vec3> = (0..n)
        .map(|i| {
            let f = 0.96 - 0.2 * v * r.f32();
            on_plate(&p.bottom, angle(i), f, inset).extend(z0)
        })
        .collect();
    let heads: Vec<Vec3> = (0..n)
        .map(|i| {
            let f = 0.96 - 0.3 * v * r.f32();
            on_plate(&p.top, angle(i), f, inset).extend(z1)
        })
        .collect();
    // Legs on neighbouring corners pinch together at a knot between them.
    let knots: Vec<Vec3> = (0..n)
        .map(|i| {
            let t = 0.5 + 0.28 * v * r.signed();
            let j = (i + 1) % n;
            let mid = (feet[i] + feet[j]).lerp(heads[i] + heads[j], t) * 0.5;
            let c = s.at(t, Vec2::ZERO);
            let pull = lerp(0.95, 0.55, a.reach) + 0.12 * v * r.signed();
            c.lerp(mid.truncate(), pull).extend(s.z(t))
        })
        .collect();

    let mut tubes = Vec::new();
    let mut leg = |from: Vec3, via: Vec3, to: Vec3, r_end: f32, r_mid: f32| {
        // Two arcs that pass through `via` heading straight up.
        let up = Vec3::Z * (to.z - from.z) * 0.22;
        let point = |t: f32| {
            let (a, b, c, d, u) = if t < 0.5 {
                (from, from + up * 0.6, via - up, via, t * 2.0)
            } else {
                (via, via + up, to - up * 0.6, to, t * 2.0 - 1.0)
            };
            let w = 1.0 - u;
            a * w * w * w + b * 3.0 * w * w * u + c * 3.0 * w * u * u + d * u * u * u
        };
        let radius = |t: f32| lerp(r_mid, r_end, (2.0 * t - 1.0).abs().powi(2));
        let segs = 32;
        tubes.push(Node::Tube(Box::new(Tube::new(
            (0..=segs)
                .map(|k| k as f32 / segs as f32)
                .map(|t| (point(t), radius(t)))
                .collect(),
        ))));
    };
    for i in 0..n {
        let j = (i + 1) % n;
        let (end, mid) = (thick * 1.15, slim * r.range(1.0 - 0.3 * v, 1.0 + 0.2 * v));
        leg(feet[i], knots[i], heads[j], end, mid);
        leg(feet[j], knots[i], heads[i], end, mid);
        // Some corners also get a leg of their own, bowed inwards.
        if r.f32() < 0.7 {
            let t = 0.5 + 0.2 * v * r.signed();
            let c = s.at(t, Vec2::ZERO).extend(s.z(t));
            let via = c.lerp(feet[i].lerp(heads[i], t), lerp(0.95, 0.7, a.reach));
            leg(feet[i], via, heads[i], end, mid);
        }
    }
    Node::smooth_union(tubes, a.blend)
}

/// A round bar along a bent line. The radius follows the nearest point on the
/// whole line, so there are no seams where its segments join.
#[derive(Clone, Debug)]
pub struct Tube {
    points: Vec<(Vec3, f32)>,
    bounds: Aabb,
}

impl Tube {
    fn new(points: Vec<(Vec3, f32)>) -> Self {
        let bounds = points
            .iter()
            .fold(Aabb::EMPTY, |b, &(p, r)| b.union(Aabb::new(p, p).expand(r)));
        Self { points, bounds }
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let (mut best, mut radius) = (f32::INFINITY, 0.0);
        for w in self.points.windows(2) {
            let ((a, ra), (b, rb)) = (w[0], w[1]);
            let (pa, ba) = (p - a, b - a);
            let h = (pa.dot(ba) / ba.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let d = (pa - ba * h).length_squared();
            if d < best {
                (best, radius) = (d, lerp(ra, rb, h));
            }
        }
        best.sqrt() - radius
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

// ------------------------------------------------------------ roof blades

fn roof_blades(s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let n = a.count();
    let mut r = rng.fork(2);
    let v = a.variation;
    let half = s.half(0.5);
    let mut parts = Vec::new();

    // Blades spring both ways from a ridge along the longer axis. `turn`
    // maps (out from the ridge, along the ridge) to the site's frame.
    let turn = if half.x <= half.y { 0.0 } else { FRAC_PI_2 };
    let (out, along) = (half.min_element(), half.max_element());
    let turned = |q: Vec2| rotate2(q, turn);

    // Two stout piers carry the top plate, open between them.
    let pier = Vec2::new(out * lerp(0.3, 0.16, a.openness), along * 0.2);
    for hand in [-1.0, 1.0] {
        let size = turned(pier).abs();
        parts.push(s.tower(turned(Vec2::new(0.0, hand * along * 0.46)), size, 2.0));
    }

    let fan = lerp(0.15, 0.55, r.f32());
    // Where the roof is highest along each side of the ridge.
    let crests = [r.range(-1.0, 1.0), r.range(-1.0, 1.0)];
    let low = lerp(0.52, 0.4, a.reach);
    for i in 0..n {
        let side = i % 2;
        let ranks = if side == 0 { n.div_ceil(2) } else { n / 2 };
        let step = 2.0 / ranks as f32;
        let f = -1.0 + step * ((i / 2) as f32 + 0.5);
        let from_crest = (f - crests[side]).abs() / (1.0 + crests[side].abs());
        let az = turn
            + side as f32 * PI
            + if side == 0 { 1.0 } else { -1.0 } * f * fan
            + r.signed() * 0.1 * v;
        let root = turned(Vec2::new(0.0, f * along * 0.8));
        let origin = s.at(0.5, root);

        // Neighbours overlap like shingles, each lower than the last.
        let thick = a.thickness * 0.5 * r.range(0.9, 1.1);
        let top = lerp(1.0, low, from_crest) + r.signed() * 0.03 * v;
        let peak = s.z(top.min(1.0)) - thick;
        let length = out * lerp(1.0, 1.42, a.reach) * (1.0 - 0.25 * v * r.f32());
        let width = along * step * 0.8 * r.range(0.8, 1.0) * lerp(0.95, 0.75, a.openness);
        let arch = s.span() * lerp(0.08, 0.2, a.reach) * r.range(0.8, 1.2);
        let blade = Blade::new(origin, s.rotation + az, length, width, thick, peak, arch);

        // A wall under each blade follows its curve and leaves the tip free.
        let reach = length * lerp(0.66, 0.42, a.openness);
        let mut wall = vec![
            Vec2::new(-pier.x, s.z0 - BITE),
            Vec2::new(reach * 0.8, s.z0 - BITE),
        ];
        for k in (0..=8).rev() {
            let u = lerp(-pier.x, reach, k as f32 / 8.0);
            wall.push(Vec2::new(u, blade.height(u)));
        }
        parts.push(Node::Prism(Box::new(Prism {
            outline: wall,
            origin,
            azimuth: s.rotation + az,
            half_width: a.thickness * 0.5,
            chamfer: 1.0,
        })));
        parts.push(Node::Blade(Box::new(blade)));
    }
    Node::smooth_union(parts, a.blend)
}

/// A long, thin, arched leaf: the roof beams of a canopy.
#[derive(Clone, Debug)]
pub struct Blade {
    origin: Vec2,
    azimuth: f32,
    length: f32,
    half_width: f32,
    half_thick: f32,
    /// Highest point of the centre surface, mm.
    peak: f32,
    /// How far the tip hangs below the peak, mm.
    arch: f32,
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
        // Slope at the tip, plus a margin for the taper.
        let slope = 2.0 * arch / (length * (1.0 - Self::CREST)) + half_thick * 0.5 / length;
        Self {
            origin,
            azimuth,
            length,
            half_width,
            half_thick,
            peak,
            arch,
            steepest: (1.0 + slope * slope).sqrt(),
        }
    }

    /// Height of the centre surface `u` mm out from the origin.
    fn height(&self, u: f32) -> f32 {
        let f = (u / self.length).clamp(0.0, 1.0);
        let x = (f - Self::CREST) / (1.0 - Self::CREST);
        self.peak - self.arch * x * x
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let q = rotate2(p.truncate() - self.origin, -self.azimuth);
        // The plan is an ellipse from just behind the origin to the tip.
        let radii = Vec2::new(self.length * 0.55, self.half_width);
        let e = (q - Vec2::new(self.length * 0.45, 0.0)) / radii;
        let plan = (e.length() - 1.0) * radii.min_element();
        let f = (q.x / self.length).clamp(0.0, 1.0);
        let thick = self.half_thick * (1.0 - 0.35 * f);
        let flat = ((p.z - self.height(q.x)).abs() - thick) / self.steepest;
        smax(plan, flat, self.half_thick)
    }

    pub fn bounds(&self) -> Aabb {
        let r = self.length.max(self.half_width);
        let low = self.height(0.0).min(self.height(self.length));
        Aabb::new(
            (self.origin - r).extend(low - self.half_thick),
            (self.origin + r).extend(self.peak + self.half_thick),
        )
    }
}

/// An outline drawn in a vertical plane and given a width: ribs and walls.
#[derive(Clone, Debug)]
pub struct Prism {
    /// Corners as (distance out from `origin` along `azimuth`, height).
    outline: Vec<Vec2>,
    origin: Vec2,
    azimuth: f32,
    half_width: f32,
    chamfer: f32,
}

impl Prism {
    pub fn eval(&self, p: Vec3) -> f32 {
        let q = rotate2(p.truncate() - self.origin, -self.azimuth);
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

// ------------------------------------------------- porous skin and vaults

fn porous_skin(p: &Params, s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let n = a.count();
    let mut r = rng.fork(3);
    let v = a.variation;
    let half = s.half(0.5);
    let bulge = half.min_element() * lerp(0.0, 0.32, a.reach);
    // Storeys roughly as tall as the openings are wide.
    let around = TAU * half.element_sum() * 0.5 / n as f32;
    let tiers = (s.span() / around * 1.4).round().clamp(1.0, 4.0) as usize;
    let storey = s.span() / tiers as f32;
    let phase = r.range(0.0, TAU);
    let mut openings = Vec::new();
    for k in 0..tiers {
        for i in 0..n {
            let size = lerp(0.5, 0.82, a.openness) * (1.0 - 0.45 * v * r.f32());
            let az = phase
                + TAU * (i as f32 + 0.5 * (k % 2) as f32) / n as f32
                + r.signed() * 0.2 * v / n as f32 * PI;
            let t = (k as f32 + 0.5 + 0.16 * v * r.signed()) / tiers as f32;
            // Leave out the odd one so the skin shows.
            if tiers > 1 && r.f32() < 0.25 * v {
                continue;
            }
            let out = edge(half, az).min(half.max_element() * 1.1) + bulge * 0.8;
            openings.push(Ellipsoid {
                centre: s.at(t, Vec2::from_angle(az) * out).extend(s.z(t)),
                azimuth: s.rotation + az,
                radii: Vec3::new(
                    out * 0.55,
                    out * (PI / n as f32).sin() * size,
                    storey * 0.5 * (size + 0.08),
                ),
            });
        }
    }
    let cell = a.thickness * lerp(2.1, 1.6, a.detail);
    let pores = (a.detail > 0.02).then(|| Pores {
        columns: (TAU * (half.element_sum() * 0.5 + bulge) / cell)
            .round()
            .max(6.0) as i32,
        row: cell,
        web: a.thickness * 0.5,
        amount: a.detail,
        rim: a.thickness * 0.55,
        seed: r.next_u64(),
    });
    let mut shell = Shell::new(p, r.next_u64());
    shell.wall = a.thickness;
    shell.bulge = bulge;
    shell.round = 0.6;
    shell.waves = half.min_element() * 0.16 * v;
    shell.wavelength = s.span().max(half.min_element()) * 0.55;
    shell.openings = openings;
    shell.lip = a.blend;
    shell.pores = pores;
    Node::Shell(Box::new(shell))
}

fn vaults(p: &Params, s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let n = a.count();
    let mut r = rng.fork(4);
    let v = a.variation;
    let half = s.half(0.5);
    let mut shell = Shell::new(p, r.next_u64());
    shell.round = r.range(0.0, 0.6);
    shell.bulge = -half.min_element() * 0.12 * a.reach;
    shell.waves = half.min_element() * 0.08 * v;
    shell.wavelength = s.span();
    shell.lip = a.blend;

    // One tall ring of arches, or a low and a tall one with a sweeping
    // gallery between them.
    let tiers = if r.f32() < 0.5 && s.span() > a.thickness * 7.0 {
        let split = r.range(0.35, 0.62);
        vec![(0.0, split), (split, 1.0)]
    } else {
        vec![(0.0, 1.0)]
    };
    let phase = r.signed() * v * PI / n as f32;
    let sweep = r.range(0.0, TAU);
    let deck = a.thickness / s.span();
    // The gallery rises and falls once around the building.
    let tilt = |az: f32| (az + sweep).sin() * 0.12 * v;
    for (k, &(lo, hi)) in tiers.iter().enumerate() {
        let turn = if k == 0 {
            0.0
        } else {
            r.range(0.0, TAU) / n as f32
        };
        for i in 0..n {
            let az = phase + turn + (TAU * i as f32 + r.signed() * 0.9 * v) / n as f32;
            let low = lo + if k > 0 { tilt(az) + deck * 0.5 } else { -0.04 };
            let mut high = hi
                + if k + 1 < tiers.len() {
                    tilt(az) - deck * 0.5
                } else {
                    -deck * 0.5
                };
            // Tall and low arches side by side.
            if r.f32() < 0.6 * v {
                high -= (high - low) * r.range(0.1, 0.4);
            }
            // Widest below the middle, so columns flare into the roof.
            let height = high - low;
            let mid = low + height * 0.4;
            let out = edge(half, az).min(half.max_element() * 1.15);
            let size = lerp(0.8, 1.05, a.openness) * (1.0 - 0.35 * v * r.f32());
            shell.openings.push(Ellipsoid {
                centre: s
                    .at(mid, Vec2::from_angle(az) * out * 1.05)
                    .extend(s.z(mid)),
                azimuth: s.rotation + az,
                radii: Vec3::new(
                    out * lerp(0.7, 0.95, a.openness),
                    out * (PI / n as f32).sin() * size,
                    s.span() * height * 0.6,
                ),
            });
        }
        // Hollow out the middle so the arches run into each other.
        let height = hi - lo - deck * 1.2;
        let mid = (lo + hi) * 0.5;
        shell.openings.push(Ellipsoid {
            centre: s.at(mid, Vec2::ZERO).extend(s.z(mid)),
            azimuth: s.rotation,
            radii: (half * lerp(0.3, 0.6, a.openness)).extend(s.span() * height * 0.46),
        });
    }
    Node::Shell(Box::new(shell))
}

#[derive(Clone, Debug)]
struct Ellipsoid {
    centre: Vec3,
    azimuth: f32,
    /// Outward, sideways and vertical.
    radii: Vec3,
}

impl Ellipsoid {
    /// `safe` gives a value that never exceeds the true distance; otherwise
    /// it's a closer estimate near the surface, which blends better.
    fn eval(&self, p: Vec3, safe: bool) -> f32 {
        let q = p - self.centre;
        let q = rotate2(q.truncate(), -self.azimuth).extend(q.z);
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
    fn eval(&self, q: Vec2, z: f32) -> f32 {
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
        if r.f32() > 0.6 + 0.4 * self.amount {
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
        let radius = self.row * r.range(0.24, 0.46);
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
        if self.round > 0.0 {
            let half = half_extents(&self.bottom.profile).lerp(half_extents(&self.top.profile), t);
            let oval = ((q / half).length() - 1.0) * half.min_element();
            flat = lerp(flat, oval, self.round * (PI * t).sin());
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
                d = smax(d, -smax(pores.eval(self.local(p).0, p.z), keep, 2.0), 1.5);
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

// ---------------------------------------------------------- ribbed floors

fn ribbed_floors(s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let mut r = rng.fork(5);
    let v = a.variation;
    let th = a.thickness;
    let mut parts = Vec::new();
    // Where the ribs bend, and the widest floor that they carry.
    let knee = r.range(0.2, 0.32);
    let belt = r.range(0.58, 0.74);
    let floors = ((s.span() * (1.0 - knee)) / (th * 0.75 + lerp(11.0, 20.0, a.openness)))
        .round()
        .clamp(2.0, 7.0) as usize;
    let foot = lerp(0.8, 0.62, a.reach);
    let wide = lerp(1.0, 1.26, a.reach);
    let cap = lerp(0.95, 0.75, r.f32());
    let size = |t: f32| {
        if t < belt {
            lerp(foot, wide, ((t - knee) / (belt - knee)).max(0.0))
        } else {
            lerp(wide, cap, (t - belt) / (1.0 - belt))
        }
    };

    let core = lerp(0.55, 0.36, a.openness);
    parts.push(s.tower(Vec2::ZERO, s.half(0.5) * core, 1.0));

    // Floors with stepped corners: three crossed rectangles each.
    let notch = r.range(0.6, 0.78);
    let mut top_of_belt = s.z(belt);
    for k in 0..floors {
        let t = lerp(knee, 1.0, (k as f32 + 0.3) / floors as f32);
        let half = s.half(t) * size(t) * (1.0 + 0.05 * v * r.signed());
        let z = (s.z(t) - th * 0.375, s.z(t) + th * 0.375);
        if t <= belt + 0.5 / floors as f32 {
            top_of_belt = z.1;
        }
        let step = (1.0 + notch) * 0.5;
        let plan = [
            Vec2::new(1.0, notch),
            Vec2::splat(step),
            Vec2::new(notch, 1.0),
        ];
        let slabs = plan.map(|f| s.block(Vec2::ZERO, half * f, z, 0.0, 1.0));
        parts.push(Node::union(slabs.into()));
    }

    // Ribs on all four sides: upright, then leaning out to the widest floor.
    let n = a.count();
    let belt_t = (top_of_belt - s.z0) / s.span();
    let depth = th * lerp(1.5, 1.15, a.openness);
    for side in 0..4 {
        let az = side as f32 * FRAC_PI_2;
        let across = |h: Vec2| {
            if side % 2 == 0 {
                h
            } else {
                Vec2::new(h.y, h.x)
            }
        };
        let low = across(s.half(0.0));
        let high = across(s.half(belt_t));
        let u0 = low.x * foot;
        let u1 = high.x * wide * 1.04;
        let run = low.y.min(high.y) * notch * 0.92 - th * 0.5;
        for i in 0..n {
            let y = run * (2.0 * i as f32 / (n - 1) as f32 - 1.0);
            let (zk, zt) = (s.z(knee), top_of_belt + th * 0.3);
            let outline = vec![
                Vec2::new(u0 - depth, s.z0 - BITE),
                Vec2::new(u0, s.z0 - BITE),
                Vec2::new(u0, zk),
                Vec2::new(u1, zt - th * 0.8),
                Vec2::new(u1, zt),
                Vec2::new(u1 - depth, zt),
                Vec2::new(u0 - depth, zk + depth * 0.4),
            ];
            let t = belt_t * 0.5;
            parts.push(Node::Prism(Box::new(Prism {
                outline,
                origin: s.at(t, rotate2(Vec2::new(0.0, y), az)),
                azimuth: s.rotation + az,
                half_width: th * 0.45,
                chamfer: 1.0,
            })));
        }
    }
    Node::smooth_union(parts, a.blend)
}

// ----------------------------------------------------------- carved block

fn carved_block(s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let rows = a.count();
    let mut r = rng.fork(6);
    let v = a.variation;
    let half = s.half(0.5) * lerp(0.92, 1.04, a.reach);
    let edge_cut = 0.8;
    // The block hovers on a recessed base.
    let lift = lerp(0.08, 0.2, r.f32());
    let mut body = vec![s.block(Vec2::ZERO, half, (s.z(lift), s.z1 + BITE), 0.0, edge_cut)];

    // Deep cuts in every face, shifted from row to row like a checkerboard.
    let row = (1.0 - lift) / rows as f32;
    let mut cuts = Vec::new();
    for side in 0..4 {
        let az = side as f32 * FRAC_PI_2;
        let (out, along) = if side % 2 == 0 {
            (half.x, half.y)
        } else {
            (half.y, half.x)
        };
        let first = if r.f32() < 0.5 { 1.0 } else { -1.0 };
        for k in 0..rows {
            if r.f32() < 0.18 * v {
                continue;
            }
            let hand = if k % 2 == 0 { first } else { -first };
            let w = along * lerp(0.18, 0.36, a.openness) * (1.0 + 0.35 * v * r.signed());
            let h = row * s.span() * 0.5 * lerp(0.6, 0.92, a.openness);
            let y = hand * along * (0.42 + 0.2 * v * r.signed());
            let deep = out * lerp(0.3, 0.5, a.openness) * (1.0 + 0.2 * v * r.signed());
            let z = s.z(lift + row * (k as f32 + 0.5));
            // Now and then a cut runs right up through the block's top row.
            let up = if k + 1 == rows && r.f32() < 0.4 * v {
                row * s.span()
            } else {
                h
            };
            // Leave at least one wall thickness at the corner.
            let y = y.clamp(-(along - a.thickness - w), along - a.thickness - w);
            let at = Vec2::new(out - deep * 0.5 + 2.0, y);
            let size = Vec2::new(deep * 0.5 + 2.0, w);
            cuts.push(s.block(rotate2(at, az), size, (z - h, z + up), az, 0.0));
        }
    }
    body = vec![Node::subtract(Node::union(body), Node::union(cuts))];

    body.push(s.block(
        Vec2::new(r.signed(), r.signed()) * half * 0.08 * v,
        half * lerp(0.86, 0.66, a.reach),
        (s.z0 - BITE, s.z(lift) + BITE),
        0.0,
        edge_cut,
    ));

    // Heavy masses wrapped around a corner, standing proud of the block.
    let masses = 1 + (r.f32() < 0.6 * v) as usize;
    let corner = r.next_u64() as usize % 4;
    for m in 0..masses {
        let c = corner + 2 * m;
        let sign = Vec2::new(
            if c.is_multiple_of(4) || c % 4 == 3 {
                1.0
            } else {
                -1.0
            },
            if c % 4 < 2 { 1.0 } else { -1.0 },
        );
        let proud = half * lerp(0.06, 0.2, a.reach);
        let size = half * Vec2::new(r.range(0.45, 0.85), r.range(0.45, 0.85));
        let t = lerp(lift, 0.55, (m as f32 + r.f32()) / masses as f32);
        let tall = r.range(0.24, 0.42);
        body.push(s.block(
            sign * (half + proud - size),
            size,
            (s.z(t), s.z((t + tall).min(0.95))),
            0.0,
            edge_cut,
        ));
    }
    Node::smooth_union(body, a.blend)
}

// ---------------------------------------------------------- stacked boxes

fn stacked_boxes(s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let layers = a.count();
    let mut r = rng.fork(7);
    let v = a.variation;
    let half = s.half(0.5);
    let mut parts = Vec::new();

    // Four tower positions, where boxes running each way cross.
    let grid = half * lerp(0.42, 0.58, a.openness);
    let beam = half.min_element() * lerp(0.36, 0.24, a.openness);
    let tower = (beam * 0.62).max(a.thickness * 0.5);
    let start = r.range(0.1, 0.22);
    let height = (1.0 - start) / layers as f32;
    let skip = r.next_u64() as usize % 6;
    for (i, c) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]
        .into_iter()
        .enumerate()
    {
        // Sometimes one tower is missing and the boxes above it hang free.
        if i != skip {
            parts.push(s.tower(grid * Vec2::from(c), Vec2::splat(tower), 0.8));
        }
    }

    let first = r.next_u64() as usize % 2;
    for k in 0..layers {
        let along_x = (k + first).is_multiple_of(2);
        let (long, line) = if along_x {
            (half.x, grid.y)
        } else {
            (half.y, grid.x)
        };
        for hand in [-1.0, 1.0] {
            // Upper layers may lose a box, which opens the stack up.
            if k > 0 && k + 1 < layers && hand > 0.0 && r.f32() < 0.35 * v * a.openness {
                continue;
            }
            let over = lerp(0.8, 1.28, a.reach);
            let l = long * over * (1.0 - 0.18 * v * r.f32());
            let slide = r.signed() * long * 0.16 * v;
            let off = hand * line + r.signed() * beam * 0.2 * v;
            let wide = beam * (1.0 + 0.15 * v * r.signed());
            // Overlap the layers slightly so every crossing is joined.
            let lo = start + height * k as f32;
            let z = (s.z(lo) - BITE, s.z(lo + height) + BITE);
            let turn = r.signed() * 0.1 * (v - 0.4).max(0.0);
            let centre = Vec2::new(slide, off);
            let (centre, az) = if along_x {
                (centre, turn)
            } else {
                (Vec2::new(-off, slide), FRAC_PI_2 + turn)
            };
            let solid = s.block(centre, Vec2::new(l, wide), z, az, 0.8);
            parts.push(if a.detail > 0.02 {
                let cuts = windows(s, a, centre, Vec2::new(l, wide), z, az, &mut r);
                Node::subtract(solid, Node::union(cuts))
            } else {
                solid
            });
        }
    }
    Node::smooth_union(parts, a.blend)
}

/// Shallow window bands along both sides of a box, and one or two at its ends.
fn windows(
    s: &Site,
    a: &Architecture,
    centre: Vec2,
    half: Vec2,
    z: (f32, f32),
    az: f32,
    r: &mut Rng,
) -> Vec<Node> {
    let tall = z.1 - z.0;
    let deep = lerp(1.5, 3.5, a.detail).min(half.y * 0.3);
    let rows = if tall > 24.0 { 2 } else { 1 };
    let h = (tall / rows as f32 * lerp(0.18, 0.28, a.detail)).max(1.5);
    let bay = (tall * 0.9).max(14.0);
    let mut cuts = Vec::new();
    // `face` is the outward direction; `run` is half the face's width.
    let mut band = |face: f32, out: f32, run: f32, bays: usize, r: &mut Rng| {
        for row in 0..rows {
            let zc = z.0 + tall * (row as f32 + 0.5) / rows as f32;
            for b in 0..bays {
                let w = run / bays as f32;
                let y = -run + w * (2 * b + 1) as f32;
                let open = w * r.range(0.6, 0.82);
                let at = rotate2(Vec2::new(out, y), face);
                cuts.push(s.block(
                    centre + rotate2(at, az),
                    Vec2::new(deep, open),
                    (zc - h, zc + h),
                    az + face,
                    0.0,
                ));
            }
        }
    };
    let bays = (half.x * 2.0 / bay).round().max(1.0) as usize;
    for face in [FRAC_PI_2, -FRAC_PI_2] {
        band(face, half.y, half.x * 0.94, bays, r);
    }
    for face in [0.0, PI] {
        band(face, half.x, half.y * 0.6, 1, r);
    }
    cuts
}

// ------------------------------------------------------- curved balconies

fn curved_balconies(s: &Site, a: &Architecture, rng: &mut Rng) -> Node {
    let floors = a.count();
    let mut r = rng.fork(8);
    let v = a.variation;
    let th = a.thickness;
    let half = s.half(0.5);
    let mut parts = Vec::new();

    // A tall slab tower towards one side, balconies sweeping out from it.
    let side = if r.f32() < 0.5 { 1.0 } else { -1.0 };
    let tower_half = Vec2::new(
        half.x * lerp(0.4, 0.26, a.openness),
        half.y * r.range(0.6, 0.85),
    );
    let tower_x = side * (half.x - tower_half.x) * 0.72;
    parts.push(s.tower(Vec2::new(tower_x, 0.0), tower_half, 1.0));
    // A round drum behind the balconies props the far end.
    let drum = half.min_element() * lerp(0.34, 0.2, a.openness);
    let drum_x = -side * half.x * 0.38;
    let lifts = ((s.offset.1 - s.offset.0).length() / drum).ceil().max(1.0) as usize;
    for i in 0..lifts {
        let f = |i: usize| i as f32 / lifts as f32;
        parts.push(Node::Extrusion {
            profile: Profile::Circle { radius: drum },
            offset: s.at((f(i) + f(i + 1)) * 0.5, Vec2::new(drum_x, 0.0)),
            rotation: 0.0,
            z0: s.z(f(i)) - BITE,
            z1: s.z(f(i + 1)) + BITE,
        });
    }

    let gap = s.span() / (floors as f32 + 0.6);
    let bow = r.range(0.0, TAU);
    for k in 0..floors {
        let t = (k as f32 + 0.55) * gap / s.span();
        // Lengths swing in and out up the tower.
        let swing = (bow + k as f32 * lerp(0.6, 2.2, v)).sin();
        let out = half.x * lerp(1.0, 1.24, a.reach) * (1.0 + 0.16 * v * swing);
        let deep = half.y * lerp(0.88, 1.1, a.reach) * (1.0 + 0.1 * v * r.signed());
        // From the tower's far face to the rounded end.
        let near = side * (half.x * 0.8);
        let far = -side * out;
        let (cx, hx) = ((near + far) * 0.5, (near - far).abs() * 0.5);
        let z = s.z(t);
        let slab = th * 0.75;
        let wall = (th * 0.6).max(2.5);
        let parapet = ((gap - slab) * lerp(0.6, 0.32, a.openness)).max(0.0);
        let centre = s.at(t, Vec2::new(cx, half.y * 0.1 * v * r.signed()));
        let corner = hx.min(deep) * r.range(0.6, 0.98);
        let tray = |inset: f32, z0: f32, z1: f32| Node::Extrusion {
            profile: Profile::Rect {
                width: (hx - inset) * 2.0,
                depth: (deep - inset) * 2.0,
                corner_radius: (corner - inset).max(1.0),
            },
            offset: centre,
            rotation: s.rotation,
            z0,
            z1,
        };
        parts.push(Node::subtract(
            tray(0.0, z, z + slab + parapet),
            tray(wall, z + slab, z + slab + parapet + 5.0),
        ));
    }
    Node::smooth_union(parts, a.blend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::{Style, generate};

    fn params(a: Architecture, seed: u64) -> Params {
        Params {
            style: Style::Architecture(a),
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
        for building in Building::ALL {
            for seed in 0..8 {
                check(&params(Architecture::random_settings(building, seed), seed));
            }
        }
    }

    #[test]
    fn slider_extremes_stay_in_one_piece() {
        for building in Building::ALL {
            for (i, end) in [(0, 0.0), (1, 1.0)] {
                let counts = building.counts();
                let a = Architecture {
                    count: [*counts.start(), *counts.end()][i],
                    openness: end,
                    reach: end,
                    variation: end,
                    detail: end,
                    ..Architecture::new(building)
                };
                check(&params(a, 3));
            }
        }
    }

    #[test]
    fn odd_plates_work() {
        for building in Building::ALL {
            let mut p = params(Architecture::new(building), 5);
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
        for building in Building::ALL {
            let mesh = |seed| {
                let mut p = params(Architecture::new(building), seed);
                p.resolution = 4.0;
                generate(&p).unwrap().mesh.vertices
            };
            assert_eq!(mesh(1), mesh(1), "{building:?}");
            assert_ne!(mesh(1), mesh(2), "{building:?}");
        }
    }

    #[test]
    fn random_reaches_every_building() {
        for building in Building::ALL {
            assert!(
                (0..200).any(|s| Architecture::random(s).building == building),
                "{building:?}"
            );
        }
    }

    /// The mesher skips blocks using `bound_range`, so it must never claim to
    /// be much further from the surface than it is.
    #[test]
    fn skipping_empty_space_loses_nothing() {
        let mut r = Rng::new(9);
        for building in Building::ALL {
            let shape = params(Architecture::new(building), 2).build().unwrap();
            for _ in 0..20_000 {
                let p = Vec3::new(r.signed() * 110.0, r.signed() * 110.0, r.range(0.0, 120.0));
                let (lo, hi) = shape.bound_range(p);
                let reach = lo.max(-hi);
                // Even at the finest voxels, only claims beyond 2 mm are used.
                if reach < 2.0 {
                    continue;
                }
                let dir = Vec3::new(r.signed(), r.signed(), r.signed()).normalize_or(Vec3::X);
                let q = p + dir * reach * r.f32() * 0.98;
                assert_eq!(
                    shape.eval(q) < 0.0,
                    hi < 0.0,
                    "{building:?}: {p} claims {lo} to {hi}, but {q} differs"
                );
            }
        }
    }

    #[test]
    fn unusable_settings_are_rejected() {
        let base = Architecture::default();
        for a in [
            Architecture {
                thickness: 0.0,
                ..base.clone()
            },
            Architecture {
                openness: 2.0,
                ..base.clone()
            },
            Architecture {
                blend: -1.0,
                ..base
            },
        ] {
            assert!(params(a.clone(), 1).validate().is_err(), "{a:?}");
        }
    }
}
