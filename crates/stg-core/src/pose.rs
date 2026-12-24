//! Tilting the top plate, and sliding it sideways.
//!
//! Every style builds its form between two level plates. To tilt the top one,
//! the finished shape is bent as a whole: the bottom plate stays put, the top
//! plate turns rigidly about the middle of its underside, and everything in
//! between is stretched on the side that rises and squeezed on the side that
//! drops. Nothing is cut or added, so whatever joined the plates while they
//! were level still joins them, with the same fillets.
//!
//! Most styles lean across to an offset top plate by themselves. Those built
//! around one upright axis can't, so they are made with the plates in line and
//! slid across by the same bend.

use glam::{Mat2, Quat, Vec2, Vec3};

use crate::generator::Params;
use crate::local::Wrap;
use crate::sdf::{Aabb, Node};

/// Most the top plate may lean, degrees.
pub const MAX_TILT_DEG: f32 = 60.0;

/// Least space to leave between the plates where they come closest, mm.
const MIN_GAP: f32 = 5.0;

/// How the top plate sits relative to the level bottom plate.
#[derive(Clone, Debug)]
struct Frame {
    /// Centres of the bottom and top plates.
    centre: (Vec2, Vec2),
    /// How far the top plate still has to slide across from where it was built.
    slide: Vec2,
    /// Top of the bottom plate, and underside of the top plate at its centre.
    z: (f32, f32),
    turn: Quat,
    /// Which way the top plate faces, and the slope of its plane.
    normal: Vec3,
    slope: Vec2,
    /// `turn` as it acts on points in the plate's plane, seen from above.
    flat: Mat2,
    /// Below this gap the plate's plane is bent up so it never meets the
    /// bottom plate, however far out you go.
    floor: f32,
}

impl Frame {
    fn new(p: &Params, slide: Vec2) -> Self {
        let turn = p.top_turn();
        let normal = turn * Vec3::Z;
        Self {
            centre: (p.bottom.offset(), p.top.offset()),
            slide,
            z: (p.bottom.thickness, p.height - p.top.thickness),
            turn,
            normal,
            slope: -normal.truncate() / normal.z,
            flat: Mat2::from_cols((turn * Vec3::X).truncate(), (turn * Vec3::Y).truncate()),
            floor: MIN_GAP.min(p.gap() * 0.5),
        }
    }

    fn span(&self) -> f32 {
        self.z.1 - self.z.0
    }

    /// Height of the top plate's plane above the bottom plate over `xy`.
    fn plane(&self, xy: Vec2) -> f32 {
        self.span() + self.slope.dot(xy - self.centre.1)
    }

    /// The same, but never zero or less.
    fn gap(&self, xy: Vec2) -> f32 {
        let g = self.plane(xy);
        if g >= self.floor {
            g
        } else {
            self.floor * (g / self.floor - 1.0).exp()
        }
    }

    /// Where a point of the level shape ends up.
    fn apply(&self, q: Vec3) -> Vec3 {
        let t = (q.z - self.z.0) / self.span();
        if t <= 0.0 {
            return q;
        }
        if t >= 1.0 {
            let pivot = self.centre.1.extend(self.z.1);
            return pivot + self.turn * (q + self.slide.extend(0.0) - pivot);
        }
        let c = self.centre.0.lerp(self.centre.1, t);
        let from = q.truncate() + self.slide * t - c;
        let xy = c + from.lerp(self.flat * from, t);
        xy.extend(self.z.0 + t * self.plane(xy))
    }

    /// The point of the level shape that ends up at `p`.
    fn undo(&self, p: Vec3) -> Vec3 {
        let xy = p.truncate();
        let rise = p.z - self.z.0;
        if rise <= 0.0 {
            return p;
        }
        let gap = self.gap(xy);
        if rise >= gap {
            let above = (rise - gap) * self.normal.z;
            let from = xy - self.centre.1 - self.normal.truncate() * above;
            let to = self.centre.1 - self.slide;
            return (to + self.flat.inverse() * from).extend(self.z.1 + above);
        }
        let t = rise / gap;
        let c = self.centre.0.lerp(self.centre.1, t);
        let mix = Mat2::IDENTITY * (1.0 - t) + self.flat * t;
        (c - self.slide * t + mix.inverse() * (xy - c)).extend(self.z.0 + t * self.span())
    }
}

