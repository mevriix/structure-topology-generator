//! A shape cut down to what matters in one small region.
//!
//! A shape can have hundreds of parts, but only a few of them come anywhere
//! near a given spot. The mesher looks at space block by block, so for each
//! block it first drops every part that can't change the surface there, and
//! then works with the few that are left. Around the surface the distances stay
//! those of the whole shape, to well within a thousandth of a millimetre.

use glam::Vec3;

use crate::combine::Combined;
use crate::sdf::{Aabb, Node, smin};
use crate::weathering::WeatherField;

/// A node that changes one other shape, its base: bends it, marks it and so on.
pub trait Wrap: Sync {
    fn base(&self) -> &Node;

    /// The distance at `p`, with `base` giving distances to the base.
    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32;

    /// See [`Node::bound_range`]; `base` gives the same for the base.
    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32);

    /// How far apart two points within `r` of each other, one of them `p`, can
    /// get in the space of the base. Infinite if there's no telling.
    fn spread(&self, p: Vec3, r: f32) -> f32;
}

/// A node made of up to 64 pieces, of which only a few count at any one spot.
/// Leaving out the others changes nothing at all.
pub trait Pieces: Sync {
    fn count(&self) -> usize;

    /// The distance at `p`, going by some of the pieces only.
    fn eval_some(&self, p: Vec3, some: Set) -> f32;

    /// Those of `some` that count anywhere within `r` of `p`, and
    /// [`Node::bound_range`] at `p`.
    fn near(&self, p: Vec3, r: f32, some: Set) -> (Set, Range);
}

/// Some of the pieces of a [`Pieces`], a bit each. Goes through them in order.
#[derive(Clone, Copy)]
pub struct Set(u64);

impl Set {
    /// The first `n`, if there's room for that many.
    fn first(n: usize) -> Option<Self> {
        (1..=64).contains(&n).then(|| Self(u64::MAX >> (64 - n)))
    }

    pub fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn only(self, keep: impl Fn(usize) -> bool) -> Self {
        Self(self.filter(|&i| keep(i)).fold(0, |bits, i| bits | 1 << i))
    }

    /// Those before number `at`, and the rest.
    pub fn split(self, at: usize) -> (Self, Self) {
        let before = 1u64.checked_shl(at as u32).map_or(u64::MAX, |b| b - 1);
        (Self(self.0 & before), Self(self.0 & !before))
    }

    /// Those no more than `slack` further away than the nearest one, and how
    /// far that one is.
    #[inline]
    pub fn closest(self, slack: f32, distance: impl Fn(usize) -> f32) -> (Self, f32) {
        let mut all = [0.0; 64];
        let mut nearest = f32::INFINITY;
        for i in self {
            all[i] = distance(i);
            nearest = nearest.min(all[i]);
        }
        // A little to spare for rounding.
        let limit = nearest + slack * 1.001 + 1e-3;
        (self.only(|i| all[i] <= limit), nearest)
    }
}

impl Iterator for Set {
    type Item = usize;

    #[inline]
    fn next(&mut self) -> Option<usize> {
        if self.0 == 0 {
            return None;
        }
        let i = self.0.trailing_zeros();
        self.0 &= self.0 - 1;
        Some(i as usize)
    }
}

