//! Sculpted shapes that borrow from geology, cloth and bone: crystals, basalt
//! columns, broken blocks, piled stones, folds, foam and so on.
//!
//! They share the settings in [`Sculpture`] with the shapes in
//! [`crate::sculpture`]. All of them are built around an upright axis at the
//! origin and then moved onto the bottom plate.

use std::f32::consts::{FRAC_PI_4, PI, TAU};

use glam::{Quat, Vec2, Vec3};

use crate::generator::Params;
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sculpture::{
    BITE, Sculpture, Shape, Site, Tilted, Tube, grain, lerp, marks, smoothstep,
};
use crate::sdf::Node;
use crate::section::Profile;
use crate::solids::{Band, Facets, Foam, Gem, Lathe, Rough, Stone, crystal, held, mesh_rows};

/// How far shapes run on past the space between the plates before they are
/// trimmed, so that nothing thins out right at a plate.
const OVER: f32 = 4.0;

/// The space between the plates, seen from the bottom plate's own axis.
struct Ground {
    bottom: Profile,
    top: Profile,
    /// How far the top plate is turned relative to the bottom one.
    turn: f32,
    z0: f32,
    z1: f32,
    /// Radius of the largest upright cylinder that fits.
    small: f32,
    site: Site,
}

impl Ground {
    fn new(p: &Params) -> Self {
        let site = Site::upright(p);
        Self {
            bottom: p.bottom.profile.clone(),
            top: p.top.profile.clone(),
            turn: p.top.rotation() - p.bottom.rotation(),
            z0: site.z0,
            z1: site.z1,
            small: p.bottom.profile.inradius().min(p.top.profile.inradius()),
            site,
        }
    }

    fn span(&self) -> f32 {
        self.z1 - self.z0
    }

    fn mid(&self) -> f32 {
        (self.z0 + self.z1) * 0.5
    }

    fn t(&self, z: f32) -> f32 {
        ((z - self.z0) / self.span()).clamp(0.0, 1.0)
    }

    /// Distance from the axis to the edge of the space, towards `az`.
    fn reach(&self, az: f32, z: f32) -> f32 {
        lerp(
            self.bottom.radius_at(az),
            self.top.radius_at(az - self.turn),
            self.t(z),
        )
    }

    /// The same without long corners.
    fn soft(&self, az: f32, z: f32) -> f32 {
        self.reach(az, z).min(self.small * 1.22)
    }

    /// Distance outside the edge of the space at a height.
    fn outside(&self, q: Vec2, z: f32) -> f32 {
        let low = self.bottom.sdf(q);
        let high = self.top.sdf(Vec2::from_angle(-self.turn).rotate(q));
        lerp(low, high, self.t(z))
    }

    fn heights(&self) -> (f32, f32) {
        (self.z0 - OVER, self.z1 + OVER)
    }

    /// Planes around a block that fills `size` of the space, sides first.
    fn block(&self, size: f32) -> Vec<(Vec3, f32)> {
        let sides: Vec<f32> = match self.bottom {
            Profile::Rect { .. } => (0..4).map(|i| i as f32 * PI / 2.0).collect(),
            Profile::Polygon { sides, .. } => (0..sides.max(3))
                .map(|i| (i as f32 + 0.5) * TAU / sides.max(3) as f32)
                .collect(),
            Profile::Circle { .. } => (0..14).map(|i| i as f32 * TAU / 14.0).collect(),
        };
        let span = self.span();
        let mut out: Vec<(Vec3, f32)> = sides
            .into_iter()
            .map(|az| {
                let (low, high) = (
                    self.reach(az, self.z0) * size,
                    self.reach(az, self.z1) * size,
                );
                let dir = Vec2::from_angle(az);
                let n = (dir * span).extend(low - high).normalize();
                (n, n.dot((dir * low).extend(self.z0)))
            })
            .collect();
        out.push((Vec3::NEG_Z, -self.z0 + OVER));
        out.push((Vec3::Z, self.z1 + OVER));
        out
    }

    /// A lumpy column through the middle, `size` of the way out.
    fn core(&self, size: impl Fn(f32) -> f32, lumps: f32, r: &mut Rng) -> Node {
        let noise = Perlin::new(r.next_u64());
        Lathe::node(self.heights(), |az, z| {
            let out = self.soft(az, z) * size(self.t(z));
            let q = Vec2::from_angle(az).extend(z / 60.0) * 1.7;
            out * (1.0 + lumps * noise.noise(q))
        })
    }

