//! Weathering: erosion gouges, pitting and cracks, applied on top of any style.
//!
//! Every effect only ever removes material, so a weathered shape always fits
//! inside the clean one. That lets the mesher skip empty space safely, and it
//! means weathering never makes a part bigger than the printer check said.

use std::sync::Arc;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::depth::DepthMap;
use crate::noise::{Perlin, sphere_field};
use crate::sdf::Node;

/// User-facing weathering settings. All zero = off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Weathering {
    /// Depth of irregular erosion gouges, mm.
    pub erosion: f32,
    /// Size of erosion features, mm. Small = gritty, large = melted.
    pub erosion_scale: f32,
    /// Radius of the largest pits, mm.
    pub pitting: f32,
    /// How many pits: 0 = none, 1 = as many as fit.
    pub pit_density: f32,
    /// Depth of cracks, mm.
    pub cracks: f32,
    /// Width of cracks, mm.
    pub crack_width: f32,
    /// Spacing between cracks, mm.
    pub crack_scale: f32,
    /// Keep the top and bottom faces flat (the speaker and desk sit there).
    pub protect_faces: bool,
}

impl Default for Weathering {
    fn default() -> Self {
        Self {
            erosion: 0.0,
            erosion_scale: 14.0,
            pitting: 0.0,
            pit_density: 0.25,
            cracks: 0.0,
            crack_width: 1.2,
            crack_scale: 40.0,
            protect_faces: true,
        }
    }
}

impl Weathering {
    pub fn is_active(&self) -> bool {
        self.erosion > 0.0 || (self.pitting > 0.0 && self.pit_density > 0.0) || self.cracks > 0.0
    }

    /// The deepest any effect can cut into the surface, mm.
    pub fn max_depth(&self) -> f32 {
        self.erosion.max(0.0) + 2.0 * self.pitting.max(0.0) + self.cracks.max(0.0)
    }

    pub fn field(&self, seed: u64, z_range: (f32, f32)) -> WeatherField {
        WeatherField {
            w: self.clone(),
            erosion_noise: Perlin::new(seed ^ 0xE205),
            crack_noise: Perlin::new(seed ^ 0xC2AC),
            pit_seed: seed ^ 0x9175,
            z_range,
            depths: None,
        }
    }
}

/// Weathering ready to evaluate, with its noise tables built.
#[derive(Clone, Debug)]
pub struct WeatherField {
    w: Weathering,
    erosion_noise: Perlin,
    crack_noise: Perlin,
    pit_seed: u64,
    z_range: (f32, f32),
    /// Real depths in the shape, so that seams between its parts aren't taken
    /// for its surface.
    depths: Option<Arc<DepthMap>>,
}

/// Fade-out distance next to protected faces, mm.
const FACE_FADE: f32 = 4.0;

impl WeatherField {
    /// Weather `base`.
    pub fn on(mut self, base: Node) -> Node {
        self.depths = Some(Arc::new(DepthMap::new(&base)));
        Node::Weather {
            base: Box::new(base),
            field: Box::new(self),
        }
    }

    pub fn max_depth(&self) -> f32 {
        self.w.max_depth()
    }

    /// How far above the clean distance the weathered one can be. A pit can
    /// open up to its radius anywhere in the affected band, so that's added
    /// to the deepest cut.
    pub fn range_pad(&self) -> f32 {
        self.w.max_depth() + self.w.pitting.max(0.0) + 0.5
    }

