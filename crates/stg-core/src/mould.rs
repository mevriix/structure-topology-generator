//! Turning a shape into a printable, break-away mould.
//!
//! The mould is a shell of constant thickness around the shape, open across
//! the underside of the bottom plate so concrete can be poured in. It is
//! turned over for printing: the top plate's face sits on the bed and the
//! opening faces up, which is also how it's filled. Optional score lines on
//! the outside make the shell easier to break away from the cured concrete,
//! and a rim stiffens the opening.

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::sdf::rotate2;
use crate::section::Section;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mould {
    /// Output the mould instead of the shape itself.
    pub enabled: bool,
    /// Shell thickness, mm. 1.6 mm is four 0.4 mm perimeters.
    pub wall: f32,
    /// How far the rim sticks out around the opening, mm (0 = no rim).
    pub rim: f32,
    /// Rim thickness, mm. Its underside is bevelled at 45° so it prints
    /// without supports.
    pub rim_thickness: f32,
    /// Vertical planes of score lines through the centre; each makes two
    /// grooves on opposite sides (0 = none).
    pub score_lines: u32,
    /// Groove depth as a fraction of the wall (0 to 0.9).
    pub score_depth: f32,
    /// Groove width, mm.
    pub score_width: f32,
}

impl Default for Mould {
    fn default() -> Self {
        Self {
            enabled: false,
            wall: 1.6,
            rim: 6.0,
            rim_thickness: 3.0,
            score_lines: 2,
            score_depth: 0.5,
            score_width: 2.0,
        }
    }
}

impl Mould {
    pub fn validate(&self) -> Result<(), String> {
        if !(0.4..=10.0).contains(&self.wall) {
            return Err("mould wall must be between 0.4 and 10 mm".into());
        }
        if !(0.0..=0.9).contains(&self.score_depth) {
            return Err("score depth must be between 0 and 0.9 of the wall".into());
        }
        Ok(())
    }

    /// Everything outside the shape this mould can add, mm.
    pub fn reach(&self) -> f32 {
        self.wall + self.rim.max(0.0)
    }

    pub fn field(&self, opening: &Section) -> MouldField {
        let planes = (0..self.score_lines)
            .map(|i| {
                // Offset from the plate axes so grooves don't line up with
                // straight faces, where they'd be easy to miss.
                let a = std::f32::consts::PI * (i as f32 + 0.25) / self.score_lines as f32
                    + opening.rotation();
                Vec2::new(-a.sin(), a.cos())
            })
            .collect();
        MouldField {
            wall: self.wall,
            rim: self.rim.max(0.0),
            rim_thickness: self.rim_thickness.max(0.0),
            opening: opening.clone(),
            centre: opening.offset(),
            planes,
            score_half_width: self.score_width * 0.5,
            // Grooves cut the outer part of the wall only.
            score_from: self.wall * (1.0 - self.score_depth),
        }
    }
}

/// A mould ready to evaluate, in the shape's own frame (opening at Z = 0).
#[derive(Clone, Debug)]
pub struct MouldField {
    wall: f32,
    rim: f32,
    rim_thickness: f32,
    opening: Section,
    centre: Vec2,
    planes: Vec<Vec2>,
    score_half_width: f32,
    score_from: f32,
}

impl MouldField {
    pub fn reach(&self) -> f32 {
        self.wall + self.rim
    }

    /// Mould distance at `p` from the shape's distance `d` there.
    pub fn apply(&self, d: f32, p: Vec3) -> f32 {
        self.apply_range((d, d), p).1
    }

