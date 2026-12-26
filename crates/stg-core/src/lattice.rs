//! Lattices: repeating cells that fill the space between the plates.
//!
//! There are two families. **Strut** patterns are networks of round bars. Their
//! nodes are laid out on a grid that is stretched to follow the plates, so the
//! outer cells are always whole and no bar is left dangling. **Sheet** patterns
//! are triply periodic surfaces (gyroid, Schwarz P) given a thickness and
//! trimmed to the space between the plates.

use std::collections::BTreeSet;
use std::f32::consts::{PI, TAU};

use glam::{IVec3, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::generator::Params;
use crate::rng::Rng;
use crate::sdf::{Aabb, Node, rotate2, smin};
use crate::section::{Profile, Section};

/// Most cells a lattice may have, so a tiny cell size can't hang the app.
const MAX_CELLS: f32 = 30_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    /// Body-centred: an X of four bars through every cell. No level bars, so
    /// air escapes upward when casting.
    Cross,
    /// The diamond crystal: four bars per joint, more open than `Cross`.
    Diamond,
    /// Octet truss: triangles everywhere, the stiffest and densest.
    Octet,
    /// Upright posts and level beams.
    Cubic,
    /// A smooth, continuously curving sheet.
    Gyroid,
    /// Schwarz P: a sheet of rounded chambers joined by round openings.
    Schwarz,
}

impl Pattern {
    pub const ALL: [Pattern; 6] = [
        Pattern::Cross,
        Pattern::Diamond,
        Pattern::Octet,
        Pattern::Cubic,
        Pattern::Gyroid,
        Pattern::Schwarz,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Pattern::Cross => "Cross-braced",
            Pattern::Diamond => "Diamond",
            Pattern::Octet => "Octet truss",
            Pattern::Cubic => "Cubic grid",
            Pattern::Gyroid => "Gyroid",
            Pattern::Schwarz => "Schwarz P",
        }
    }

    /// Cell width and height that suit this pattern at the default thickness:
    /// open enough to see through.
    pub fn suggested_cell(self) -> (f32, f32) {
        match self {
            Pattern::Cross => (45.0, 52.0),
            Pattern::Diamond => (50.0, 75.0),
            Pattern::Octet => (75.0, 104.0),
            Pattern::Cubic => (36.0, 36.0),
            Pattern::Gyroid => (70.0, 70.0),
            Pattern::Schwarz => (60.0, 60.0),
        }
    }

    pub fn is_sheet(self) -> bool {
        matches!(self, Pattern::Gyroid | Pattern::Schwarz)
    }
}

/// A repeating lattice between the plates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lattice {
    pub pattern: Pattern,
    /// Cell width, mm. Strut patterns round it so whole cells fit the plates.
    pub cell: f32,
    /// Cell height, mm. Taller than wide makes bars steeper, which prints and
    /// fills better.
    pub cell_height: f32,
    /// Bar diameter or sheet thickness at the bottom plate, mm.
    pub thickness_bottom: f32,
    /// Bar diameter or sheet thickness at the top plate, mm.
    pub thickness_top: f32,
    /// Fillet where bars meet each other and the plates, and rounding on the
    /// trimmed edges of sheets, mm.
    pub blend: f32,
    /// How uneven the cells are: 0 = perfectly regular, 1 = very distorted.
    pub irregularity: f32,
    /// Narrowing at mid height: 0.3 = 30% slimmer, negative bulges out.
    pub waist: f32,
    /// Rotation of the pattern from bottom to top, degrees.
    pub twist_deg: f32,
}

impl Default for Lattice {
    fn default() -> Self {
        Self::new(Pattern::Cross)
    }
}

impl Lattice {
    /// Default settings for a pattern, with cells sized to suit it.
    pub fn new(pattern: Pattern) -> Self {
        let (cell, cell_height) = pattern.suggested_cell();
        Self {
            pattern,
            cell,
            cell_height,
            thickness_bottom: 9.0,
            thickness_top: 7.0,
            blend: 3.0,
            irregularity: 0.15,
            waist: 0.0,
            twist_deg: 0.0,
        }
    }

    /// How far bars and sheets stay inside the plate edges, mm. At least the
    /// blend radius, or fillets would push the plates' sides out in ripples.
    fn edge_gap(&self) -> f32 {
        self.blend.max(1.0)
    }

