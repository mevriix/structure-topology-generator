//! Headphone stands: a slim column on the usual base, with a curved rest for
//! the headband in place of the top plate.
//!
//! The column is any style (or two combined), built between two small sections
//! and then widened towards its ends by [`Flared`], so that it stays narrow in
//! the middle but stands firmly and holds the rest up. The rest is a [`Saddle`]:
//! a slab whose top follows the curves in [`Rest`].
//!
//! The headband runs left to right (along X) over the rest, with an ear cup
//! hanging on each side.

use std::f32::consts::{FRAC_1_SQRT_2, TAU};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::ends::{End, Extend};
use crate::generator::{Params, Style};
use crate::local::Wrap;
use crate::sculpture::Shape;
use crate::sdf::{Aabb, Node, rotate2};
use crate::section::{Profile, Section};
use crate::styles::half_extents;

/// What turns a shape into a headphone stand; see [`Params::headphones`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Headphones {
    pub column: Column,
    pub rest: Rest,
}

/// The slim part between the base and the rest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Column {
    /// Left to right at the narrowest point, mm.
    pub width: f32,
    /// Front to back at the narrowest point, mm.
    pub depth: f32,
    /// Outline, from 0 (square corners) to 1 (fully rounded).
    pub roundness: f32,
    /// How far the foot widens towards the edge of the base, 0 to 1.
    pub flare_bottom: f32,
    /// How far the head widens towards the edge of the rest, 0 to 1.
    pub flare_top: f32,
    /// Where the narrowest point is, 0 (at the base) to 1 (at the rest).
    pub waist: f32,
}

impl Default for Column {
    fn default() -> Self {
        Self {
            width: 38.0,
            depth: 34.0,
            roundness: 0.6,
            flare_bottom: 0.45,
            flare_top: 0.65,
            waist: 0.5,
        }
    }
}

impl Column {
    fn half(&self) -> Vec2 {
        Vec2::new(self.width, self.depth) * 0.5
    }

    fn profile(&self) -> Profile {
        Profile::Rect {
            width: self.width,
            depth: self.depth,
            corner_radius: self.half().min_element() * self.roundness,
        }
    }
}

/// Ready-made curves for the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// Bends down at both ends, like the headband itself.
    Arch,
    /// Arched, with the front and back edges swept up.
    Saddle,
    /// Arched, with a lip along the front and back.
    Cradle,
    /// Rounded over in every direction, like a pebble.
    Dome,
    /// Arched, and wider at the ends than in the middle.
    Wings,
    /// A straight, level bar.
    Bar,
}

impl Curve {
    pub const ALL: [Curve; 6] = [
        Curve::Arch,
        Curve::Saddle,
        Curve::Cradle,
        Curve::Dome,
        Curve::Wings,
        Curve::Bar,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Curve::Arch => "Arch",
            Curve::Saddle => "Saddle",
            Curve::Cradle => "Cradle",
            Curve::Dome => "Dome",
            Curve::Wings => "Wings",
            Curve::Bar => "Bar",
        }
    }
}

/// The part the headband lies on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rest {
    /// Along the headband (left to right), mm.
    pub length: f32,
    /// Across the headband (front to back), mm.
    pub width: f32,
    pub thickness: f32,
    /// How far the ends drop below the middle, mm. Negative lifts them.
    pub arch: f32,
    /// How far the front and back edges rise above the middle, mm. Negative
    /// rounds them down.
    pub dish: f32,
    /// Height of the lips that stop the band sliding off forwards or
    /// backwards, mm.
    pub lip: f32,
    /// How much wider the ends are than the middle; 0.5 is half as wide again,
    /// and negative makes them narrower.
    pub flare: f32,
    /// Outline, from 0 (square corners) to 1 (fully rounded).
    pub roundness: f32,
    /// How round the edges are, from 0 (hard) to 1, which protects soft pads.
    pub soft_edges: f32,
    /// How far the underside is filled in towards the column. At 1 it reaches
    /// the ends at 45°, so it prints without supports.
    pub support: f32,
    /// Fillet between the rest and the column, mm.
    pub blend: f32,
}

impl Default for Rest {
    fn default() -> Self {
        Self::new(Curve::Saddle)
    }
}

