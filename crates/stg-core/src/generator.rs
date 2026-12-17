//! Turns [`Params`] into a shape: two fixed plates plus a seeded form between them.

use std::f32::consts::{PI, TAU};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::mesh::{Mesh, MeshSettings, mesh_sdf};
use crate::printer::{Fit, Printer};
use crate::rng::Rng;
use crate::sdf::{Aabb, Node};
use crate::section::{Profile, Section};

/// Everything needed to reproduce a shape. Same params + same seed = same shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    pub seed: u64,
    /// Overall height from the underside of the bottom plate to the top of the top plate, mm.
    pub height: f32,
    pub bottom: Section,
    pub top: Section,
    pub style: Style,
    /// Voxel size for meshing, mm. 1.0 is a good preview; 0.5 for final prints.
    pub resolution: f32,
    pub printer: Printer,
}

impl Default for Params {
    /// A desktop speaker stand.
    fn default() -> Self {
        Self {
            seed: 1,
            height: 120.0,
            bottom: Section {
                profile: Profile::Rect {
                    width: 150.0,
                    depth: 170.0,
                    corner_radius: 10.0,
                },
                thickness: 8.0,
                offset: [0.0, 0.0],
                rotation_deg: 0.0,
            },
            top: Section {
                profile: Profile::Rect {
                    width: 130.0,
                    depth: 150.0,
                    corner_radius: 6.0,
                },
                thickness: 8.0,
                offset: [0.0, 0.0],
                rotation_deg: 0.0,
            },
            style: Style::default(),
            resolution: 1.0,
            printer: Printer::default(),
        }
    }
}

/// How the space between the plates is filled. More styles (brutalist,
/// branching tendrils, weathering) arrive in step 3.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Style {
    /// Curving tapered strands from the bottom plate to the top, blended together.
    Strands(Strands),
}

impl Default for Style {
    fn default() -> Self {
        Style::Strands(Strands::default())
    }
}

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

impl Params {
    pub fn validate(&self) -> Result<(), String> {
        let gap = self.height - self.bottom.thickness - self.top.thickness;
        if gap <= 0.0 {
            return Err(format!(
                "height {} mm leaves no room between the plates",
                self.height
            ));
        }
        for (name, s) in [("bottom", &self.bottom), ("top", &self.top)] {
            if s.thickness <= 0.0 {
                return Err(format!("{name} plate thickness must be positive"));
            }
            if s.profile.inradius() <= 0.0 {
                return Err(format!("{name} plate must have a positive size"));
            }
        }
        if !(0.1..=20.0).contains(&self.resolution) {
            return Err("resolution must be between 0.1 and 20 mm".into());
        }
        match &self.style {
            Style::Strands(s) => {
                if s.count == 0 || s.segments == 0 {
                    return Err("strands need a count and segments of at least 1".into());
                }
                if s.radius_bottom <= 0.0 || s.radius_top <= 0.0 {
                    return Err("strand radii must be positive".into());
                }
            }
        }
        Ok(())
    }

    /// Build the signed distance field without meshing it.
    pub fn build(&self) -> Result<Node, String> {
        self.validate()?;
        let mut rng = Rng::new(self.seed);
        let bottom = plate(&self.bottom, 0.0);
        let top = plate(&self.top, self.height - self.top.thickness);
        let (form, k) = match &self.style {
            Style::Strands(s) => (strands(self, s, &mut rng), s.blend),
        };
        // Strands blend into each other and into the plates, then everything
        // is trimmed so the plates' outer faces stay flat and the overall
        // height is exactly what was asked for.
        let mut parts = vec![bottom, top];
        parts.extend(form);
        Ok(Node::intersect(
            Node::smooth_union(parts, k),
            Node::ZRange {
                z0: 0.0,
                z1: self.height,
            },
        ))
    }
}

fn plate(s: &Section, z0: f32) -> Node {
    Node::Extrusion {
        profile: s.profile.clone(),
        offset: s.offset(),
        rotation: s.rotation(),
        z0,
        z1: z0 + s.thickness,
    }
}

fn strands(p: &Params, s: &Strands, rng: &mut Rng) -> Vec<Node> {
    let z_start = p.bottom.thickness * 0.5;
    let z_end = p.height - p.top.thickness * 0.5;
    let rise = z_end - z_start;
    let n = s.count as usize;
    let segs = s.segments as usize;
    let base_phase = rng.range(0.0, TAU);
    let mut nodes = Vec::with_capacity(n * segs);

    for i in 0..n {
        let mut r = rng.fork(i as u64 + 1);
        let a0 = base_phase + TAU * i as f32 / n as f32 + r.signed() * PI / n as f32 * 0.6;
        let a1 = a0 + p_twist(s) + r.signed() * PI / n as f32 * 0.4;
        let start = anchor(
            &p.bottom,
            a0,
            s.spread * r.range(0.65, 1.0),
            s.radius_bottom,
        );
        let end = anchor(&p.top, a1, s.spread * r.range(0.65, 1.0), s.radius_top);
        let p0 = start.extend(z_start);
        let p3 = end.extend(z_end);
        // Bezier handles rise vertically from each plate so strands leave the
        // plates cleanly, then bow sideways by up to `wander`.
        let bow = |r: &mut Rng| Vec3::new(r.signed(), r.signed(), 0.0) * s.wander;
        let p1 = p0 + Vec3::Z * rise * 0.35 + bow(&mut r);
        let p2 = p3 - Vec3::Z * rise * 0.35 + bow(&mut r);
        let (fx, fy) = (r.range(1.0, 3.0), r.range(1.0, 3.0));
        let (phx, phy) = (r.range(0.0, TAU), r.range(0.0, TAU));

        let point = |t: f32| {
            let u = 1.0 - t;
            let b = p0 * (u * u * u)
                + p1 * (3.0 * u * u * t)
                + p2 * (3.0 * u * t * t)
                + p3 * (t * t * t);
            let env = (PI * t).sin();
            let w = Vec3::new((TAU * fx * t + phx).sin(), (TAU * fy * t + phy).sin(), 0.0);
            b + w * s.wiggle * env
        };
        let radius = |t: f32| s.radius_bottom + (s.radius_top - s.radius_bottom) * t;

        let mut prev = point(0.0);
        for j in 1..=segs {
            let t0 = (j - 1) as f32 / segs as f32;
            let t1 = j as f32 / segs as f32;
            let next = point(t1);
            nodes.push(Node::Capsule {
                a: prev,
                b: next,
                ra: radius(t0),
                rb: radius(t1),
            });
            prev = next;
        }
    }
    nodes
}

