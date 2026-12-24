//! The sides of the cradle that holds the speaker.
//!
//! Each side is grown as one piece rather than from copies of an arm. First
//! it gets a skyline: a random outline with uneven peaks where the arms stand,
//! filled in between as [`End::cover`] asks. Then the style builds whatever
//! lies under that skyline its own way: a vein network for sinew, a drift of
//! holes for pores, layers that follow the whole skyline for strata and so on.
//!
//! [`End::cover`]: crate::ends::End::cover

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec2, Vec3};

use crate::dressing;
use crate::ends::{Layer, on_section, web};
use crate::generator::{Params, Style};
use crate::lattice::Pattern;
use crate::limbs::{Curl, Limb};
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sculpture::{Shape, Tilted, marks};
use crate::sdf::{Aabb, Node};

/// Furthest from the middle of a side that arms stand, on the square.
const CORNER: f32 = 0.86;
/// Points each side is described with.
const SAMPLES: usize = 49;

/// Where arms stand: the side's middle on the square, the direction along it,
/// and places along that. Both sides and the back, never the front.
type Row = (Vec2, Vec2, Vec<f32>);

fn rows(n: u32, place: f32, apart: impl Fn(Vec2, Vec2) -> f32) -> Vec<Row> {
    let back = match n {
        0 | 1 | 2 | 4 => n % 2,
        3 | 5 => 1,
        n => n - n / 3 * 2,
    };
    let side = (n - back) / 2;
    [
        (side, Vec2::NEG_X, Vec2::Y),
        (side, Vec2::X, Vec2::Y),
        (back, Vec2::Y, Vec2::X),
    ]
    .into_iter()
    .filter(|row| row.0 > 0)
    .map(|(n, from, along)| {
        // Moved to the middle, they still stand apart.
        let close = (apart(from, along) * (n - 1) as f32 * 0.5).min(CORNER);
        let half = CORNER + (close - CORNER) * place;
        let step = |k: u32| 2.0 * k as f32 / (n - 1).max(1) as f32 - 1.0;
        let places = if n == 1 {
            vec![0.0]
        } else {
            (0..n).map(|k| half * step(k)).collect()
        };
        (from, along, places)
    })
    .collect()
}

/// One place along a side.
#[derive(Clone, Copy)]
struct Post {
    /// Distance along the side, mm.
    w: f32,
    at: Vec2,
    /// Level direction away from the speaker.
    out: Vec2,
    /// Height of the skyline above the rim, mm. Zero where nothing stands.
    high: f32,
    /// How far in the form lies below the rim, mm.
    inset: f32,
}

/// One side: a sheet that stands on the rim and leans in towards the form
/// below it.
pub(crate) struct Panel {
    posts: Vec<Post>,
    /// Height of the rim, and how far below it the sheet starts.
    pub rim: f32,
    pub drop: f32,
    /// Tallest any side gets, and how far the top leans out.
    pub tall: f32,
    reach: f32,
    /// Half thickness of a typical part.
    pub thick: f32,
    /// Typical half width of a part.
    pub broad: f32,
    noise: Perlin,
}

impl Panel {
    pub(crate) fn length(&self) -> f32 {
        self.posts[SAMPLES - 1].w
    }

    fn post(&self, w: f32) -> Post {
        let k = self
            .posts
            .partition_point(|p| p.w < w)
            .clamp(1, SAMPLES - 1);
        let (a, b) = (self.posts[k - 1], self.posts[k]);
        let f = ((w - a.w) / (b.w - a.w).max(1e-6)).clamp(0.0, 1.0);
        Post {
            w,
            at: a.at.lerp(b.at, f),
            out: a.out.lerp(b.out, f).normalize_or(a.out),
            high: a.high + (b.high - a.high) * f,
            inset: a.inset + (b.inset - a.inset) * f,
        }
    }

    /// Top and bottom of the side at a place along it.
    pub(crate) fn top(&self, w: f32) -> f32 {
        self.rim + self.post(w).high
    }

    pub(crate) fn foot(&self, w: f32) -> f32 {
        self.rim - self.drop * (1.3 * self.post(w).high / self.tall).min(1.0)
    }

    /// Highest skyline between two places.
    pub(crate) fn peak(&self, a: f32, b: f32) -> f32 {
        (0..=6)
            .map(|k| self.top(a + (b - a) * k as f32 / 6.0))
            .fold(self.rim, f32::max)
    }

    /// How far the sheet stands out from the rim at a height.
    fn lean(&self, inset: f32, z: f32) -> f32 {
        if z < self.rim {
            -inset * ((self.rim - z) / self.drop.max(1e-3)).min(1.0).powf(1.4)
        } else {
            let u = (z - self.rim) / self.tall;
            self.reach * u * u
        }
    }

    /// A point in the world: along the side, up, and out from its middle.
    pub(crate) fn at(&self, w: f32, z: f32, out: f32) -> Vec3 {
        let p = self.post(w);
        (p.at + p.out * (self.lean(p.inset, z) + out)).extend(z)
    }

    pub(crate) fn across(&self, w: f32) -> Vec3 {
        let out = self.post(w).out;
        Vec3::new(-out.y, out.x, 0.0)
    }

    pub(crate) fn yaw(&self, w: f32) -> f32 {
        let out = self.post(w).out;
        out.y.atan2(out.x)
    }

    /// Smooth variation over the side, about -1 to 1, with features of `size`.
    pub(crate) fn vary(&self, w: f32, z: f32, size: f32) -> f32 {
        let q = Vec3::new(w, z, 17.3) / size;
        (self.noise.noise(q) * 1.6).clamp(-1.0, 1.0)
    }

    /// Stretches of the side that stand at a height.
    pub(crate) fn runs(&self, z: f32) -> Vec<(f32, f32)> {
        let up = |p: &Post| {
            if z >= self.rim {
                p.high > 0.0 && self.rim + p.high >= z
            } else {
                p.high > 0.0 && self.foot(p.w) <= z
            }
        };
        let mut out: Vec<(f32, f32)> = Vec::new();
        let mut open = false;
        for p in &self.posts {
            if up(p) {
                if open {
                    out.last_mut().expect("a run is open").1 = p.w;
                } else {
                    out.push((p.w, p.w));
                }
            }
            open = up(p);
        }
        out
    }

