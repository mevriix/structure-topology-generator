//! Ends that grow out of the form instead of being flat plates.
//!
//! The form itself carries on through the space its plate would have filled,
//! right to the floor or to the surface the speaker rests on. An open web then
//! ties together every place it arrives, and limbs spread from it: tapering
//! feet at the bottom, and at the top arms that rise around the speaker.
//!
//! [`End::blend`] slides between the two: from a solid plate, through a plate
//! that opens up while its limbs grow, to a fully open web.
//!
//! The limbs are made the way the style makes everything else; see
//! [`crate::limbs`].
//!
//! Everything here is built between level plates; [`crate::pose`] tilts it.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::generator::{Params, Style};
use crate::lattice::{Pattern, spread};
use crate::limbs::{Limb, Spine, dress};
use crate::rng::Rng;
use crate::sculpture::Shape;
use crate::sdf::{Aabb, Node, rotate2};
use crate::section::{Profile, Section};

/// What the form ends in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct End {
    /// 0 = a flat plate, 1 = fully blended into the form.
    pub blend: f32,
    /// Feet at the bottom, arms at the top.
    pub limbs: u32,
    /// How far feet climb the form, or arms rise above the resting surface, mm.
    pub rise: f32,
    /// How far limbs spread beyond the outline of the section, mm.
    pub reach: f32,
    /// Where arms stand: 0 = at the corners, 1 = at the middle of each side.
    pub place: f32,
    /// How much of the sides arms fill: 0 = single arms, 1 = a wall.
    pub cover: f32,
}

impl End {
    pub fn feet(blend: f32) -> Self {
        Self {
            blend,
            limbs: 5,
            rise: 45.0,
            reach: 15.0,
            ..Self::default()
        }
    }

    pub fn arms(blend: f32) -> Self {
        Self {
            blend,
            limbs: 4,
            rise: 60.0,
            reach: 3.0,
            ..Self::default()
        }
    }

    pub fn is_flat(&self) -> bool {
        self.blend <= 0.0
    }

    /// Size of limbs and rim relative to fully grown ones.
    fn growth(&self) -> f32 {
        (self.blend / 0.35).clamp(0.4, 1.0)
    }
}

impl Default for End {
    fn default() -> Self {
        Self {
            blend: 0.0,
            limbs: 4,
            rise: 50.0,
            reach: 5.0,
            place: 0.4,
            cover: 0.0,
        }
    }
}

pub(crate) fn validate(p: &Params) -> Result<(), String> {
    for (name, s) in [("bottom", &p.bottom), ("top", &p.top)] {
        let f = &s.end;
        if !(0.0..=1.0).contains(&f.blend) {
            return Err(format!("{name} blend must be between 0 and 1"));
        }
        if f.is_flat() {
            continue;
        }
        if f.limbs > 12 {
            return Err(format!("the {name} end can have at most 12 limbs"));
        }
        if !(0.0..=200.0).contains(&f.rise) || !(0.0..=100.0).contains(&f.reach) {
            return Err(format!(
                "{name} limbs must rise 0 to 200 mm and reach 0 to 100 mm"
            ));
        }
        if !(0.0..=1.0).contains(&f.place) || !(0.0..=1.0).contains(&f.cover) {
            return Err(format!("{name} place and cover must be between 0 and 1"));
        }
        if s.profile.inradius() < s.thickness {
            return Err(format!("the {name} end is too small for its thickness"));
        }
    }
    Ok(())
}

/// Space left around the speaker so it slides in, mm.
const CLEARANCE: f32 = 0.75;
/// How far inside the form its last slice is taken, mm. Past the point where
/// styles trim or bury their ends.
const SLICE: f32 = 1.5;

/// Thickness of a foot's toe relative to the bars it grows from.
const TIP: f32 = 0.42;

/// How limbs are shaped, to match the form they grow from.
#[derive(Clone, Copy)]
struct Look {
    /// Width and height of a limb relative to a round one.
    aspect: Vec2,
    square: bool,
    /// Pieces each curve is drawn with; 1 makes straight bars.
    segments: usize,
    blend: f32,
}

impl Look {
    fn of(p: &Params) -> Self {
        let round = |blend: f32| Self {
            aspect: Vec2::ONE,
            square: false,
            segments: 10,
            blend: blend.max(7.0),
        };
        let square = |blend: f32| Self {
            aspect: Vec2::ONE,
            square: true,
            segments: 1,
            blend,
        };
        match &p.style {
            Style::Strands(s) => round(s.blend),
            Style::Brutalist(b) => square(b.blend),
            Style::Lattice(l) => match l.pattern {
                Pattern::Gyroid | Pattern::Schwarz => round(l.blend),
                _ => Self {
                    segments: 1,
                    blend: l.blend,
                    ..round(0.0)
                },
            },
            Style::Sculpture(a) => match a.shape {
                Shape::Sinew | Shape::Pores | Shape::Sweeps => round(a.blend),
                Shape::Carved | Shape::Stacked => square(a.blend),
                Shape::Ribs | Shape::Blades => Self {
                    aspect: Vec2::new(0.6, 1.35),
                    blend: a.blend.max(3.0),
                    ..round(0.0)
                },
                Shape::Strata => Self {
                    aspect: Vec2::new(1.4, 0.7),
                    blend: a.blend.max(4.0),
                    ..round(0.0)
                },
            },
        }
    }

