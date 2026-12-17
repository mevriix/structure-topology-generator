//! The forms that fill the space between the plates.
//!
//! Each style turns its settings plus a seeded RNG into SDF nodes. The
//! generator adds the plates, blending, weathering and final trimming.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::generator::Params;
use crate::rng::Rng;
use crate::sdf::{Node, rotate2};
use crate::section::{Profile, Section};

// ---------------------------------------------------------------- strands

/// Curving tapered strands from the bottom plate to the top, blended together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Strands {
    /// Number of strands.
    pub count: u32,
    /// Strand radius where it meets the bottom plate, mm.
    pub radius_bottom: f32,
    /// Strand radius where it meets the top plate, mm.
    pub radius_top: f32,
    /// How far strands bow sideways, mm.
    pub wander: f32,
    /// Amplitude of the smaller wiggles along each strand, mm.
    pub wiggle: f32,
    /// How far strands rotate around the centre from bottom to top, degrees.
    pub twist_deg: f32,
    /// Fillet radius where strands meet each other and the plates, mm.
    pub blend: f32,
    /// Where strands attach: 0 = all at the centre, 1 = right at the plate edge.
    pub spread: f32,
    /// Capsule segments per strand. More is smoother and slower.
    pub segments: u32,
}

impl Default for Strands {
    fn default() -> Self {
        Self {
            count: 7,
            radius_bottom: 7.0,
            radius_top: 4.5,
            wander: 25.0,
            wiggle: 5.0,
            twist_deg: 40.0,
            blend: 10.0,
            spread: 0.75,
            segments: 24,
        }
    }
}

/// The shared shape of a strand or stem: a cubic Bézier from plate to plate
/// with sideways wiggles that fade out at both ends.
struct Curve {
    p: [Vec3; 4],
    freq: (f32, f32),
    phase: (f32, f32),
    wiggle: f32,
}

impl Curve {
    fn point(&self, t: f32) -> Vec3 {
        let [p0, p1, p2, p3] = self.p;
        let u = 1.0 - t;
        let b =
            p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t);
        let env = (PI * t).sin();
        let w = Vec3::new(
            (TAU * self.freq.0 * t + self.phase.0).sin(),
            (TAU * self.freq.1 * t + self.phase.1).sin(),
            0.0,
        );
        b + w * self.wiggle * env
    }

    fn tangent(&self, t: f32) -> Vec3 {
        let (a, b) = ((t - 0.01).max(0.0), (t + 0.01).min(1.0));
        (self.point(b) - self.point(a)).normalize_or(Vec3::Z)
    }
}

/// Settings shared by everything that runs plate to plate.
struct Run {
    radius_bottom: f32,
    radius_top: f32,
    wander: f32,
    wiggle: f32,
    twist: f32,
    spread: f32,
}

/// Build the curve for run `i` of `n`. Consumes `r` in a fixed order so seeds
/// stay stable.
fn run_curve(p: &Params, run: &Run, i: usize, n: usize, base_phase: f32, r: &mut Rng) -> Curve {
    let z_start = p.bottom.thickness * 0.5;
    let z_end = p.height - p.top.thickness * 0.5;
    let rise = z_end - z_start;
    let a0 = base_phase + TAU * i as f32 / n as f32 + r.signed() * PI / n as f32 * 0.6;
    let a1 = a0 + run.twist + r.signed() * PI / n as f32 * 0.4;
    let start = anchor(
        &p.bottom,
        a0,
        run.spread * r.range(0.65, 1.0),
        run.radius_bottom,
    );
    let end = anchor(&p.top, a1, run.spread * r.range(0.65, 1.0), run.radius_top);
    let p0 = start.extend(z_start);
    let p3 = end.extend(z_end);
    // Handles rise vertically from each plate so runs leave the plates
    // cleanly, then bow sideways by up to `wander`.
    let mut bow = || Vec3::new(r.signed(), r.signed(), 0.0) * run.wander;
    let p1 = p0 + Vec3::Z * rise * 0.35 + bow();
    let p2 = p3 - Vec3::Z * rise * 0.35 + bow();
    let freq = (r.range(1.0, 3.0), r.range(1.0, 3.0));
    let phase = (r.range(0.0, TAU), r.range(0.0, TAU));
    Curve {
        p: [p0, p1, p2, p3],
        freq,
        phase,
        wiggle: run.wiggle,
    }
}