    /// Places where the skyline peaks: at least one in every run.
    pub(crate) fn peaks(&self) -> Vec<f32> {
        let h = |k: usize| self.posts[k].high;
        (0..SAMPLES)
            .filter(|&k| {
                h(k) > 0.0 && (k == 0 || h(k) > h(k - 1)) && (k == SAMPLES - 1 || h(k) >= h(k + 1))
            })
            .map(|k| self.posts[k].w)
            .collect()
    }

    /// Uneven places along the side, `gap` apart give or take, with one on
    /// every peak.
    pub(crate) fn stations(&self, gap: f32, r: &mut Rng) -> Vec<f32> {
        let mut out = self.peaks();
        for (a, b) in self.runs(self.rim) {
            let mut w = a + gap * r.range(0.1, 0.5);
            while w < b {
                if out.iter().all(|o| (o - w).abs() > gap * 0.45) {
                    out.push(w);
                }
                w += gap * r.range(0.55, 1.45);
            }
        }
        out.sort_by(f32::total_cmp);
        out
    }

    /// A bar through the given places, lying across the side.
    pub(crate) fn bar(&self, points: Vec<(Vec3, f32)>, aspect: Vec2, square: bool, w: f32) -> Node {
        Node::Limb(Box::new(Limb::facing(
            points,
            aspect,
            square,
            self.across(w),
        )))
    }

    /// An upright round bar at one place, from `a` to `b`.
    pub(crate) fn stem(&self, w: f32, (a, b): (f32, f32), radius: f32) -> Node {
        let n = 8;
        let points = (0..=n)
            .map(|k| {
                let u = k as f32 / n as f32;
                (self.at(w, a + (b - a) * u, 0.0), radius * (1.0 - 0.35 * u))
            })
            .collect();
        self.bar(points, Vec2::ONE, false, w)
    }

    /// Level bar following the side from `a` to `b`.
    pub(crate) fn rail(
        &self,
        (a, b): (f32, f32),
        z: f32,
        out: f32,
        radius: impl Fn(f32) -> f32,
    ) -> Vec<Vec4> {
        let (a, b) = if b - a < 4.0 {
            ((a + b) * 0.5 - 2.0, (a + b) * 0.5 + 2.0)
        } else {
            (a, b)
        };
        let n = ((b - a) / 4.0).ceil().clamp(1.0, 40.0) as usize;
        (0..=n)
            .map(|k| {
                let w = a + (b - a) * k as f32 / n as f32;
                (self.at(w, z, out), radius(w))
            })
            .collect()
    }
}

type Vec4 = (Vec3, f32);

/// What the sides need to know about where they stand.
pub(crate) struct Seat<'a> {
    pub p: &'a Params,
    pub form: &'a Node,
    /// Height of the middle of the rim, and of the form's last slice.
    pub rim: f32,
    pub slice: f32,
    /// How far out from the outline the sides stand.
    pub stand: f32,
    pub thick: f32,
    pub broad: f32,
}

/// Grow every side of the cradle.
pub(crate) fn grow(s: &Seat, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    for (k, panel) in panels(s, r).iter().enumerate() {
        let mut r = r.fork(k as u64 + 40);
        // A ledge along the rim that everything stands on.
        for run in panel.runs(panel.rim) {
            let ledge = panel.rail(run, panel.rim, -s.stand * 0.5, |_| panel.thick * 0.95);
            out.push(Node::Limb(Box::new(Limb::new(ledge, Vec2::ONE, false))));
        }
        out.extend(fill(s.p, panel, &mut r));
    }
    out
}

fn panels(s: &Seat, r: &mut Rng) -> Vec<Panel> {
    let section = &s.p.top;
    let f = &section.end;
    let gap = s.p.gap();
    let drop = (gap * 0.35).min(60.0) * f.blend;
    // Full height well before the plate has fully opened up.
    let tall = (f.rise * (f.blend * 2.0).min(1.0)).max(1.0);
    let pitch = s.broad * 1.6;
    let line = |from: Vec2, along: Vec2, t: f32| on_section(section, from + along * t, s.stand);
    let apart = |from: Vec2, along: Vec2| {
        let long = line(from, along, CORNER).distance(line(from, along, -CORNER));
        pitch * 2.0 * CORNER / long.max(1.0)
    };
    let layer = Layer::new(s.form, s.slice - drop);
    let mut out: Vec<Panel> = rows(f.limbs, f.place, apart)
        .into_iter()
        .map(|(from, along, places)| {
            let mut posts: Vec<Post> = Vec::with_capacity(SAMPLES);
            let place = |k: usize| (2.0 * k as f32 / (SAMPLES - 1) as f32 - 1.0) * 0.97;
            for k in 0..SAMPLES {
                let uv = from + along * place(k);
                let at = on_section(section, uv, s.stand);
                let out = (at - on_section(section, uv, 0.0)).normalize_or(Vec2::X);
                let root = layer.nearest(section.offset().lerp(at, 0.4));
                let inset = root.map_or(0.0, |q| (at - q.truncate()).dot(out));
                posts.push(Post {
                    w: posts.last().map_or(0.0, |p| p.w + p.at.distance(at)),
                    at,
                    out,
                    high: 0.0,
                    // Never flatter than can be printed.
                    inset: inset.clamp(0.0, drop * 1.4),
                });
            }
            for _ in 0..4 {
                let was: Vec<f32> = posts.iter().map(|p| p.inset).collect();
                for k in 0..SAMPLES {
                    let (a, b) = (was[k.saturating_sub(1)], was[(k + 1).min(SAMPLES - 1)]);
                    posts[k].inset = (a + was[k] * 2.0 + b) * 0.25;
                }
            }
            let mut panel = Panel {
                posts,
                rim: s.rim,
                drop,
                tall,
                reach: f.reach * f.blend,
                thick: s.thick,
                broad: s.broad,
                noise: Perlin::new(r.next_u64()),
            };
            let mains: Vec<f32> = places
                .iter()
                .map(|t| (t / 0.97 + 1.0) * 0.5 * panel.length())
                .collect();
            skyline(&mut panel, &mains, f.cover, r);
            panel
        })
        .collect();
    // The tallest is exactly as tall as asked for.
    let highest = out
        .iter()
        .flat_map(|p| p.posts.iter().map(|q| q.high))
        .fold(1e-3, f32::max);
    for q in out.iter_mut().flat_map(|p| &mut p.posts) {
        q.high *= tall / highest;
        // Slivers would only leave crumbs.
        if q.high < tall * 0.07 {
            q.high = 0.0;
        }
    }
    out
}