    /// A limb along a cubic Bézier curve, its radius going from `r.0` to `r.1`.
    fn limb(&self, [a, b, c, d]: [Vec3; 4], r: (f32, f32)) -> Node {
        let n = self.segments;
        let at = |u: f32| {
            let w = 1.0 - u;
            a * w * w * w + b * 3.0 * w * w * u + c * 3.0 * w * u * u + d * u * u * u
        };
        self.path((0..=n).map(|k| {
            let u = k as f32 / n as f32;
            (at(u), r.0 + (r.1 - r.0) * u)
        }))
    }

    fn path(&self, points: impl IntoIterator<Item = (Vec3, f32)>) -> Node {
        Node::Limb(Box::new(Limb::new(
            points.into_iter().collect(),
            self.aspect,
            self.square,
        )))
    }
}

/// Points inside the form at one height.
struct Layer(Vec<Vec3>);

impl Layer {
    fn new(form: &Node, z: f32) -> Self {
        let b = form.bounds();
        let size = b.size().truncate();
        let step = (size.max_element() / 60.0).max(3.0);
        let n = (size / step).ceil().as_ivec2();
        let mut deep = Vec::new();
        let mut any = Vec::new();
        for j in 0..=n.y {
            for i in 0..=n.x {
                let q = (b.min.truncate() + Vec2::new(i as f32, j as f32) * step).extend(z);
                let d = form.eval(q);
                if d < -1.2 {
                    deep.push(q);
                } else if d < 0.0 {
                    any.push(q);
                }
            }
        }
        Self(if deep.is_empty() { any } else { deep })
    }

    fn nearest(&self, to: Vec2) -> Option<Vec3> {
        let far = |q: &Vec3| q.truncate().distance_squared(to);
        self.0
            .iter()
            .copied()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
    }
}

/// Everywhere the form arrives at a height: points spread over each separate
/// patch, with the patch each belongs to.
fn landings(form: &Node, z: f32, spacing: f32) -> Vec<(Vec2, usize)> {
    let b = form.bounds();
    let size = b.size().truncate();
    let step = (size.max_element() / 160.0).max(1.0);
    let (nx, ny) = (
        (size.x / step).ceil() as usize + 1,
        (size.y / step).ceil() as usize + 1,
    );
    let at = |k: usize| b.min.truncate() + Vec2::new((k % nx) as f32, (k / nx) as f32) * step;
    let depth: Vec<f32> = (0..nx * ny)
        .into_par_iter()
        .map(|k| form.eval(at(k).extend(z)))
        .collect();
    let mut patch = vec![usize::MAX; nx * ny];
    let mut out: Vec<(Vec2, usize)> = Vec::new();
    let mut patches = 0;
    for start in 0..nx * ny {
        if depth[start] >= 0.0 || patch[start] != usize::MAX {
            continue;
        }
        patch[start] = patches;
        let mut cells = vec![start];
        let mut next = 0;
        while next < cells.len() {
            let k = cells[next];
            next += 1;
            let (x, y) = (k % nx, k / nx);
            for (x, y) in [
                (x.wrapping_sub(1), y),
                (x + 1, y),
                (x, y.wrapping_sub(1)),
                (x, y + 1),
            ] {
                if x < nx && y < ny {
                    let k = x + y * nx;
                    if depth[k] < 0.0 && patch[k] == usize::MAX {
                        patch[k] = patches;
                        cells.push(k);
                    }
                }
            }
        }
        // Deepest first, so points sit well inside the patch.
        cells.sort_by(|a, b| depth[*a].total_cmp(&depth[*b]));
        let first = out.len();
        for k in cells {
            let q = at(k);
            if out[first..].iter().all(|(o, _)| o.distance(q) > spacing) {
                out.push((q, patches));
            }
        }
        patches += 1;
    }
    out
}

/// Pairs worth joining: those with no third point closer to both. This always
/// links everything up, without crossings, and looks like veins.
fn web(nodes: &[(Vec2, usize)]) -> Vec<(usize, usize)> {
    let d = |a: usize, b: usize| {
        if nodes[a].1 == nodes[b].1 {
            0.0
        } else {
            nodes[a].0.distance(nodes[b].0)
        }
    };
    let mut out = Vec::new();
    for i in 0..nodes.len() {
        for j in i + 1..nodes.len() {
            let l = d(i, j);
            if l > 0.0 && (0..nodes.len()).all(|k| k == i || k == j || d(i, k).max(d(j, k)) >= l) {
                out.push((i, j));
            }
        }
    }
    out
}

