//! Two styles in one shape.
//!
//! Both styles are built in full between the plates, and a [`Combined`] node
//! decides from place to place which one shows. It only ever looks at their
//! distances, so any style combines with any other.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::generator::{Params, Style};
use crate::lattice::{Lattice, Pattern};
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sculpture::Sculpture;
use crate::sdf::{Aabb, Node, rotate2, smin};
use crate::section::Section;
use crate::styles::half_extents;

/// How the second style meets the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// The first style turns into the second as it rises.
    MeltUp,
    /// The first style turns into the second from one side to the other.
    MeltAcross,
    /// The first style is ripped open in patches, with the second inside.
    TornOpen,
    /// The second style creeps up over the skin of the first.
    Overgrown,
}

impl Way {
    pub const ALL: [Way; 4] = [Way::MeltUp, Way::MeltAcross, Way::TornOpen, Way::Overgrown];

    pub fn name(self) -> &'static str {
        match self {
            Way::MeltUp => "Melt up",
            Way::MeltAcross => "Melt across",
            Way::TornOpen => "Torn open",
            Way::Overgrown => "Overgrown",
        }
    }
}

/// A second style, and how it joins the first ([`Params::style`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Combine {
    pub way: Way,
    /// How much of the shape the second style takes over, 0 to 1.
    pub amount: f32,
    /// How gradually the styles meet, 0 (abrupt) to 1.
    pub softness: f32,
    /// How far the line between them wanders, 0 (straight) to 1.
    pub wander: f32,
    /// Which way [`Way::MeltAcross`] runs, degrees anticlockwise from the
    /// right. The other ways don't use it.
    pub direction_deg: f32,
    pub style: Style,
}

impl Default for Combine {
    fn default() -> Self {
        Self {
            way: Way::MeltUp,
            amount: 0.5,
            softness: 0.6,
            wander: 0.5,
            direction_deg: -35.0,
            style: Style::Lattice(Lattice::new(Pattern::Gyroid)),
        }
    }
}

impl Combine {
    /// A random second style, joined in a random way.
    pub fn random(seed: u64) -> Self {
        let mut r = Rng::new(seed).fork(0xC0B);
        let way = Way::ALL[(r.next_u64() % Way::ALL.len() as u64) as usize];
        // Growth needs an all-over pattern to show, which lattices give.
        let lattice = if way == Way::Overgrown { 0.7 } else { 0.25 };
        let style = if r.f32() < lattice {
            let k = r.next_u64() % Pattern::ALL.len() as u64;
            Style::Lattice(Lattice::new(Pattern::ALL[k as usize]))
        } else {
            Style::Sculpture(Sculpture::random(r.next_u64()))
        };
        Self {
            way,
            amount: r.range(0.35, 0.65),
            softness: r.range(0.3, 0.9),
            wander: r.range(0.2, 0.9),
            direction_deg: r.range(-180.0, 180.0).round(),
            style,
        }
    }

    pub(crate) fn validate(&self, p: &Params) -> Result<(), String> {
        for (name, v) in [
            ("amount", self.amount),
            ("softness", self.softness),
            ("wander", self.wander),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("combine {name} must be between 0 and 1"));
            }
        }
        if !self.direction_deg.is_finite() {
            return Err("combine direction must be a number".into());
        }
        self.style
            .validate(p)
            .map_err(|e| format!("second style: {e}"))
    }
}

/// How much of a growth's skin or a torn edge is rounded away, mm. Slivers
/// thinner than about half of this vanish instead of printing as shards.
const ROUND: f32 = 5.0;

/// Distances beyond this count the same while one style melts into another, mm.
const FAR: f32 = 14.0;
/// Fillet between two styles that melt into each other, mm.
const GRIP: f32 = 6.0;

fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 0 at `a`, 1 at `b`, easing in and out.
fn ease(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where each style shows.
#[derive(Clone, Debug)]
enum Mask {
    /// The second takes over along `axis`, across a band around `middle`.
    Melt { axis: Vec3, middle: f32, half: f32 },
    /// Balls out of the first style.
    Torn {
        holes: Vec<(Vec3, f32)>,
        fillet: f32,
    },
    /// Up to `top`, and `deep` mm thick at the foot.
    Grown {
        /// What it grows on: the first style without its plates, which would
        /// otherwise sprout stubs of their own.
        host: Node,
        top: f32,
        deep: f32,
        fillet: f32,
        /// Pulls the second style's outside in to sample it, which makes it
        /// bigger, so that slim forms come through the skin of the first.
        squeeze: f32,
        /// The bottom plate, which growth stays on.
        floor: Section,
    },
}

/// Two shapes joined into one; see [`Combine`].
#[derive(Clone, Debug)]
pub struct Combined {
    first: Node,
    second: Node,
    mask: Mask,
    noise: Perlin,
    /// Largest wander of the line between them, mm.
    wander: f32,
    /// Size of the wanderings, 1/mm.
    pitch: f32,
    /// Centre line, from the bottom plate to the top.
    offset: (Vec2, Vec2),
    z: (f32, f32),
    bounds: Aabb,
}

impl Combined {
    /// `first` and `second` are joined to their plates, which are level, and
    /// `host` is the first without them.
    pub(crate) fn new(
        p: &Params,
        c: &Combine,
        (first, host): (Node, Node),
        second: Node,
        r: &mut Rng,
    ) -> Self {
        let z = (p.bottom.thickness, p.height - p.top.thickness);
        let span = z.1 - z.0;
        let half = (half_extents(&p.bottom.profile) + half_extents(&p.top.profile)) * 0.5;
        // Everything scales with the shape. The default stand is about 100 mm.
        let size = span.min(half.min_element() * 2.0);
        let melt = |axis: Vec3, reach: f32| {
            let half = reach * lerp(0.06, 1.0, c.softness);
            Mask::Melt {
                axis,
                middle: lerp(reach + half, -reach - half, c.amount),
                half,
            }
        };
        let mask = match c.way {
            Way::MeltUp => melt(Vec3::Z, span * 0.5),
            Way::MeltAcross => {
                let d = Vec2::from_angle(c.direction_deg.to_radians());
                // Leaning a little, so the line isn't bolt upright.
                let axis = d.extend(0.3).normalize();
                melt(axis, axis.abs().dot(half.extend(span * 0.5)) * 0.8)
            }
            Way::TornOpen => {
                let n = 4;
                let turn = r.range(0.0, TAU);
                let holes = (0..n)
                    .map(|i| {
                        let a = turn + TAU * (i as f32 + 0.22 * r.signed()) / n as f32;
                        let t = [0.34, 0.66][i % 2] + 0.1 * r.signed();
                        let out = Vec2::from_angle(a) * half * 0.95;
                        let at = out.extend((t - 0.5) * span);
                        (at, size * lerp(0.08, 0.78, c.amount) * r.range(0.85, 1.15))
                    })
                    .collect();
                Mask::Torn {
                    holes,
                    fillet: lerp(0.5, 8.0, c.softness),
                }
            }
            Way::Overgrown => Mask::Grown {
                host,
                top: z.0 + span * lerp(0.0, 1.8, c.amount),
                deep: size * lerp(0.03, 0.11, c.amount),
                fillet: lerp(0.5, 9.0, c.softness),
                squeeze: match c.style {
                    Style::Lattice(_) => 1.0,
                    _ => 0.78,
                },
                floor: p.bottom.clone(),
            },
        };
        let mut bounds = first.bounds().union(second.bounds());
        if let Mask::Grown { deep, fillet, .. } = &mask {
            let b = first.bounds();
            bounds = b.expand(deep + fillet * 0.25);
            (bounds.min.z, bounds.max.z) = (b.min.z, b.max.z);
        }
        Self {
            first,
            second,
            mask,
            noise: Perlin::new(r.next_u64()),
            wander: size * 0.4 * c.wander,
            pitch: 2.3 / size,
            offset: (p.bottom.offset(), p.top.offset()),
            z,
            bounds,
        }
    }

    /// Position relative to the middle of the shape.
    fn local(&self, p: Vec3) -> Vec3 {
        let t = ((p.z - self.z.0) / (self.z.1 - self.z.0)).clamp(0.0, 1.0);
        let mid = self.offset.0.lerp(self.offset.1, t);
        p - mid.extend((self.z.0 + self.z.1) * 0.5)
    }

    /// Where to sample the second style for the growth at `p`.
    fn squeezed(&self, p: Vec3, squeeze: f32) -> Vec3 {
        p + self.local(p) * (squeeze - 1.0) * Vec3::new(1.0, 1.0, 0.0)
    }

    fn slope(&self) -> f32 {
        (self.offset.1 - self.offset.0).length() / (self.z.1 - self.z.0)
    }

    fn stray(&self, p: Vec3) -> f32 {
        if self.wander == 0.0 {
            return 0.0;
        }
        let q = p * self.pitch;
        (self.noise.noise(q) + 0.2 * self.noise.noise(q * 2.7 + 9.0)) * self.wander
    }

    /// The shapes it is made of, in the order [`Self::eval_on`] numbers them.
    pub(crate) fn parts(&self) -> [&Node; 3] {
        let host = match &self.mask {
            Mask::Grown { host, .. } => host,
            _ => &self.first,
        };
        [&self.first, &self.second, host]
    }

    /// Where in each part to look, and how far around it, to know everything
    /// within `r` of `p`.
    pub(crate) fn reach(&self, p: Vec3, r: f32) -> [(Vec3, f32); 3] {
        let second = match &self.mask {
            Mask::Grown { squeeze, .. } => (
                self.squeezed(p, *squeeze),
                r * (1.0 + (1.0 - squeeze) * self.slope()),
            ),
            _ => (p, r),
        };
        [(p, r), second, (p, r)]
    }

    /// The part that is all there is within `r` of `p`, if there's just one.
    pub(crate) fn only(&self, p: Vec3, r: f32) -> Option<usize> {
        let Mask::Melt { axis, middle, half } = &self.mask else {
            return None;
        };
        // The noise changes by less than 4 for each unit of distance.
        let bend = self.wander * self.pitch * 4.0 * (1.0 + 0.2 * 2.7);
        let spare = r * (1.0 + self.slope() + bend);
        let at = self.melted(p, *axis, *middle);
        if at + spare < -half {
            Some(0)
        } else if at - spare > *half {
            Some(1)
        } else {
            None
        }
    }

    fn melted(&self, p: Vec3, axis: Vec3, middle: f32) -> f32 {
        self.local(p).dot(axis) + self.stray(p) - middle
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let parts = self.parts();
        self.eval_on(p, &|i, q| parts[i].eval(q))
    }

    /// The distance at `p`, with `part` giving distances to the [`Self::parts`].
    pub(crate) fn eval_on(&self, p: Vec3, part: &dyn Fn(usize, Vec3) -> f32) -> f32 {
        let (first, second) = (|| part(0, p), || part(1, p));
        match &self.mask {
            Mask::Melt { axis, middle, half } => {
                let at = self.melted(p, *axis, *middle);
                let u = ease(-half, *half, at);
                if u <= 0.0 {
                    return first();
                }
                if u >= 1.0 {
                    return second();
                }
                // Far off, only which side of a surface this is should count,
                // not by how much: otherwise the style with the wider gaps
                // eats into the other and leaves ragged films.
                let [a, b] = [first(), second()].map(|d| d.clamp(-FAR, FAR));
                // Both carry on whole for a little past the middle, so that
                // even forms with little in common get a hold on each other.
                let hold = half * 0.3;
                let grip = smin(smax(a, at - hold, ROUND), smax(b, -at - hold, ROUND), GRIP);
                lerp(a, b, u).min(grip)
            }
            Mask::Torn { holes, fillet } => {
                let q = self.local(p);
                let hole = holes
                    .iter()
                    .fold(f32::INFINITY, |d, (c, r)| smin(d, q.distance(*c) - r, 10.0))
                    + self.stray(p) * 0.6;
                // The two overlap by more than is rounded off either.
                let kept = smax(first(), -hole, ROUND);
                if hole > 2.0 * ROUND + fillet {
                    return kept;
                }
                let inner = smax(second(), hole - 1.5 * ROUND, ROUND);
                smin(kept, inner, *fillet)
            }
            Mask::Grown {
                top,
                deep,
                fillet,
                squeeze,
                floor,
                ..
            } => {
                let first = first();
                let deep = deep * ease(*top, self.z.0, p.z + self.stray(p) * 1.5);
                if first > deep + fillet || deep <= 0.0 {
                    return first;
                }
                let grown = part(1, self.squeezed(p, *squeeze));
                let growth = smax(part(2, p) - deep, grown, ROUND);
                // Leave the plates' own edges alone.
                let growth = growth.max(self.z.0 - p.z).max(p.z - self.z.1);
                let on_floor = rotate2(p.truncate() - floor.offset(), -floor.rotation());
                let growth = growth.max(floor.profile.sdf(on_floor));
                smin(first, growth, *fillet)
            }
        }
    }

    /// See [`Node::bound_range`]. Wherever both styles are solid the result
    /// is, and wherever neither is it isn't, give or take the rounding.
    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let first = self.first.bound_range(p);
        self.range_on(first, || self.second.bound_range(p))
    }

    /// The same from the ranges of the two styles.
    pub(crate) fn range_on(
        &self,
        a: (f32, f32),
        second: impl FnOnce() -> (f32, f32),
    ) -> (f32, f32) {
        match &self.mask {
            Mask::Melt { .. } => {
                let b = second();
                (a.0.min(b.0) - GRIP * 0.25, a.1.max(b.1))
            }
            Mask::Torn { fillet, .. } => {
                let b = second();
                (a.0.min(b.0) - fillet * 0.25, a.1.max(b.1) + ROUND * 0.25)
            }
            Mask::Grown { deep, fillet, .. } => (a.0 - deep - fillet * 0.25, a.1),
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

#[cfg(test)]
mod tests {
    use rayon::prelude::*;

    use super::*;
    use crate::generate;
    use crate::generator::{Brutalist, Strands};
    use crate::sculpture::Shape;

    fn styles() -> Vec<Style> {
        let mut out = vec![
            Style::Strands(Strands::default()),
            Style::Brutalist(Brutalist::default()),
        ];
        out.extend(Pattern::ALL.map(|q| Style::Lattice(Lattice::new(q))));
        out.extend(Shape::ALL.map(|q| Style::Sculpture(Sculpture::new(q))));
        out
    }

    fn joined(first: Style, way: Way, second: Style) -> Params {
        Params {
            resolution: 2.5,
            style: first,
            combine: Some(Combine {
                way,
                style: second,
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// Every style meets others in every way, spread over different plates.
    fn samples() -> Vec<Params> {
        let styles = styles();
        let n = styles.len();
        let mut out = Vec::new();
        for i in 0..n {
            for (k, way) in Way::ALL.into_iter().enumerate() {
                let j = (i + 1 + (i + k * 5) % (n - 1)) % n;
                let mut p = joined(styles[i].clone(), way, styles[j].clone());
                p.seed = (i * 4 + k) as u64;
                if (i + k) % 3 == 1 {
                    p.top_tilt_deg = [12.0, -6.0];
                    p.top.offset = [20.0, 10.0];
                }
                if (i + k) % 3 == 2 {
                    p.bottom.end.blend = 1.0;
                    p.top.end.blend = 1.0;
                }
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn combinations_come_out_in_one_piece() {
        samples().par_iter().for_each(|p| {
            let s = generate(p).unwrap().stats;
            assert_eq!(s.pieces, 1, "{p:?}");
        });
    }

    #[test]
    fn ranges_are_safe() {
        samples().par_iter().step_by(2).for_each(|p| {
            let shape = p.build().unwrap();
            let b = shape.bounds();
            for i in 0..800u32 {
                let u = |k: u32| (i.wrapping_mul(k) % 997) as f32 / 997.0;
                let at = b.min + b.size() * Vec3::new(u(211), u(463), u(701));
                let (lo, hi) = shape.bound_range(at);
                // The mesher keeps more than this in hand as well.
                let free = lo.max(-hi) - 0.75;
                if free < 4.0 {
                    continue;
                }
                for k in 0..26 {
                    let d = Vec3::new(
                        (k % 3) as f32 - 1.0,
                        (k / 3 % 3) as f32 - 1.0,
                        (k / 9) as f32 - 1.0,
                    );
                    let q = at + d.normalize_or(Vec3::Z) * free;
                    assert_eq!(shape.eval(q) > 0.0, lo > 0.0, "{at} ± {free}: {p:?}");
                }
            }
        });
    }

    /// At either end of the slider only one of the styles is left.
    #[test]
    fn melting_runs_from_all_of_one_style_to_all_of_the_other() {
        let first = Style::Sculpture(Sculpture::new(Shape::Strata));
        for way in [Way::MeltUp, Way::MeltAcross] {
            let volume = |second: Style, amount: f32| {
                let mut p = joined(first.clone(), way, second);
                p.combine.as_mut().unwrap().amount = amount;
                p.combine.as_mut().unwrap().wander = 0.0;
                generate(&p).unwrap().stats.volume_cm3
            };
            let [ribs, sinew] =
                [Shape::Ribs, Shape::Sinew].map(|q| Style::Sculpture(Sculpture::new(q)));
            // The second style makes no difference at 0, and all of it at 1.
            let (a, b) = (volume(ribs.clone(), 0.0), volume(sinew.clone(), 0.0));
            assert!((a - b).abs() < 1.0, "{way:?}: {a} vs {b}");
            let (a, b) = (volume(ribs, 1.0), volume(sinew, 1.0));
            assert!((a - b).abs() > 50.0, "{way:?}: {a} vs {b}");
        }
    }

    #[test]
    fn growth_adds_only_and_stays_on_the_plate() {
        let plain = Params {
            style: Style::Sculpture(Sculpture::new(Shape::Stacked)),
            resolution: 2.5,
            ..Default::default()
        };
        let lattice = Style::Lattice(Lattice::new(Pattern::Gyroid));
        let grown = generate(&joined(plain.style.clone(), Way::Overgrown, lattice)).unwrap();
        let plain = generate(&plain).unwrap();
        assert!(grown.stats.volume_cm3 > plain.stats.volume_cm3 + 20.0);
        let (a, b) = (grown.stats.bounds.size(), plain.stats.bounds.size());
        assert!((a - b).max_element() < 1.0, "{a} vs {b}");
    }

    #[test]
    fn settings_round_trip_and_bad_ones_are_rejected() {
        for seed in 0..40 {
            let p = Params {
                combine: Some(Combine::random(seed)),
                ..Default::default()
            };
            assert_eq!(p.validate(), Ok(()));
            let text = toml::to_string(&p).unwrap();
            assert_eq!(toml::from_str::<Params>(&text).unwrap(), p);
        }
        let mut p = joined(Style::default(), Way::MeltUp, Style::default());
        p.combine.as_mut().unwrap().amount = 1.5;
        assert!(p.validate().is_err());
        let example = include_str!("../../../examples/combined.toml");
        assert!(toml::from_str::<Params>(example).unwrap().combine.is_some());
    }
}