/// Chain of tapered capsules along `f(t)` for t in 0..=1.
fn tube(nodes: &mut Vec<Node>, segs: usize, f: impl Fn(f32) -> Vec3, radius: impl Fn(f32) -> f32) {
    let mut prev = f(0.0);
    for j in 1..=segs {
        let (t0, t1) = ((j - 1) as f32 / segs as f32, j as f32 / segs as f32);
        let next = f(t1);
        nodes.push(Node::Capsule {
            a: prev,
            b: next,
            ra: radius(t0),
            rb: radius(t1),
        });
        prev = next;
    }
}

pub(crate) fn strands(p: &Params, s: &Strands, rng: &mut Rng) -> Vec<Node> {
    let n = s.count as usize;
    let segs = s.segments as usize;
    let base_phase = rng.range(0.0, TAU);
    let run = Run {
        radius_bottom: s.radius_bottom,
        radius_top: s.radius_top,
        wander: s.wander,
        wiggle: s.wiggle,
        twist: s.twist_deg.to_radians(),
        spread: s.spread,
    };
    let mut nodes = Vec::with_capacity(n * segs);
    for i in 0..n {
        let mut r = rng.fork(i as u64 + 1);
        let c = run_curve(p, &run, i, n, base_phase, &mut r);
        tube(
            &mut nodes,
            segs,
            |t| c.point(t),
            |t| s.radius_bottom + (s.radius_top - s.radius_bottom) * t,
        );
    }
    nodes
}

/// A point on the plate, pulled in so a run of `radius` stays on the plate.
fn anchor(section: &Section, angle: f32, fraction: f32, radius: f32) -> Vec2 {
    let edge = section.profile.radius_at(angle - section.rotation());
    let max_frac = ((edge - radius - 1.0) / edge).max(0.0);
    section.point_at(angle, fraction.min(max_frac))
}

// ---------------------------------------------------------------- tendrils

/// Vine-like stems from plate to plate, with side branches that end in curls.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tendrils {
    /// Number of main stems.
    pub stems: u32,
    /// Stem radius at the bottom plate, mm.
    pub radius_bottom: f32,
    /// Stem radius at the top plate, mm.
    pub radius_top: f32,
    /// How far stems bow sideways, mm.
    pub wander: f32,
    /// Small waves along each stem, mm.
    pub wiggle: f32,
    /// Rotation around the centre from bottom to top, degrees.
    pub twist_deg: f32,
    /// Side branches per stem.
    pub branches: u32,
    /// Typical branch length before it curls, mm.
    pub branch_length: f32,
    /// Branch thickness as a fraction of the stem where it starts.
    pub branch_ratio: f32,
    /// Branch direction: -1 droops down, 0 level, 1 reaches up.
    pub rise: f32,
    /// Turns of the curl at each branch tip (0 = straight tips).
    pub curl: f32,
    /// Radius of the curls, mm.
    pub curl_size: f32,
    /// Thinnest allowed tip, mm. Keep it castable: 2.5 mm or more for concrete.
    pub min_radius: f32,
    /// Fillet where branches meet stems and plates, mm.
    pub blend: f32,
    /// Where stems attach: 0 = centre, 1 = plate edge.
    pub spread: f32,
}

impl Default for Tendrils {
    fn default() -> Self {
        Self {
            stems: 5,
            radius_bottom: 8.0,
            radius_top: 5.0,
            wander: 20.0,
            wiggle: 4.0,
            twist_deg: 70.0,
            branches: 3,
            branch_length: 30.0,
            branch_ratio: 0.6,
            rise: 0.3,
            curl: 0.9,
            curl_size: 11.0,
            min_radius: 2.5,
            blend: 6.0,
            spread: 0.7,
        }
    }
}