    /// Points scattered through the space, at least `apart` from each other.
    fn scatter(&self, n: usize, size: f32, apart: f32, r: &mut Rng) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::new();
        let far = self.bottom.circumradius().max(self.top.circumradius());
        let mut apart = apart;
        for k in 0..n * 80 {
            if out.len() == n {
                break;
            }
            if k % (n * 8) == n * 8 - 1 {
                apart *= 0.9;
            }
            let q = Vec3::new(
                r.signed() * far,
                r.signed() * far,
                r.range(self.z0, self.z1),
            );
            let edge = self.outside(q.truncate() / size, q.z);
            if edge < 0.0 && out.iter().all(|o| o.distance(q) > apart) {
                out.push(q);
            }
        }
        out
    }
}

/// Everything between the plates for one of the shapes made here.
pub(crate) fn form(p: &Params, a: &Sculpture, r: &mut Rng) -> Node {
    let g = Ground::new(p);
    let node = match a.shape {
        Shape::Rupture => rupture(&g, a, r),
        Shape::Fold => fold(&g, a, r),
        Shape::Shards => shards(&g, a, r),
        Shape::Drape => drape(&g, a, r),
        Shape::Basalt => basalt(&g, a, r),
        Shape::Fracture => fracture(&g, a, r),
        Shape::Pebbles => pebbles(&g, a, r),
        Shape::Foam => foam(&g, a, r),
        Shape::Drip => drip(&g, a, r),
        _ => ribbon(&g, a, r),
    };
    let turn = Quat::from_rotation_z(p.bottom.rotation());
    let at = p.bottom.offset().extend(0.0);
    Node::Tilted(Box::new(Tilted::new(node, at, turn)))
}

/// Break a block into chunks around `sites`, `gap` mm apart. The planes of the
/// breaks come last, from the returned number on.
fn split(block: &[(Vec3, f32)], sites: &[Vec3], gap: impl Fn(Vec3) -> f32) -> Vec<(Vec3, Gem)> {
    sites
        .iter()
        .enumerate()
        .filter_map(|(i, &c)| {
            let mut planes = block.to_vec();
            let half = gap(c) * 0.5;
            // The nearest neighbours are the only ones that can matter.
            let mut near: Vec<Vec3> = sites
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, q)| *q)
                .collect();
            near.sort_by(|a, b| a.distance_squared(c).total_cmp(&b.distance_squared(c)));
            planes.extend(near.into_iter().take(18).map(|q| {
                let n = (q - c).normalize_or(Vec3::X);
                (n, n.dot((q + c) * 0.5) - half)
            }));
            Gem::new(planes).map(|g| (c, g))
        })
        .collect()
}

/// Knock a chunk outwards and askew, unless that would break it off.
fn knock(c: Vec3, g: Gem, core: &Node, mid: f32, far: f32, tilt: f32, r: &mut Rng) -> Option<Gem> {
    let out = Vec3::new(c.x, c.y, (c.z - mid) * 0.15).normalize_or(Vec3::X);
    let axis = Vec3::new(r.signed(), r.signed(), r.signed()).normalize_or(Vec3::Z);
    let turn = Quat::from_axis_angle(axis, tilt * r.signed());
    let by = far * r.range(-0.5, 1.0);
    [1.0, 0.5, 0.0]
        .into_iter()
        .map(|f| {
            g.clone()
                .moved(c, Quat::IDENTITY.slerp(turn, f), out * by * f)
        })
        .find(|g| g.bites(core, 2.5))
}

// ---------------------------------------------------------------- rupture