/// Random heights along a side: a lopsided peak for each arm, no two alike,
/// and uneven ground between them as `cover` goes up. Heights are 0 to 1.
fn skyline(panel: &mut Panel, mains: &[f32], cover: f32, r: &mut Rng) {
    struct Peak {
        w: f32,
        wide: [f32; 2],
        high: f32,
        blunt: f32,
    }
    let (long, broad) = (panel.length(), panel.broad);
    let edge = long * (1.0 - CORNER / 0.97) * 0.5;
    let mut peaks: Vec<Peak> = mains
        .iter()
        .map(|&w| {
            let shift = r.signed() * broad * 0.45;
            Peak {
                w: (w + shift).clamp(edge, long - edge),
                wide: [r.range(0.75, 1.9), r.range(0.75, 1.9)].map(|k| k * broad),
                high: r.range(0.55, 1.0),
                blunt: r.range(1.3, 3.2),
            }
        })
        .collect();
    // Smaller ones join in between.
    if cover > 0.0 {
        let gap = broad * 2.0;
        let mut w = edge + gap * r.range(0.0, 0.6);
        while w < long - edge {
            let far = mains.iter().map(|m| (m - w).abs()).fold(long, f32::min);
            let high = r.range(0.3, 0.95);
            let room = ((cover * (long * 0.5 + gap) - far) / gap).clamp(0.0, 1.0);
            if room > 0.15 {
                peaks.push(Peak {
                    w,
                    wide: [r.range(0.6, 1.8), r.range(0.6, 1.8)].map(|k| k * broad),
                    high: high * room,
                    blunt: r.range(1.2, 3.0),
                });
            }
            w += gap * r.range(0.4, 1.5);
        }
    }
    let ground: Vec<f32> = panel
        .posts
        .iter()
        .map(|p| 0.5 + 0.3 * panel.vary(p.w, 0.0, broad * 2.6))
        .collect();
    for (p, ground) in panel.posts.iter_mut().zip(ground) {
        let far = mains.iter().map(|m| (m - p.w).abs()).fold(long, f32::min);
        let mut high: f32 = 0.0;
        for q in &peaks {
            let x = (p.w - q.w) / q.wide[usize::from(p.w > q.w)];
            high = high.max(q.high * (1.0 - x.abs().powf(q.blunt)));
        }
        let near = (cover * (long * 0.5 + broad) - far) / broad;
        let ends = (p.w.min(long - p.w) / edge.max(1.0)).min(1.0);
        p.high = high.max(ground * near.clamp(0.0, 1.0) * ends).max(0.0);
    }
}

fn fill(p: &Params, s: &Panel, r: &mut Rng) -> Vec<Node> {
    match &p.style {
        Style::Strands(_) => veins(s, 0.5, 1.2, r),
        Style::Brutalist(b) => piers(s, b.chamfer, r),
        Style::Lattice(l) => match l.pattern {
            Pattern::Gyroid | Pattern::Schwarz => curls(s, l.pattern == Pattern::Schwarz, r),
            pattern => truss(s, pattern, l.thickness_top.min(l.thickness_bottom) * 0.5, r),
        },
        Style::Sculpture(a) => match a.shape {
            Shape::Sinew => veins(s, 0.8, 1.35, r),
            Shape::Blades => leaves(s, a.thickness, r),
            Shape::Pores => pores(s, a.thickness, r),
            Shape::Sweeps => swept(s, a.detail, r),
            Shape::Ribs => fins(s, a.thickness, r),
            Shape::Carved => boards(s, a.detail, r),
            Shape::Stacked => blocks(s, a.detail, r),
            Shape::Strata => layers(s, a.thickness, r),
            _ => dressing::side(s, a, r),
        },
    }
}

