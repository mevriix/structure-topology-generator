//! Feet and cradle sides for the shapes in [`crate::forms`], made of the same
//! things: crystals, columns, broken chunks, stones, folds, foam and bands.
//!
//! [`crate::limbs`] and [`crate::cradle`] decide where they go and what the
//! skyline looks like.

use std::f32::consts::{PI, TAU};

use glam::{Quat, Vec2, Vec3};

use crate::cradle::{Panel, sheet, veins};
use crate::forms::{close, hexagon};
use crate::limbs::{Spine, yaw};
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sculpture::{Sculpture, Shape, marks};
use crate::sdf::Node;
use crate::solids::{Band, Facets, Foam, Gem, Rough, Stone, crystal, held, mesh_rows};

// ------------------------------------------------------------------- feet

/// The body of one foot.
pub(crate) fn foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    match a.shape {
        Shape::Rupture => split_foot(s, a, r),
        Shape::Fold => folded_foot(s, r),
        Shape::Shards => crystal_foot(s, r),
        Shape::Drape => draped_foot(s, r),
        Shape::Basalt => column_foot(s, a, r),
        Shape::Fracture => broken_foot(s, a, r),
        Shape::Pebbles => pebble_foot(s, r),
        Shape::Foam => foam_foot(s, a, r),
        Shape::Drip => wax_foot(s, a, r),
        _ => ribbon_foot(s, a, r),
    }
}

/// A stem through a foot, so that nothing on it comes loose.
fn stem(s: &Spine, size: f32, square: bool) -> Node {
    s.bar(
        (0.0, 0.96),
        14,
        Vec2::ONE,
        square,
        |_| Vec3::ZERO,
        |u| s.thick * size * s.full(u),
    )
}

/// Broken chunks with something soft pushing out between them.
fn split_foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let n = 3;
    let mut out = broken_foot(s, a, r);
    let mut soft = vec![stem(s, 1.25, false)];
    for k in 0..n {
        let u = k as f32 / n as f32;
        let size = s.broad * s.full(u) * r.range(0.6, 0.85);
        for _ in 0..3 {
            let c = s.at(u) + s.side * s.broad * s.full(u) * 0.8 * r.signed();
            let c = c + Vec3::Z * s.thick * 0.5 * r.f32();
            soft.push(Stone::node(
                c,
                Quat::IDENTITY,
                Vec3::splat(size) * r.range(0.75, 1.05),
            ));
        }
    }
    out.push(Node::smooth_union(soft, a.blend + 5.0));
    out
}

/// Creased facets all along the foot.
fn folded_foot(s: &Spine, r: &mut Rng) -> Vec<Node> {
    let n = 5;
    let rows = ((s.length() / (s.broad * 0.9)).round() as usize).clamp(3, 7);
    let grid: Vec<Vec<Vec3>> = (0..=rows)
        .map(|j| {
            let u = j as f32 / rows as f32;
            let size = s.full(u) * if j == rows { 0.45 } else { 1.0 };
            let up = s.face(u);
            (0..n)
                .map(|i| {
                    let step = i as f32 + 0.5 * (j % 2) as f32 + 0.25 * r.signed();
                    let angle = TAU * step / n as f32;
                    let deep = if (i + j) % 2 == 0 { 1.0 } else { 0.7 } * r.range(0.85, 1.1);
                    s.at(u)
                        + s.side * angle.cos() * s.broad * 1.15 * size * deep
                        + up * angle.sin() * s.thick * 1.7 * size * deep
                })
                .collect()
        })
        .collect();
    let faces = mesh_rows(&grid, true, |j, i| (i + j) % 2 == 0);
    vec![close(faces, &grid), stem(s, 0.7, false)]
}