impl Rest {
    /// A rest with one of the ready-made curves.
    pub fn new(curve: Curve) -> Self {
        // Listings of printed and bought stands take bands up to about 50 mm
        // wide. The arch follows a circle of about 80 mm radius.
        let base = Self {
            length: 90.0,
            width: 52.0,
            thickness: 6.5,
            arch: 14.0,
            dish: 0.0,
            lip: 0.0,
            flare: 0.0,
            roundness: 0.5,
            soft_edges: 0.8,
            support: 1.0,
            blend: 8.0,
        };
        match curve {
            Curve::Arch => base,
            Curve::Saddle => Self {
                width: 54.0,
                dish: 8.0,
                roundness: 0.6,
                ..base
            },
            Curve::Cradle => Self {
                width: 64.0,
                lip: 9.0,
                roundness: 0.35,
                ..base
            },
            Curve::Dome => Self {
                width: 56.0,
                thickness: 10.0,
                arch: 18.0,
                dish: -11.0,
                roundness: 1.0,
                soft_edges: 1.0,
                ..base
            },
            Curve::Wings => Self {
                length: 100.0,
                width: 44.0,
                arch: 20.0,
                dish: 4.0,
                flare: 0.55,
                roundness: 0.3,
                ..base
            },
            Curve::Bar => Self {
                length: 100.0,
                width: 42.0,
                thickness: 8.0,
                arch: 0.0,
                roundness: 0.15,
                soft_edges: 0.5,
                ..base
            },
        }
    }

    /// Take on another curve, keeping what isn't part of it.
    pub fn set_curve(&mut self, curve: Curve) {
        *self = Self {
            support: self.support,
            blend: self.blend,
            ..Self::new(curve)
        };
    }

    /// The ready-made curve these settings still match, if any.
    pub fn curve(&self) -> Option<Curve> {
        Curve::ALL.into_iter().find(|&c| {
            let mut same = self.clone();
            same.set_curve(c);
            same == *self
        })
    }

    /// Furthest a rest this long can arch, mm.
    pub fn most_arch(&self) -> f32 {
        self.length * 0.35
    }

    /// Furthest a rest this wide can dish, mm.
    pub fn most_dish(&self) -> f32 {
        self.width * 0.4
    }

    fn half(&self) -> Vec2 {
        Vec2::new(self.length, self.width) * 0.5
    }

    /// Half width at `x` along the band.
    fn half_width(&self, x: f32) -> f32 {
        let u = (x / (self.length * 0.5)).clamp(-1.0, 1.0);
        self.width * 0.5 * (1.0 + self.flare * u * u)
    }

    /// Largest half width anywhere.
    fn widest(&self) -> f32 {
        self.width * 0.5 * (1.0 + self.flare.max(0.0))
    }

    /// Height of the arch at `x` relative to the middle, and its slope.
    fn arc(&self, x: f32) -> (f32, f32) {
        let h = self.length * 0.5;
        let drop = self.arch.abs();
        if drop < 0.01 {
            return (0.0, 0.0);
        }
        let x = x.clamp(-h, h);
        let radius = (h * h + drop * drop) / (2.0 * drop);
        let up = (radius * radius - x * x).sqrt();
        let s = -self.arch.signum();
        (s * (radius - up), s * x / up)
    }

    /// Radius that hard edges are rounded to, mm.
    fn rounding(&self) -> f32 {
        self.soft_edges * self.thickness * 0.48
    }

    /// Height of the surface the band lies on, relative to its middle.
    fn surface(&self, q: Vec2) -> f32 {
        let half = self.half_width(q.x);
        let y = q.y.abs().min(half);
        let v = y / half;
        let mut z = self.arc(q.x).0 + self.dish * v * v;
        if self.lip > 0.0 {
            // Full height is reached before the edge starts to round off.
            let crest = half - self.rounding();
            let run = (self.lip * 1.2).clamp(3.0, (half * 0.45).max(3.0));
            let t = ((y - crest + run) / run).clamp(0.0, 1.0);
            z += self.lip * t * t * (3.0 - 2.0 * t);
        }
        z
    }

    fn validate(&self) -> Result<(), String> {
        for (name, v, lo, hi) in [
            ("length", self.length, 30.0, 200.0),
            ("width", self.width, 15.0, 120.0),
            ("thickness", self.thickness, 3.0, 30.0),
            ("arch", self.arch, -70.0, 70.0),
            ("dish", self.dish, -48.0, 48.0),
            ("lip", self.lip, 0.0, 30.0),
            ("flare", self.flare, -0.6, 1.0),
            ("roundness", self.roundness, 0.0, 1.0),
            ("soft edges", self.soft_edges, 0.0, 1.0),
            ("support", self.support, 0.0, 1.0),
            ("blend", self.blend, 0.0, 40.0),
        ] {
            if !(lo..=hi).contains(&v) {
                return Err(format!("headband rest {name} must be {lo} to {hi}"));
            }
        }
        let most = self.most_arch();
        if self.arch.abs() > most {
            return Err(format!(
                "a headband rest {:.0} mm long can arch at most {most:.0} mm: \
                 make it longer or arch it less",
                self.length
            ));
        }
        let most = self.most_dish();
        if self.dish.abs() > most {
            return Err(format!(
                "a headband rest {:.0} mm wide can dish at most {most:.0} mm: \
                 make it wider or dish it less",
                self.width
            ));
        }
        Ok(())
    }
}