/// The parts of a [`Node`] that matter in some region.
#[derive(Clone)]
pub(crate) enum Local<'a> {
    /// Used whole. Any kind of node can be; those with parts are only taken
    /// apart when [`Local::near`] gets to them.
    Whole(&'a Node),
    Pieces(&'a dyn Pieces, Set),
    Union(Vec<Part<'a>>),
    SmoothUnion(Vec<Part<'a>>, f32),
    Subtract(Box<Local<'a>>, Box<Local<'a>>),
    Intersect(Box<Local<'a>>, Box<Local<'a>>),
    Weather(Box<Local<'a>>, &'a WeatherField),
    Wrap(&'a dyn Wrap, Box<Local<'a>>),
    Combined(&'a Combined, Box<[Local<'a>; 3]>),
}

#[derive(Clone)]
pub(crate) struct Part<'a> {
    shape: Local<'a>,
    bounds: Aabb,
}

type Range = (f32, f32);

impl<'a> Local<'a> {
    pub fn eval(&self, p: Vec3) -> f32 {
        // The same sums as in `Node::eval`, in the same order.
        match self {
            Local::Whole(n) => n.eval(p),
            Local::Pieces(n, some) => n.eval_some(p, *some),
            Local::Union(parts) => {
                let mut d = f32::INFINITY;
                for c in parts {
                    if c.bounds.matters(p, d) {
                        d = d.min(c.shape.eval(p));
                    }
                }
                d
            }
            Local::SmoothUnion(parts, k) => {
                let mut d = f32::INFINITY;
                for c in parts {
                    if c.bounds.matters(p, d + k) {
                        d = smin(d, c.shape.eval(p), *k);
                    }
                }
                d
            }
            Local::Subtract(base, cut) => base.eval(p).max(-cut.eval(p)),
            Local::Intersect(a, b) => a.eval(p).max(b.eval(p)),
            Local::Weather(base, field) => field.apply(base.eval(p), p),
            Local::Wrap(w, base) => w.eval_on(p, &|q| base.eval(q)),
            Local::Combined(c, parts) => c.eval_on(p, &|i, q| parts[i].eval(q)),
        }
    }

    /// What's left of this within `r` of `p`, and [`Node::bound_range`] at `p`.
    pub fn near(&self, p: Vec3, r: f32) -> (Local<'a>, Range) {
        match self {
            Local::Whole(n) => match n {
                Node::Union { children, bounds } => {
                    let parts = children.iter().zip(bounds);
                    union(parts.map(|(c, b)| (Local::Whole(c), *b)), None, p, r)
                }
                Node::SmoothUnion {
                    children,
                    bounds,
                    k,
                } => {
                    let parts = children.iter().zip(bounds);
                    union(parts.map(|(c, b)| (Local::Whole(c), *b)), Some(*k), p, r)
                }
                Node::Subtract { base, cut } => {
                    subtract(&Local::Whole(base), &Local::Whole(cut), p, r)
                }
                Node::Intersect { a, b } => intersect(&Local::Whole(a), &Local::Whole(b), p, r),
                Node::Weather { base, field } => weather(&Local::Whole(base), field, p, r),
                Node::Tilted(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Warp(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Grain(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Pose(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Filled(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Extend(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Flared(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Curl(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Molded(w) => wrap(&**w, &Local::Whole(w.base()), p, r),
                Node::Combined(c) => combined(c, &c.parts().map(Local::Whole), p, r),
                _ => {
                    let made_of: Option<&dyn Pieces> = match n {
                        Node::Tube(n) => Some(&**n),
                        Node::Limb(n) => Some(&**n),
                        Node::Gem(n) => Some(&**n),
                        _ => None,
                    };
                    match made_of.and_then(|m| Some((m, Set::first(m.count())?))) {
                        Some((m, all)) => pieces(m, all, p, r),
                        None => (Local::Whole(n), n.bound_range(p)),
                    }
                }
            },
            Local::Pieces(n, some) => pieces(*n, *some, p, r),
            Local::Union(parts) => union(
                parts.iter().map(|c| (c.shape.clone(), c.bounds)),
                None,
                p,
                r,
            ),
            Local::SmoothUnion(parts, k) => union(
                parts.iter().map(|c| (c.shape.clone(), c.bounds)),
                Some(*k),
                p,
                r,
            ),
            Local::Subtract(base, cut) => subtract(base, cut, p, r),
            Local::Intersect(a, b) => intersect(a, b, p, r),
            Local::Weather(base, field) => weather(base, field, p, r),
            Local::Wrap(w, base) => wrap(*w, base, p, r),
            Local::Combined(c, parts) => combined(c, parts, p, r),
        }
    }
}

fn pieces<'a>(n: &'a dyn Pieces, some: Set, p: Vec3, r: f32) -> (Local<'a>, Range) {
    let (left, range) = n.near(p, r, some);
    (Local::Pieces(n, left), range)
}

fn union<'a>(
    parts: impl Iterator<Item = (Local<'a>, Aabb)>,
    k: Option<f32>,
    p: Vec3,
    r: f32,
) -> (Local<'a>, Range) {
    let blend = k.unwrap_or(0.0);
    // Both this part and the nearest one can be `r` closer or further away
    // elsewhere in the region. A part more than one blend further than the
    // nearest can still pull on those in between, which pull on others in turn;
    // past four that no longer shows.
    let slack = 2.0 * r + 4.0 * blend;
    let (mut lo, mut hi) = (f32::INFINITY, f32::INFINITY);
    let mut nearest = f32::INFINITY;
    let mut kept: Vec<(Part, f32)> = Vec::new();
    for (shape, bounds) in parts {
        let far = bounds.distance(p);
        if far > (nearest + slack).max(r) {
            continue;
        }
        let (shape, range) = shape.near(p, r);
        if bounds.matters(p, hi + blend) {
            (lo, hi) = (smin(lo, range.0, blend), smin(hi, range.1, blend));
        }
        nearest = nearest.min(range.1);
        kept.push((Part { shape, bounds }, range.0));
    }
    // A part that reaches in here counts even where another goes deeper.
    kept.retain(|(_, lo)| *lo <= (nearest + slack).max(r));
    let mut kept: Vec<Part> = kept.into_iter().map(|(c, _)| c).collect();
    let shape = match k {
        _ if kept.len() == 1 => kept.remove(0).shape,
        Some(k) => Local::SmoothUnion(kept, k),
        None => Local::Union(kept),
    };
    (shape, (lo, hi))
}

fn subtract<'a>(base: &Local<'a>, cut: &Local<'a>, p: Vec3, r: f32) -> (Local<'a>, Range) {
    let ((base, b), (cut, c)) = (base.near(p, r), cut.near(p, r));
    let range = (b.0.max(-c.1), b.1.max(-c.0));
    if r - c.0 < b.0 - r {
        return (base, range);
    }
    (Local::Subtract(Box::new(base), Box::new(cut)), range)
}

fn intersect<'a>(a: &Local<'a>, b: &Local<'a>, p: Vec3, r: f32) -> (Local<'a>, Range) {
    let ((a, ra), (b, rb)) = (a.near(p, r), b.near(p, r));
    let range = (ra.0.max(rb.0), ra.1.max(rb.1));
    if rb.1 + r < ra.0 - r {
        return (a, range);
    }
    if ra.1 + r < rb.0 - r {
        return (b, range);
    }
    (Local::Intersect(Box::new(a), Box::new(b)), range)
}

fn weather<'a>(base: &Local<'a>, field: &'a WeatherField, p: Vec3, r: f32) -> (Local<'a>, Range) {
    let (base, (lo, hi)) = base.near(p, r);
    (
        Local::Weather(Box::new(base), field),
        (lo, hi + field.range_pad()),
    )
}

fn wrap<'a>(w: &'a dyn Wrap, base: &Local<'a>, p: Vec3, r: f32) -> (Local<'a>, Range) {
    let spread = w.spread(p, r);
    let mut left = None;
    let range = w.range_on(p, &mut |q| {
        let (shape, range) = base.near(q, spread);
        left = Some(shape);
        range
    });
    let base = left.unwrap_or_else(|| base.clone());
    (Local::Wrap(w, Box::new(base)), range)
}

fn combined<'a>(c: &'a Combined, parts: &[Local<'a>; 3], p: Vec3, r: f32) -> (Local<'a>, Range) {
    if let Some(i) = c.only(p, r) {
        return parts[i].near(p, r);
    }
    let reach = c.reach(p, r);
    let [first, second, host] = std::array::from_fn(|i| parts[i].near(reach[i].0, reach[i].1));
    let range = c.range_on(first.1, || second.1);
    (
        Local::Combined(c, Box::new([first.0, second.0, host.0])),
        range,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Params;
    use crate::ends::End;
    use crate::generator::{
        Brutalist, Combine, Lattice, Pattern, Sculpture, Shape, Strands, Style, Way,
    };
    use crate::rng::Rng;
    use crate::weathering::Weathering;

    fn check(name: &str, p: &Params) {
        let shape = p.build().unwrap();
        let whole = Local::Whole(&shape);
        let b = shape.bounds();
        let mut r = Rng::new(7);
        let mut random = || Vec3::new(r.f32(), r.f32(), r.f32());
        let mut compared = 0;
        for _ in 0..1500 {
            let centre = b.min + b.size() * random();
            // As the mesher does it: a big region first, then one within it.
            let (big, _) = whole.near(centre, 14.0);
            let inner = centre + (random() - 0.5) * 8.0;
            let (small, _) = big.near(inner, 3.0);
            for _ in 0..8 {
                let at = inner + (random() - 0.5) * 3.0;
                let (d, e) = (small.eval(at), shape.eval(at));
                if d.min(e) < 1.0 && d.max(e) > -1.0 {
                    assert!((d - e).abs() < 1e-3, "{name} at {at}: {d}, really {e}");
                    compared += 1;
                }
            }
        }
        assert!(compared > 100, "{name}: only {compared} near the surface");
    }

    #[test]
    fn dropped_parts_never_show() {
        let mut styles = vec![
            Style::Strands(Strands::default()),
            Style::Brutalist(Brutalist::default()),
        ];
        styles.extend(Pattern::ALL.map(|q| Style::Lattice(Lattice::new(q))));
        styles.extend(Shape::ALL.map(|q| Style::Sculpture(Sculpture::new(q))));
        for style in styles {
            let name = format!("{style:?}");
            let mut p = Params {
                style,
                ..Default::default()
            };
            check(&name, &p);
            p.top_tilt_deg = [20.0, -12.0];
            p.weathering = Weathering {
                erosion: 2.0,
                pitting: 1.5,
                cracks: 2.0,
                ..Default::default()
            };
            check(&format!("worn {name}"), &p);
            p.bottom.end = End::feet(1.0);
            p.top.end = End::arms(1.0);
            check(&format!("flowing {name}"), &p);
            p.make_headphone_stand();
            check(&format!("headphone {name}"), &p);
        }
    }

    #[test]
    fn dropped_parts_never_show_in_combinations() {
        let all = Shape::ALL.map(|q| Style::Sculpture(Sculpture::new(q)));
        for (i, first) in all.iter().enumerate() {
            for (k, way) in Way::ALL.into_iter().enumerate() {
                let second = match (i + k) % 3 {
                    0 => Style::Lattice(Lattice::new(Pattern::ALL[(i + k) % 6])),
                    _ => all[(i + 3 * k + 1) % all.len()].clone(),
                };
                let mut p = Params {
                    style: first.clone(),
                    combine: Some(Combine {
                        way,
                        style: second,
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                if k % 2 == 1 {
                    p.top_tilt_deg = [20.0, -12.0];
                    p.top.offset = [25.0, 10.0];
                    p.bottom.end = End::feet(1.0);
                    p.top.end = End::arms(1.0);
                }
                check(&format!("{way:?} {i}"), &p);
            }
        }
    }
}