/// Slabs of a hard block forced apart by something soft swelling inside.
fn rupture(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let block = g.block(lerp(0.78, 0.84, a.reach));
    let apart = g.small * 1.5 / (a.count() as f32).powf(0.4);
    let sites = g.scatter(a.count(), 0.8, apart, r);
    let gap = lerp(7.0, 22.0, a.openness);
    let core = g.core(|t| lerp(0.6, 0.68, (PI * t).sin()), 0.14 * v.max(0.3), r);

    // The soft mass wells up along the breaks, most where they are widest.
    let torn = |q: Vec3| {
        let mut d: Vec<f32> = sites.iter().map(|s| s.distance(q)).collect();
        d.sort_by(f32::total_cmp);
        d.get(1).map_or(1e3, |second| second - d[0])
    };
    let mut lumps: Vec<(Vec3, f32)> = Vec::new();
    for _ in 0..12_000 {
        if lumps.len() >= 110 {
            break;
        }
        let (az, z) = (r.range(0.0, TAU), r.range(g.z0, g.z1));
        let out = g.reach(az, z).min(g.small * 1.35);
        let q = (Vec2::from_angle(az) * out * 0.8).extend(z);
        if torn(q) > gap * 0.32 {
            continue;
        }
        let swell = 0.75 + 0.45 * (PI * g.t(z)).sin();
        let size = (a.thickness * r.range(0.4, 1.45) + gap * 0.22) * swell;
        if lumps.iter().all(|(o, s)| o.distance(q) > 0.42 * (s + size)) {
            lumps.push((q, size));
        }
    }
    let mut soft = vec![core.clone()];
    soft.extend(lumps.into_iter().map(|(q, size)| {
        let az = q.y.atan2(q.x);
        let sink = lerp(1.1, 0.5, a.reach) * size;
        let c = q - Vec2::from_angle(az).extend(0.0) * sink;
        let long = size * 1.7;
        Stone::node(
            c,
            Quat::from_rotation_z(az),
            Vec3::new(long, size, size * r.range(0.95, 1.25)),
        )
    }));
    let soft = Node::smooth_union(soft, a.blend + 11.0);

    let rough = |r: &mut Rng| Rough {
        depth: lerp(0.4, 4.5, a.detail),
        size: 11.0,
        noise: Perlin::new(r.next_u64()),
    };
    let mut parts = vec![soft];
    let faces = block.len();
    for (c, gem) in split(&block, &sites, |_| gap) {
        let far = g.small * lerp(0.03, 0.2, a.reach);
        if let Some(gem) = knock(c, gem, &core, g.mid(), far, 0.32 * v, r) {
            parts.push(Node::Gem(Box::new(gem.tear(faces, rough(r)))));
        }
    }
    Node::smooth_union(parts, a.blend)
}

// ------------------------------------------------------------------- fold

/// A creased skin of flat facets, like folded paper.
fn fold(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let n = a.count();
    let wide = TAU * g.small / n as f32;
    // Tall facets, squat ones and anything between.
    let squat = lerp(1.0, r.range(0.65, 1.5), v);
    let rows = (g.span() / (wide * squat)).round().clamp(2.0, 9.0) as usize;
    let deep = lerp(0.1, 0.42, a.reach);
    let twist = r.signed().signum() * r.range(0.2, 1.0) * lerp(0.2, 1.3, a.reach);
    let pattern = r.next_u64() % 4;
    let cut = r.next_u64() % 3;
    let lobes = 2.0 + (r.next_u64() % 2) as f32;
    let phase = r.range(0.0, TAU);
    let waist = r.range(0.3, 0.7);
    let grid: Vec<Vec<Vec3>> = (0..=rows)
        .map(|j| {
            let end = j == 0 || j == rows;
            let t = j as f32 / rows as f32;
            (0..n)
                .map(|i| {
                    let loose = if end { 0.0 } else { v };
                    let step = i as f32 + 0.5 * (j % 2) as f32 + 0.32 * loose * r.signed();
                    let az = TAU * step / n as f32 + twist * (t - 0.5);
                    let high = match pattern {
                        // Peaks in a chequer, a spiral, in bands or anyhow.
                        0 => (i + j / 2) % 2 == 0,
                        1 => (i + j) % 3 != 0,
                        2 => j % 2 == 0,
                        _ => r.f32() < 0.55,
                    };
                    let z = if end {
                        lerp(g.z0 - OVER, g.z1 + OVER, t)
                    } else {
                        lerp(g.z0, g.z1, t + 0.28 * loose * r.signed() / rows as f32)
                    };
                    let mut out = g.soft(az, z) * 0.93;
                    // Pinched in at the waist, and lopsided.
                    let near = 1.0 - ((t - waist).abs() / 0.7).min(1.0);
                    out *= 1.0 - lerp(0.0, 0.5, a.openness) * smoothstep(near);
                    out *= 1.0 + 0.16 * v * (lobes * az + phase + 2.0 * t).sin();
                    if !high {
                        out *= 1.0 - if end { deep * 0.5 } else { deep };
                    }
                    out *= 1.0 - 0.2 * loose * r.f32();
                    (Vec2::from_angle(az) * out).extend(z)
                })
                .collect()
        })
        .collect();
    let mut faces = mesh_rows(&grid, true, |j, i| match cut {
        0 => j % 2 == 0,
        1 => (i + j) % 2 == 0,
        _ => r.f32() < 0.5,
    });
    // Some facets are creased again around a point of their own.
    let mut creased = Vec::with_capacity(faces.len() * 2);
    for f in faces.drain(..) {
        let normal = (f[1] - f[0]).cross(f[2] - f[0]).normalize_or(Vec3::Z);
        let size = f[0].distance(f[1]).min(f[1].distance(f[2]));
        if r.f32() < a.detail * 0.75 && size > 9.0 {
            let w = [r.range(0.6, 1.4), r.range(0.6, 1.4), r.range(0.6, 1.4)];
            let mid = (f[0] * w[0] + f[1] * w[1] + f[2] * w[2]) / w.iter().sum::<f32>();
            let push = size * r.range(0.07, 0.17) * r.signed().signum();
            let top = mid + normal * push;
            creased.extend([[f[0], f[1], top], [f[1], f[2], top], [f[2], f[0], top]]);
        } else {
            creased.push(f);
        }
    }
    // Airy ones lose facets here and there, never two that touch, and the
    // rest becomes a sheet.
    let share = ((a.openness - 0.55) / 0.45).max(0.0) * 0.8;
    let mut open: Vec<[Vec3; 3]> = Vec::new();
    let solid = creased.clone();
    creased.retain(|f| {
        let clear = f.iter().all(|c| c.z > g.z0 + 1.0 && c.z < g.z1 - 1.0);
        let alone = open.iter().all(|o| !o.iter().any(|c| f.contains(c)));
        if share > 0.0 && clear && alone && r.f32() < share {
            open.push(*f);
            return false;
        }
        true
    });
    if open.is_empty() {
        close(solid, &grid)
    } else {
        Facets::sheet(creased, a.thickness * 0.5)
    }
}