/// Directions in which the depth of the filling is worked out.
const DIRECTIONS: usize = 72;

/// Usual height of the rest, mm. Ear cups hang some 200 mm below the top of the
/// band, and the stand still fits a 256 mm tall printer.
pub const HEIGHT: f32 = 235.0;

/// Least space between the base and the lowest point of the rest, mm.
const MIN_COLUMN: f32 = 20.0;

impl Headphones {
    /// The usual base.
    pub fn base() -> Section {
        Section {
            end: End::feet(0.0),
            profile: Profile::Rect {
                width: 130.0,
                depth: 120.0,
                corner_radius: 45.0,
            },
            thickness: 8.0,
            offset: [0.0, 0.0],
            rotation_deg: 0.0,
        }
    }

    /// The rest's outline as a plate, for placing and tilting it.
    pub(crate) fn plate(&self, top: &Section) -> Section {
        Section {
            end: End::default(),
            profile: Profile::Rect {
                width: self.rest.length,
                depth: self.rest.widest() * 2.0,
                corner_radius: 0.0,
            },
            thickness: self.rest.thickness,
            ..top.clone()
        }
    }

    pub(crate) fn validate(&self, p: &Params) -> Result<(), String> {
        let c = &self.column;
        if !(10.0..=150.0).contains(&c.width) || !(10.0..=150.0).contains(&c.depth) {
            return Err("the column must be 10 to 150 mm wide and deep".into());
        }
        for (name, v) in [
            ("roundness", c.roundness),
            ("flare at the bottom", c.flare_bottom),
            ("flare at the top", c.flare_top),
            ("waist", c.waist),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("column {name} must be between 0 and 1"));
            }
        }
        self.rest.validate()?;
        if p.gap() - self.rest.arch.max(0.0) < MIN_COLUMN {
            return Err("the stand is too low for this headband rest: make it taller".into());
        }
        Ok(())
    }

    /// The column as if it ran between two small plates, in line above each
    /// other.
    pub(crate) fn slim(&self, p: &Params) -> Params {
        let section = |s: &Section, thickness: f32| Section {
            end: End::default(),
            profile: self.column.profile(),
            thickness,
            offset: p.bottom.offset,
            rotation_deg: s.rotation_deg,
        };
        Params {
            bottom: section(&p.bottom, p.bottom.thickness),
            top: section(&p.bottom, self.rest.thickness),
            top_tilt_deg: [0.0, 0.0],
            headphones: None,
            ..p.clone()
        }
    }

    /// How much wider the column is at its foot and head than at its waist.
    fn scales(&self, p: &Params) -> (Vec2, Vec2) {
        let toward = |edge: Vec2, flare: f32| {
            let full = (edge / self.column.half()).max(Vec2::ONE);
            Vec2::ONE.lerp(full, flare)
        };
        (
            toward(
                half_extents(&p.bottom.profile) * 0.9,
                self.column.flare_bottom,
            ),
            toward(self.rest.half() * 0.95, self.column.flare_top),
        )
    }

    /// Widen a column built in the space of [`Self::slim`], and carry it on
    /// up into the rest.
    pub(crate) fn flare(&self, p: &Params, column: Node) -> Node {
        let z = (p.bottom.thickness, p.height - self.rest.thickness);
        let up = self.rest.arch.min(0.0).abs() + self.rest.dish.max(0.0) + self.rest.lip;
        let column = Node::Extend(Box::new(Extend::upwards(column, z.1 - 1.5, p.height + up)));
        Node::Flared(Box::new(Flared::new(
            column,
            p.bottom.offset(),
            z,
            self.scales(p),
            self.column.waist.clamp(0.1, 0.9),
        )))
    }

    /// The rest, level above the base.
    pub(crate) fn saddle(&self, p: &Params) -> Saddle {
        Saddle::new(
            self.rest.clone(),
            // Parts of the column stand a little inside its outline.
            self.column.half() * self.scales(p).1 * 0.55,
            p.bottom.rotation(),
            p.bottom.offset(),
            p.top.rotation(),
            p.height,
        )
    }
}

impl Params {
    /// Change to a headphone stand: a slim column with a headband rest, on a
    /// base and at a height that suit one. Keeps the kind of style, with sizes
    /// that fit the column.
    pub fn make_headphone_stand(&mut self) {
        if self.headphones.is_some() {
            return;
        }
        self.headphones = Some(Headphones::default());
        self.height = HEIGHT;
        self.top_tilt_deg = [0.0, 0.0];
        self.top.offset = [0.0, 0.0];
        self.top.rotation_deg = 0.0;
        self.bottom = Section {
            end: self.bottom.end.clone(),
            ..Headphones::base()
        };
        self.fit_styles();
    }