/// Check that the tilted top plate stays clear of the bottom one.
pub(crate) fn validate(p: &Params) -> Result<(), String> {
    let [x, y] = p.top_tilt_deg;
    let total = x.hypot(y);
    if total.is_nan() || total > MAX_TILT_DEG {
        return Err(format!(
            "the top plate can tilt at most {MAX_TILT_DEG}° in total"
        ));
    }
    if !p.is_tilted() {
        return Ok(());
    }
    let f = Frame::new(p, Vec2::ZERO);
    let mut low = f32::INFINITY;
    for i in 0..360 {
        let edge = p.top.point_at((i as f32).to_radians(), 1.0);
        for z in [f.z.1, p.height] {
            low = low.min(f.plane(f.apply(edge.extend(z)).truncate()));
        }
    }
    if low < f.floor {
        return Err(format!(
            "tilted this far, the top plate runs into the bottom one: \
             set the distance between them to at least {:.0} mm, or tilt it less",
            (p.gap() + MIN_GAP - low).ceil()
        ));
    }
    Ok(())
}

/// A shape built between level plates, bent so the top one is in its place.
#[derive(Clone, Debug)]
pub struct Pose {
    base: Node,
    frame: Frame,
    /// Limits on how much distances are stretched; see [`Pose::shrink`].
    skew: f32,
    bounds: Aabb,
}

impl Pose {
    /// Pose `base`, whose top plate was built `slide` short of its place in `p`.
    pub(crate) fn new(base: Node, p: &Params, slide: Vec2) -> Self {
        let frame = Frame::new(p, slide);
        let b = base.bounds();
        // At any one height the bend is a straight stretch and turn, so the
        // extremes are at the corners of the level box.
        let mut bounds = Aabb::EMPTY;
        let steps = 32;
        for k in 0..=steps {
            let z = b.min.z + (b.max.z - b.min.z) * k as f32 / steps as f32;
            for (x, y) in [
                (b.min.x, b.min.y),
                (b.max.x, b.min.y),
                (b.min.x, b.max.y),
                (b.max.x, b.max.y),
            ] {
                let q = frame.apply(Vec3::new(x, y, z));
                bounds = bounds.union(Aabb::new(q, q));
            }
        }
        bounds = bounds.expand(1.0);
        bounds.min.z = b.min.z;

        let reach = (frame.centre.1 - frame.centre.0).length() + b.size().truncate().length();
        let lean = frame.slope.length();
        let sideways = (1.0 / frame.normal.z - 1.0) * reach + slide.length();
        let skew = frame.span() * lean + sideways * (1.0 + lean * lean).sqrt();
        Self {
            base,
            frame,
            skew,
            bounds,
        }
    }