pub(crate) fn tendrils(p: &Params, s: &Tendrils, rng: &mut Rng) -> Vec<Node> {
    let n = s.stems as usize;
    let segs = 28;
    let base_phase = rng.range(0.0, TAU);
    let run = Run {
        radius_bottom: s.radius_bottom,
        radius_top: s.radius_top,
        wander: s.wander,
        wiggle: s.wiggle,
        twist: s.twist_deg.to_radians(),
        spread: s.spread,
    };
    let centre = (p.bottom.offset() + p.top.offset()) * 0.5;
    let stem_r = |t: f32| s.radius_bottom + (s.radius_top - s.radius_bottom) * t;
    let mut nodes = Vec::new();

    for i in 0..n {
        let mut r = rng.fork(i as u64 + 1);
        let c = run_curve(p, &run, i, n, base_phase, &mut r);
        tube(&mut nodes, segs, |t| c.point(t), stem_r);

        let mut br = rng.fork(1000 + i as u64);
        for b in 0..s.branches {
            // Spread branches along the stem, avoiding the very ends.
            let slot = (b as f32 + br.range(0.2, 0.8)) / s.branches as f32;
            let t0 = 0.12 + 0.76 * slot;
            let base = c.point(t0);
            let along = c.tangent(t0);
            // Head outward from the middle, with some randomness.
            let out = (base.truncate() - centre).normalize_or(Vec2::X);
            let out = rotate2(out, br.signed() * 1.1).extend(0.0);
            let up = (s.rise + br.signed() * 0.25).clamp(-1.0, 1.0) * 0.9;
            let mut dir = (out * (1.0 - up.abs()) + Vec3::Z * up).normalize_or(out);
            let r0 = (stem_r(t0) * s.branch_ratio).max(s.min_radius);
            let length = s.branch_length * br.range(0.6, 1.3);
            let steps = 10;
            let step = length / steps as f32;

            // Grow: start a little inside the stem, bend randomly as we go.
            let mut pts =
                vec![base - (dir - along * along.dot(dir)).normalize_or(dir) * stem_r(t0) * 0.3];
            let bend = Vec3::new(br.signed(), br.signed(), br.signed() * 0.5) * 0.18;
            for _ in 0..steps {
                dir = (dir + bend + Vec3::new(br.signed(), br.signed(), br.signed()) * 0.08)
                    .normalize_or(dir);
                pts.push(*pts.last().unwrap() + dir * step);
            }

            // Curl: a shrinking spiral that leaves the branch tangentially.
            if s.curl > 0.0 {
                let end = *pts.last().unwrap();
                let side = dir.cross(Vec3::Z).normalize_or(Vec3::X);
                let mut normal = side.cross(dir).normalize_or(Vec3::Z);
                if br.f32() < 0.5 {
                    normal = -normal; // curl up or down
                }
                // Keep the spiral open enough that its turns don't fuse
                // together: at least ~3 tube widths across.
                let rho0 = (s.curl_size * br.range(0.8, 1.2)).max(r0 * 3.0);
                let centre_c = end + normal * rho0;
                let turns = s.curl * br.range(0.8, 1.2);
                let csteps = (turns * 14.0).ceil().max(4.0) as usize;
                for k in 1..=csteps {
                    let f = k as f32 / csteps as f32;
                    let th = f * turns * TAU;
                    let rho = rho0 * (1.0 - 0.45 * f);
                    pts.push(centre_c + (dir * th.sin() - normal * th.cos()) * rho);
                }
            }

            let total = pts.len() - 1;
            let tip = s.min_radius.min(r0);
            for (k, w) in pts.windows(2).enumerate() {
                let (f0, f1) = (k as f32 / total as f32, (k + 1) as f32 / total as f32);
                let rad = |f: f32| r0 + (tip - r0) * f;
                nodes.push(Node::Capsule {
                    a: w[0],
                    b: w[1],
                    ra: rad(f0),
                    rb: rad(f1),
                });
            }
        }
    }
    nodes
}

// ---------------------------------------------------------------- brutalist