/// Point at `uv` in the square [-1, 1]² mapped onto a section, with the
/// square's edge landing `out` mm beyond the outline.
fn on_section(s: &Section, uv: Vec2, out: f32) -> Vec2 {
    s.offset() + rotate2(spread(s, uv, 0.0, -out), s.rotation())
}

fn on_square(angle: f32) -> Vec2 {
    let d = Vec2::from_angle(angle);
    d / d.abs().max_element()
}

/// One upright of the cradle.
struct Arm {
    /// Where it stands on the square.
    uv: Vec2,
    /// Height relative to the tallest it could be.
    high: f32,
    /// Whether another arm stands next to it, before and after along its side.
    beside: [bool; 2],
}

/// Furthest from the middle of a side that arms stand.
const CORNER: f32 = 0.86;

/// Where arms stand on the square: down both sides and across the back,
/// leaving the front of the speaker clear. `cover` fills in between them with
/// more, about `pitch` mm apart, which grow as it goes up.
fn arm_spots(s: &Section, pitch: f32) -> Vec<Arm> {
    let f = &s.end;
    let n = f.limbs;
    let back = match n {
        0 | 1 | 2 | 4 => n % 2,
        3 | 5 => 1,
        n => n - n / 3 * 2,
    };
    let side = (n - back) / 2;
    let mut out = Vec::new();
    for (n, from, along) in [
        (side, Vec2::NEG_X, Vec2::Y),
        (side, Vec2::X, Vec2::Y),
        (back, Vec2::Y, Vec2::X),
    ] {
        if n == 0 {
            continue;
        }
        let at = |t: f32| on_section(s, from + along * t, 0.0);
        let unit = (at(CORNER).distance(at(-CORNER)) / (2.0 * CORNER)).max(1.0);
        let pitch = pitch / unit;
        // Moved to the middle, they still stand apart.
        let close = (pitch * (n - 1) as f32 * 0.5).min(CORNER);
        let half = CORNER + (close - CORNER) * f.place;
        let mains: Vec<f32> = (0..n)
            .map(|k| {
                if n == 1 {
                    0.0
                } else {
                    half * (2.0 * k as f32 / (n - 1) as f32 - 1.0)
                }
            })
            .collect();
        // (place along the side, distance to the nearest main arm)
        let mut spots: Vec<(f32, f32)> = mains.iter().map(|t| (*t, 0.0)).collect();
        if f.cover > 0.0 {
            for w in mains.windows(2) {
                let gap = w[1] - w[0];
                let m = (gap / pitch).round() as usize;
                spots.extend((1..m).map(|k| {
                    let d = gap * k as f32 / m as f32;
                    (w[0] + d, d.min(gap - d))
                }));
            }
            for (t, way) in [(mains[0], -1.0), (mains[mains.len() - 1], 1.0)] {
                let gap = CORNER - t * way;
                let m = (gap / pitch).round() as usize;
                spots.extend((1..=m).map(|k| {
                    let d = gap * k as f32 / m as f32;
                    (t + way * d, d)
                }));
            }
        }
        let far = spots.iter().map(|q| q.1).fold(0.0, f32::max);
        let mut spots: Vec<(f32, f32)> = spots
            .into_iter()
            .map(|(t, d)| (t, ((pitch + far * f.cover - d) / pitch).clamp(0.0, 1.0)))
            .filter(|q| q.1 > 0.1)
            .collect();
        spots.sort_by(|a, b| a.0.total_cmp(&b.0));
        let near = |a: usize, b: usize| (spots[a].0 - spots[b].0).abs() < pitch * 1.6;
        for (k, &(t, high)) in spots.iter().enumerate() {
            out.push(Arm {
                uv: from + along * t,
                high,
                beside: [
                    k > 0 && near(k - 1, k),
                    k + 1 < spots.len() && near(k, k + 1),
                ],
            });
        }
    }
    out
}