    /// Turn a distance `d` in the level shape into one that is certainly free
    /// of any surface around `p`. Going down the slope squeezes things harder,
    /// so this allows for the gap closing over that distance.
    fn shrink(&self, d: f32, p: Vec3) -> f32 {
        let gap = self.frame.gap(p.truncate());
        let squeeze = self.frame.span().max(gap / self.frame.normal.z) + self.skew;
        d * gap / (squeeze + self.frame.slope.length() * d.abs())
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

impl Wrap for Pose {
    fn base(&self) -> &Node {
        &self.base
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        base(self.frame.undo(p))
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        let (lo, hi) = base(self.frame.undo(p));
        (
            if lo > 0.0 {
                self.shrink(lo, p).max(self.bounds.distance(p))
            } else {
                lo
            },
            if hi < 0.0 { self.shrink(hi, p) } else { hi },
        )
    }

    /// [`Pose::shrink`] the other way round.
    fn spread(&self, p: Vec3, r: f32) -> f32 {
        let gap = self.frame.gap(p.truncate());
        let squeeze = self.frame.span().max(gap / self.frame.normal.z) + self.skew;
        let left = gap - r * self.frame.slope.length();
        if left > 0.0 {
            r * squeeze / left
        } else {
            f32::INFINITY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate;
    use crate::generator::{Brutalist, Lattice, Pattern, Sculpture, Shape, Strands, Style};
    use crate::weathering::Weathering;

    fn tilted(x: f32, y: f32, offset: [f32; 2]) -> Params {
        let mut p = Params {
            top_tilt_deg: [x, y],
            resolution: 2.0,
            ..Default::default()
        };
        p.top.offset = offset;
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

    #[test]
    fn undo_reverses_apply() {
        let f = Frame::new(&tilted(25.0, -15.0, [30.0, 10.0]), Vec2::new(12.0, 18.0));
        for i in 0..500 {
            let q = Vec3::new(
                (i * 37 % 160) as f32 - 80.0,
                (i * 53 % 160) as f32 - 80.0,
                (i * 71 % 140) as f32 - 10.0,
            );
            let back = f.undo(f.apply(q));
            assert!((back - q).length() < 0.01, "{q} came back as {back}");
        }
    }

    #[test]
    fn both_plates_keep_their_exact_shape() {
        let p = tilted(20.0, 10.0, [25.0, -15.0]);
        let shape = p.build().unwrap();
        let pivot = Vec3::new(25.0, -15.0, 112.0);
        // Just inside and outside each face, near the edges of the plate.
        for (x, y) in [(0.0, 0.0), (60.0, 70.0), (-60.0, 70.0), (60.0, -70.0)] {
            let top = |up: f32| shape.eval(pivot + p.top_turn() * Vec3::new(x, y, up));
            assert!(top(0.2) < 0.0 && top(7.8) < 0.0, "at {x}, {y}");
            assert!(top(8.2) > 0.0, "at {x}, {y}");
            assert!(shape.eval(Vec3::new(x, y, 0.2)) < 0.0);
            assert!(shape.eval(Vec3::new(x, y, -0.2)) > 0.0);
        }
        // And its sides.
        let side = |x: f32| shape.eval(pivot + p.top_turn() * Vec3::new(x, 0.0, 7.0));
        assert!(side(64.8) < 0.0 && side(65.2) > 0.0);
    }

    /// Skipping empty space must never skip some surface.
    #[test]
    fn ranges_are_safe() {
        for style in styles() {
            let mut p = tilted(32.0, -18.0, [30.0, 20.0]);
            let name = format!("{style:?}");
            p.style = style;
            let shape = p.build().unwrap();
            let b = shape.bounds();
            let mut checked = 0;
            for i in 0..1500u32 {
                let u = |k: u32| (i.wrapping_mul(k) % 997) as f32 / 997.0;
                let at = b.min + b.size() * Vec3::new(u(211), u(463), u(701));
                let (lo, hi) = shape.bound_range(at);
                let free = lo.max(-hi) * 0.99;
                // The mesher only skips blocks at least this far from a surface.
                if free < 4.0 {
                    continue;
                }
                checked += 1;
                let sign = lo > 0.0;
                for k in 0..26 {
                    let d = Vec3::new(
                        (k % 3) as f32 - 1.0,
                        (k / 3 % 3) as f32 - 1.0,
                        (k / 9) as f32 - 1.0,
                    )
                    .normalize_or(Vec3::Z);
                    for f in [0.5, 1.0] {
                        let v = shape.eval(at + d * free * f);
                        assert_eq!(v > 0.0, sign, "{name}: {at} ± {free}");
                    }
                }
            }
            assert!(checked > 100, "{name}: only {checked} points to check");
        }
    }

    #[test]
    fn every_style_joins_a_tilted_offset_plate() {
        for style in styles() {
            for (x, y, offset) in [
                (15.0, 0.0, [0.0, 0.0]),
                (-25.0, 20.0, [40.0, -30.0]),
                (0.0, 0.0, [50.0, 40.0]),
            ] {
                let mut p = tilted(x, y, offset);
                p.style = style.clone();
                let s = generate(&p).unwrap().stats;
                assert_eq!(s.pieces, 1, "{x} {y} {offset:?} {style:?}");
            }
        }
    }

    #[test]
    fn upright_forms_follow_an_offset_plate() {
        for q in [Shape::Ribs, Shape::Carved, Shape::Stacked] {
            let mut p = tilted(0.0, 0.0, [0.0, 0.0]);
            p.style = Style::Sculpture(Sculpture::new(q));
            let inline = p.build().unwrap();
            p.top.offset = [50.0, 40.0];
            let offset = p.build().unwrap();
            for i in 0..2000 {
                let at = Vec3::new(
                    (i * 37 % 160) as f32 - 80.0,
                    (i * 53 % 180) as f32 - 90.0,
                    (i * 71 % 104) as f32 + 8.0,
                );
                let t = (at.z - 8.0) / 104.0;
                let moved = at + Vec3::new(50.0, 40.0, 0.0) * t;
                let (a, b) = (inline.eval(at), offset.eval(moved));
                assert!((a - b).abs() < 0.01, "{q:?} at {at}: {a} vs {b}");
            }
        }
    }

    #[test]
    fn weathering_leaves_the_tilted_face_flat() {
        let mut p = tilted(20.0, 0.0, [0.0, 0.0]);
        p.weathering = Weathering {
            erosion: 3.0,
            ..Default::default()
        };
        let shape = p.build().unwrap();
        for x in -5..=5 {
            let at = Vec3::new(x as f32 * 10.0, 30.0, 7.9);
            let at = Vec3::Z * 112.0 + p.top_turn() * at;
            assert!(shape.eval(at) < 0.0);
        }
    }

    #[test]
    fn colliding_plates_are_rejected_with_a_distance_that_works() {
        let mut p = tilted(40.0, 0.0, [0.0, 0.0]);
        p.set_gap(30.0);
        let e = p.validate().unwrap_err();
        let need: f32 = e
            .split_whitespace()
            .filter_map(|w| w.parse().ok())
            .next()
            .unwrap();
        p.set_gap(need);
        assert_eq!(p.validate(), Ok(()));
        p.set_gap(need - 2.0);
        assert!(p.validate().is_err());
        assert!(tilted(50.0, 50.0, [0.0, 0.0]).validate().is_err());
        assert!(tilted(f32::NAN, 0.0, [0.0, 0.0]).validate().is_err());
    }
}