/// Stacked slabs on piers and fins, with chamfered edges and optional voids.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brutalist {
    /// Intermediate slabs between the plates.
    pub levels: u32,
    /// Piers in each gap between slabs.
    pub piers: u32,
    /// Typical pier width, mm.
    pub pier_size: f32,
    /// Chance that a pier becomes a long wall-like fin (0 to 1).
    pub fins: f32,
    /// Thickness of the intermediate slabs, mm.
    pub slab_thickness: f32,
    /// Slab size relative to the plates (1 = same size).
    pub slab_scale: f32,
    /// Random sideways shift of each slab, mm (makes cantilevers).
    pub shift: f32,
    /// Rotation added at each level, degrees (a stepped twist).
    pub rotation_step: f32,
    /// Random extra rotation per level, degrees.
    pub rotation_jitter: f32,
    /// Width of a solid central core, mm (0 = none).
    pub core: f32,
    /// Rectangular openings punched through the form.
    pub voids: u32,
    /// Bevel on every edge, mm.
    pub chamfer: f32,
    /// Fillet where parts meet, mm (0 = hard joints).
    pub blend: f32,
}

impl Default for Brutalist {
    fn default() -> Self {
        Self {
            levels: 2,
            piers: 4,
            pier_size: 18.0,
            fins: 0.25,
            slab_thickness: 10.0,
            slab_scale: 0.85,
            shift: 12.0,
            rotation_step: 0.0,
            rotation_jitter: 6.0,
            core: 0.0,
            voids: 0,
            chamfer: 1.5,
            blend: 0.0,
        }
    }
}

/// Half width and depth of a profile's footprint, for sizing slabs.
fn half_extents(profile: &Profile) -> Vec2 {
    match *profile {
        Profile::Circle { radius } => Vec2::splat(radius * 0.85),
        Profile::Rect { width, depth, .. } => Vec2::new(width, depth) * 0.5,
        Profile::Polygon { .. } => Vec2::splat(profile.inradius() * 0.9),
    }
}

struct Level {
    centre: Vec2,
    half: Vec2,
    rotation: f32,
    /// Bottom and top of the slab (or plate), mm.
    z: (f32, f32),
}