/// A network of veins under the skyline, coarse and fine by turns. `stretch`
/// below 1 draws it out upwards.
pub(crate) fn veins(s: &Panel, stretch: f32, size: f32, r: &mut Rng) -> Vec<Node> {
    // (place along, height); those on the rim come first.
    let mut points: Vec<Vec2> = s
        .stations(s.broad * 1.5, r)
        .into_iter()
        .map(|w| Vec2::new(w, s.rim))
        .collect();
    // A tapering limb swings up to every peak; the veins hang between them.
    let mut limbs = Vec::new();
    for tip in s.peaks() {
        let high = s.post(tip).high;
        let foot = (tip + r.signed() * s.broad * 1.7).clamp(0.0, s.length());
        let (lo, hi) = (s.foot(tip), s.top(tip));
        let (sway, out) = (r.signed() * s.broad * 0.8, r.range(0.0, 1.0) * s.thick);
        let full = s.thick * size * r.range(0.85, 1.2) * (0.6 + 0.4 * high / s.tall);
        let line = |u: f32| {
            let ease = u * u * (3.0 - 2.0 * u);
            let w = foot + (tip - foot) * ease + sway * (PI * u).sin();
            Vec2::new(w.clamp(0.0, s.length()), lo + (hi - lo) * u)
        };
        let bar = (0..=16)
            .map(|k| {
                let u = k as f32 / 16.0;
                let q = line(u);
                (
                    s.at(q.x, q.y, out * (PI * u).sin()),
                    full * (1.0 - 0.55 * u * u),
                )
            })
            .collect();
        limbs.push(Node::Limb(Box::new(Limb::new(bar, Vec2::ONE, false))));
        // Some split part of the way up.
        let rim = (s.rim - lo) / (hi - lo).max(1.0);
        if r.f32() < 0.6 && high > s.broad {
            let from = rim + (1.0 - rim) * r.range(0.25, 0.5);
            let a = line(from);
            let way = r.signed().signum();
            let end = a.x + way * s.broad * r.range(0.6, 1.5);
            let b = Vec2::new(
                end.clamp(0.0, s.length()),
                a.y + (hi - a.y) * r.range(0.4, 0.85),
            );
            let start = full * (1.0 - 0.55 * from * from) * 0.85;
            let bar = (0..=10)
                .map(|k| {
                    let u = k as f32 / 10.0;
                    // Swings out, then up.
                    let q = Vec2::new(
                        a.x + (b.x - a.x) * (PI * 0.5 * u).sin(),
                        a.y + (b.y - a.y) * u,
                    );
                    let out = out * (PI * from).sin();
                    (s.at(q.x, q.y, out), start * (1.0 - 0.45 * u))
                })
                .collect();
            limbs.push(Node::Limb(Box::new(Limb::new(bar, Vec2::ONE, false))));
        }
        points.extend([0.35, 0.68].map(|u| line(rim + (1.0 - rim) * u)));
    }
    let rooted = points.len();
    let flat = |q: Vec2| Vec2::new(q.x, q.y * stretch);
    let free = |points: &[Vec2], q: Vec2, room: f32| {
        points.iter().all(|o| flat(*o).distance(flat(q)) > room)
    };
    for w in s.peaks() {
        points.push(Vec2::new(w, s.foot(w)));
    }
    for k in 0..500 {
        if points.len() > 70 {
            break;
        }
        let w = r.range(0.0, s.length());
        let (lo, hi) = (s.foot(w), s.top(w));
        // First along the skyline, to trace it; then anywhere under it.
        let u = if k < 60 { 0.8 } else { 0.8 * r.f32() };
        let q = Vec2::new(w, lo + (hi - lo) * u);
        let room = s.broad * 0.92 * (1.0 + 0.5 * s.vary(q.x, q.y, s.broad * 3.0));
        if hi - s.rim > s.thick && (q.y - s.rim).abs() > s.thick && free(&points, q, room) {
            points.push(q);
        }
    }
    let nodes: Vec<(Vec2, usize)> = points
        .iter()
        .enumerate()
        .map(|(i, q)| (flat(*q), i))
        .collect();
    let inside = |q: Vec2| {
        let slack = s.thick;
        q.y < s.top(q.x) + slack && q.y > s.foot(q.x) - slack && s.post(q.x).high > 0.0
    };
    let mut bars: Vec<(usize, usize)> = web(&nodes)
        .into_iter()
        .filter(|&(a, b)| {
            (1..4).all(|k| inside(points[a].lerp(points[b], k as f32 / 4.0)))
                // The ledge already runs along the rim.
                && !(points[a].y == s.rim && points[b].y == s.rim)
        })
        .collect();
    // Veins that lead nowhere are left out.
    loop {
        let mut met = vec![0; points.len()];
        for &(a, b) in &bars {
            met[a] += 1;
            met[b] += 1;
        }
        let before = bars.len();
        bars.retain(|&(a, b)| [a, b].iter().all(|k| *k < rooted || met[*k] > 1));
        if bars.len() == before {
            break;
        }
    }
    let used: Vec<bool> = (0..points.len())
        .map(|k| bars.iter().any(|&(a, b)| a == k || b == k))
        .collect();
    // Anything cut off gets a vein of its own down (or up) to the rim.
    let mut root: Vec<usize> = (0..points.len()).collect();
    fn find(root: &[usize], mut i: usize) -> usize {
        while root[i] != i {
            i = root[i];
        }
        i
    }
    for &(a, b) in &bars {
        let (a, b) = (find(&root, a), find(&root, b));
        // The lowest number leads, so anything on the rim does.
        root[a.max(b)] = a.min(b);
    }
    for i in (rooted..points.len()).filter(|i| used[*i]) {
        let a = find(&root, i);
        if a >= rooted {
            let near = (0..rooted).min_by(|x, y| {
                let d = |k: usize| (points[k].x - points[i].x).abs();
                d(*x).total_cmp(&d(*y))
            });
            if let Some(b) = near {
                bars.push((i, b));
                root[a] = find(&root, b);
            }
        }
    }
    let radius: Vec<f32> = points
        .iter()
        .map(|q| {
            let up = ((q.y - s.rim) / s.tall).clamp(0.0, 1.0);
            s.thick * size * (0.7 - 0.3 * up) * r.range(0.72, 1.25)
        })
        .collect();
    limbs.extend(bars.into_iter().map(|(a, b)| {
        let (qa, qb) = (points[a], points[b]);
        let side = (qb - qa).perp() * 0.13 * r.signed();
        let out = s.thick * 0.7 * r.signed();
        let slim = r.range(0.6, 0.95);
        let line = (0..=6)
            .map(|k| {
                let u = k as f32 / 6.0;
                let bow = (PI * u).sin();
                let q = qa.lerp(qb, u) + side * bow;
                let thin = 1.0 - (1.0 - slim) * bow;
                let radius = (radius[a] + (radius[b] - radius[a]) * u) * thin;
                (s.at(q.x, q.y, out * bow), radius)
            })
            .collect();
        Node::Limb(Box::new(Limb::new(line, Vec2::ONE, false)))
    }));
    // Joined gently among themselves, or every junction swells into a knob.
    vec![Node::smooth_union(limbs, 4.0)]
}