/// Cap the open ends of a ring of rows.
pub(crate) fn close(mut faces: Vec<[Vec3; 3]>, rows: &[Vec<Vec3>]) -> Node {
    for row in [&rows[0], &rows[rows.len() - 1]] {
        let mid = row.iter().sum::<Vec3>() / row.len() as f32;
        faces.extend((0..row.len()).map(|i| [row[i], row[(i + 1) % row.len()], mid]));
    }
    Facets::solid(faces)
}

// ----------------------------------------------------------------- shards

/// A burst of pointed crystals growing through each other.
fn shards(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let slim = lerp(1.25, 0.75, a.openness);
    let thick = a.thickness * slim;
    let (low, high) = (g.z0 - 12.0, g.z1 + 12.0);
    // One stout crystal in the middle that every other one grows from.
    let lean = Vec2::from_angle(r.range(0.0, TAU)) * g.small * 0.12 * v;
    let girth = (g.small * lerp(0.36, 0.24, a.openness)).max(a.thickness * 0.8);
    let mut parts = Vec::new();
    parts.extend(crystal(
        (-lean).extend(low),
        lean.extend(high + 260.0),
        girth,
        r,
    ));
    let axis = |z: f32| lean * (2.0 * g.t(z) - 1.0);
    // A few more run from plate to plate, leaning past it.
    let pillars = 3 + (r.next_u64() % 3) as usize;
    let phase = r.range(0.0, TAU);
    for i in 0..pillars {
        let az = phase + TAU * (i as f32 + 0.3 * v * r.signed()) / pillars as f32;
        let swing = r.signed().signum() * lerp(0.3, 1.6, a.reach) * r.range(0.6, 1.1);
        let foot = g.soft(az, g.z0) * r.range(0.35, 0.72);
        let head = g.soft(az + swing, g.z1) * r.range(0.35, 0.72);
        let from = (Vec2::from_angle(az) * foot).extend(low);
        let to = (Vec2::from_angle(az + swing) * head).extend(high);
        let on = to + (to - from) * 1.6;
        parts.extend(crystal(from, on, thick * r.range(0.85, 1.3), r));
    }
    // The rest fling out all round, up above and down below.
    let n = a.count();
    let small = (a.detail * 0.9 * n as f32) as usize;
    for i in 0..n + small {
        let minor = i >= n;
        let az = phase + 2.4 * i as f32 + 0.8 * v * r.signed();
        let up = if i % 2 == 0 { 1.0 } else { -1.0 };
        let z = g.mid() - up * g.span() * r.range(-0.1, 0.42);
        let steep = r.range(0.1, lerp(1.6, 0.9, a.reach));
        let dir = Vec2::from_angle(az).extend(up * steep).normalize();
        let from = axis(z).extend(z) + dir * girth * 0.2;
        let grow = if minor {
            r.range(0.5, 0.85)
        } else {
            r.range(1.0 - 0.4 * v, 1.0)
        };
        let far = g.soft(az, z) * lerp(0.8, 1.3, a.reach) * grow;
        let mut long = far / dir.truncate().length().max(0.35);
        // Points stop short of the plates rather than being cut off by them.
        let room = if up > 0.0 {
            g.z1 - from.z
        } else {
            from.z - g.z0
        };
        long = long.min((room - 2.0) / dir.z.abs().max(0.05));
        if long < girth * 1.25 {
            continue;
        }
        let radius = if minor { 0.45 } else { r.range(0.75, 1.3) } * thick;
        let radius = radius.min(long * 0.27).max(2.2);
        parts.extend(crystal(from, from + dir * long, radius, r));
    }
    Node::smooth_union(parts, a.blend)
}