    /// The same for a range of possible shape distances `(lo, hi)`, giving a
    /// range for the mould. Used to skip empty space safely.
    pub fn apply_range(&self, (lo, hi): (f32, f32), p: Vec3) -> (f32, f32) {
        // Solid out to `wall` beyond the shape...
        let mut outer = (lo - self.wall, hi - self.wall);
        // ...minus score grooves in the outer part of the wall...
        let xy = Vec2::new(p.x, p.y) - self.centre;
        for n in &self.planes {
            let slab = xy.dot(*n).abs() - self.score_half_width;
            let cut = (
                slab.max(self.score_from - hi),
                slab.max(self.score_from - lo),
            );
            outer = (outer.0.max(-cut.1), outer.1.max(-cut.0));
        }
        // ...plus the rim around the opening...
        if self.rim > 0.0 {
            let f = self.rim_field(p);
            outer = (outer.0.min(f), outer.1.min(f));
        }
        // ...minus the shape itself (the cavity), open below Z = 0.
        let m = (outer.0.max(-hi), outer.1.max(-lo));
        (m.0.max(-p.z), m.1.max(-p.z))
    }

    fn rim_field(&self, p: Vec3) -> f32 {
        let s = &self.opening;
        let q = rotate2(Vec2::new(p.x, p.y) - s.offset(), -s.rotation());
        // Full width up to the rim thickness, then a 45° bevel back to the wall.
        let prof = s.profile.sdf(q);
        let extra = self.rim.min(self.rim_thickness + self.rim - p.z);
        // A ring: outside the plate's outline, within the rim's reach, and
        // between the opening and the end of the bevel.
        let d = (prof - self.wall - extra)
            .max(-p.z)
            .max(p.z - self.rim_thickness - self.rim)
            .max(-prof);
        // Scale down so the field never changes faster than distance.
        d * std::f32::consts::FRAC_1_SQRT_2
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::Profile;

    fn plate() -> Section {
        Section {
            profile: Profile::Circle { radius: 50.0 },
            thickness: 8.0,
            offset: [0.0, 0.0],
            rotation_deg: 0.0,
        }
    }

    fn field(m: Mould) -> MouldField {
        m.field(&plate())
    }

    #[test]
    fn shell_sits_just_outside_the_shape() {
        let f = field(Mould {
            rim: 0.0,
            score_lines: 0,
            ..Default::default()
        });
        let p = Vec3::new(0.0, 0.0, 50.0);
        assert!(f.apply(-1.0, p) > 0.0, "cavity is empty");
        assert!(f.apply(0.8, p) < 0.0, "wall is solid");
        assert!(f.apply(2.0, p) > 0.0, "outside the wall is empty");
    }

    #[test]
    fn open_below_the_pour_face() {
        let f = field(Mould::default());
        assert!(f.apply(0.8, Vec3::new(0.0, 0.0, -0.5)) > 0.0);
    }

    #[test]
    fn score_lines_thin_the_wall() {
        let f = field(Mould {
            rim: 0.0,
            score_lines: 1,
            ..Default::default()
        });
        // On the groove plane, the outer part of the wall is gone but the
        // inner part stays.
        let groove = f.planes[0];
        let on = Vec3::new(groove.y, -groove.x, 0.0) * 30.0 + Vec3::Z * 50.0;
        assert!(f.apply(1.4, on) > 0.0);
        assert!(f.apply(0.3, on) < 0.0);
    }

    #[test]
    fn rim_around_the_opening() {
        let f = field(Mould::default());
        // Just outside the plate edge, at the opening: rim.
        assert!(f.apply(4.0, Vec3::new(54.0, 0.0, 1.0)) < 0.0);
        // Same spot higher up, past the bevel: nothing.
        assert!(f.apply(4.0, Vec3::new(54.0, 0.0, 20.0)) > 0.0);
    }

    #[test]
    fn range_brackets_the_value() {
        let f = field(Mould::default());
        for i in 0..2000 {
            let p = Vec3::new(
                (i % 37) as f32 * 3.0 - 50.0,
                (i % 23) as f32 * 4.0 - 40.0,
                (i % 11) as f32 * 2.0,
            );
            let d = (i % 13) as f32 * 0.7 - 4.0;
            let (lo, hi) = f.apply_range((d - 1.0, d + 1.0), p);
            let v = f.apply(d, p);
            assert!(lo <= v + 1e-5 && v <= hi + 1e-5);
        }
    }
}