/// The form's lattice, its cells stretched unevenly, up to the skyline.
fn truss(s: &Panel, pattern: Pattern, radius: f32, r: &mut Rng) -> Vec<Node> {
    let radius = radius.min(s.thick).max(1.8);
    let cell = s.broad * 1.05;
    let mut out = Vec::new();
    let mut rows = vec![s.rim];
    while rows[rows.len() - 1] < s.rim + s.tall {
        rows.push(rows[rows.len() - 1] + cell * r.range(0.75, 1.5));
    }
    let above = rows.len();
    let mut z = s.rim;
    while z > s.rim - s.drop {
        z -= cell * r.range(0.75, 1.4);
        rows.push(z.max(s.rim - s.drop));
    }
    rows.sort_by(f32::total_cmp);
    let base = rows.len() - above;
    for (a, b) in s.runs(s.rim) {
        let mut lines = vec![a];
        while lines[lines.len() - 1] < b - cell * 0.5 {
            let w = lines[lines.len() - 1] + cell * r.range(0.6, 1.45);
            lines.push(w.min(b));
        }
        if lines.len() == 1 {
            lines.push(b.max(a + 2.0));
        }
        // Each crossing strays a little from the grid.
        let mut stray = |i: usize, k: usize| {
            let edge = i == 0 || i == lines.len() - 1;
            let w = lines[i] + if edge { 0.0 } else { cell * 0.2 * r.signed() };
            let z = rows[k]
                + if k == base {
                    0.0
                } else {
                    cell * 0.2 * r.signed()
                };
            Vec2::new(w, z)
        };
        let nodes: Vec<Vec<Vec2>> = (0..lines.len())
            .map(|i| (0..rows.len()).map(|k| stray(i, k)).collect())
            .collect();
        let mut add = |a: Vec2, b: Vec2| {
            out.push(Node::Capsule {
                a: s.at(a.x, a.y, 0.0),
                b: s.at(b.x, b.y, 0.0),
                ra: radius,
                rb: radius,
            });
        };
        for i in 0..lines.len() - 1 {
            let (w0, w1) = (lines[i], lines[i + 1]);
            let peak = s.peak(w0, w1);
            let ground = s.foot(w0).min(s.foot(w1));
            let full = |k: usize| {
                if k >= base {
                    rows[k + 1] <= peak
                } else {
                    rows[k] >= ground - cell * 0.4
                }
            };
            let mut last = base;
            for k in (0..rows.len() - 1).filter(|k| full(*k)) {
                last = last.max(k + 1);
                let (l0, r0, l1, r1) = (
                    nodes[i][k],
                    nodes[i + 1][k],
                    nodes[i][k + 1],
                    nodes[i + 1][k + 1],
                );
                let odd = (i + k) % 2 == 1;
                match pattern {
                    Pattern::Cubic => {
                        add(l0, l1);
                        add(r0, r1);
                        add(l0, r0);
                        add(l1, r1);
                    }
                    Pattern::Octet => {
                        add(l0, l1);
                        add(r0, r1);
                        add(l0, r0);
                        add(l1, r1);
                        if odd { add(l0, r1) } else { add(r0, l1) }
                    }
                    _ => {
                        let c = (l0 + r0 + l1 + r1) * 0.25;
                        [l0, r0, l1, r1].into_iter().for_each(|q| add(q, c));
                    }
                }
            }
            // A last point where the skyline sticks up past whole cells.
            let (l, r) = (nodes[i][last], nodes[i + 1][last]);
            if peak - rows[last] > radius {
                let w = (0..=6)
                    .map(|k| w0 + (w1 - w0) * k as f32 / 6.0)
                    .max_by(|a, b| s.top(*a).total_cmp(&s.top(*b)))
                    .unwrap_or(w0);
                let tip = Vec2::new(w, peak);
                add(l, tip);
                add(r, tip);
            }
            add(l, r);
        }
    }
    out
}

/// A sheet in the shape of the side.
pub(crate) fn sheet(s: &Panel, half: f32, sway: f32) -> Vec<Node> {
    let mut out = Vec::new();
    for (a, b) in s.runs(s.rim) {
        let n = (((b - a) / 3.0).ceil() as usize).max(2);
        let w = |k: usize| a + (b - a) * k as f32 / n as f32;
        let mut outline: Vec<Vec2> = (0..=n).map(|k| Vec2::new(w(k), s.top(w(k)))).collect();
        outline.extend(
            (0..=n)
                .rev()
                .map(|k| Vec2::new(w(k), s.foot(w(k)) - s.thick)),
        );
        let steep = s
            .posts
            .iter()
            .map(|p| p.inset * 1.4 / s.drop.max(1.0))
            .fold(2.0 * s.reach / s.tall, f32::max);
        let far = s.posts.iter().map(|p| p.inset).fold(s.reach, f32::max) + sway;
        let bounds = outline.iter().fold(Aabb::EMPTY, |b, q| {
            let p = s.at(q.x, q.y, 0.0);
            b.union(Aabb::new(p, p).expand(half + sway + 1.0))
        });
        out.push(Node::Flank(Box::new(Flank {
            line: s.posts.iter().map(|p| (p.at, p.w, p.inset)).collect(),
            facing: s.posts[SAMPLES / 2].out,
            outline,
            rim: s.rim,
            drop: s.drop.max(1e-3),
            tall: s.tall,
            reach: s.reach,
            half,
            sway,
            size: s.broad * 1.8,
            noise: s.noise.clone(),
            steep: (1.0 + (steep + sway * 3.0 / (s.broad * 1.8)).powi(2)).sqrt(),
            far,
            bounds,
        })));
    }
    out
}

/// A skin with holes of all sizes packed into it.
fn pores(s: &Panel, wall: f32, r: &mut Rng) -> Vec<Node> {
    let half = (wall * 0.55).min(s.thick);
    let mut holes: Vec<(Vec2, f32)> = Vec::new();
    let web = wall * 0.5;
    // Big ones first, then smaller and smaller ones in what is left.
    for k in 0..900 {
        let big = 1.6 - 1.25 * k as f32 / 900.0;
        let size = wall * big * r.range(0.75, 1.15);
        let w = r.range(0.0, s.length());
        let q = Vec2::new(w, r.range(s.rim - s.drop, s.rim + s.tall));
        let room = (0..8).all(|i| {
            let e = q + Vec2::from_angle(TAU * i as f32 / 8.0) * (size + web);
            let on = (0.0..=s.length()).contains(&e.x) && s.post(e.x).high > 0.0;
            on && e.y < s.top(e.x) && e.y > s.foot(e.x)
        });
        // Keep clear of the ledge, which would show through.
        let rim = (q.y - s.rim).abs() > size + s.thick * 0.6;
        let apart = holes
            .iter()
            .all(|(o, b)| o.distance(q) > b + size + web * 0.8);
        if room && rim && apart {
            holes.push((q, size));
        }
    }
    let holes: Vec<Node> = holes
        .into_iter()
        .map(|(q, size)| Node::Capsule {
            a: s.at(q.x, q.y, -half * 3.0),
            b: s.at(q.x, q.y, half * 3.0),
            ra: size,
            rb: size,
        })
        .collect();
    let skin = Node::union(sheet(s, half, 1.0));
    if holes.is_empty() {
        vec![skin]
    } else {
        vec![Node::subtract(skin, Node::union(holes))]
    }
}