    pub(crate) fn validate(&self, p: &Params) -> Result<(), String> {
        if self.cell < 4.0 || self.cell_height < 4.0 {
            return Err("lattice cells must be at least 4 mm".into());
        }
        let thick = self.thickness_bottom.max(self.thickness_top);
        if self.thickness_bottom <= 0.0 || self.thickness_top <= 0.0 {
            return Err("lattice thickness must be positive".into());
        }
        if thick > 0.75 * self.cell.min(self.cell_height) {
            return Err(format!(
                "lattice thickness {thick} mm would fill the cells: use bigger cells or thinner bars"
            ));
        }
        for (name, s) in [("bottom", &p.bottom), ("top", &p.top)] {
            if s.profile.inradius() < thick * 0.5 + self.edge_gap() {
                return Err(format!(
                    "{name} plate is too small for a {thick} mm thick lattice"
                ));
            }
        }
        if !(-1.0..=0.9).contains(&self.waist) {
            return Err("lattice waist must be between -1 and 0.9".into());
        }
        let n = grid(p, self).as_vec3();
        if n.x * n.y * n.z > MAX_CELLS {
            return Err("lattice cells are too small for a shape this size".into());
        }
        Ok(())
    }

    fn thickness(&self, t: f32) -> f32 {
        self.thickness_bottom + (self.thickness_top - self.thickness_bottom) * t
    }

    /// Sideways scale at `t` of the way up.
    fn scale(&self, t: f32) -> f32 {
        1.0 - self.waist * (PI * t).sin()
    }
}

/// Everything between the plates, as one node.
pub(crate) fn lattice(p: &Params, l: &Lattice, rng: &mut Rng) -> Node {
    if l.pattern.is_sheet() {
        Node::Sheet(Box::new(Sheet::new(p, l, rng)))
    } else {
        Node::Struts(Box::new(Struts::new(struts(p, l, rng), l.blend)))
    }
}

/// Half width and depth of a profile.
fn half_size(profile: &Profile) -> Vec2 {
    match *profile {
        Profile::Rect { width, depth, .. } => Vec2::new(width, depth) * 0.5,
        _ => Vec2::splat(profile.circumradius()),
    }
}

/// Whole cells along each axis.
fn grid(p: &Params, l: &Lattice) -> IVec3 {
    let size = half_size(&p.bottom.profile) + half_size(&p.top.profile);
    let span = p.height - p.bottom.thickness - p.top.thickness;
    Vec3::new(size.x / l.cell, size.y / l.cell, span / l.cell_height)
        .round()
        .max(Vec3::ONE)
        .as_ivec3()
}

// ----------------------------------------------------------------- struts

/// Bars of a pattern as pairs of nodes, in quarters of a cell.
fn bars(pattern: Pattern, n: IVec3) -> BTreeSet<([i32; 3], [i32; 3])> {
    let mut out = BTreeSet::new();
    let mut add = |a: IVec3, b: IVec3| {
        // Bars lying flat in a plate's face would only thicken the plate.
        if a.z == b.z && (a.z == 0 || a.z == 4 * n.z) {
            return;
        }
        let (a, b) = (a.to_array(), b.to_array());
        out.insert((a.min(b), a.max(b)));
    };
    let corners: [IVec3; 8] =
        std::array::from_fn(|i| IVec3::new(i as i32 & 1, i as i32 >> 1 & 1, i as i32 >> 2) * 4);
    let faces = [
        IVec3::new(0, 2, 2),
        IVec3::new(4, 2, 2),
        IVec3::new(2, 0, 2),
        IVec3::new(2, 4, 2),
        IVec3::new(2, 2, 0),
        IVec3::new(2, 2, 4),
    ];
    for z in 0..n.z {
        for y in 0..n.y {
            for x in 0..n.x {
                let o = IVec3::new(x, y, z) * 4;
                match pattern {
                    Pattern::Cubic => {
                        for (i, a) in corners.iter().enumerate() {
                            for b in &corners[i + 1..] {
                                if (*a - *b).length_squared() == 16 {
                                    add(o + *a, o + *b);
                                }
                            }
                        }
                    }
                    Pattern::Octet => {
                        for (i, f) in faces.iter().enumerate() {
                            for q in corners.iter().chain(&faces[i + 1..]) {
                                if (*f - *q).length_squared() == 8 {
                                    add(o + *f, o + *q);
                                }
                            }
                        }
                    }
                    Pattern::Diamond => {
                        for c in [[1, 1, 1], [3, 3, 1], [3, 1, 3], [1, 3, 3]].map(IVec3::from) {
                            for q in corners.iter().chain(&faces) {
                                if (c - *q).length_squared() == 3 {
                                    add(o + c, o + *q);
                                }
                            }
                        }
                    }
                    _ => {
                        for c in corners {
                            add(o + IVec3::splat(2), o + c);
                        }
                    }
                }
            }
        }
    }
    // Drop bars that end in mid-air, until none are left.
    loop {
        let mut joined = std::collections::BTreeMap::new();
        for q in out.iter().flat_map(|&(a, b)| [a, b]) {
            *joined.entry(q).or_insert(0) += 1;
        }
        let free = |q: &[i32; 3]| joined[q] == 1 && q[2] != 0 && q[2] != 4 * n.z;
        let before = out.len();
        out.retain(|(a, b)| !free(a) && !free(b));
        if out.len() == before {
            return out;
        }
    }
}