    /// Change back to a speaker stand of the default size.
    pub fn make_speaker_stand(&mut self) {
        if self.headphones.take().is_none() {
            return;
        }
        let d = Params::default();
        self.height = d.height;
        self.top_tilt_deg = d.top_tilt_deg;
        self.bottom = Section {
            end: self.bottom.end.clone(),
            ..d.bottom
        };
        self.top = Section {
            end: self.top.end.clone(),
            ..d.top
        };
        self.style = self.style.defaults();
        if let Some(c) = &mut self.combine {
            c.style = c.style.defaults();
        }
    }

    /// On a headphone stand, bring sizes meant for a wide stand down to what
    /// suits its slim column.
    pub fn fit_styles(&mut self) {
        if self.headphones.is_none() {
            return;
        }
        fit_column(&mut self.style);
        if let Some(c) = &mut self.combine {
            fit_column(&mut c.style);
        }
    }
}

/// Limit a style's sizes to what looks right in a column some 40 mm across.
/// Call it after picking a new style for a headphone stand.
pub fn fit_column(style: &mut Style) {
    match style {
        Style::Strands(s) => {
            s.radius_bottom = s.radius_bottom.min(5.0);
            s.radius_top = s.radius_top.min(4.5);
            s.wander = s.wander.min(12.0);
            s.wiggle = s.wiggle.min(3.0);
            s.blend = s.blend.min(4.0);
            // Twice as tall, so more pieces keep the curves smooth.
            s.segments = s.segments.max(64);
        }
        Style::Brutalist(b) => {
            b.levels = b.levels.max(5);
            b.pier_size = b.pier_size.min(12.0);
            b.slab_thickness = b.slab_thickness.min(8.0);
            b.shift = b.shift.min(5.0);
        }
        Style::Lattice(l) => {
            let shrink = (22.0 / l.cell).min(1.0);
            l.cell *= shrink;
            l.cell_height *= shrink;
            l.thickness_bottom = l.thickness_bottom.min(5.0);
            l.thickness_top = l.thickness_top.min(5.0);
            l.blend = l.blend.min(2.0);
        }
        Style::Sculpture(a) => {
            a.thickness = a.thickness.min(8.0);
            a.blend = a.blend.min(6.0);
            // Fewer, bigger parts, or they'd be too fine to see or print.
            match a.shape {
                Shape::Foam => a.count = a.count.min(3),
                Shape::Basalt => a.count = a.count.min(5),
                Shape::Ribs => a.count = a.count.min(18),
                Shape::Rupture => {
                    a.thickness = a.thickness.min(3.0);
                    a.openness = a.openness.min(0.05);
                    a.blend = a.blend.min(0.5);
                    a.detail = a.detail.min(0.25);
                }
                _ => {}
            }
        }
    }
}

/// A column that widens towards its ends.
#[derive(Clone, Debug)]
pub struct Flared {
    base: Node,
    centre: Vec2,
    z: (f32, f32),
    /// Scale at the foot and the head; it is 1 at the waist.
    scale: (Vec2, Vec2),
    waist: f32,
    /// Furthest any of it is from the axis, mm.
    radius: f32,
    /// Fastest the scale changes with height, relative to itself, 1/mm.
    rate: f32,
    bounds: Aabb,
}

impl Flared {
    fn new(base: Node, centre: Vec2, z: (f32, f32), scale: (Vec2, Vec2), waist: f32) -> Self {
        let b = base.bounds();
        let mut new = Self {
            base,
            centre,
            z,
            scale,
            waist,
            radius: 0.0,
            rate: 0.0,
            bounds: Aabb::EMPTY,
        };
        let steps = 64;
        let mut last: Option<Vec2> = None;
        let step = (b.max.z - b.min.z) / steps as f32;
        for k in 0..=steps {
            let z = b.min.z + step * k as f32;
            let s = new.scale(z);
            if let Some(last) = last {
                let change = (s - last).abs() / s.min(last) / step;
                new.rate = new.rate.max(change.max_element() * 1.05);
            }
            last = Some(s);
            for corner in [b.min, b.max] {
                let q = centre + (corner.truncate() - centre) * s;
                new.bounds = new.bounds.union(Aabb::new(q.extend(z), q.extend(z)));
            }
        }
        let far = (new.bounds.min.truncate() - centre)
            .abs()
            .max((new.bounds.max.truncate() - centre).abs());
        new.radius = far.length();
        new.bounds = Aabb::new(
            new.bounds.min - Vec3::new(1.0, 1.0, 0.0),
            new.bounds.max + Vec3::new(1.0, 1.0, 0.0),
        );
        new
    }