/// Replace the flowing ends' plates: carries `form` on through them and adds
/// their webs and limbs.
pub(crate) fn grow(p: &Params, form: Node) -> Node {
    let r = Rng::new(p.seed).fork(0xE4D);
    let look = Look::of(p);
    let (z0, z1) = (p.bottom.thickness, p.height - p.top.thickness);
    let slice = SLICE.min((z1 - z0) * 0.25);
    let mut parts = Vec::new();
    if !p.bottom.end.is_flat() {
        feet(p, &form, z0 + slice, look, &mut r.fork(1), &mut parts);
    }
    if !p.top.end.is_flat() {
        arms(p, &form, z1 - slice, look, &mut r.fork(2), &mut parts);
    }

    let open = (!p.bottom.end.is_flat(), !p.top.end.is_flat());
    let mut bounds = form.bounds();
    if open.0 {
        bounds.min.z = 0.0;
    }
    if open.1 {
        bounds.max.z = p.height;
    }
    parts.insert(
        0,
        Node::Extend(Box::new(Extend {
            base: form,
            from: (
                if open.0 {
                    z0 + slice
                } else {
                    f32::NEG_INFINITY
                },
                if open.1 { z1 - slice } else { f32::INFINITY },
            ),
            to: (bounds.min.z, bounds.max.z),
            bounds,
        })),
    );
    Node::smooth_union(parts, look.blend)
}

/// The space the speaker takes up above a flowing top, to be kept clear.
pub(crate) fn speaker(p: &Params) -> Option<Node> {
    if p.top.end.is_flat() {
        return None;
    }
    Some(Node::Extrusion {
        profile: p.top.profile.grown(CLEARANCE),
        offset: p.top.offset(),
        rotation: p.top.rotation(),
        z0: p.height,
        z1: p.height + p.top.end.rise + 100.0,
    })
}

/// Join everything in `nodes` with bars lying at height `z`. Bars thin out
/// towards nodes from `tips` on.
fn weave(
    nodes: &[(Vec2, usize)],
    tips: usize,
    z: f32,
    radius: f32,
    look: Look,
    r: &mut Rng,
) -> Vec<Node> {
    web(nodes)
        .into_iter()
        .map(|(i, j)| {
            let end = |k: usize| {
                let slim = if k < tips { 1.0 } else { TIP };
                (nodes[k].0.extend(z * slim), slim)
            };
            let ((a, ra), (b, rb)) = (end(i), end(j));
            let bow = (b - a).cross(Vec3::Z) * 0.12 * r.signed();
            let thick = radius * r.range(0.85, 1.1);
            look.limb(
                [a, a.lerp(b, 0.33) + bow, a.lerp(b, 0.67) + bow, b],
                (thick * ra, thick * rb),
            )
        })
        .collect()
}

/// What the plate leaves behind as it opens up: whatever lies near the web.
fn remains(s: &Section, web: Vec<(Vec2, Vec2)>, thick: f32, z0: f32) -> Option<Node> {
    let near = 90.0 * (1.0 - s.end.blend).powi(3);
    if near < 0.3 {
        return None;
    }
    let reach = s.profile.circumradius();
    Some(Node::Skin(Box::new(Skin {
        profile: s.profile.clone(),
        offset: s.offset(),
        rotation: s.rotation(),
        web,
        near: near + thick * 0.5,
        z: (z0, z0 + s.thickness),
        bounds: Aabb::new(
            (s.offset() - reach).extend(z0),
            (s.offset() + reach).extend(z0 + s.thickness),
        ),
    })))
}

/// Whether neighbouring limbs are tied together by webs, as sinews are.
fn webbed(p: &Params) -> bool {
    match &p.style {
        Style::Strands(_) => true,
        Style::Sculpture(a) => a.shape == Shape::Sinew,
        _ => false,
    }
}

/// Points along a cubic Bézier curve.
fn curve([a, b, c, d]: [Vec3; 4]) -> Vec<Vec3> {
    let n = 14;
    (0..=n)
        .map(|k| {
            let u = k as f32 / n as f32;
            let w = 1.0 - u;
            a * w * w * w + b * 3.0 * w * w * u + c * 3.0 * w * u * u + d * u * u * u
        })
        .collect()
}

/// Half width of a limb at its fullest, so that neighbours keep apart.
fn breadth(s: &Section) -> f32 {
    let crowd = (5.0 / s.end.limbs.max(1) as f32).min(1.0);
    (s.profile.inradius() * 0.3).clamp(7.0, 19.0) * crowd.max(0.5)
}