// ------------------------------------------------------------------ drape

/// Heavy cloth, gathered at the waist and falling in folds.
fn drape(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let n = a.count() as f32;
    let tie = r.range(0.5 - 0.2 * v, 0.5 + 0.2 * v);
    let waist = (g.small * lerp(0.68, 0.34, a.openness)).max(a.thickness * 1.2);
    let noise = Perlin::new(r.next_u64());
    let fine = Perlin::new(r.next_u64());
    let phase = r.range(0.0, TAU);
    let drift = r.signed() * 1.4;
    // Folds deepen away from the waist, but never overlap.
    let deep = (g.small * lerp(0.07, 0.19, a.reach)).min(TAU * g.small / n * 0.62);
    let body = Lathe::node(g.heights(), |az, z| {
        let u = (g.t(z) - tie) / 0.5;
        let flare = 1.0 - (-2.6 * u * u).exp();
        let q = Vec2::from_angle(az);
        // Folds wander, split up and run together as they fall.
        let sway = noise.noise((q * 1.25).extend(z / 85.0));
        let small = fine.noise((q * 2.4).extend(z / 55.0));
        let at = n * az + phase + drift * u + v * (3.4 * sway + 1.1 * small);
        let s = at.sin();
        // Broad rounded crests, tight valleys.
        let pleat = s - 0.28 * (1.0 - s * s);
        let minor = (2.0 * at + 4.0 * small).sin() + 0.6 * (3.0 * at - 5.0 * sway).sin();
        let edge = g.soft(az, z) * 0.9 - deep;
        let depth = deep * lerp(0.4, 1.0, flare) * (1.0 + 0.6 * v * small);
        lerp(waist, edge.max(waist), flare)
            + depth * (pleat + 0.24 * a.detail * minor)
            + g.small * 0.1 * v * sway
    });
    let twist = r.signed().signum() * lerp(0.1, 1.2, a.reach) * r.range(0.6, 1.0);
    let lean = Vec2::from_angle(r.range(0.0, TAU)) * g.small * 0.17 * v;
    g.site.warp(body, twist, lean)
}

// ----------------------------------------------------------------- basalt

/// Six-sided columns packed together, stepping up from below and hanging down
/// from above.
fn basalt(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let pitch = 2.0 * g.small / a.count() as f32;
    let far = g.bottom.circumradius().max(g.top.circumradius());
    let around = (far / pitch).ceil() as i32 + 2;
    let mut sites: Vec<Vec2> = Vec::new();
    for j in -around..=around {
        for i in -around..=around {
            let even = Vec2::new(i as f32 + 0.5 * (j & 1) as f32, j as f32 * 0.866);
            let stray = Vec2::new(r.signed(), r.signed()) * 0.24 * v;
            sites.push((even + stray) * pitch);
        }
    }
    let heart = Vec2::from_angle(r.range(0.0, TAU)) * g.small * 0.24 * v;
    let solid = (g.small * lerp(0.62, 0.3, a.openness)).max(pitch * 0.8);
    let noise = Perlin::new(r.next_u64());
    let span = g.span();
    let bevel = lerp(0.5, 1.5, a.detail).min(pitch * 0.12);
    let mut parts = Vec::new();
    for &c in &sites {
        let near: Vec<Vec2> = sites
            .iter()
            .copied()
            .filter(|o| *o != c && o.distance(c) < pitch * 1.75)
            .collect();
        let sides: Vec<(Vec3, f32)> = near
            .iter()
            .map(|o| {
                let n = (*o - c).normalize();
                // A hair of overlap welds neighbours together.
                (n.extend(0.0), n.dot((*o + c) * 0.5) + 0.06)
            })
            .collect();
        let off = c.distance(heart);
        let through = off < solid;
        // How tall the steps are here, from beside the core to the rim.
        let fade = ((off - solid) / (g.small * 1.1 - solid * 0.6)).clamp(0.0, 1.0);
        let lift = noise.noise((c / (g.small * 0.9)).extend(0.5));
        let height = |way: f32, r: &mut Rng| {
            let slope = lerp(0.72, 0.1, fade.powf(lerp(1.2, 0.6, a.reach)));
            let step = slope * lerp(1.15, 0.8, a.openness) + way * 0.42 * v * lift;
            (span * (step + 0.09 * v * r.signed())).max(a.thickness * r.range(0.35, 1.0))
        };
        let inside = |q: Vec2, z: f32| g.outside(q, z) < -pitch * 0.42;
        // Nobody sees the ones in the middle.
        let hidden = off < solid - pitch * 1.5;
        let mut stand = |z: (f32, f32), r: &mut Rng| {
            let mut planes = sides.clone();
            // Broken ends are never quite level.
            let tip = Vec2::new(r.signed(), r.signed()) * 0.14 * v;
            let (up, down) = (tip.extend(1.0).normalize(), (-tip).extend(-1.0).normalize());
            planes.push((up, up.dot(c.extend(z.1))));
            planes.push((down, down.dot(c.extend(z.0))));
            let Some(gem) = Gem::new(planes) else { return };
            if hidden {
                parts.push(Node::Gem(Box::new(gem)));
                return;
            }
            let node = Node::Gem(Box::new(gem.bevel(bevel)));
            // Columns are cracked across at intervals of their own.
            let node = if a.detail > 0.05 {
                let every = pitch * r.range(1.1, 2.3);
                let from = r.range(0.0, every);
                marks(node, Vec3::Z, every, 1.3 * a.detail, from, true, r)
            } else {
                node
            };
            parts.push(node);
        };
        let (low, high) = g.heights();
        if through && inside(c, g.z0) && inside(c, g.z1) || off < pitch * 0.6 {
            stand((low, high), r);
            continue;
        }
        let (mut from_below, mut from_above) = (height(1.0, r), height(-1.0, r));
        // Leave a clear gap where the two nearly meet.
        let most = span - pitch * 0.5;
        if from_below + from_above > most {
            let f = most / (from_below + from_above);
            (from_below, from_above) = (from_below * f, from_above * f);
        }
        if inside(c, g.z0) {
            stand((low, g.z0 + from_below), r);
        }
        if inside(c, g.z1) {
            stand((g.z1 - from_above, high), r);
        }
    }
    let twist = r.signed() * lerp(0.0, 0.7, a.reach);
    let bend = Vec2::from_angle(r.range(0.0, TAU)) * g.small * 0.3 * a.reach * r.range(0.5, 1.0);
    g.site.warp(Node::smooth_union(parts, a.blend), twist, bend)
}