/// Crystals pointing outwards along the foot.
fn crystal_foot(s: &Spine, r: &mut Rng) -> Vec<Node> {
    let mut out = vec![stem(s, 0.75, true)];
    let n = 7;
    for k in 0..n {
        let main = k % 2 == 0;
        let u = 0.62 * k as f32 / (n - 1) as f32;
        let ahead = s.at((u + 0.42).min(1.0)) - s.at(u);
        let stray = if main { 0.12 } else { 0.55 };
        let long = ahead.length() * if main { 1.0 } else { 0.75 };
        let dir =
            ahead.normalize_or(s.out) + s.side * r.signed() * stray + Vec3::Z * r.range(0.0, stray);
        let radius = s.broad * s.full(u) * if main { 0.72 } else { 0.42 } * r.range(0.8, 1.1);
        let from = s.at(u) - ahead.normalize_or(s.out) * radius * 0.5;
        out.extend(crystal(
            from,
            s.at(u) + dir.normalize_or(s.out) * long.max(radius * 1.5),
            radius,
            r,
        ));
    }
    out
}

/// Cloth trailing out over the floor.
fn draped_foot(s: &Spine, r: &mut Rng) -> Vec<Node> {
    let folds = 5;
    let bars = (0..folds)
        .map(|j| {
            let x = j as f32 - (folds - 1) as f32 * 0.5;
            let end = 1.0 - 0.09 * x.abs() - 0.12 * r.f32();
            let (sway, phase) = (r.range(0.1, 0.3) * s.broad, r.range(0.0, TAU));
            let tall = r.range(0.75, 1.15);
            s.bar(
                (0.0, end),
                16,
                Vec2::new(1.0, 1.25),
                false,
                |u| {
                    let fan = x * s.broad * 0.44 * (0.9 + 0.35 * u);
                    s.side * (fan + sway * (u * 5.0 + phase).sin() * u)
                },
                |u| (s.thick * 0.95 * tall * s.full(u)).max(1.6),
            )
        })
        .collect();
    vec![Node::smooth_union(bars, 3.0)]
}

/// Six-sided columns stepping down to the floor.
fn column_foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let size = (s.broad * 0.62).max(5.0);
    let level = Vec2::new(s.out.x, s.out.y);
    let run = (s.at(1.0) - s.at(0.0)).dot(s.out).max(size);
    let phase = level.y.atan2(level.x);
    let mut out = vec![stem(s, 0.7, true)];
    let rows = (run / (size * 1.5)).ceil() as i32;
    for i in 0..=rows {
        let far = (i as f32 * size * 1.5 / run).min(1.0);
        // Where the foot has got to at this distance out.
        let u = (0..=40)
            .map(|k| k as f32 / 40.0)
            .find(|u| (s.at(*u) - s.at(0.0)).dot(s.out) >= run * far - 0.01)
            .unwrap_or(1.0);
        let across = if far < 0.75 { 1 } else { 0 };
        for j in -across..=across {
            let c = s.at(u) + s.side * j as f32 * size * 1.68;
            let c = c + s.out * if j == 0 { 0.0 } else { size * 0.75 };
            let high = s.at(u).z + s.thick * r.range(-0.5, 1.6);
            let high = if j == 0 {
                high
            } else {
                high * r.range(0.4, 0.85)
            };
            let radius = size * if i == rows { 0.8 } else { 1.0 };
            out.extend(column(c, (0.0 - 1.0, high.max(3.0)), radius, phase, a, r));
        }
    }
    out
}

/// One upright column. `radius` is to its flat sides.
fn column(
    c: Vec3,
    z: (f32, f32),
    radius: f32,
    phase: f32,
    a: &Sculpture,
    r: &mut Rng,
) -> Option<Node> {
    let mut planes: Vec<(Vec3, f32)> = hexagon(phase)
        .into_iter()
        .map(|n| {
            let n = n.extend(0.0);
            (n, n.dot(c) + radius * 0.87 * r.range(0.96, 1.06))
        })
        .collect();
    let tip = Vec3::new(r.signed() * 0.08, r.signed() * 0.08, 1.0).normalize();
    planes.push((tip, tip.dot(c.with_z(z.1))));
    planes.push((Vec3::NEG_Z, -z.0));
    let gem = Gem::new(planes)?.bevel(0.7);
    let every = radius * r.range(2.0, 4.0);
    let from = r.range(0.0, every);
    let node = Node::Gem(Box::new(gem));
    Some(marks(node, Vec3::Z, every, a.detail, from, true, r))
}