/// A rippling wall with contour lines.
fn swept(s: &Panel, detail: f32, r: &mut Rng) -> Vec<Node> {
    let along = Vec3::new(0.3 * r.signed(), 0.3 * r.signed(), 1.0).normalize();
    let body = Node::union(sheet(s, s.thick * 0.75, s.thick * 0.9));
    vec![marks(body, along, 7.0, 0.5 + 0.9 * detail, 0.0, false, r)]
}

/// The same curving sheet as the form, cut to the skyline.
fn curls(s: &Panel, schwarz: bool, r: &mut Rng) -> Vec<Node> {
    let mut out: Vec<Node> = sheet(s, s.thick * 1.5, s.thick * 0.6)
        .into_iter()
        .map(|body| {
            let wave = Vec3::new(r.range(0.0, TAU), r.range(0.0, TAU), r.range(0.0, TAU));
            Node::Curl(Box::new(Curl::new(
                body,
                s.broad * r.range(1.9, 2.5),
                s.thick * 0.6,
                wave,
                schwarz,
            )))
        })
        .collect();
    // Slim veins, so no scrap of sheet is left on its own.
    out.extend(veins(s, 0.8, 0.62, r));
    out
}

/// Thin upright fins whose ends draw the skyline.
fn fins(s: &Panel, thickness: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    let size = s.broad * 2.2;
    for (a, b) in s.runs(s.rim) {
        let mut w = a + thickness * 0.5;
        while w <= b.max(a + thickness) {
            let (lo, hi) = (s.foot(w), s.top(w));
            let deep = s.thick * (1.55 + 0.75 * s.vary(w, 0.0, size));
            let thin = (thickness * 0.5 / deep).clamp(0.15, 0.6);
            let line = (0..=10)
                .map(|k| {
                    let u = k as f32 / 10.0;
                    let z = lo + (hi - lo) * u;
                    // Edges ripple outwards, a little differently on each fin.
                    let wave = s.vary(w * 0.8, z, size) * s.thick * 0.7;
                    let up = ((z - s.rim) / (hi - s.rim).max(1.0)).clamp(0.0, 1.0);
                    (s.at(w, z, wave), deep * (1.0 - 0.45 * up * up))
                })
                .collect();
            out.push(s.bar(line, Vec2::new(thin, 1.0), true, w));
            w += thickness * (1.95 + 0.6 * s.vary(w, 90.0, size));
        }
        // Thin shelves thread through them, each over its own stretch.
        for _ in 0..((b - a) / s.broad).ceil() as usize + 1 {
            let c = r.range(a, b);
            let z = s.rim + s.post(c).high * r.range(0.15, 0.8);
            let half = s.broad * r.range(0.5, 1.6);
            for (from, to) in s.runs(z) {
                let (from, to) = (from.max(c - half), to.min(c + half));
                if to - from > thickness {
                    let rail = s.rail((from, to), z, 0.0, |_| thickness * 0.42);
                    out.push(Node::Limb(Box::new(Limb::new(rail, Vec2::ONE, false))));
                }
            }
        }
    }
    // Every peak gets a fin of its own.
    for w in s.peaks() {
        let line = vec![
            (s.at(w, s.rim, 0.0), s.thick * 1.6),
            (s.at(w, s.top(w), 0.0), s.thick),
        ];
        let thin = (thickness * 0.5 / (s.thick * 1.6)).clamp(0.15, 0.6);
        out.push(s.bar(line, Vec2::new(thin, 1.0), true, w));
    }
    out
}

/// Leaves of all sizes that branch from one another.
fn leaves(s: &Panel, thickness: f32, r: &mut Rng) -> Vec<Node> {
    struct Leaf {
        from: Vec2,
        long: f32,
        lean: f32,
        age: u32,
        out: f32,
    }
    let mut todo: Vec<Leaf> = Vec::new();
    let peaks = s.peaks();
    for w in s.stations(s.broad * 0.95, r) {
        let high = s.post(w).high;
        if high < 4.0 {
            continue;
        }
        let from = Vec2::new(w, s.rim - (s.rim - s.foot(w)) * r.range(0.3, 1.0));
        // One leaf on each peak reaches all the way up.
        let (part, lean) = if peaks.contains(&w) {
            (1.0, 0.1 * r.signed())
        } else {
            let lean = 0.55 * s.vary(w, 40.0, s.broad * 2.5) + 0.2 * r.signed();
            (r.range(0.55, 1.0), lean)
        };
        todo.push(Leaf {
            from,
            long: s.rim + high * part - from.y,
            lean,
            age: 0,
            out: 0.0,
        });
    }
    let mut out = Vec::new();
    // Stems hold every leaf's root to the rim.
    for l in &todo {
        out.push(s.stem(l.from.x, (l.from.y, s.rim + 2.0), s.thick * 0.7));
    }
    while let Some(l) = todo.pop() {
        let wide = (l.long * r.range(0.24, 0.42)).clamp(4.0, s.broad * 1.3);
        let curl = l.long * r.range(0.05, 0.28);
        let bend = r.signed() * 0.3;
        let at = |u: f32| {
            let lean = l.lean + bend * u;
            Vec2::new(
                (l.from.x + l.long * u * lean.sin()).clamp(0.0, s.length()),
                l.from.y + l.long * u * lean.cos(),
            )
        };
        let flat = (thickness * 0.75 / wide).clamp(0.16, 0.6);
        let line = (0..=11)
            .map(|k| {
                let u = k as f32 / 11.0;
                let q = at(u);
                let full = (PI * (0.13 + 0.82 * u)).sin().powf(0.8);
                (s.at(q.x, q.y, l.out + curl * u * u), wide * full)
            })
            .collect();
        out.push(s.bar(line, Vec2::new(1.0, flat), false, l.from.x));
        if l.age >= 2 || out.len() > 90 {
            continue;
        }
        for way in [-1.0, 1.0] {
            let u = r.range(0.3, 0.62);
            let from = at(u);
            let room = s.top(from.x) - from.y;
            if r.f32() < 0.62 && room > 9.0 {
                todo.push(Leaf {
                    from,
                    long: room.min(l.long) * r.range(0.6, 0.95),
                    lean: l.lean + way * r.range(0.25, 0.75),
                    age: l.age + 1,
                    out: l.out + curl * u * u,
                });
            }
        }
    }
    out
}