fn feet(p: &Params, form: &Node, z: f32, look: Look, r: &mut Rng, out: &mut Vec<Node>) {
    let s = &p.bottom;
    let f = &s.end;
    let thick = s.thickness * 0.55;
    // Bars sit a little low, so the floor cuts them a flat sole.
    let lie = thick * look.aspect.y * 0.8;
    let mut nodes = landings(form, z, 38.0);
    let patches = nodes.len();
    let n = f.limbs as usize;
    let base = if n == 4 { PI / 4.0 } else { PI / 2.0 };
    let rise = (f.rise * f.blend).min(p.gap() * 0.8);
    let layer = Layer::new(form, z + rise);
    for i in 0..n {
        let angle = base + TAU * (i as f32 + 0.14 * r.signed()) / n as f32;
        let tip = on_section(s, on_square(angle), f.reach * f.blend);
        nodes.push((tip, patches + i));
    }
    let mut knees = Vec::new();
    for (i, &(tip, _)) in nodes[patches..].iter().enumerate() {
        let toe = tip.extend(lie * TIP);
        let hold = s.offset().lerp(tip, 0.3);
        let Some(root) = layer.nearest(hold) else {
            continue;
        };
        // Sweeps out low, then turns up along the form.
        let run = toe - root;
        let line = curve([
            root,
            root + run * Vec3::new(0.3, 0.3, 0.62),
            root + run * Vec3::new(0.62, 0.62, 0.88),
            toe,
        ]);
        knees.push(line[line.len() / 2]);
        let heading = run.truncate().normalize_or(Vec2::X);
        let (thick, broad) = (thick * f.growth(), breadth(s) * f.growth());
        let spine = Spine::new(line, heading, None, thick, broad);
        out.extend(dress(p, &spine, &mut r.fork(i as u64 + 1)));
    }
    // Bars from foot to foot, leaving openings under and over them.
    if webbed(p) && knees.len() > 2 {
        for i in 0..knees.len() {
            let (a, b) = (knees[i], knees[(i + 1) % knees.len()]);
            let sag = Vec3::new(0.0, 0.0, -0.25 * a.z.min(b.z));
            // Curve in towards the middle, as a web pulled tight would.
            let pull = (s.offset().extend(a.z) - a.lerp(b, 0.5)) * Vec3::new(0.3, 0.3, 0.0);
            let bend = pull + sag;
            out.push(look.limb(
                [a, a.lerp(b, 0.33) + bend, a.lerp(b, 0.67) + bend, b],
                (thick * 0.7, thick * 0.7),
            ));
        }
    }
    let bars = lines(&nodes);
    out.extend(remains(s, bars, thick, 0.0));
    out.extend(weave(&nodes, patches, lie, thick, look, r));
}

/// The web between `nodes` as pairs of points, plus each point by itself.
fn lines(nodes: &[(Vec2, usize)]) -> Vec<(Vec2, Vec2)> {
    web(nodes)
        .into_iter()
        .map(|(i, j)| (nodes[i].0, nodes[j].0))
        .chain(nodes.iter().map(|n| (n.0, n.0)))
        .collect()
}