/// A chunk with corners knocked off, turned by `turn`.
fn chunk(c: Vec3, half: Vec3, turn: Quat, a: &Sculpture, r: &mut Rng) -> Option<Node> {
    let mut planes: Vec<(Vec3, f32)> = Vec3::AXES
        .into_iter()
        .zip(half.to_array())
        .flat_map(|(n, h)| [(n, h), (-n, h)])
        .collect();
    let faces = planes.len();
    for _ in 0..4 {
        let n = Vec3::new(r.signed(), r.signed(), r.signed()).normalize_or(Vec3::X);
        let far = n.abs().dot(half);
        planes.push((n, far * r.range(0.62, 0.85)));
    }
    let gem = Gem::new(planes)?.moved(Vec3::ZERO, turn, c);
    let rough = Rough {
        depth: a.detail,
        size: 5.0,
        noise: Perlin::new(r.next_u64()),
    };
    Some(Node::Gem(Box::new(gem.tear(faces, rough))))
}

/// Broken chunks strung along the foot.
fn broken_foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let mut out = vec![stem(s, 0.85, true)];
    let n = (s.length() / (s.broad * 1.15)).round().clamp(3.0, 7.0) as usize;
    let step = s.length() / n as f32;
    for k in 0..n {
        let u = (k as f32 + 0.5) / n as f32;
        let half = Vec3::new(
            step * 0.46,
            s.broad * 1.15 * s.full(u) * r.range(0.8, 1.15),
            s.thick * 1.7 * s.full(u).max(0.55),
        );
        let ahead = s.at((u + 0.05).min(1.0)) - s.at((u - 0.05).max(0.0));
        let slope = ahead.z.atan2(ahead.truncate().length());
        let turn = Quat::from_rotation_z(yaw(s) + 0.22 * r.signed())
            * Quat::from_rotation_y(-slope)
            * Quat::from_rotation_x(0.2 * r.signed());
        out.extend(chunk(s.at(u), half, turn, a, r));
    }
    out
}

/// A trail of stones getting smaller.
fn pebble_foot(s: &Spine, r: &mut Rng) -> Vec<Node> {
    let core = stem(s, 0.8, false);
    let n = (s.length() / (s.broad * 0.42)).round().clamp(6.0, 18.0) as usize;
    let stones = (0..n)
        .map(|k| {
            let u = k as f32 / n as f32 + 0.04;
            let wide = s.broad * s.full(u);
            let size = wide * r.range(0.5, 0.95);
            let c = s.at(u) + s.side * wide * 0.5 * r.signed();
            let turn =
                Quat::from_rotation_z(r.range(0.0, TAU)) * Quat::from_rotation_x(0.35 * r.signed());
            Stone::new(c, turn, Vec3::new(1.15, 0.95, 0.66) * size)
        })
        .collect();
    let mut out = held(stones, &core);
    out.push(core);
    vec![Node::smooth_union(out, 1.5)]
}

/// The same foam, showing in the shape of a foot.
fn foam_foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let body = s.bar(
        (0.0, 1.0),
        14,
        Vec2::new(1.0, 0.75),
        false,
        |_| Vec3::ZERO,
        |u| s.broad * 1.3 * s.full(u).max(0.5),
    );
    let half = (a.thickness * 0.36).min(s.thick);
    vec![
        Node::Foam(Box::new(Foam::new(body, s.broad * 1.35, half, 0.0, 1.0, r))),
        stem(s, 0.75, false),
    ]
}

/// Wax that has run out over the floor.
fn wax_foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let mut out = vec![stem(s, 1.3, false)];
    for k in 0..7 {
        let u = 0.05 + 0.88 * k as f32 / 6.0;
        let size = s.broad * s.full(u) * r.range(0.55, 0.9);
        let c = s.at(u) + s.side * s.broad * 0.4 * s.full(u) * r.signed();
        out.push(Stone::node(
            c,
            Quat::IDENTITY,
            Vec3::new(size, size, size * r.range(0.6, 0.9)),
        ));
    }
    let body = Node::smooth_union(out, 8.0);
    vec![marks(
        body,
        Vec3::Z,
        6.5,
        0.4 + 0.8 * a.detail,
        0.0,
        false,
        r,
    )]
}