// --------------------------------------------------------------- fracture

/// A block shattered into chunks that have shifted apart.
fn fracture(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let block = g.block(0.86);
    let n = a.count();
    let volume = 4.0 * g.small * g.small * g.span();
    let apart = (volume / n as f32).cbrt() * lerp(0.95, 0.6, a.variation);
    let sites = g.scatter(n, 0.86, apart, r);
    // What the chunks still cling to.
    let hold = (1.0 - (a.thickness * 1.5 + 4.0) / g.small).max(0.35) * 0.86;
    let core = Node::Gem(Box::new(
        Gem::new(g.block(hold)).expect("the block is solid"),
    ));
    let ax = Vec3::new(r.signed(), r.signed(), r.signed()).normalize_or(Vec3::X);
    let gap = |c: Vec3| {
        // Wider towards one side, where the blow landed.
        let side = (c - Vec3::Z * g.mid()).dot(ax) / g.small;
        lerp(2.2, 7.5, a.openness) * (1.0 + 0.6 * a.variation * side).max(0.6)
    };
    let mut parts = Vec::new();
    let faces = block.len();
    for (c, gem) in split(&block, &sites, gap) {
        let far = g.small * lerp(0.01, 0.17, a.reach);
        let tilt = lerp(0.02, 0.2, a.reach);
        if let Some(gem) = knock(c, gem, &core, g.mid(), far, tilt, r) {
            let rough = Rough {
                depth: lerp(0.0, 1.3, a.detail),
                size: 5.0,
                noise: Perlin::new(r.next_u64()),
            };
            parts.push(Node::Gem(Box::new(gem.tear(faces, rough))));
        }
    }
    let rough = Rough {
        depth: lerp(0.0, 2.0, a.detail),
        size: 8.0,
        noise: Perlin::new(r.next_u64()),
    };
    let core = Gem::new(g.block(hold)).expect("the block is solid");
    parts.push(Node::Gem(Box::new(core.tear(0, rough))));
    Node::smooth_union(parts, a.blend)
}

// ---------------------------------------------------------------- pebbles

