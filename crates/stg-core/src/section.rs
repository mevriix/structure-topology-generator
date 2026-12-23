//! Constrained sections: the fixed plates the generated form must connect,
//! such as the top and bottom of a speaker stand.

use std::f32::consts::{PI, TAU};

use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::ends::End;

/// A 2D outline, centred on the origin, in millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Profile {
    Circle {
        radius: f32,
    },
    Rect {
        width: f32,
        depth: f32,
        #[serde(default)]
        corner_radius: f32,
    },
    /// Regular polygon; `radius` is centre to corner.
    Polygon {
        sides: u32,
        radius: f32,
    },
}

impl Profile {
    /// 2D signed distance (exact inside; a lower bound outside polygon corners).
    pub fn sdf(&self, p: Vec2) -> f32 {
        match *self {
            Profile::Circle { radius } => p.length() - radius,
            Profile::Rect {
                width,
                depth,
                corner_radius,
            } => {
                let r = corner_radius.clamp(0.0, 0.5 * width.min(depth));
                let half = Vec2::new(width, depth) * 0.5 - Vec2::splat(r);
                let q = p.abs() - half;
                q.max(Vec2::ZERO).length() + q.x.max(q.y).min(0.0) - r
            }
            Profile::Polygon { sides, radius } => {
                let n = sides.max(3);
                let apothem = radius * (PI / n as f32).cos();
                (0..n)
                    .map(|i| {
                        let a = (i as f32 + 0.5) * TAU / n as f32;
                        p.dot(Vec2::new(a.cos(), a.sin())) - apothem
                    })
                    .fold(f32::NEG_INFINITY, f32::max)
            }
        }
    }

    /// Distance from the centre to the outline along direction `angle`.
    pub fn radius_at(&self, angle: f32) -> f32 {
        match *self {
            Profile::Circle { radius } => radius,
            Profile::Rect { width, depth, .. } => {
                // Ignores corner rounding: anchors are inset from the edge anyway.
                let (s, c) = angle.sin_cos();
                let tx = if c.abs() > 1e-6 {
                    0.5 * width / c.abs()
                } else {
                    f32::INFINITY
                };
                let ty = if s.abs() > 1e-6 {
                    0.5 * depth / s.abs()
                } else {
                    f32::INFINITY
                };
                tx.min(ty)
            }
            Profile::Polygon { sides, radius } => {
                let n = sides.max(3) as f32;
                let seg = TAU / n;
                let apothem = radius * (PI / n).cos();
                let local = angle.rem_euclid(seg) - 0.5 * seg;
                apothem / local.cos()
            }
        }
    }

    /// The same outline, moved out by `by` mm all round.
    pub fn grown(&self, by: f32) -> Profile {
        match *self {
            Profile::Circle { radius } => Profile::Circle {
                radius: radius + by,
            },
            Profile::Rect {
                width,
                depth,
                corner_radius,
            } => Profile::Rect {
                width: width + 2.0 * by,
                depth: depth + 2.0 * by,
                corner_radius: corner_radius + by,
            },
            Profile::Polygon { sides, radius } => Profile::Polygon {
                sides,
                radius: radius + by / (PI / sides.max(3) as f32).cos(),
            },
        }
    }

    /// Radius of the smallest centred circle containing the profile.
    pub fn circumradius(&self) -> f32 {
        match *self {
            Profile::Circle { radius } => radius,
            Profile::Rect { width, depth, .. } => 0.5 * Vec2::new(width, depth).length(),
            Profile::Polygon { radius, .. } => radius,
        }
    }

    /// Radius of the largest centred circle inside the profile.
    pub fn inradius(&self) -> f32 {
        match *self {
            Profile::Circle { radius } => radius,
            Profile::Rect { width, depth, .. } => 0.5 * width.min(depth),
            Profile::Polygon { sides, radius } => radius * (PI / sides.max(3) as f32).cos(),
        }
    }
}

/// A fixed plate: a profile with a thickness, placed in XY.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// How far the plate gives way to feet or arms that continue the form.
    #[serde(default)]
    pub end: End,
    pub profile: Profile,
    /// Plate thickness in mm.
    pub thickness: f32,
    /// XY offset of the plate centre in mm.
    #[serde(default)]
    pub offset: [f32; 2],
    /// Rotation about Z in degrees.
    #[serde(default)]
    pub rotation_deg: f32,
}

impl Section {
    pub fn offset(&self) -> Vec2 {
        Vec2::from(self.offset)
    }

    pub fn rotation(&self) -> f32 {
        self.rotation_deg.to_radians()
    }

    /// Point on the plate at world `angle`, `fraction` of the way from the
    /// centre (0) to the outline (1).
    pub fn point_at(&self, angle: f32, fraction: f32) -> Vec2 {
        let local = angle - self.rotation();
        let r = self.profile.radius_at(local) * fraction;
        self.offset() + Vec2::new(angle.cos(), angle.sin()) * r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_points_are_on_the_boundary() {
        let profiles = [
            Profile::Circle { radius: 50.0 },
            Profile::Rect {
                width: 120.0,
                depth: 80.0,
                corner_radius: 0.0,
            },
            Profile::Polygon {
                sides: 6,
                radius: 60.0,
            },
        ];
        for p in &profiles {
            for i in 0..64 {
                let a = i as f32 * TAU / 64.0;
                let q = Vec2::new(a.cos(), a.sin()) * p.radius_at(a);
                assert!(p.sdf(q).abs() < 1e-3, "{p:?} at angle {a}: {}", p.sdf(q));
            }
        }
    }

    #[test]
    fn radii_are_ordered() {
        let p = Profile::Polygon {
            sides: 5,
            radius: 40.0,
        };
        assert!(p.inradius() < p.circumradius());
    }

    #[test]
    fn section_point_respects_rotation_and_offset() {
        let s = Section {
            end: End::default(),
            profile: Profile::Rect {
                width: 100.0,
                depth: 20.0,
                corner_radius: 0.0,
            },
            thickness: 5.0,
            offset: [10.0, 0.0],
            rotation_deg: 90.0,
        };
        // Rotated 90°, the long axis is along Y.
        let p = s.point_at(PI / 2.0, 1.0);
        assert!((p - Vec2::new(10.0, 50.0)).length() < 1e-3, "{p}");
    }
}