/// A band that comes down and curls out along the floor.
fn ribbon_foot(s: &Spine, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let half = (a.thickness * 0.5).min(s.thick);
    let roll = r.signed() * 0.9;
    let line: Vec<(Vec3, Vec3)> = (0..=36)
        .map(|k| {
            let u = k as f32 / 36.0;
            let angle = roll * (PI * u).sin();
            let wide = s.broad * 1.25 * s.full(u);
            let across = s.side * angle.cos() + s.face(u) * angle.sin();
            (s.at(u), across * wide)
        })
        .collect();
    vec![Band::node(&line, half, 0.6 * a.detail), stem(s, 0.7, false)]
}

// ------------------------------------------------------------------ sides

/// One side of the cradle.
pub(crate) fn side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    match a.shape {
        Shape::Rupture => split_side(s, a, r),
        Shape::Fold => folded_side(s, r),
        Shape::Shards => crystal_side(s, r),
        Shape::Drape => draped_side(s, r),
        Shape::Basalt => column_side(s, a, r),
        Shape::Fracture => broken_side(s, a, r),
        Shape::Pebbles => pebble_side(s, a, r),
        Shape::Foam => foam_side(s, a, r),
        Shape::Drip => wax_side(s, a, r),
        _ => ribbon_side(s, a, r),
    }
}

/// A stem up to every peak.
fn stems(s: &Panel, size: f32) -> Vec<Node> {
    s.peaks()
        .into_iter()
        .map(|w| s.stem(w, (s.foot(w), s.top(w) - 1.0), s.thick * size))
        .collect()
}

/// A broken wall with something soft climbing out through the cracks.
fn split_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let mut soft = Vec::new();
    for w in s.stations(s.broad * 2.2, r) {
        let (lo, hi) = (s.foot(w), s.top(w));
        let size = s.thick * 1.25;
        soft.push(s.stem(w, (lo, hi - 1.0), size * 0.9));
        let n = ((hi - lo) / (size * 1.5)).ceil().max(1.0) as usize;
        for k in 0..n {
            let u = (k as f32 + 0.5) / n as f32;
            let size = size * (1.25 - 0.55 * u) * r.range(0.75, 1.2);
            let along = (w + s.broad * 0.45 * r.signed()).clamp(0.0, s.length());
            let z = (lo + (hi - lo) * u).min(hi - size);
            let c = s.at(along, z, s.thick * 0.5);
            soft.push(Stone::node(c, Quat::IDENTITY, Vec3::splat(size)));
        }
    }
    let mut out = broken_side(s, a, r);
    out.push(Node::smooth_union(soft, a.blend + 5.0));
    out
}

/// A creased sheet cut to the skyline.
fn folded_side(s: &Panel, r: &mut Rng) -> Vec<Node> {
    let mut out = stems(s, 0.6);
    for (a, b) in s.runs(s.rim) {
        let (a, b) = if b - a < 6.0 {
            (a - 3.0, b + 3.0)
        } else {
            (a, b)
        };
        let across = ((b - a) / (s.broad * 0.8)).ceil().max(2.0) as usize;
        let up = ((s.tall + s.drop) / (s.broad * 1.25))
            .round()
            .clamp(3.0, 8.0) as usize;
        // Lines that follow the skyline's own peaks.
        let mut places: Vec<f32> = (0..=across)
            .map(|i| a + (b - a) * i as f32 / across as f32)
            .collect();
        for w in s.peaks() {
            let near = places
                .iter_mut()
                .min_by(|x, y| (**x - w).abs().total_cmp(&(**y - w).abs()));
            if let Some(near) = near.filter(|n| (**n - w).abs() < s.broad) {
                *near = w;
            }
        }
        let grid: Vec<Vec<Vec3>> = (0..=up)
            .map(|j| {
                places
                    .iter()
                    .enumerate()
                    .map(|(i, &w)| {
                        let w = w.clamp(0.0, s.length());
                        let (lo, hi) = (s.foot(w), s.top(w) - s.thick * 0.4);
                        let edge = j == 0 || j == up;
                        let stray = if edge { 0.0 } else { 0.3 * r.signed() };
                        let u = (j as f32 + stray) / up as f32;
                        let out = if (i + j) % 2 == 0 { 1.0 } else { -0.3 };
                        let out = out * s.thick * r.range(0.6, 1.5);
                        s.at(w, lo + (hi - lo).max(1.0) * u, if edge { 0.0 } else { out })
                    })
                    .collect()
            })
            .collect();
        let faces = mesh_rows(&grid, false, |j, i| (i + j) % 2 == 0);
        out.push(Facets::sheet(faces, s.thick * 0.48));
    }
    out
}