    fn scale(&self, z: f32) -> Vec2 {
        let t = ((z - self.z.0) / (self.z.1 - self.z.0)).clamp(0.0, 1.0);
        let (u, full) = if t < self.waist {
            ((self.waist - t) / self.waist, self.scale.0)
        } else {
            ((t - self.waist) / (1.0 - self.waist), self.scale.1)
        };
        Vec2::ONE.lerp(full, u * u)
    }

    /// The point of the straight column that ends up at `p`, and how much its
    /// distances grow there. That goes by upright surfaces, which most are,
    /// and allows for how far they lean.
    fn undo(&self, p: Vec3) -> (Vec3, f32) {
        let s = self.scale(p.z);
        let from = p.truncate() - self.centre;
        let e = 0.5;
        let change = (self.scale(p.z + e) - self.scale(p.z - e)) / (2.0 * e);
        let lean = (from * change / s).length_squared();
        let q = self.centre + from / s;
        (q.extend(p.z), s.min_element() / (1.0 + lean).sqrt())
    }

    /// Most that distances can shrink on the way into the base's space, for
    /// points no further than `out` from the axis.
    fn stretch(&self, out: f32) -> f32 {
        1.0 + out * self.rate
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Wrap for Flared {
    fn base(&self) -> &Node {
        &self.base
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        let (q, grow) = self.undo(p);
        base(q) * grow
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        let (q, grow) = self.undo(p);
        let (lo, hi) = base(q);
        let out = (p.truncate() - self.centre).length().max(self.radius);
        let k = 1.0 / self.stretch(out);
        (
            if lo > 0.0 {
                lo * k.min(grow)
            } else {
                lo * grow
            },
            if hi < 0.0 {
                hi * k.min(grow)
            } else {
                hi * grow
            },
        )
    }

    fn spread(&self, p: Vec3, r: f32) -> f32 {
        r * self.stretch((p.truncate() - self.centre).length() + r)
    }
}

/// The headband rest: a curved slab, filled in underneath towards the column.
#[derive(Clone, Debug)]
pub struct Saddle {
    rest: Rest,
    /// Half width and depth of the filling where it meets the column's head,
    /// and how that's turned.
    neck: Vec2,
    neck_turn: f32,
    centre: Vec2,
    turn: f32,
    /// Height of the middle of the top surface, mm.
    top: f32,
    /// Lowest height of the filling under the rest in each direction, mm.
    foot: Vec<f32>,
    /// Used only for the space under the top surface, less this much, mm.
    below: Option<f32>,
    /// Largest change of any of the distances below per mm.
    steep: f32,
    bounds: Aabb,
}

impl Saddle {
    fn new(rest: Rest, neck: Vec2, neck_turn: f32, centre: Vec2, turn: f32, top: f32) -> Self {
        let mut new = Self {
            neck,
            neck_turn,
            centre,
            turn,
            top,
            foot: vec![top; DIRECTIONS],
            below: None,
            steep: 1.0,
            bounds: Aabb::EMPTY,
            rest,
        };
        let half = Vec2::new(new.rest.length * 0.5, new.rest.widest());
        let n = 48;
        let (mut lo, mut hi) = (0f32, 0f32);
        for i in 0..=n {
            for j in 0..=n {
                let q = (Vec2::new(i as f32, j as f32) / n as f32 * 2.0 - 1.0) * half;
                let z = new.rest.surface(q);
                (lo, hi) = (lo.min(z), hi.max(z));
                new.steep = new.steep.max(new.slope(q).length());
            }
        }
        let flare = new.rest.width * new.rest.flare.abs() / half.x;
        new.steep = (1.0 + new.steep * new.steep).sqrt().max(1.0 + flare) * 1.1;
        let feet: Vec<f32> = (0..DIRECTIONS)
            .map(|i| {
                let d = Vec2::from_angle(i as f32 * TAU / DIRECTIONS as f32);
                let rim = d * new.rim(d);
                let under = top + new.rest.surface(rim) - new.thick(rim.x);
                // Down at 45° from the rim to the column. Without support it
                // starts inside the slab, where it doesn't show.
                let full = under - (rim.length() - new.hold(d)).max(0.0);
                let none = under + new.rest.thickness;
                full * new.rest.support + none * (1.0 - new.rest.support)
            })
            .collect();
        let round = new.neck.min_element();
        for i in 0..DIRECTIONS {
            let turn = (feet[(i + 1) % DIRECTIONS] - feet[i]).abs() * DIRECTIONS as f32 / TAU;
            new.steep = new.steep.max((1.0 + turn / round) * 1.1);
        }
        let foot = feet.iter().copied().fold(top, f32::min);
        new.foot = feet;
        let thick = new.thick(half.x);
        let reach = half.length();
        new.bounds = Aabb::new(
            (centre - reach).extend((top + lo - thick).min(foot) - 0.5),
            (centre + reach).extend(top + hi + 0.5),
        );
        new
    }

    /// Slope of the top surface.
    fn slope(&self, q: Vec2) -> Vec2 {
        let e = 0.25;
        let z = |d: Vec2| self.rest.surface(q + d) - self.rest.surface(q - d);
        Vec2::new(z(Vec2::X * e), z(Vec2::Y * e)) / (2.0 * e)
    }

    /// Distance to the outline seen from above.
    fn outline(&self, q: Vec2) -> f32 {
        let r = &self.rest;
        let wide = r.half_width(q.x) / (r.width * 0.5);
        let slant = r.flare * r.width * q.x.abs().min(r.length * 0.5) / (r.length * 0.5).powi(2);
        let box_ = Profile::Rect {
            width: r.length,
            depth: r.width,
            corner_radius: r.half().min_element() * r.roundness,
        };
        box_.sdf(Vec2::new(q.x, q.y / wide)) * wide.min(1.0) / (1.0 + slant * slant).sqrt()
    }

    /// Where the filling meets the column in direction `d` from the middle.
    fn hold(&self, d: Vec2) -> f32 {
        let d = rotate2(d, self.turn - self.neck_turn);
        1.0 / (d / self.neck).length().max(1e-6)
    }

    /// Upright thickness of the slab, which is the same all along the arch
    /// when measured square to it.
    fn thick(&self, x: f32) -> f32 {
        self.rest.thickness * (1.0 + self.rest.arc(x).1.powi(2)).sqrt()
    }

    /// Outline of the filling: just inside where the slab's edge rounds off.
    fn inset(&self) -> f32 {
        self.rest.rounding().max(0.5)
    }

    /// Distance from the middle to the filling's outline in direction `d`.
    fn rim(&self, d: Vec2) -> f32 {
        let (mut inside, mut outside) = (0.0, self.rest.length + self.rest.widest());
        for _ in 0..24 {
            let mid = (inside + outside) * 0.5;
            if self.outline(d * mid) < -self.inset() {
                inside = mid;
            } else {
                outside = mid;
            }
        }
        inside
    }

    /// Underside of the filling below the rest. Outside the column it rises
    /// outwards at 45° or more, so each layer rests on the one before.
    fn fill(&self, q: Vec2) -> f32 {
        let n = DIRECTIONS as f32;
        let at = q.to_angle().rem_euclid(TAU) / TAU * n;
        let i = at as usize % DIRECTIONS;
        let (a, b) = (self.foot[i], self.foot[(i + 1) % DIRECTIONS]);
        let foot = a + (b - a) * at.fract();
        // All directions meet at the same height in the middle.
        let middle = self.foot.iter().sum::<f32>() / n;
        let r = q.length();
        let hold = self.hold(q / r.max(1e-3));
        middle + (foot - middle) * (r / hold).min(1.0) + (r - hold).max(0.0)
    }

    /// The space under the top surface, less the top `inset` mm.
    pub(crate) fn below(&self, inset: f32) -> Node {
        Node::Saddle(Box::new(Self {
            below: Some(inset),
            ..self.clone()
        }))
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let q = rotate2(p.truncate() - self.centre, -self.turn);
        let up = p.z - self.top - self.rest.surface(q);
        let level = 1.0 / (1.0 + self.slope(q).length_squared()).sqrt();
        if let Some(inset) = self.below {
            return (up + inset) * level;
        }
        let r = self.rest.rounding();
        let thick = self.thick(q.x);
        let outline = self.outline(q);
        let slab = (up * level).max((-up - thick) * level);
        let w = Vec2::new(outline, slab) + r;
        let slab = w.max(Vec2::ZERO).length() + w.max_element().min(0.0) - r;
        let fill = (self.fill(q) - p.z) * FRAC_1_SQRT_2;
        let fill = fill
            .max((up + thick * 0.5) * level)
            .max(outline + self.inset());
        slab.min(fill)
    }

    /// See [`Node::bound_range`].
    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval(p);
        let safe = d / (self.steep * 1.5);
        if d > 0.0 {
            let far = if self.below.is_some() {
                0.0
            } else {
                self.bounds.distance(p)
            };
            (safe.max(far), d.max(far))
        } else {
            (d, safe)
        }
    }

    pub fn bounds(&self) -> Aabb {
        if self.below.is_some() {
            return Aabb::new(Vec3::splat(-1e6), Vec3::new(1e6, 1e6, self.bounds.max.z));
        }
        self.bounds
    }
}

#[cfg(test)]
mod tests {
    use rayon::prelude::*;