/// A box standing in the side, sized (out, along, up).
fn slab(s: &Panel, w: f32, z: (f32, f32), out: f32, half: Vec2, chamfer: f32) -> Node {
    let half = half.extend((z.1 - z.0) * 0.5);
    let mid = (z.0 + z.1) * 0.5;
    Node::Cuboid {
        center: s.at(w, mid, out),
        half,
        rotation: s.yaw(w),
        chamfer: chamfer.min(half.min_element() * 0.4),
    }
}

/// Steps from the form out to the rim under a column.
fn corbel(s: &Panel, w: f32, half: Vec2, chamfer: f32, n: usize, out: &mut Vec<Node>) {
    let lo = s.foot(w);
    for k in 0..n {
        let f = |k: usize| lo + (s.rim - lo) * k as f32 / n as f32;
        let (a, b) = (f(k), f(k + 1));
        let run = s
            .at(w, a, 0.0)
            .truncate()
            .distance(s.at(w, b, 0.0).truncate());
        let half = half + Vec2::new(run * 0.5, 0.0);
        out.push(slab(s, w, (a - 0.5, b + 1.0), 0.0, half, chamfer));
    }
}

/// Piers of all widths, with slabs and boxes pushed through them.
pub(crate) fn piers(s: &Panel, chamfer: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    let mut stood: Vec<(f32, f32, f32)> = Vec::new();
    for (a, b) in s.runs(s.rim) {
        let mut w = a;
        while w < b - 1.0 {
            let wide = (s.broad * r.range(0.3, 1.25)).min((b - w).max(5.0));
            let c = w + wide * 0.5;
            let hi = s.peak(w, w + wide);
            let deep = s.thick * r.range(0.7, 1.35);
            let half = Vec2::new(deep, wide * 0.5);
            out.push(slab(s, c, (s.rim - 1.0, hi), deep - s.thick, half, chamfer));
            corbel(
                s,
                c,
                half,
                chamfer,
                1 + (r.next_u64() % 3) as usize,
                &mut out,
            );
            stood.push((c, wide, hi));
            // Sometimes hard against the next one, sometimes well apart.
            w += wide + (s.broad * r.range(-0.5, 0.6)).max(-0.4);
        }
    }
    for _ in 0..stood.len().div_ceil(2) {
        let (c, wide, hi) = stood[(r.next_u64() % stood.len() as u64) as usize];
        let z = s.rim + (hi - s.rim) * r.range(0.12, 0.85);
        let (thin, long) = if r.f32() < 0.6 {
            (r.range(1.6, 3.2), s.broad * r.range(0.5, 1.5))
        } else {
            (s.broad * r.range(0.2, 0.5), wide * r.range(0.6, 0.9))
        };
        let shift = r.signed() * long * 0.5;
        let half = Vec2::new(s.thick * r.range(1.0, 1.7), long);
        let (lo, hi) = ((z - thin).max(s.rim), z + thin);
        let c = (c + shift).clamp(0.0, s.length());
        out.push(slab(s, c, (lo, hi), s.thick * 0.4, half, chamfer));
    }
    out
}

/// Boarded columns of all widths, each stepping in and out as it rises.
fn boards(s: &Panel, detail: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    for (a, b) in s.runs(s.rim) {
        let mut w = a;
        while w < b - 1.0 {
            let wide = (s.broad * r.range(0.25, 0.95)).min((b - w).max(4.0));
            let c = w + wide * 0.5;
            let hi = s.peak(w, w + wide);
            // Heights land on whole boards.
            let tall = (((hi - s.rim) / 7.0).round().max(1.0) * 7.0).min(s.tall);
            let mut deep = s.thick * r.range(0.8, 1.7);
            let half = |deep: f32| Vec2::new(deep, wide * 0.5 + 0.4);
            corbel(s, c, half(deep), 0.6, 4, &mut out);
            let mut z = 0.0;
            while z < tall {
                let step = (r.range(1.0, 5.0).floor() * 7.0).min(tall - z);
                let (lo, up) = (s.rim + z - 0.5, s.rim + z + step);
                out.push(slab(s, c, (lo, up), deep - s.thick, half(deep), 0.6));
                deep = (deep * r.range(0.6, 1.25)).clamp(s.thick * 0.6, s.thick * 1.8);
                z += step;
            }
            w += wide;
        }
    }
    let body = Node::union(out);
    vec![marks(body, Vec3::Z, 7.0, 0.5 + 0.5 * detail, 1.5, true, r)]
}