/// Crystals growing up to the skyline.
fn crystal_side(s: &Panel, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    let peaks = s.peaks();
    for w in s.stations(s.broad * 0.85, r) {
        let (lo, hi) = (s.foot(w), s.top(w));
        out.push(s.stem(w, (lo, s.rim + 2.0), s.thick * 0.85));
        let main = peaks.contains(&w);
        let high = hi - s.rim;
        if high < s.thick {
            continue;
        }
        let lean = if main { 0.12 } else { 0.5 } * r.signed();
        let long = high * if main { 1.0 } else { r.range(0.55, 0.95) };
        let to = (w + long * lean).clamp(0.0, s.length());
        let tip = s.at(to, s.rim + long, s.thick * r.range(0.0, 1.2));
        let from = s.at(w, s.rim - s.thick * 0.9, 0.0);
        let radius = s.broad * if main { 0.55 } else { r.range(0.3, 0.5) };
        let radius = radius.min(long * 0.4).max(s.thick * 0.7);
        out.extend(crystal(from, tip, radius, r));
        // A smaller one leaning out from its foot.
        if r.f32() < 0.7 {
            let z = s.rim + long * r.range(0.35, 0.6);
            let to = (w + s.broad * r.signed()).clamp(0.0, s.length());
            let tip = s.at(to, z, s.thick * r.range(1.2, 2.6));
            out.extend(crystal(from, tip, (radius * 0.55).max(2.2), r));
        }
    }
    out
}

/// A curtain of soft folds hanging from the skyline.
fn draped_side(s: &Panel, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    for (a, b) in s.runs(s.rim) {
        let n = ((b - a) / (s.thick * 1.7)).round().max(1.0) as usize;
        for k in 0..=n {
            let w = a + (b - a) * k as f32 / n as f32;
            let (lo, hi) = (s.foot(w), s.top(w));
            let proud = if k % 2 == 0 { 0.55 } else { -0.15 };
            let size = s.thick * r.range(0.75, 1.0);
            let sway = s.thick * 0.7 * r.signed();
            let line = (0..=10)
                .map(|j| {
                    let u = j as f32 / 10.0;
                    let z = lo + (hi - size * 0.6 - lo).max(1.0) * u;
                    let along = (w + sway * (PI * u).sin()).clamp(0.0, s.length());
                    // Fuller towards the bottom, where the cloth gathers.
                    (
                        s.at(along, z, proud * s.thick * (1.3 - u)),
                        size * (1.0 - 0.25 * u),
                    )
                })
                .collect();
            out.push(s.bar(line, Vec2::ONE, false, w));
        }
    }
    out.extend(stems(s, 0.9));
    vec![Node::smooth_union(out, 3.0)]
}

/// Columns of all heights, broken off along the skyline.
fn column_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let size = (s.broad * 0.5).max(s.thick);
    let mut out = stems(s, 0.7);
    for (from, to) in s.runs(s.rim) {
        let n = ((to - from) / (size * 1.62)).floor().max(0.0) as usize;
        for k in 0..=n {
            let w = from + (to - from) * (k as f32 + 0.5) / (n + 1) as f32;
            let half = (to - from) / (n + 1) as f32 * 0.5;
            let hi = s.peak((w - half).max(0.0), (w + half).min(s.length()));
            let phase = s.yaw(w) + PI / 6.0;
            // Down past the rim, stepping in with the side below it.
            let lo = s.foot(w);
            let steps = 3;
            for j in 0..steps {
                let z = lo + (s.rim - lo) * j as f32 / steps as f32;
                let next = lo + (s.rim - lo) * (j + 1) as f32 / steps as f32;
                let c = s.at(w, (z + next) * 0.5, 0.0);
                let up = if j + 1 == steps { hi } else { next + size };
                let c = if j + 1 == steps {
                    s.at(w, s.rim, 0.0)
                } else {
                    c
                };
                out.extend(column(c, (z - 1.0, up), size, phase, a, r));
            }
            // Shorter ones stand in front.
            if r.f32() < 0.6 && hi - s.rim > size * 2.0 {
                let c = s.at(w, s.rim, size * 1.4);
                let up = s.rim + (hi - s.rim) * r.range(0.2, 0.7);
                let low = s.rim - size * r.range(0.6, 1.6);
                out.extend(column(c, (low, up), size * 0.9, phase, a, r));
            }
        }
    }
    out
}