/// Returns the solid parts and the voids to cut from them.
pub(crate) fn brutalist(p: &Params, s: &Brutalist, rng: &mut Rng) -> (Vec<Node>, Vec<Node>) {
    let mut parts = Vec::new();
    let mut voids = Vec::new();
    let zb = p.bottom.thickness;
    let zt = p.height - p.top.thickness;
    let span = zt - zb;
    let hb = half_extents(&p.bottom.profile);
    let ht = half_extents(&p.top.profile);
    let n = s.levels as usize;

    let mut levels = vec![Level {
        centre: p.bottom.offset(),
        half: hb,
        rotation: p.bottom.rotation(),
        z: (0.0, zb),
    }];
    let mut lr = rng.fork(1);
    for k in 1..=n {
        let f = k as f32 / (n + 1) as f32;
        let jitter = lr.signed() * 0.25 / (n + 1) as f32;
        let zc = zb + span * (f + jitter);
        let half_t = (s.slab_thickness * 0.5).min(span / (n as f32 * 2.0 + 2.0));
        let half =
            (hb.lerp(ht, f) * s.slab_scale * Vec2::new(lr.range(0.85, 1.1), lr.range(0.85, 1.1)))
                .max(Vec2::splat(5.0));
        let centre = p.bottom.offset().lerp(p.top.offset(), f)
            + Vec2::new(lr.signed(), lr.signed()) * s.shift;
        let rotation = p.bottom.rotation()
            + (p.top.rotation() - p.bottom.rotation()) * f
            + (s.rotation_step * k as f32 + lr.signed() * s.rotation_jitter).to_radians();
        let level = Level {
            centre,
            half,
            rotation,
            z: (zc - half_t, zc + half_t),
        };
        parts.push(cuboid(
            level.centre,
            level.half,
            level.z,
            level.rotation,
            s.chamfer,
        ));
        levels.push(level);
    }
    levels.push(Level {
        centre: p.top.offset(),
        half: ht,
        rotation: p.top.rotation(),
        z: (zt, p.height),
    });

    // Piers in each bay, placed where the slabs above and below overlap.
    let mut pr = rng.fork(2);
    for (b, pair) in levels.windows(2).enumerate() {
        let (lo, hi) = (&pair[0], &pair[1]);
        let z = (lo.z.1 - 0.5, hi.z.0 + 0.5);
        if z.1 <= z.0 {
            continue;
        }
        let mid = (lo.centre + hi.centre) * 0.5;
        let reach = lo.half.min(hi.half) - (lo.centre - hi.centre).abs() * 0.5;
        let reach = reach.max(Vec2::splat(s.pier_size * 0.6));
        // Without a core, every bay needs at least one pier or slabs float.
        let count = if s.core > 0.0 {
            s.piers as usize
        } else {
            (s.piers as usize).max(1)
        };
        let base = pr.range(0.0, TAU) * if b % 2 == 0 { 0.0 } else { 1.0 } + PI / 4.0;
        for m in 0..count {
            let a = base + TAU * m as f32 / count as f32 + pr.signed() * 0.2;
            let f = pr.range(0.55, 0.8);
            let mut half = Vec2::new(pr.range(0.7, 1.3), pr.range(0.7, 1.3)) * s.pier_size * 0.5;
            if pr.f32() < s.fins {
                // A fin: long in the direction around the centre.
                if a.cos().abs() > a.sin().abs() {
                    half.y *= 3.0;
                } else {
                    half.x *= 3.0;
                }
            }
            // Slide the pier in towards the middle until it stands fully on
            // both the slab below and the slab above.
            let mut centre = mid;
            for step in 0..8 {
                let shrink = 1.0 - step as f32 / 8.0;
                let local = Vec2::new(a.cos() * reach.x, a.sin() * reach.y) * f * shrink;
                let c = mid + rotate2(local, lo.rotation);
                if on_level(lo, c, half, lo.rotation) && on_level(hi, c, half, lo.rotation) {
                    centre = c;
                    break;
                }
            }
            // Still hanging off a narrow slab: shrink it to fit the overlap.
            let fit = |l: &Level| {
                let local = rotate2(centre - l.centre, -l.rotation).abs();
                (l.half - local).max(Vec2::splat(1.0)) * 0.95
            };
            if !(on_level(lo, centre, half, lo.rotation) && on_level(hi, centre, half, lo.rotation))
            {
                let room = fit(lo).min(fit(hi));
                half = half.min(Vec2::splat(room.min_element() / std::f32::consts::SQRT_2));
            }
            parts.push(cuboid(centre, half, z, lo.rotation, s.chamfer));
        }
    }

    if s.core > 0.0 {
        let c = p.bottom.offset().lerp(p.top.offset(), 0.5);
        parts.push(cuboid(
            c,
            Vec2::splat(s.core * 0.5),
            (zb - 0.5, zt + 0.5),
            p.bottom.rotation(),
            s.chamfer,
        ));
    }

    let mut vr = rng.fork(3);
    let size = hb.max(ht);
    for _ in 0..s.voids {
        let zc = zb + span * vr.range(0.15, 0.85);
        let h = span * vr.range(0.08, 0.2);
        // Long thin box straight through, along X or Y.
        let along_x = vr.f32() < 0.5;
        let w = vr.range(0.15, 0.4) * size.min_element();
        let half = if along_x {
            Vec2::new(size.x * 2.0, w)
        } else {
            Vec2::new(w, size.y * 2.0)
        };
        let off = Vec2::new(vr.signed(), vr.signed()) * size * 0.4;
        voids.push(cuboid(
            p.bottom.offset() + off,
            half,
            (zc - h, zc + h),
            p.bottom.rotation(),
            0.0,
        ));
    }
    (parts, voids)
}

/// Whether a box of `half` extents at `centre` (rotated `rotation`) lies
/// within the footprint of `level`.
fn on_level(level: &Level, centre: Vec2, half: Vec2, rotation: f32) -> bool {
    let rel = rotation - level.rotation;
    // Footprint of the rotated box, measured in the level's frame.
    let (s, c) = rel.sin_cos();
    let ext = Vec2::new(
        c.abs() * half.x + s.abs() * half.y,
        s.abs() * half.x + c.abs() * half.y,
    );
    let local = rotate2(centre - level.centre, -level.rotation).abs();
    local.x + ext.x <= level.half.x && local.y + ext.y <= level.half.y
}

fn cuboid(centre: Vec2, half: Vec2, z: (f32, f32), rotation: f32, chamfer: f32) -> Node {
    let hz = (z.1 - z.0) * 0.5;
    let chamfer = chamfer.min(half.min_element()).min(hz).max(0.0);
    Node::Cuboid {
        center: centre.extend(z.0 + hz),
        half: half.extend(hz),
        rotation,
        chamfer,
    }
}