struct Strut {
    a: Vec3,
    b: Vec3,
    ra: f32,
    rb: f32,
}

fn struts(p: &Params, l: &Lattice, rng: &mut Rng) -> Vec<Strut> {
    let n = grid(p, l);
    let twist = l.twist_deg.to_radians();
    // Bars start a little inside the plates so they're firmly attached.
    let z0 = p.bottom.thickness - (l.thickness_bottom * 0.5).min(p.bottom.thickness * 0.5);
    let z1 = p.height - p.top.thickness + (l.thickness_top * 0.5).min(p.top.thickness * 0.5);
    let size = (half_size(&p.bottom.profile) + half_size(&p.top.profile)) / n.as_vec3().truncate();
    let wobble = Vec3::new(size.x, size.y, (z1 - z0) / n.z as f32) * 0.3 * l.irregularity;
    let seeds = rng.fork(1);

    let place = |q: [i32; 3]| {
        let f = Vec3::from(q.map(|v| v as f32)) / (4.0 * n.as_vec3());
        let uv = Vec2::new(f.x, f.y) * 2.0 - 1.0;
        let t = f.z;
        let lo = spread(&p.bottom, uv, 0.0, l.thickness_bottom * 0.5 + l.edge_gap());
        // The top is fitted to its plate after twisting, then untwisted, so
        // twisted bars still land on the plate.
        let hi = rotate2(
            spread(&p.top, uv, twist, l.thickness_top * 0.5 + l.edge_gap()),
            -twist,
        );
        let turn = p.bottom.rotation() + (p.top.rotation() - p.bottom.rotation() + twist) * t;
        let xy =
            p.bottom.offset().lerp(p.top.offset(), t) + rotate2(lo.lerp(hi, t) * l.scale(t), turn);
        let mut at = xy.extend(z0 + (z1 - z0) * t);
        if q[2] != 0 && q[2] != 4 * n.z {
            let id = q
                .iter()
                .fold(0u64, |h, &v| h.wrapping_mul(4099).wrapping_add(v as u64));
            let mut r = seeds.fork(id);
            at += Vec3::new(r.signed(), r.signed(), r.signed()) * wobble;
        }
        (at, l.thickness(t) * 0.5)
    };
    bars(l.pattern, n)
        .into_iter()
        .map(|(a, b)| {
            let ((a, ra), (b, rb)) = (place(a), place(b));
            Strut { a, b, ra, rb }
        })
        .collect()
}