    use super::*;
    use crate::generate;
    use crate::generator::{Brutalist, Combine, Lattice, Pattern, Sculpture, Strands, Way};
    use crate::weathering::Weathering;

    fn stand(style: Style) -> Params {
        let mut p = Params {
            style,
            resolution: 1.5,
            ..Default::default()
        };
        p.make_headphone_stand();
        p
    }

    fn styles() -> Vec<Style> {
        let mut out = vec![
            Style::Strands(Strands::default()),
            Style::Brutalist(Brutalist::default()),
        ];
        out.extend(Pattern::ALL.map(|q| Style::Lattice(Lattice::new(q))));
        out.extend(Shape::ALL.map(|q| Style::Sculpture(Sculpture::new(q))));
        out
    }

    /// Checks that the band lies on solid material with nothing in its way.
    fn check_rest(name: &str, p: &Params, shape: &Node) {
        let rest = &p.headphones.as_ref().unwrap().rest;
        let pivot = p.top.offset().extend(p.height - rest.thickness);
        for i in 0..21 {
            for j in 0..11 {
                let at = Vec2::new(i as f32 / 10.0 - 1.0, j as f32 / 5.0 - 1.0) * 0.6 * rest.half();
                let on = |up: f32| {
                    let q = at.extend(rest.surface(at) + rest.thickness + up);
                    shape.eval(pivot + p.top_turn() * q)
                };
                assert!(on(-0.8) < 0.0, "{name}: hole in the rest at {at}");
                for up in [0.8, 5.0, 20.0] {
                    assert!(on(up) > 0.0, "{name}: bump on the rest at {at}");
                }
            }
        }
    }