    /// Weather a clean distance `d` at `p`. Always returns a value >= `d`.
    pub fn apply(&self, d: f32, p: Vec3) -> f32 {
        let w = &self.w;
        let depth = w.max_depth();
        // Far outside, or deeper inside than any effect reaches: unchanged.
        if d > 0.5 || d < -(depth + 0.5) {
            return d;
        }
        let mask = if w.protect_faces {
            let edge = (p.z - self.z_range.0).min((self.z_range.1 - p.z).abs());
            (edge / FACE_FADE).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if mask <= 0.0 {
            return d;
        }
        // Between two parts of the shape, `d` may be far too close to 0.
        let clean = d;
        let d = match &self.depths {
            Some(depths) => depths.deepen(d, p),
            None => d,
        };
        if d < -(depth + 0.5) {
            return clean;
        }
        let mut out = d;

        if w.erosion > 0.0 {
            let s = w.erosion_scale.max(1.0);
            // Domain warp makes the gouges flow rather than look like blobs.
            let q = p / s;
            let warp = Vec3::new(
                self.erosion_noise.noise(q + Vec3::new(5.2, 1.3, 0.0)),
                self.erosion_noise.noise(q + Vec3::new(1.7, 9.2, 0.0)),
                self.erosion_noise.noise(q + Vec3::new(8.3, 2.8, 0.0)),
            );
            let n = self.erosion_noise.fbm(q + warp * 0.6, 4);
            let t = ((n + 0.1) / 0.6).clamp(0.0, 1.0);
            out += w.erosion * mask * t * t * (3.0 - 2.0 * t);
        }

        if w.pitting > 0.0 && w.pit_density > 0.0 {
            let cell = w.pitting * 3.0;
            // Pits are sphere-shaped holes, shrunk near protected faces.
            let pit = sphere_field(
                p,
                cell,
                w.pitting * mask,
                w.pit_density.clamp(0.0, 1.0),
                self.pit_seed,
                -out,
            );
            out = out.max(-pit);
        }

        // As deep as a crack can go; often something else has gone deeper.
        if w.cracks > 0.0 && d + w.cracks * mask > out {
            let s = w.crack_scale.max(2.0);
            let n = self.crack_noise.fbm(p / s, 2);
            // |n| near zero traces thin sheets through space; ~1.5/s is the
            // noise gradient, which turns |n| into a rough distance in mm.
            let slab = n.abs() * s / 1.5 - 0.5 * w.crack_width;
            let cut = slab.max(-(d + w.cracks * mask));
            out = out.max(-cut);
        }
        out.max(clean)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heavy() -> Weathering {
        Weathering {
            erosion: 3.0,
            pitting: 2.0,
            pit_density: 0.6,
            cracks: 2.0,
            ..Default::default()
        }
    }

    #[test]
    fn only_removes_material() {
        let f = heavy().field(1, (0.0, 100.0));
        for i in 0..5000 {
            let p = Vec3::new(
                i as f32 * 0.31 % 50.0,
                i as f32 * 0.17 % 40.0,
                10.0 + i as f32 * 0.013,
            );
            let d = (i as f32 * 0.37) % 12.0 - 8.0;
            assert!(f.apply(d, p) >= d);
        }
    }

    #[test]
    fn stays_within_range_pad() {
        let f = heavy().field(1, (0.0, 100.0));
        for i in 0..20000 {
            let p = Vec3::new(
                i as f32 * 0.31 % 50.0,
                i as f32 * 0.17 % 40.0,
                10.0 + i as f32 * 0.0013,
            );
            let d = (i as f32 * 0.37) % 16.0 - 12.0;
            assert!(f.apply(d, p) <= d + f.range_pad());
        }
    }

    #[test]
    fn seams_between_touching_parts_stay_solid() {
        let slab = |z: f32| Node::Cuboid {
            center: Vec3::Z * z,
            half: Vec3::new(30.0, 30.0, 20.05),
            rotation: 0.0,
            chamfer: 0.0,
        };
        // They overlap by 0.1 mm, half way up.
        let field = heavy().field(1, (0.0, 80.0));
        let worn = field.on(Node::union(vec![slab(20.0), slab(60.0)]));
        for i in 0..1600 {
            let p = Vec3::new((i % 40) as f32 - 20.0, (i / 40) as f32 - 20.0, 40.0);
            assert!(worn.eval(p) < 0.0, "hollow at {p}");
        }
    }

    #[test]
    fn untouched_deep_inside() {
        let f = heavy().field(1, (0.0, 100.0));
        let d = -(heavy().max_depth() + 1.0);
        assert_eq!(f.apply(d, Vec3::new(3.0, 4.0, 50.0)), d);
    }

    #[test]
    fn protected_faces_stay_flat() {
        let f = heavy().field(1, (0.0, 100.0));
        for i in 0..500 {
            let p = Vec3::new(i as f32 * 0.7, i as f32 * 0.3, 100.0);
            assert_eq!(f.apply(-0.2, p), -0.2);
        }
    }

    #[test]
    fn does_something_near_surface() {
        let f = heavy().field(1, (0.0, 100.0));
        let changed = (0..1000)
            .filter(|&i| f.apply(-0.5, Vec3::new(i as f32 * 0.5, 7.0, 50.0)) > -0.5)
            .count();
        assert!(changed > 100, "changed {changed}");
    }

    #[test]
    fn off_by_default() {
        assert!(!Weathering::default().is_active());
    }
}