fn p_twist(s: &Strands) -> f32 {
    s.twist_deg.to_radians()
}

/// A point on the plate, pulled in so a strand of `radius` stays on the plate.
fn anchor(section: &Section, angle: f32, fraction: f32, radius: f32) -> Vec2 {
    let edge = section.profile.radius_at(angle - section.rotation());
    let max_frac = ((edge - radius - 1.0) / edge).max(0.0);
    section.point_at(angle, fraction.min(max_frac))
}

/// A generated shape and its mesh.
pub struct Generated {
    pub shape: Node,
    pub mesh: Mesh,
    pub stats: Stats,
}

#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub bounds: Aabb,
    pub triangles: usize,
    /// Solid volume in cm³ (what the mould cavity will hold).
    pub volume_cm3: f32,
    /// Edges where the mesh isn't cleanly closed (0 is perfect). A handful
    /// of pinch points is normal for very close strands; slicers fix them.
    pub bad_edges: usize,
    /// Voxel size actually used (it grows if the requested one would be too fine).
    pub voxel: f32,
    pub fit: Fit,
}

pub fn generate(params: &Params) -> Result<Generated, String> {
    let shape = params.build()?;
    let out = mesh_sdf(
        &shape,
        MeshSettings {
            voxel: params.resolution,
            ..Default::default()
        },
    );
    let mut mesh = out.mesh;
    mesh.drop_to_bed();
    let bounds = mesh.bounds();
    let stats = Stats {
        bounds,
        triangles: mesh.triangles.len(),
        volume_cm3: mesh.volume() / 1000.0,
        bad_edges: mesh.bad_edges(),
        voxel: out.voxel,
        fit: params.printer.check(&bounds),
    };
    Ok(Generated { shape, mesh, stats })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick() -> Params {
        Params {
            resolution: 2.0,
            ..Default::default()
        }
    }

    #[test]
    fn default_speaker_stand_generates() {
        let g = generate(&quick()).unwrap();
        let s = g.stats;
        assert!(s.triangles > 1000);
        assert!(s.volume_cm3 > 100.0, "volume {}", s.volume_cm3);
        assert!(s.fit.fits, "size {}", s.fit.size);
        // Height should match the request to within a voxel.
        assert!(
            (s.bounds.size().z - 120.0).abs() < 1.0,
            "height {}",
            s.bounds.size().z
        );
        assert!(s.bounds.min.z.abs() < 1e-4);
    }

    #[test]
    fn same_seed_same_shape() {
        let a = generate(&quick()).unwrap().mesh;
        let b = generate(&quick()).unwrap().mesh;
        assert_eq!(a.vertices, b.vertices);
        assert_eq!(a.triangles, b.triangles);
    }

    #[test]
    fn different_seed_different_shape() {
        let a = generate(&quick()).unwrap().mesh;
        let b = generate(&Params { seed: 2, ..quick() }).unwrap().mesh;
        assert_ne!(a.vertices, b.vertices);
    }

    #[test]
    fn plates_are_solid_and_strands_connect() {
        let p = quick();
        let shape = p.build().unwrap();
        // Centre of each plate is inside.
        assert!(shape.eval(Vec3::new(0.0, 0.0, 4.0)) < 0.0);
        assert!(shape.eval(Vec3::new(0.0, 0.0, 116.0)) < 0.0);
        // Every horizontal slice between the plates cuts some material.
        for z in (10..110).step_by(5) {
            let hit = (0..80)
                .flat_map(|i| (0..80).map(move |j| (i, j)))
                .any(|(i, j)| {
                    let q = Vec3::new(i as f32 * 2.0 - 80.0, j as f32 * 2.0 - 80.0, z as f32);
                    shape.eval(q) < 0.0
                });
            assert!(hit, "no material at z = {z}");
        }
    }

    #[test]
    fn invalid_params_are_rejected() {
        assert!(
            Params {
                height: 10.0,
                ..quick()
            }
            .validate()
            .is_err()
        );
        let mut p = quick();
        p.style = Style::Strands(Strands {
            count: 0,
            ..Default::default()
        });
        assert!(p.validate().is_err());
    }

    #[test]
    fn params_round_trip_through_toml() {
        let p = Params::default();
        let text = toml::to_string(&p).unwrap();
        let back: Params = toml::from_str(&text).unwrap();
        assert_eq!(p, back);
        // Missing fields fall back to defaults, so configs can be short.
        let partial: Params = toml::from_str("seed = 9\nheight = 100.0").unwrap();
        assert_eq!(partial.seed, 9);
        assert_eq!(partial.style, Style::default());
    }
}