    #[test]
    fn every_style_is_slim_and_holds_a_headband() {
        styles().into_par_iter().enumerate().for_each(|(i, style)| {
            for feet in [0.0, 1.0] {
                let mut p = stand(style.clone());
                p.seed = i as u64 + 1;
                p.bottom.end.blend = feet;
                let name = format!("{style:?} with feet {feet}");
                let g = generate(&p).unwrap();
                assert_eq!(g.stats.pieces, 1, "{name}");
                assert!(g.stats.fit.fits, "{name}: {}", g.stats.fit.size);
                assert!(g.stats.steady > 20.0, "{name}: {}", g.stats.steady);
                check_rest(&name, &p, &g.shape);
                // Well clear of the ear cups on either side.
                let middle = g
                    .mesh
                    .vertices
                    .iter()
                    .filter(|v| (v.z - 120.0).abs() < 15.0);
                let wide = middle.fold(0f32, |w, v| w.max(v.x.abs()));
                assert!((4.0..40.0).contains(&wide), "{name}: {wide} mm out");
            }
        });
    }

    #[test]
    fn every_curve_works_moved_and_tilted() {
        for (i, curve) in Curve::ALL.into_iter().enumerate() {
            let mut p = stand(Style::Sculpture(Sculpture::new(Shape::ALL[i * 3])));
            let h = p.headphones.as_mut().unwrap();
            h.rest = Rest::new(curve);
            assert_eq!(h.rest.curve(), Some(curve));
            let g = generate(&p).unwrap();
            assert_eq!(g.stats.pieces, 1, "{curve:?}");
            check_rest(curve.name(), &p, &g.shape);
            p.top_tilt_deg = [12.0, -5.0];
            p.top.offset = [10.0, 15.0];
            let g = generate(&p).unwrap();
            assert_eq!(g.stats.pieces, 1, "{curve:?} tilted");
        }
    }

    #[test]
    fn extreme_rests_work() {
        for (arch, dish, lip, flare, support) in [
            (31.0, 20.0, 25.0, 1.0, 1.0),
            (-31.0, -20.0, 0.0, -0.6, 0.0),
            (31.0, -20.0, 10.0, -0.6, 0.5),
            (0.0, 0.0, 0.0, 1.0, 0.0),
        ] {
            for (round, soft) in [(0.0, 0.0), (1.0, 1.0)] {
                // One solid column, so any flaw in the mesh is the rest's.
                // Separate strands can pinch where they nearly touch.
                let mut p = stand(Style::Strands(Strands::default()));
                p.style = Style::Strands(Strands {
                    count: 1,
                    radius_bottom: 15.0,
                    radius_top: 15.0,
                    wander: 0.0,
                    wiggle: 0.0,
                    ..Default::default()
                });
                p.height = 200.0;
                p.headphones.as_mut().unwrap().rest = Rest {
                    arch,
                    dish,
                    lip,
                    flare,
                    support,
                    roundness: round,
                    soft_edges: soft,
                    ..Default::default()
                };
                let s = generate(&p).unwrap().stats;
                let name = format!("{:?}", p.headphones);
                assert_eq!(s.pieces, 1, "{name}");
                assert_eq!(s.bad_edges, 0, "{name}");
            }
        }
    }