fn arms(p: &Params, form: &Node, z: f32, look: Look, r: &mut Rng, out: &mut Vec<Node>) {
    let s = &p.top;
    let f = &s.end;
    let thick = s.thickness * 0.55;
    // Bars reach a little above the resting surface, which cuts them flat.
    let lie = p.height - thick * look.aspect.y * 0.8;
    let mut nodes = landings(form, z, 38.0);
    let patches = nodes.len();
    let round = 10;
    let phase = r.range(0.0, TAU / round as f32);
    for i in 0..round {
        // One patch: the rim joins these to each other already.
        let uv = on_square(phase + TAU * i as f32 / round as f32);
        nodes.push((on_section(s, uv, 0.0), patches));
    }
    out.extend(weave(&nodes, nodes.len(), lie, thick, look, r));
    let mut bars = lines(&nodes);
    // But make sure the rim is held up all round, not just where it's nearest.
    for &(rim, _) in nodes[patches..].iter().step_by(2) {
        let near = nodes[..patches]
            .iter()
            .min_by(|a, b| a.0.distance(rim).total_cmp(&b.0.distance(rim)));
        if let Some(&(q, _)) = near {
            let (a, b) = (q.extend(lie), rim.extend(lie));
            bars.push((q, rim));
            out.push(look.limb([a, a.lerp(b, 0.33), a.lerp(b, 0.67), b], (thick, thick)));
        }
    }
    let rim = 72;
    let edge = |i: usize| on_section(s, on_square(TAU * (i % rim) as f32 / rim as f32), 0.0);
    bars.extend((0..rim / 4).map(|i| (edge(i * 4), edge(i * 4 + 4))));
    out.push(look.path((0..=rim).map(|i| (edge(i).extend(lie), thick * f.growth()))));
    out.extend(remains(s, bars, thick, p.height - s.thickness));

    // Arms spring from the form well below, pass the rim and rise.
    let wide = thick.max(4.0) * f.growth();
    let broad = breadth(s) * f.growth();
    let stand = wide + CLEARANCE + 0.5;
    let drop = (p.gap() * 0.35).min(60.0) * f.blend;
    let layer = Layer::new(form, z - drop);
    // Full height well before the plate has fully opened up.
    let grown = f.rise * (f.blend * 2.0).min(1.0);
    let spots = arm_spots(s, broad * 1.6);
    // Uneven, but with the tallest exactly as tall as asked for.
    let mut heights: Vec<f32> = spots.iter().map(|a| a.high * r.range(0.86, 1.0)).collect();
    let tallest = heights.iter().copied().fold(1e-3, f32::max);
    heights.iter_mut().for_each(|h| *h *= grown / tallest);
    for (i, &Arm { uv, beside, .. }) in spots.iter().enumerate() {
        let foot = on_section(s, uv, stand);
        let heading = (foot - on_section(s, uv, 0.0)).normalize_or(Vec2::X);
        let elbow = foot.extend(lie);
        let rise = heights[i].max(1.0);
        let root = layer.nearest(s.offset().lerp(foot, 0.4));
        let mut line = match root {
            Some(root) => {
                let run = elbow - root;
                curve([
                    root,
                    root + run * Vec3::new(0.25, 0.25, 0.45),
                    root + run * Vec3::new(0.85, 0.85, 0.6),
                    elbow,
                ])
            }
            None => vec![elbow - Vec3::Z, elbow],
        };
        let hold = on_section(s, uv, 0.0).extend(lie);
        out.push(look.path([(hold, wide), (elbow, wide * 1.2)]));
        let passes = line.len() - 1;
        line.extend((1..=10).map(|k| {
            let u = k as f32 / 10.0;
            let flare = on_section(s, uv, stand + f.reach * f.blend * u * u);
            flare.extend(lie + (p.height + rise - lie) * u)
        }));
        let spine = Spine::new(line, heading, Some(passes), wide, broad);
        out.extend(dress(p, &spine, &mut r.fork(i as u64 + 1)));
        if !webbed(p) {
            continue;
        }
        // Braces run down from the arm to the rim on either side, along the
        // outline, and leave an eye-shaped opening beside it.
        let along = if uv.y.abs() >= 1.0 { Vec2::X } else { Vec2::Y };
        for (way, beside) in [(-1.0, beside[0]), (1.0, beside[1])] {
            if beside {
                continue;
            }
            let room = 0.95 - way * uv.dot(along);
            let far = (0.6f32).min(room) * r.range(0.8, 1.0);
            if far < 0.12 {
                continue;
            }
            let from = r.range(0.45, 0.65) * rise + p.height - lie;
            out.push(look.path((0..=8).map(|k| {
                let u = k as f32 / 8.0;
                let q = on_section(s, uv + along * way * far * u, stand * (1.0 - u * u));
                let z = lie + from * (1.0 - u) * (1.0 - u);
                (q.extend(z), wide * (0.45 + 0.5 * u))
            })));
        }
        // Neighbours are tied together higher up, leaving eyes below.
        if beside[1] {
            let (next, up) = (spots[i + 1].uv, heights[i + 1].max(1.0));
            let from = p.height - lie + rise * 0.42;
            let to = p.height - lie + up * 0.42;
            let sag = rise.min(up) * r.range(0.15, 0.3);
            out.push(look.path((0..=8).map(|k| {
                let u = k as f32 / 8.0;
                let q = on_section(s, uv.lerp(next, u), stand);
                let z = lie + from + (to - from) * u - sag * (PI * u).sin();
                (q.extend(z), wide * (0.5 + 0.45 * (PI * u).sin()))
            })));
        }
    }
}

/// A plate with openings: only what lies within `near` of some web is left.
#[derive(Clone, Debug)]
pub struct Skin {
    profile: Profile,
    offset: Vec2,
    rotation: f32,
    web: Vec<(Vec2, Vec2)>,
    near: f32,
    z: (f32, f32),
    bounds: Aabb,
}