/// Smooth stones of all sizes, piled up and pressed together.
fn pebbles(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let n = a.count();
    let volume = 4.0 * g.small * g.small * g.span();
    // Big enough that this many fill the space.
    // In a slim column, thick stones could need more room than there is.
    let most = g.small * 0.6;
    let big = ((volume / n as f32).cbrt() * 0.74).clamp(a.thickness.min(most), most);
    let flat = lerp(0.85, 0.42, a.reach);
    let mut stones: Vec<(Vec3, f32)> = Vec::new();
    let small = (a.detail * 1.6 * n as f32) as usize;
    let tries = 160;
    for k in 0..(n + small) * tries {
        if stones.len() >= n + small {
            break;
        }
        // Big ones first, then smaller ones in what is left.
        let u = k as f32 / ((n + small) * tries) as f32;
        let size = lerp(
            big * lerp(1.0, 1.35, v),
            big * lerp(1.0, 0.36, v),
            u.powf(0.6),
        )
        .max(a.thickness * 0.5);
        let z = r.range(g.z0, g.z1);
        let az = r.range(0.0, TAU);
        let waist = 1.0 - 0.3 * a.openness * (PI * g.t(z)).sin();
        let most = g.soft(az, z) * waist - size * 0.8;
        let q = (Vec2::from_angle(az) * most.max(0.0) * r.f32().sqrt()).extend(z);
        let tight = lerp(0.7, 0.82, a.openness);
        let free = stones.iter().all(|(o, s)| {
            let d = (q - *o) * Vec3::new(1.0, 1.0, 1.0 / flat);
            d.length() > tight * (s + size)
        });
        if free {
            stones.push((q, size));
        }
    }
    let stones = stones
        .into_iter()
        .map(|(q, size)| {
            let tilt = Vec2::from_angle(r.range(0.0, TAU)).extend(0.0);
            let turn = Quat::from_axis_angle(tilt, 0.38 * v * r.f32())
                * Quat::from_rotation_z(r.range(0.0, TAU));
            let radii = Vec3::new(
                size * r.range(1.0, 1.0 + 0.3 * v),
                size * r.range(1.0 - 0.2 * v, 1.0),
                size * flat * r.range(0.9, 1.15),
            );
            Stone::new(q, turn, radii)
        })
        .collect();
    // Hidden behind the stones, a stem that holds up both plates.
    let core = g.core(|_| lerp(0.5, 0.3, a.openness), 0.1, r);
    let mut parts = held(stones, &core);
    parts.push(core);
    Node::smooth_union(parts, a.blend)
}

// ------------------------------------------------------------------- foam

/// Irregular bubbles with only the bars between them left, like bone.
fn foam(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let cell = 2.0 * g.small / a.count() as f32;
    let waist = lerp(0.06, 0.4, a.reach);
    let noise = Perlin::new(r.next_u64());
    let tie = r.range(0.35, 0.65);
    let body = Lathe::node(g.heights(), |az, z| {
        let t = g.t(z);
        let q = Vec2::from_angle(az).extend(z / 70.0) * 1.3;
        let pinch = smoothstep(1.0 - ((t - tie).abs() / 0.65).min(1.0));
        let swell = 0.2 * a.variation * noise.noise(q) * (PI * t).sin();
        g.soft(az, z) * 0.95 * (1.0 - waist * pinch + swell)
    });
    let half = a.thickness * 0.5 * lerp(1.25, 0.85, a.openness);
    Node::Foam(Box::new(Foam::new(
        body,
        cell,
        half.min(cell * 0.2),
        a.detail * 0.3,
        lerp(0.35, 1.0, a.variation),
        r,
    )))
}

// ------------------------------------------------------------------- drip