/// Map `uv` in the square [-1, 1]² onto a plate, in the plate's own frame,
/// turned by `turn`. The square's edge lands `inset` inside the outline.
pub(crate) fn spread(s: &Section, uv: Vec2, turn: f32, inset: f32) -> Vec2 {
    let m = uv.abs().max_element();
    if m == 0.0 {
        return Vec2::ZERO;
    }
    let dir = rotate2(uv / m * half_size(&s.profile), turn);
    // Largest multiple of `dir` that stays inside; plates are convex.
    let (mut lo, mut hi) = (0.0, 2.0);
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if s.profile.sdf(dir * mid) <= -inset {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    dir * lo * m
}

/// A smoothly joined network of round bars. Lattices can have thousands, so
/// they're kept in a bounding box tree rather than a flat list.
#[derive(Clone, Debug)]
pub struct Struts {
    /// Bars as [`Node::Capsule`]s, ordered so each tree node owns a range.
    bars: Vec<Node>,
    tree: Vec<Branch>,
    /// Softness of the exponential blend, mm (0 = hard joints).
    soft: f32,
    bounds: Aabb,
}

#[derive(Clone, Debug)]
struct Branch {
    bounds: Aabb,
    range: (usize, usize),
    /// Index of the second child; the first follows its parent. 0 = leaf.
    right: usize,
}

impl Struts {
    fn new(struts: Vec<Strut>, blend: f32) -> Self {
        let mut bars: Vec<Node> = struts
            .into_iter()
            .map(|Strut { a, b, ra, rb }| Node::Capsule { a, b, ra, rb })
            .collect();
        let mut tree = Vec::new();
        let n = bars.len();
        split(&mut bars, 0, n, &mut tree);
        Self {
            // Two equal distances then blend exactly as much as `smin` does.
            soft: blend.max(0.0) / (4.0 * std::f32::consts::LN_2),
            // Joints of many bars swell by up to about one blend radius.
            bounds: tree[0].bounds.expand(blend.max(0.0)),
            bars,
            tree,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    pub fn eval(&self, p: Vec3) -> f32 {
        let nearest = self.nearest(0, p, f32::INFINITY);
        if self.soft <= 0.0 {
            return nearest;
        }
        // Unlike a chain of `smin`s this doesn't depend on the order of the
        // bars, so joints come out symmetrical. Bars further than this change
        // the result by well under a hundredth of a millimetre.
        let limit = nearest + 8.0 * self.soft;
        nearest - self.soft * self.weight(0, p, nearest, limit).ln()
    }

    fn nearest(&self, i: usize, p: Vec3, mut best: f32) -> f32 {
        let node = &self.tree[i];
        if node.bounds.distance(p) >= best {
            return best;
        }
        if node.right == 0 {
            let (a, b) = node.range;
            return self.bars[a..b].iter().fold(best, |d, c| d.min(c.eval(p)));
        }
        let (l, r) = (i + 1, node.right);
        let closer = |k: usize| (self.tree[k].bounds.center() - p).length_squared();
        let order = if closer(l) <= closer(r) {
            [l, r]
        } else {
            [r, l]
        };
        for k in order {
            best = self.nearest(k, p, best);
        }
        best
    }

    fn weight(&self, i: usize, p: Vec3, nearest: f32, limit: f32) -> f32 {
        let node = &self.tree[i];
        // Deep inside a thick bar the limit is negative, but the distance to the
        // box round the bar is never less than 0.
        if node.bounds.distance(p) >= limit.max(f32::MIN_POSITIVE) {
            return 0.0;
        }
        if node.right == 0 {
            let (a, b) = node.range;
            return self.bars[a..b]
                .iter()
                .map(|c| c.eval(p))
                .filter(|d| *d < limit)
                .map(|d| ((nearest - d) / self.soft).exp())
                .sum();
        }
        self.weight(i + 1, p, nearest, limit) + self.weight(node.right, p, nearest, limit)
    }
}

fn split(bars: &mut [Node], from: usize, to: usize, tree: &mut Vec<Branch>) {
    let part = &mut bars[from..to];
    let bounds = part
        .iter()
        .fold(Aabb::EMPTY, |b, c| b.union(Node::bounds(c)));
    let me = tree.len();
    tree.push(Branch {
        bounds,
        range: (from, to),
        right: 0,
    });
    if part.len() <= 4 {
        return;
    }
    let axis = bounds.size().max_position();
    let mid = part.len() / 2;
    part.select_nth_unstable_by(mid, |a, b| {
        a.bounds().center()[axis].total_cmp(&b.bounds().center()[axis])
    });
    split(bars, from, from + mid, tree);
    tree[me].right = tree.len();
    split(bars, from + mid, to, tree);
}

// ----------------------------------------------------------------- sheets

/// A thickened periodic surface, trimmed to the space between the plates.
#[derive(Clone, Debug)]
pub struct Sheet {
    l: Lattice,
    bottom: Section,
    top: Section,
    height: f32,
    phase: Vec3,
    warp: Vec3,
    bounds: Aabb,
}

impl Sheet {
    fn new(p: &Params, l: &Lattice, rng: &mut Rng) -> Self {
        let mut r = rng.fork(2);
        let mut random = || Vec3::new(r.range(0.0, TAU), r.range(0.0, TAU), r.range(0.0, TAU));
        let (phase, warp) = (random(), random());
        // Widest the envelope can get at any height.
        let bulge = 1.0 + (-l.waist).max(0.0);
        let reach = p
            .bottom
            .profile
            .circumradius()
            .max(p.top.profile.circumradius())
            * bulge;
        let (a, b) = (p.bottom.offset(), p.top.offset());
        Self {
            bounds: Aabb::new(
                (a.min(b) - reach).extend(p.bottom.thickness * 0.5),
                (a.max(b) + reach).extend(p.height - p.top.thickness * 0.5),
            ),
            l: l.clone(),
            bottom: p.bottom.clone(),
            top: p.top.clone(),
            height: p.height,
            phase,
            warp,
        }
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }

    /// How far up between the plates `z` is, 0 to 1.
    fn rise(&self, z: f32) -> f32 {
        let (z0, z1) = (self.bottom.thickness, self.height - self.top.thickness);
        ((z - z0) / (z1 - z0)).clamp(0.0, 1.0)
    }

    /// The raw surface function and the outline at `p`. Neither is a distance
    /// yet; `eval` divides each by how fast it changes.
    fn raw(&self, p: Vec3) -> (f32, f32) {
        let l = &self.l;
        let t = self.rise(p.z);
        let scale = l.scale(t);
        let xy = Vec2::new(p.x, p.y) - self.bottom.offset().lerp(self.top.offset(), t);
        let turn = self.bottom.rotation() + (self.top.rotation() - self.bottom.rotation()) * t;
        let q = rotate2(xy, -turn) / scale;
        let (lo, hi) = (self.bottom.profile.sdf(q), self.top.profile.sdf(q));
        let outline = (lo + (hi - lo) * t) * scale + l.edge_gap();

        let c = rotate2(q, -l.twist_deg.to_radians() * t);
        let c = Vec3::new(c.x / l.cell, c.y / l.cell, p.z / l.cell_height) * TAU;
        // Slow waves push the cells out of line.
        let w = c * 0.37 + self.warp;
        let c = c
            + self.phase
            + Vec3::new((w.y + w.z).sin(), (w.z + w.x).sin(), (w.x + w.y).sin()) * l.irregularity;
        let (s, k) = (c.map(f32::sin), c.map(f32::cos));
        let surface = match l.pattern {
            Pattern::Schwarz => k.element_sum(),
            _ => s.x * k.y + s.y * k.z + s.z * k.x,
        };
        (surface, outline)
    }

    /// Close to a true distance near the surface, so sheets come
    /// out at the thickness asked for.
    pub fn eval(&self, p: Vec3) -> f32 {
        const H: f32 = 0.05;
        let (g, e) = self.raw(p);
        let (mut dg, mut de) = (Vec3::ZERO, Vec3::ZERO);
        for i in 0..3 {
            let mut q = p;
            // Step towards mid height so the clamp in `rise` isn't crossed.
            let h = if i == 2 && p.z > self.height * 0.5 {
                -H
            } else {
                H
            };
            q[i] += h;
            let (gi, ei) = self.raw(q);
            dg[i] = (gi - g) / h;
            de[i] = (ei - e) / h;
        }
        // The slope vanishes midway between sheets; the second term keeps the
        // distance sensible there (it's tuned to the real spacing).
        let far = match self.l.pattern {
            Pattern::Schwarz => 0.37,
            _ => 0.72,
        } * TAU
            / self.l.cell.max(self.l.cell_height);
        let d = g.abs() / (dg.length_squared() + (far * g).powi(2)).sqrt().max(1e-6);
        let sheet = d - self.l.thickness(self.rise(p.z)) * 0.5;
        let outline = e / de.length().max(1.0);
        // Round the trimmed edges: knife edges mesh badly and chip in concrete.
        (-smin(-sheet, -outline, self.l.blend))
            .max(self.bounds.min.z - p.z)
            .max(p.z - self.bounds.max.z)
    }

    /// Safe bounds for skipping empty space: `eval` is only approximately a
    /// distance away from the surface, so allow for it being well over.
    pub fn range(&self, p: Vec3) -> (f32, f32) {
        let d = self.eval(p);
        (d.min(d * 0.6), d.max(d * 0.6))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generator::{Style, generate};

    fn params(l: Lattice) -> Params {
        Params {
            style: Style::Lattice(l),
            resolution: 2.0,
            ..Default::default()
        }
    }

    fn with(pattern: Pattern) -> Lattice {
        Lattice::new(pattern)
    }

    #[test]
    fn thick_bars_with_small_fillets_stay_solid() {
        for pattern in [Pattern::Cubic, Pattern::Diamond, Pattern::Octet] {
            let p = params(Lattice {
                thickness_bottom: 16.0,
                thickness_top: 13.0,
                blend: 1.0,
                ..with(pattern)
            });
            let s = generate(&p).unwrap().stats;
            let height = s.bounds.size().z;
            assert_eq!(s.pieces, 1, "{pattern:?}");
            assert!((height - p.height).abs() < 1.0, "{pattern:?}: {height} mm");
        }
    }

    /// Places where air would be caught if the shape is cast upside
    /// down through the bottom plate, so air rises towards Z = 0: a pocket is any patch of
    /// concrete with nothing below it (in the shape's own frame).
    fn air_pockets(p: &Params, step: f32) -> usize {
        let shape = p.build().unwrap();
        let b = shape.bounds();
        let n = (b.size() / step).ceil().as_ivec3() + 1;
        let (w, h) = (n.x as usize, n.y as usize);
        let layer = |k: i32| -> Vec<bool> {
            (0..w * h)
                .map(|i| {
                    let o = Vec3::new((i % w) as f32, (i / w) as f32, k as f32 + 0.5);
                    shape.eval(b.min + o * step) < 0.0
                })
                .collect()
        };
        let mut below = layer(0);
        let mut pockets = 0;
        for k in 1..n.z {
            let here = layer(k);
            let mut seen = vec![false; w * h];
            for start in 0..w * h {
                if !here[start] || seen[start] {
                    continue;
                }
                let (mut stack, mut held) = (vec![start], false);
                seen[start] = true;
                while let Some(i) = stack.pop() {
                    held |= below[i];
                    let (x, y) = (i % w, i / w);
                    let near = [
                        (x > 0).then(|| i - 1),
                        (x + 1 < w).then_some(i + 1),
                        (y > 0).then(|| i - w),
                        (y + 1 < h).then_some(i + w),
                    ];
                    for j in near.into_iter().flatten() {
                        if here[j] && !seen[j] {
                            seen[j] = true;
                            stack.push(j);
                        }
                    }
                }
                pockets += usize::from(!held);
            }
            below = here;
        }
        pockets
    }

    #[test]
    fn every_pattern_is_one_piece() {
        for pattern in Pattern::ALL {
            for seed in 1..4 {
                let p = Params {
                    seed,
                    ..params(with(pattern))
                };
                let s = generate(&p).unwrap().stats;
                assert_eq!(s.pieces, 1, "{pattern:?} seed {seed}");
                assert!(s.fit.fits, "{pattern:?}");
                assert!((s.bounds.size().z - p.height).abs() < 1.0, "{pattern:?}");
            }
        }
    }

    #[test]
    fn slanted_patterns_trap_no_air() {
        for pattern in [Pattern::Cross, Pattern::Diamond] {
            assert_eq!(air_pockets(&params(with(pattern)), 1.5), 0, "{pattern:?}");
        }
    }

    #[test]
    fn no_bar_ends_in_mid_air() {
        let n = IVec3::new(3, 4, 2);
        for pattern in Pattern::ALL.into_iter().filter(|p| !p.is_sheet()) {
            let bars = bars(pattern, n);
            for q in bars.iter().flat_map(|&(a, b)| [a, b]) {
                let joined = bars.iter().filter(|(a, b)| *a == q || *b == q).count();
                assert!(joined > 1 || q[2] == 0 || q[2] == 8, "{pattern:?} {q:?}");
            }
        }
    }

    #[test]
    fn bars_stay_on_every_kind_of_plate() {
        let profiles = [
            Profile::Circle { radius: 70.0 },
            Profile::Polygon {
                sides: 3,
                radius: 90.0,
            },
            Profile::Rect {
                width: 160.0,
                depth: 90.0,
                corner_radius: 30.0,
            },
        ];
        for profile in profiles {
            let l = Lattice {
                twist_deg: 50.0,
                ..Default::default()
            };
            let mut p = params(l.clone());
            p.bottom.profile = profile.clone();
            p.top.profile = profile.clone();
            for s in struts(&p, &l, &mut Rng::new(1)) {
                for (q, r) in [(s.a, s.ra), (s.b, s.rb)] {
                    if q.z < p.bottom.thickness || q.z > p.height - p.top.thickness {
                        let d = profile.sdf(q.truncate());
                        assert!(d <= -r, "{profile:?}: {q} is {d} from the edge");
                    }
                }
            }
        }
    }

    #[test]
    fn tree_matches_brute_force() {
        let l = with(Pattern::Octet);
        let p = params(l.clone());
        let s = Struts::new(struts(&p, &l, &mut Rng::new(1)), l.blend);
        let mut r = Rng::new(5);
        for _ in 0..500 {
            let q = Vec3::new(r.signed() * 90.0, r.signed() * 90.0, r.range(0.0, 120.0));
            let d: Vec<f32> = s.bars.iter().map(|b| b.eval(q)).collect();
            let m = d.iter().copied().fold(f32::INFINITY, f32::min);
            let sum: f32 = d.iter().map(|d| ((m - d) / s.soft).exp()).sum();
            let brute = m - s.soft * sum.ln();
            assert!((s.eval(q) - brute).abs() < 0.01, "at {q}");
        }
    }

    #[test]
    fn sheets_have_the_thickness_asked_for() {
        // March from the middle of the sheet out along the steepest direction.
        for pattern in [Pattern::Gyroid, Pattern::Schwarz] {
            let l = Lattice {
                thickness_bottom: 6.0,
                thickness_top: 6.0,
                irregularity: 0.0,
                cell_height: 40.0,
                cell: 40.0,
                ..with(pattern)
            };
            let p = params(l.clone());
            let s = Sheet::new(&p, &l, &mut Rng::new(1));
            let mut r = Rng::new(2);
            let mut tried = 0;
            while tried < 200 {
                let q = Vec3::new(r.signed() * 40.0, r.signed() * 40.0, r.range(40.0, 80.0));
                if s.raw(q).0.abs() > 0.01 {
                    continue;
                }
                tried += 1;
                let e = 0.05;
                let slope = Vec3::new(
                    s.raw(q + Vec3::X * e).0 - s.raw(q - Vec3::X * e).0,
                    s.raw(q + Vec3::Y * e).0 - s.raw(q - Vec3::Y * e).0,
                    s.raw(q + Vec3::Z * e).0 - s.raw(q - Vec3::Z * e).0,
                )
                .normalize();
                let edge = (0..200)
                    .map(|i| i as f32 * 0.05)
                    .find(|&x| s.eval(q + slope * x) > 0.0)
                    .unwrap();
                assert!((edge - 3.0).abs() < 0.5, "{pattern:?}: half is {edge} mm");
            }
        }
    }

    #[test]
    fn seed_and_waist_change_the_shape() {
        let volume = |l: Lattice, seed| {
            let p = Params { seed, ..params(l) };
            generate(&p).unwrap().mesh
        };
        let a = volume(Lattice::default(), 1);
        assert_ne!(a.vertices, volume(Lattice::default(), 2).vertices);
        let slim = Lattice {
            waist: 0.4,
            ..Default::default()
        };
        assert!(volume(slim, 1).volume() < a.volume());
    }

    #[test]
    fn unusable_settings_are_rejected() {
        let bad = [
            Lattice {
                cell: 1.0,
                ..Default::default()
            },
            Lattice {
                cell: 4.0,
                cell_height: 4.0,
                thickness_bottom: 1.0,
                thickness_top: 1.0,
                ..Default::default()
            },
            Lattice {
                thickness_bottom: 40.0,
                ..Default::default()
            },
            Lattice {
                thickness_top: 0.0,
                ..Default::default()
            },
        ];
        for l in bad {
            assert!(params(l.clone()).validate().is_err(), "{l:?}");
        }
    }
}