/// A broken wall: chunks with cracks between them, held by a thin sheet.
fn broken_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let mut out = sheet(s, s.thick * 0.55, 0.5);
    out.extend(stems(s, 0.7));
    let mut z = s.rim - s.drop;
    while z < s.rim + s.tall {
        let up = s.broad * r.range(0.8, 1.5);
        for (from, to) in s.runs(z + up * 0.5) {
            let mut w = from;
            while w < to - s.thick * 0.5 {
                let wide = (s.broad * r.range(0.8, 1.9)).min(to - w).max(s.thick);
                let c = w + wide * 0.5;
                let hi = (z + up).min(s.peak(w, (w + wide).min(s.length())));
                let tall = hi - z;
                if tall > s.thick * 0.6 {
                    let gap = 1.0 + 1.6 * a.openness;
                    let half = Vec3::new(
                        s.thick * r.range(1.0, 1.55),
                        (wide - gap).max(3.0) * 0.52,
                        (tall - gap).max(3.0) * 0.52,
                    );
                    let turn = Quat::from_rotation_z(s.yaw(c) + 0.1 * r.signed())
                        * Quat::from_rotation_x(0.12 * r.signed());
                    let at = s.at(c, z + tall * 0.5, s.thick * 0.3 * r.f32());
                    out.extend(chunk(at, half, turn, a, r));
                }
                w += wide;
            }
        }
        z += up;
    }
    out
}

/// Stones piled up under the skyline.
fn pebble_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    // Threaded through the piles, so that no stone comes loose.
    let mut ledge: Vec<Node> = s
        .peaks()
        .into_iter()
        .map(|w| s.stem(w, (s.foot(w), s.top(w) - s.thick), s.thick * 0.55))
        .collect();
    for run in s.runs(s.rim) {
        let line = s.rail(run, s.rim, 0.0, |_| s.thick * 0.9);
        ledge.push(s.bar(line, Vec2::ONE, false, run.0));
    }
    let mut spots: Vec<(Vec2, f32)> = Vec::new();
    let mut piles: Vec<(Vec2, f32)> = Vec::new();
    // A pile up to every peak, the stones getting smaller, then more around.
    for w in s.peaks() {
        let (lo, hi) = (s.foot(w), s.top(w));
        let mut z = lo;
        let mut at = w;
        while z < hi - 2.0 {
            let up = ((z - s.rim) / (hi - s.rim).max(1.0)).clamp(0.0, 1.0);
            let size = s.broad * (0.85 - 0.45 * up) * r.range(0.8, 1.15);
            let size = size.min((hi - z) * 0.72).max(s.thick * 0.8);
            piles.push((Vec2::new(at, z + size * 0.6), size));
            z += size * r.range(0.9, 1.1);
            at = (w + size * 0.3 * r.signed()).clamp(0.0, s.length());
        }
    }
    for k in 0..700 {
        let size = s.broad * (0.72 - 0.42 * k as f32 / 700.0) * r.range(0.85, 1.15);
        let w = r.range(0.0, s.length());
        let (lo, hi) = (s.foot(w), s.top(w) - size * 0.55);
        if s.top(w) - s.rim < size || hi < lo {
            continue;
        }
        let q = Vec2::new(w, r.range(lo, hi));
        // Stones lie flat, so they pack closer upwards.
        let free = piles.iter().chain(&spots).all(|(o, b)| {
            let d = (q - *o) * Vec2::new(1.0, 1.5);
            d.length() > 0.74 * (b + size)
        });
        if free {
            spots.push((q, size));
        }
    }
    spots.append(&mut piles);
    let stones = spots
        .into_iter()
        .map(|(q, size)| {
            let turn = Quat::from_rotation_z(s.yaw(q.x)) * Quat::from_rotation_x(0.3 * r.signed());
            let deep = (s.thick * 1.7).min(size * 1.1);
            // Clear of the speaker, which would shave them flat.
            Stone::new(
                s.at(q.x, q.y, (deep - s.thick).max(0.0) * 0.8),
                turn,
                Vec3::new(deep, size * 1.1, size * 0.68),
            )
        })
        .collect();
    let core = Node::smooth_union(ledge, 2.0);
    let mut out = held(stones, &core);
    out.push(core);
    vec![Node::smooth_union(out, a.blend.min(3.0))]
}