/// Wax or limestone dripping down from above and building up from below.
fn drip(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let n = a.count();
    let thick = a.thickness * 0.5;
    let apart = g.small * 1.55 / (n as f32).sqrt();
    let level = g.scatter(n * 3, 0.84, 0.0, r);
    let mut places: Vec<Vec2> = vec![Vec2::ZERO];
    for q in level {
        let q = q.truncate();
        let inside = g.outside(q, g.z0).max(g.outside(q, g.z1)) < -thick * 1.6;
        if places.len() < n && inside && places.iter().all(|o| o.distance(q) > apart) {
            places.push(q);
        }
    }
    let span = g.span();
    let mut parts = Vec::new();
    for (i, &c) in places.iter().enumerate() {
        let e = c.length() / g.small;
        let fat = lerp(1.35, 0.75, e.min(1.0)) * r.range(1.0 - 0.4 * v, 1.0 + 0.4 * v);
        let whole = i == 0 || r.f32() < lerp(0.75, 0.15, a.openness);
        let sway = Vec2::from_angle(r.range(0.0, TAU)) * thick * 2.4 * a.reach * r.f32();
        let bend = Vec2::new(r.signed(), r.signed()) * thick * 1.2 * v;
        // The line a drop would take, wandering a little.
        let line = |t: f32| c + sway * t + bend * (TAU * t).sin() * 0.5;
        let mut run = |from: f32, to: f32, root: f32, tip: f32, bead: f32, r: &mut Rng| {
            let wobble = r.range(0.0, TAU);
            let steps = 16;
            let points = (0..=steps)
                .map(|k| {
                    let u = k as f32 / steps as f32;
                    let t = lerp(from, to, u);
                    let taper = lerp(tip, root, (1.0 - u).powf(1.8));
                    let drop = bead * (-((u - 0.96) * 8.0).powi(2)).exp();
                    let lumps = 1.0 + 0.16 * v * (u * 13.0 + wobble).sin();
                    let z = lerp(g.z0 - BITE, g.z1 + BITE, t);
                    (line(t).extend(z), (taper + drop) * lumps)
                })
                .collect();
            parts.push(Node::Tube(Box::new(Tube::new(points))));
        };
        let (top, base) = (thick * 1.7 * fat, thick * 2.1 * fat);
        if whole {
            let neck = r.range(0.35, 0.7);
            let slim = thick * fat * lerp(1.0, 0.7, a.openness);
            run(1.0, neck - 0.04, top, slim, 0.0, r);
            run(0.0, neck + 0.04, base, slim, 0.0, r);
            continue;
        }
        // Below each drip a mound rises to meet it, but doesn't.
        let gap = (lerp(0.06, 0.32, a.openness) * r.range(0.6, 1.4)).max(thick * 1.4 / span);
        let meet = r.range(0.22, 0.72);
        let tip = (thick * 0.42).max(1.6);
        run(1.0, (meet + gap * 0.5).min(0.92), top, tip, tip * 0.75, r);
        run(
            0.0,
            (meet - gap * 0.5).max(0.06),
            base,
            thick * 0.75,
            0.0,
            r,
        );
    }
    let form = Node::smooth_union(parts, a.blend);
    // Ripples, softer than the contours other shapes carry.
    let soft = Sculpture {
        detail: a.detail * 0.4,
        ..a.clone()
    };
    grain(form, &g.site, &soft, Vec3::Z, 26.0, false, r)
}

// ----------------------------------------------------------------- ribbon

/// Wide flat bands sweeping round each other from plate to plate.
fn ribbon(g: &Ground, a: &Sculpture, r: &mut Rng) -> Node {
    let v = a.variation;
    let n = a.count();
    let handed = r.signed().signum();
    let phase = r.range(0.0, TAU);
    let mut parts = Vec::new();
    for i in 0..n {
        let start = phase + TAU * (i as f32 + 0.3 * v * r.signed()) / n as f32;
        // Every other one runs the opposite way.
        let way = handed * if i % 2 == 0 { 1.0 } else { -0.85 };
        let turn = way * PI * lerp(0.5, 1.7, a.reach) * r.range(1.0 - 0.35 * v, 1.0);
        let wide = g.small * lerp(0.32, 0.17, a.openness) * r.range(1.0 - 0.3 * v, 1.0 + 0.3 * v);
        let roll = r.signed() * 0.35 * v;
        let twist = r.signed().signum() * lerp(0.2, 1.1, a.reach) * r.range(0.4, 1.0);
        let belly = r.range(-0.3, 0.2) * lerp(0.5, 1.0, v);
        let (wave, beat) = (r.range(0.0, TAU), r.range(0.05, 0.12) * v);
        let depth = 0.74 + 0.04 * (i % 3) as f32;
        let at = |u: f32| {
            let z = lerp(g.z0 - 9.0, g.z1 + 9.0, u);
            let az = start + turn * u;
            let bulge = 1.0 + belly * (PI * u).sin() + beat * (TAU * 1.5 * u + wave).sin();
            (Vec2::from_angle(az) * g.soft(az, z).min(g.small * 1.12) * depth * bulge).extend(z)
        };
        let steps = 72;
        let line: Vec<(Vec3, Vec3)> = (0..=steps)
            .map(|k| {
                let u = k as f32 / steps as f32;
                let along = (at(u + 0.01) - at(u - 0.01)).normalize_or(Vec3::Z);
                let c = at(u);
                let out = c.with_z(0.0).normalize_or(Vec3::X);
                let out = (out - along * out.dot(along)).normalize_or(Vec3::X);
                let side = along.cross(out);
                let angle = roll + twist * (TAU * u).sin();
                // Broader where it lands.
                let full = wide * (0.85 + 0.45 * (PI * u).cos().powi(2));
                (c, (side * angle.cos() + out * angle.sin()) * full)
            })
            .collect();
        // Raised edges, as if the band had been rolled.
        parts.push(Band::node(&line, a.thickness * 0.5, 0.6 * a.detail));
    }
    Node::smooth_union(parts, a.blend)
}

/// Six directions of a column's sides.
pub(crate) fn hexagon(phase: f32) -> [Vec2; 6] {
    std::array::from_fn(|i| Vec2::from_angle(phase + FRAC_PI_4 * 4.0 / 3.0 * i as f32))
}