    #[test]
    fn the_rest_prints_without_supports() {
        for curve in Curve::ALL {
            let mut p = stand(Style::default());
            let h = p.headphones.as_mut().unwrap();
            h.rest = Rest::new(curve);
            let h = h.clone();
            let saddle = h.saddle(&p);
            let b = saddle.bounds();
            let mut checked = 0;
            for i in 0..60_000 {
                let f =
                    |k: i32| (i as f32 * [0.618_034, 0.754_877_7, 0.569_84][k as usize]).fract();
                let q = b.min + b.size() * Vec3::new(f(0), f(1), f(2));
                let d = q.truncate().normalize_or_zero();
                // The slab's own rounded edge hangs over by its radius.
                let inside = saddle.outline(q.truncate()) < -saddle.inset() - 0.5;
                let past = q.truncate().length() - saddle.hold(d);
                if saddle.eval(q) >= 0.0 || !inside || past < 3.0 {
                    continue;
                }
                let under = q - Vec3::Z * 2.0 - d.extend(0.0) * 2.2;
                assert!(saddle.eval(under) < 0.3, "{curve:?} hangs over at {q}");
                checked += 1;
            }
            assert!(checked > 500, "{curve:?}: only {checked}");
        }
    }

    #[test]
    fn combined_and_weathered_stands_hold_together() {
        for (i, way) in Way::ALL.into_iter().enumerate() {
            let mut p = stand(Style::Sculpture(Sculpture::new(Shape::ALL[i * 4])));
            p.combine = Some(Combine {
                way,
                ..Default::default()
            });
            p.fit_styles();
            p.weathering = Weathering {
                erosion: 1.5,
                pitting: 1.0,
                pit_density: 0.3,
                ..Default::default()
            };
            let g = generate(&p).unwrap();
            assert_eq!(g.stats.pieces, 1, "{way:?}");
            // Weathering leaves the part the band lies on alone.
            check_rest(way.name(), &p, &g.shape);
        }
    }

    /// See the test of the same name in [`crate::sculpture`].
    #[test]
    fn skipping_empty_space_loses_nothing() {
        let mut curves = Curve::ALL.into_iter().cycle();
        for style in styles() {
            let name = format!("{style:?}");
            let mut p = stand(style);
            p.headphones.as_mut().unwrap().rest = Rest::new(curves.next().unwrap());
            let node = p.build().unwrap();
            let mut r = crate::rng::Rng::new(9);
            for _ in 0..20_000 {
                let p = Vec3::new(r.signed() * 80.0, r.signed() * 80.0, r.range(0.0, 250.0));
                let (lo, hi) = node.bound_range(p);
                let reach = lo.max(-hi);
                if reach < 2.0 {
                    continue;
                }
                let dir = Vec3::new(r.signed(), r.signed(), r.signed()).normalize_or(Vec3::X);
                let q = p + dir * reach * r.f32() * 0.98;
                assert_eq!(
                    node.eval(q) < 0.0,
                    hi < 0.0,
                    "{name}: {p} claims {lo} to {hi}, but {q} differs"
                );
            }
        }
    }

    #[test]
    fn switching_there_and_back() {
        let mut p = Params::default();
        p.make_headphone_stand();
        assert_ne!(p, Params::default());
        let once = p.clone();
        p.make_headphone_stand();
        assert_eq!(p, once, "already one");
        p.make_speaker_stand();
        assert_eq!(p, Params::default());
    }

    #[test]
    fn settings_round_trip() {
        let p = stand(Style::default());
        let text = toml::to_string(&p).unwrap();
        assert_eq!(toml::from_str::<Params>(&text).unwrap(), p);
        assert!(
            !toml::to_string(&Params::default())
                .unwrap()
                .contains("headphones")
        );
        let short: Params = toml::from_str("height = 235.0\n[headphones]").unwrap();
        assert_eq!(short.headphones, Some(Headphones::default()));
    }

    #[test]
    fn impossible_rests_are_refused() {
        let mut p = stand(Style::default());
        p.headphones.as_mut().unwrap().rest.arch = 60.0;
        assert!(p.validate().unwrap_err().contains("arch"));
        let mut p = stand(Style::default());
        p.height = 40.0;
        assert!(p.validate().unwrap_err().contains("too low"));
    }
}