/// Foam under the skyline.
fn foam_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let half = (a.thickness * 0.34).min(s.thick * 0.8);
    let mut out: Vec<Node> = sheet(s, s.thick * 1.15, s.thick * 0.5)
        .into_iter()
        .map(|body| {
            let cell = s.broad * r.range(1.25, 1.6);
            Node::Foam(Box::new(Foam::new(body, cell, half, 0.0, 1.0, r)))
        })
        .collect();
    // Slim veins, so no scrap is left on its own.
    out.extend(veins(s, 0.8, 0.6, r));
    out
}

/// Wax built up into uneven spires.
fn wax_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let mut out = Vec::new();
    for w in s.stations(s.broad * 0.8, r) {
        let (lo, hi) = (s.foot(w), s.top(w));
        let size = s.thick * r.range(0.95, 1.45);
        let phase = r.range(0.0, TAU);
        let sway = s.thick * r.signed();
        let line = (0..=16)
            .map(|k| {
                let u = k as f32 / 16.0;
                let z = lo + (hi - size * 0.5 - lo).max(1.0) * u;
                let along = (w + sway * (u * 4.0 + phase).sin()).clamp(0.0, s.length());
                let lumps = 1.0 + 0.22 * (u * 15.0 + phase).sin();
                (s.at(along, z, 0.0), size * (1.25 - 0.7 * u) * lumps)
            })
            .collect();
        out.push(s.bar(line, Vec2::ONE, false, w));
    }
    let body = Node::smooth_union(out, 6.0);
    let depth = 0.4 + 0.7 * a.detail;
    vec![marks(body, Vec3::Z, 6.5, depth, 0.0, false, r)]
}

/// Bands sweeping up to the peaks and crossing on the way.
fn ribbon_side(s: &Panel, a: &Sculpture, r: &mut Rng) -> Vec<Node> {
    let half = (a.thickness * 0.45).min(s.thick * 0.8);
    let mut out = stems(s, 0.6);
    for tip in s.peaks() {
        let high = s.top(tip) - s.rim;
        for way in [-1.0, 1.0] {
            let foot = tip + way * s.broad * r.range(1.0, 2.2);
            let foot = foot.clamp(0.0, s.length());
            let lo = s.foot(tip);
            // One of each pair goes all the way up.
            let hi = s.top(tip)
                - half
                - if way > 0.0 {
                    0.0
                } else {
                    high * r.range(0.1, 0.4)
                };
            let bulge = s.thick * way * 0.5;
            let wide = s.broad * r.range(0.32, 0.5);
            let over = -way * s.broad * r.range(0.1, 0.5);
            let twist = r.signed() * 0.7;
            let at = |u: f32| {
                let ease = u * u * (3.0 - 2.0 * u);
                let w = foot + (tip - foot) * ease + over * (PI * u).sin();
                let z = lo + (hi - lo).max(2.0) * u;
                s.at(w.clamp(0.0, s.length()), z, bulge * (PI * u).sin())
            };
            let line: Vec<(Vec3, Vec3)> = (0..=28)
                .map(|k| {
                    let u = k as f32 / 28.0;
                    let along =
                        (at((u + 0.02).min(1.0)) - at((u - 0.02).max(0.0))).normalize_or(Vec3::Z);
                    let side = s.across(tip);
                    let side = (side - along * side.dot(along)).normalize_or(side);
                    let turned = Quat::from_axis_angle(along, twist * (PI * u).sin()) * side;
                    (at(u), turned * wide * (1.0 - 0.45 * u))
                })
                .collect();
            out.push(Band::node(&line, half, 0.6 * a.detail));
        }
    }
    out
}
