//! Printer build volumes, so we can warn before a shape is too big to print.

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::sdf::Aabb;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Printer {
    pub name: String,
    /// Build volume in mm (X, Y, Z).
    pub build_volume: [f32; 3],
}

impl Printer {
    pub fn bambu_p1s() -> Self {
        Self {
            name: "Bambu Lab P1S".into(),
            build_volume: [256.0, 256.0, 256.0],
        }
    }

    /// Whether a part with these bounds fits as-is (no rotation or splitting).
    pub fn check(&self, bounds: &Aabb) -> Fit {
        let size = bounds.size();
        let vol = Vec3::from(self.build_volume);
        Fit {
            fits: size.cmple(vol).all(),
            size,
            build_volume: vol,
        }
    }
}

impl Default for Printer {
    fn default() -> Self {
        Self::bambu_p1s()
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub fits: bool,
    pub size: Vec3,
    pub build_volume: Vec3,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p1s_fit() {
        let p = Printer::bambu_p1s();
        assert!(p.check(&Aabb::new(Vec3::ZERO, Vec3::splat(200.0))).fits);
        assert!(
            !p.check(&Aabb::new(Vec3::ZERO, Vec3::new(100.0, 100.0, 300.0)))
                .fits
        );
    }
}