/// Blocks of all sizes, piled up at all angles.
fn blocks(s: &Panel, detail: f32, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    for start in s.stations(s.broad * 1.05, r) {
        let hi = s.top(start);
        let mut w = start;
        let mut z = s.foot(start);
        let mut core = vec![(s.at(w, z, 0.0), s.thick * 0.6)];
        while z < hi - 1.0 {
            let up = r.range(3.5, 13.0).min((hi - z).max(3.0) * 0.5);
            let wide = s.broad * r.range(0.3, 0.95);
            let mid = z + up;
            let half = Vec3::new(s.thick * r.range(0.8, 1.5), wide, up * 1.12);
            // Big blocks lie flatter.
            let tip = 0.4 * r.signed() * (1.0 - 0.5 * wide / s.broad);
            let turn = Quat::from_rotation_z(s.yaw(w) + r.signed() * 0.35)
                * Quat::from_rotation_x(tip)
                * Quat::from_rotation_y(r.signed() * 0.18);
            let block = Node::Cuboid {
                center: Vec3::ZERO,
                half,
                rotation: 0.0,
                chamfer: 0.8,
            };
            let axis = if r.f32() < 0.5 { 2 } else { 1 };
            let lines = (2.0 * half[axis] / r.range(6.0, 10.0)).round().max(1.0);
            let block = marks(
                block,
                Vec3::AXES[axis],
                2.0 * half[axis] / lines,
                0.5 + 0.5 * detail,
                -half[axis],
                true,
                r,
            );
            let c = s.at(w, mid, s.thick * 0.3 * r.signed());
            out.push(Node::Tilted(Box::new(Tilted::new(block, c, turn))));
            core.push((c, s.thick * 0.6));
            z += up * 2.0;
            w = (w + wide * 0.55 * r.signed()).clamp(0.0, s.length());
        }
        // Through every block, so none can come loose.
        if core.len() > 1 {
            // And down through the ledge.
            out.push(s.stem(start, (s.foot(start), s.rim + 2.0), s.thick * 0.7));
            out.push(s.bar(core, Vec2::ONE, true, start));
        }
    }
    out
}

/// Level layers that follow the whole skyline, like lines on a map.
fn layers(s: &Panel, thickness: f32, r: &mut Rng) -> Vec<Node> {
    let mut out: Vec<Node> = s
        .peaks()
        .into_iter()
        .map(|w| s.stem(w, (s.foot(w), s.top(w) - 1.0), s.thick * 0.8))
        .collect();
    let pitch = thickness * 1.55;
    let from = -(s.drop / pitch).floor() as i32;
    let to = (s.tall / pitch).ceil() as i32;
    let size = s.broad * 2.0;
    for k in from..=to {
        let z = (s.rim + k as f32 * pitch).min(s.rim + s.tall - thickness * 0.3);
        // Each layer slides out or back a little as a whole.
        let slide = s.thick * 0.35 * r.signed();
        for (a, b) in s.runs(z) {
            let radius = |w: f32| {
                // Layers further apart in height share less of their shape.
                let wave = s.vary(w, z * 2.2, size);
                let edge = ((w - a).min(b - w) / s.thick).clamp(0.0, 1.0);
                s.thick * (1.15 + 0.6 * wave) * (0.7 + 0.3 * edge)
            };
            let flat = (pitch * 0.36 / (s.thick * 1.15)).min(1.0);
            let rail = s.rail((a, b), z, slide, radius);
            out.push(Node::Limb(Box::new(Limb::new(
                rail,
                Vec2::new(1.0, flat),
                false,
            ))));
        }
    }
    out
}

/// A curved, rippling sheet standing on the rim, cut to an outline.
#[derive(Clone, Debug)]
pub struct Flank {
    /// Points along the rim: position, distance along, and lean below.
    line: Vec<(Vec2, f32, f32)>,
    /// Roughly away from the speaker.
    facing: Vec2,
    /// Closed outline in (distance along, height).
    outline: Vec<Vec2>,
    rim: f32,
    drop: f32,
    tall: f32,
    reach: f32,
    half: f32,
    /// How far the sheet ripples in and out, and over what distance.
    sway: f32,
    size: f32,
    noise: Perlin,
    /// Fastest the distance to the sheet can change.
    steep: f32,
    /// Furthest the sheet gets from the line.
    far: f32,
    bounds: Aabb,
}

impl Flank {
    /// Signed distance out from the line, distance along it, and lean there.
    fn project(&self, q: Vec2) -> (f32, f32, f32) {
        let mut best = (f32::INFINITY, 0.0, 0.0, 0.0);
        for l in self.line.windows(2) {
            let ((a, wa, ia), (b, wb, ib)) = (l[0], l[1]);
            let (v, e) = (q - a, b - a);
            let t = (v.dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
            let off = v - e * t;
            let far = off.length_squared();
            if far < best.0 {
                let mut out = e.perp();
                if out.dot(self.facing) < 0.0 {
                    out = -out;
                }
                best = (far, off.dot(out), wa + (wb - wa) * t, ia + (ib - ia) * t);
            }
        }
        (best.0.sqrt().copysign(best.1), best.2, best.3)
    }

    fn cut(&self, q: Vec2) -> f32 {
        let n = self.outline.len();
        let mut near = f32::INFINITY;
        let mut inside = false;
        for i in 0..n {
            let (a, b) = (self.outline[i], self.outline[(i + 1) % n]);
            let (v, e) = (q - a, b - a);
            let t = (v.dot(e) / e.length_squared().max(1e-9)).clamp(0.0, 1.0);
            near = near.min((v - e * t).length_squared());
            if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * e.x {
                inside = !inside;
            }
        }
        if inside { -near.sqrt() } else { near.sqrt() }
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let (d, w, inset) = self.project(p.truncate());
        let lean = if p.z < self.rim {
            -inset * ((self.rim - p.z) / self.drop).min(1.0).powf(1.4)
        } else {
            let u = ((p.z - self.rim) / self.tall).min(1.0);
            self.reach * u * u
        };
        let ripple = self.sway * self.noise.noise(Vec3::new(w, p.z, 5.1) / self.size);
        let sheet = ((d - lean - ripple).abs() - self.half) / self.steep;
        // Too far out for the outline to matter.
        if sheet > 14.0 {
            return sheet;
        }
        let cut = self.cut(Vec2::new(w, p.z));
        // Rounded edges.
        let k = self.half * 0.8;
        let h = (k - (sheet - cut).abs()).max(0.0) / k;
        sheet.max(cut) + h * h * k * 0.25
    }

    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval(p);
        let q = p.clamp(self.bounds.min, self.bounds.max);
        let (off, _, _) = self.project(p.truncate());
        // What holds wherever along the sheet the nearest point turns out to be.
        let sure = (off.abs() - self.far - self.half).max(p.distance(q));
        let near = if d > 0.0 { d.min(8.0) } else { d };
        // Nothing useful is known the other way: cuts jump where the sheet bends.
        (sure.max(near / self.steep), 1e6)
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}