impl Skin {
    pub fn eval(&self, p: Vec3) -> f32 {
        let q = p.truncate();
        let plate = self.profile.sdf(rotate2(q - self.offset, -self.rotation));
        let web = self
            .web
            .iter()
            .map(|&(a, b)| {
                let (w, e) = (q - a, b - a);
                let t = (w.dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
                (w - e * t).length_squared()
            })
            .fold(f32::INFINITY, f32::min)
            .sqrt();
        let flat = plate.max(web - self.near);
        let up = (self.z.0 - p.z).max(p.z - self.z.1);
        let d = Vec2::new(flat, up);
        d.max(Vec2::ZERO).length() + d.max_element().min(0.0)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

/// A form carried straight on past its first and last slices.
#[derive(Clone, Debug)]
pub struct Extend {
    base: Node,
    from: (f32, f32),
    to: (f32, f32),
    bounds: Aabb,
}

impl Extend {
    fn slice(&self, p: Vec3) -> Vec3 {
        p.truncate().extend(p.z.max(self.from.0).min(self.from.1))
    }

    fn outside(&self, p: Vec3) -> f32 {
        (self.to.0 - p.z).max(p.z - self.to.1)
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        self.base.eval(self.slice(p)).max(self.outside(p))
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let (lo, hi) = self.base.bound_range(self.slice(p));
        let o = self.outside(p);
        (lo.max(o), hi.max(o))
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate;
    use crate::generator::{Brutalist, Lattice, Sculpture, Strands};

    fn flowing(style: Style) -> Params {
        let mut p = Params {
            style,
            resolution: 2.0,
            ..Default::default()
        };
        p.bottom.end = End::feet(1.0);
        p.top.end = End::arms(1.0);
        p.top.profile = Profile::Rect {
            width: 110.0,
            depth: 130.0,
            corner_radius: 5.0,
        };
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

    /// Whether anything solid lies within `r` of a point.
    fn touches(shape: &Node, at: Vec3, r: f32) -> bool {
        (0..25).any(|i| {
            let d = Vec2::new((i % 5) as f32 - 2.0, (i / 5) as f32 - 2.0) * r * 0.5;
            shape.eval(at + d.extend(0.0)) < 0.0
        })
    }

    #[test]
    fn every_style_is_one_piece_and_holds_a_speaker() {
        for (i, style) in styles().into_iter().enumerate() {
            let mut p = flowing(style);
            p.seed = i as u64 + 1;
            if i % 2 == 0 {
                p.top_tilt_deg = [-12.0, 0.0];
                p.top.offset = [15.0, 10.0];
            }
            let g = generate(&p).unwrap();
            let name = format!("{:?}", p.style);
            assert_eq!(g.stats.pieces, 1, "{name}");
            assert!(g.stats.fit.fits, "{name}: {}", g.stats.fit.size);
            assert!(g.stats.steady > 5.0, "{name}: {}", g.stats.steady);
            // Look at it in the top plate's own frame.
            let pivot = p.top.offset().extend(p.height - p.top.thickness);
            let at = |x: f32, y: f32, up: f32| {
                pivot + p.top_turn() * Vec3::new(x, y, p.top.thickness + up)
            };
            // Nothing is in the speaker's way...
            for k in 0..400 {
                let (x, y) = ((k % 20) as f32 / 19.0 - 0.5, (k / 20) as f32 / 19.0 - 0.5);
                for up in [0.3, 10.0, 50.0] {
                    let q = at(x * 104.0, y * 124.0, up);
                    assert!(g.shape.eval(q) > 0.0, "{name} blocks the speaker at {q}");
                }
            }
            // ...and it rests on something all the way round.
            for (x, y) in [
                (-1.0, -1.0),
                (1.0, -1.0),
                (1.0, 1.0),
                (-1.0, 1.0),
                (0.0, 1.0),
                (0.0, -1.0),
            ] {
                let q = at(x * 52.0, y * 62.0, -0.5);
                assert!(touches(&g.shape, q, 6.0), "{name}: no support at {x}, {y}");
            }
        }
    }

    #[test]
    fn other_outlines_and_settings_work() {
        let outlines = [
            Profile::Circle { radius: 50.0 },
            Profile::Polygon {
                sides: 3,
                radius: 80.0,
            },
            Profile::Polygon {
                sides: 6,
                radius: 60.0,
            },
        ];
        for (i, profile) in outlines.into_iter().enumerate() {
            for limbs in [0, 1, 3, 6, 12] {
                let mut p = flowing(Style::Sculpture(Sculpture::new(Shape::ALL[limbs % 8])));
                p.resolution = 2.5;
                p.seed = (i * 13 + limbs) as u64;
                p.bottom.profile = profile.clone();
                p.top.profile = profile.clone();
                for s in [&mut p.bottom, &mut p.top] {
                    s.rotation_deg = 20.0;
                    s.end.limbs = limbs as u32;
                }
                let s = generate(&p).unwrap().stats;
                assert_eq!(s.pieces, 1, "{profile:?} with {limbs}");
            }
        }
    }

    #[test]
    fn one_end_can_stay_flat() {
        for top in [false, true] {
            let mut p = flowing(Style::Strands(Strands::default()));
            if top {
                p.bottom.end.blend = 0.0;
            } else {
                p.top.end.blend = 0.0;
            }
            let g = generate(&p).unwrap();
            assert_eq!(g.stats.pieces, 1);
            let corner = Vec3::new(50.0, 60.0, 0.0);
            let solid = |z: f32| g.shape.eval(corner + Vec3::Z * z) < 0.0;
            assert!(solid(if top { 4.0 } else { 116.0 }));
            assert_eq!(g.stats.bounds.size().z > 130.0, top);
        }
    }

    #[test]
    fn the_slider_runs_smoothly_from_a_plate_to_a_web() {
        for (i, style) in styles().into_iter().enumerate() {
            let mut p = flowing(style);
            p.resolution = 2.5;
            p.seed = i as u64 + 3;
            let name = format!("{:?}", p.style);
            // How much of the top face is solid.
            let solid = |g: &Node, p: &Params| {
                (0..900)
                    .filter(|k| {
                        let at =
                            Vec2::new((k % 30) as f32 / 29.0 - 0.5, (k / 30) as f32 / 29.0 - 0.5);
                        let q = (at * Vec2::new(100.0, 120.0)).extend(p.height - 1.5);
                        g.eval(q) < 0.0
                    })
                    .count()
            };
            let mut last = 901;
            for blend in [0.0, 0.05, 0.35, 0.7, 1.0] {
                p.bottom.end.blend = blend;
                p.top.end.blend = blend;
                let g = generate(&p).unwrap();
                assert_eq!(g.stats.pieces, 1, "{name} at {blend}");
                let now = solid(&g.shape, &p);
                assert!(now <= last + 9, "{name} at {blend}: {now} after {last}");
                assert!(blend > 0.1 || now > 890, "{name} at {blend}: {now}");
                last = now;
            }
        }
    }

    #[test]
    fn webs_join_everything() {
        let mut r = Rng::new(3);
        let nodes: Vec<(Vec2, usize)> = (0..40)
            .map(|i| (Vec2::new(r.signed(), r.signed()) * 80.0, i))
            .collect();
        let mut seen = vec![0];
        let bars = web(&nodes);
        let mut k = 0;
        while k < seen.len() {
            for &(a, b) in &bars {
                for (a, b) in [(a, b), (b, a)] {
                    if a == seen[k] && !seen.contains(&b) {
                        seen.push(b);
                    }
                }
            }
            k += 1;
        }
        assert_eq!(seen.len(), nodes.len());
    }

    #[test]
    fn arms_never_block_the_front() {
        let mut s = flowing(Style::Strands(Strands::default())).top;
        for n in 0..=12 {
            for (place, cover) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 0.5)] {
                s.end.limbs = n;
                s.end.place = place;
                s.end.cover = cover;
                let spots = arm_spots(&s, 26.0);
                assert!(spots.len() >= n as usize);
                assert!(cover > 0.0 || spots.len() == n as usize);
                assert!(spots.iter().all(|a| a.uv.y > -0.9), "{n}");
            }
        }
    }

    #[test]
    fn arms_move_from_corners_to_sides_and_fill_them() {
        let mut s = flowing(Style::Strands(Strands::default())).top;
        let furthest = |s: &Section| {
            let spots = arm_spots(s, 26.0);
            spots.iter().map(|a| a.uv.y.abs()).fold(0.0, f32::max)
        };
        s.end.place = 0.0;
        assert!(furthest(&s) > 0.8);
        s.end.place = 1.0;
        assert!(furthest(&s) < 0.3);
        let mut last = 0.0;
        for cover in [0.0, 0.1, 0.3, 0.6, 1.0] {
            s.end.cover = cover;
            let filled: f32 = arm_spots(&s, 26.0).iter().map(|a| a.high).sum();
            assert!(filled > last, "{cover}");
            last = filled;
        }
    }

    #[test]
    fn arms_of_any_height_place_and_cover_work() {
        for (i, style) in styles().into_iter().enumerate() {
            for (rise, place, cover) in [(15.0, 0.0, 0.0), (90.0, 0.0, 1.0), (60.0, 1.0, 0.4)] {
                let mut p = flowing(style.clone());
                p.resolution = 2.5;
                p.seed = i as u64 + 20;
                p.top.end.rise = rise;
                p.top.end.place = place;
                p.top.end.cover = cover;
                let g = generate(&p).unwrap();
                let name = format!("{:?} {rise} {place} {cover}", p.style);
                assert_eq!(g.stats.pieces, 1, "{name}");
                // As tall as asked for, give or take a rounded tip.
                let up = g.stats.bounds.max.z - p.height;
                assert!((up - rise).abs() < 9.0, "{name}: {up}");
                for k in 0..400 {
                    let (x, y) = ((k % 20) as f32 / 19.0 - 0.5, (k / 20) as f32 / 19.0 - 0.5);
                    for up in [0.3, 10.0, 50.0] {
                        let q = Vec3::new(x * 104.0, y * 124.0, p.height + up);
                        assert!(g.shape.eval(q) > 0.0, "{name} blocks the speaker");
                    }
                }
            }
        }
    }

    #[test]
    fn ranges_are_safe() {
        for style in styles() {
            let name = format!("{style:?}");
            let shape = flowing(style).build().unwrap();
            let b = shape.bounds();
            for i in 0..1000u32 {
                let u = |k: u32| (i.wrapping_mul(k) % 997) as f32 / 997.0;
                let at = b.min + b.size() * Vec3::new(u(211), u(463), u(701));
                let (lo, hi) = shape.bound_range(at);
                let free = lo.max(-hi) * 0.99;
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
                    assert_eq!(shape.eval(q) > 0.0, lo > 0.0, "{name}: {at} ± {free}");
                }
            }
        }
    }
}
