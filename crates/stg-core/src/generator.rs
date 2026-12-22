//! Turns [`Params`] into a shape: two fixed plates plus a seeded form between them.

use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::lattice::lattice;
pub use crate::lattice::{Lattice, Pattern};
use crate::mesh::{Mesh, MeshSettings, mesh_sdf};
use crate::pose::{self, Pose};
use crate::printer::{Fit, Printer};
use crate::rng::Rng;
use crate::sculpture::sculpture;
pub use crate::sculpture::{Sculpture, Shape};
use crate::sdf::{Aabb, Node};
use crate::section::{Profile, Section};
pub use crate::styles::{Brutalist, Strands};
use crate::styles::{brutalist, strands};
use crate::weathering::Weathering;

/// Everything needed to reproduce a shape. Same params + same seed = same shape.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    pub seed: u64,
    /// Height from the underside of the bottom plate to the top of the top
    /// plate, mm. With a tilted top plate, measured before tilting (it turns
    /// about the centre of its underside). See also [`Params::gap`].
    pub height: f32,
    /// Tilt of the top plate about the X and Y axes, degrees. Positive X
    /// raises the back (+Y) edge; positive Y raises the left (-X) edge.
    pub top_tilt_deg: [f32; 2],
    pub bottom: Section,
    pub top: Section,
    pub style: Style,
    /// Optional erosion, pitting and cracks on top of the style.
    pub weathering: Weathering,
    /// Keep hard edges crisp when meshing (dual contouring). Smooth styles
    /// look the same either way.
    pub sharp_edges: bool,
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
            top_tilt_deg: [0.0, 0.0],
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
            weathering: Weathering::default(),
            sharp_edges: true,
            resolution: 1.0,
            printer: Printer::default(),
        }
    }
}

/// How the space between the plates is filled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Style {
    /// Curving tapered strands from the bottom plate to the top, blended together.
    Strands(Strands),
    /// Stacked slabs on piers and fins, hard edges.
    Brutalist(Brutalist),
    /// Repeating cells of bars or curved sheets.
    Lattice(Lattice),
    /// Twisting, layered, carved and ribbed sculptural forms.
    Sculpture(Sculpture),
}

impl Style {
    pub fn name(&self) -> &'static str {
        match self {
            Style::Strands(_) => "Strands",
            Style::Brutalist(_) => "Brutalist",
            Style::Lattice(_) => "Lattice",
            Style::Sculpture(_) => "Sculpted",
        }
    }

    /// Built around one upright axis, so it can't lean across to an offset
    /// top plate by itself.
    fn is_upright(&self) -> bool {
        matches!(self, Style::Sculpture(s) if s.shape.is_upright())
    }
}

impl Default for Style {
    fn default() -> Self {
        Style::Strands(Strands::default())
    }
}

impl Params {
    /// Distance between the facing sides of the plates (at the centre of the
    /// top plate, if it's tilted), mm.
    pub fn gap(&self) -> f32 {
        self.height - self.bottom.thickness - self.top.thickness
    }

    /// Set the distance between the plates, keeping their thicknesses.
    pub fn set_gap(&mut self, gap: f32) {
        self.height = gap + self.bottom.thickness + self.top.thickness;
    }

    pub fn is_tilted(&self) -> bool {
        self.top_tilt_deg != [0.0, 0.0]
    }

    /// The turn that takes a level top plate to its tilted position.
    pub fn top_turn(&self) -> Quat {
        let [x, y] = self.top_tilt_deg.map(f32::to_radians);
        Quat::from_scaled_axis(Vec3::new(x, y, 0.0))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.gap() <= 0.0 {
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
        pose::validate(self)?;
        match &self.style {
            Style::Strands(s) => {
                if s.count == 0 || s.segments == 0 {
                    return Err("strands need a count and segments of at least 1".into());
                }
                if s.radius_bottom <= 0.0 || s.radius_top <= 0.0 {
                    return Err("strand radii must be positive".into());
                }
            }
            Style::Brutalist(b) => {
                if b.pier_size <= 0.0 || b.slab_thickness <= 0.0 || b.slab_scale <= 0.0 {
                    return Err("brutalist sizes must be positive".into());
                }
            }
            Style::Lattice(l) => l.validate(self)?,
            Style::Sculpture(a) => a.validate(self)?,
        }
        Ok(())
    }

    /// Build the signed distance field of the shape.
    pub fn build(&self) -> Result<Node, String> {
        self.validate()?;
        let mut level = self.clone();
        let mut slide = Vec2::ZERO;
        if self.style.is_upright() {
            slide = self.top.offset() - self.bottom.offset();
            level.top.offset = self.bottom.offset;
        }
        let shape = level.build_level();
        Ok(if self.is_tilted() || slide != Vec2::ZERO {
            Node::Pose(Box::new(Pose::new(shape, self, slide)))
        } else {
            shape
        })
    }

    /// The shape with its top plate still level.
    fn build_level(&self) -> Node {
        let mut rng = Rng::new(self.seed);
        let bottom = plate(&self.bottom, 0.0);
        let top = plate(&self.top, self.height - self.top.thickness);
        // Parts blend into each other and into the plates.
        let shape = match &self.style {
            Style::Strands(s) => {
                let mut parts = vec![bottom, top];
                parts.extend(strands(self, s, &mut rng));
                Node::smooth_union(parts, s.blend)
            }
            Style::Brutalist(b) => {
                let (parts, voids) = brutalist(self, b, &mut rng);
                let mut form = Node::smooth_union(parts, b.blend);
                if !voids.is_empty() {
                    form = Node::subtract(form, Node::union(voids));
                }
                Node::smooth_union(vec![bottom, top, form], b.blend)
            }
            Style::Lattice(l) => {
                Node::smooth_union(vec![bottom, top, lattice(self, l, &mut rng)], l.blend)
            }
            Style::Sculpture(a) => {
                Node::smooth_union(vec![bottom, top, sculpture(self, a, &mut rng)], a.blend)
            }
        };
        let shape = if self.weathering.is_active() {
            let field = self
                .weathering
                .field(rng.fork(0xEA7).next_u64(), (0.0, self.height));
            Node::Weather {
                base: Box::new(shape),
                field: Box::new(field),
            }
        } else {
            shape
        };
        // Trim so the plates' outer faces stay flat and the overall height is
        // exactly what was asked for.
        Node::intersect(
            shape,
            Node::ZRange {
                z0: 0.0,
                z1: self.height,
            },
        )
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
    /// Volume of the shape, cm³: the concrete needed to cast it.
    pub volume_cm3: f32,
    /// Edges where the mesh isn't cleanly closed (0 is perfect). A handful
    /// of pinch points is normal for very close strands; slicers fix them.
    pub bad_edges: usize,
    /// Separate pieces in the mesh; 1 is what you want.
    pub pieces: usize,
    /// Tiny loose pieces (under 1% of the main one) that were deleted.
    pub crumbs_removed: usize,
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
            sharp: params.sharp_edges,
            ..Default::default()
        },
    );
    let mut mesh = out.mesh;
    // Weathering can cut off tiny loose crumbs.
    let crumbs = mesh.remove_crumbs(0.01);
    mesh.drop_to_bed();
    let bounds = mesh.bounds();
    let stats = Stats {
        bounds,
        triangles: mesh.triangles.len(),
        volume_cm3: mesh.volume() / 1000.0,
        bad_edges: mesh.bad_edges(),
        pieces: mesh.components(),
        crumbs_removed: crumbs,
        voxel: out.voxel,
        fit: params.printer.check(&bounds),
    };
    Ok(Generated { shape, mesh, stats })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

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
        assert_eq!(s.pieces, 1);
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
    fn every_style_generates_one_piece() {
        let styles = [
            Style::Strands(Strands::default()),
            Style::Brutalist(Brutalist::default()),
            Style::Lattice(Lattice::default()),
            Style::Sculpture(Sculpture::default()),
        ];
        for style in styles {
            let name = style.name();
            let p = Params { style, ..quick() };
            let g = generate(&p).unwrap();
            assert!(g.stats.fit.fits, "{name}");
            assert_eq!(g.stats.pieces, 1, "{name}");
            assert!((g.stats.bounds.size().z - p.height).abs() < 1.0, "{name}");
        }
    }

    #[test]
    fn weathering_only_removes_material() {
        let clean = generate(&quick()).unwrap().stats.volume_cm3;
        let mut p = quick();
        p.weathering = Weathering {
            erosion: 2.0,
            pitting: 1.5,
            pit_density: 0.4,
            cracks: 2.0,
            ..Default::default()
        };
        let worn = generate(&p).unwrap().stats;
        assert!(worn.volume_cm3 < clean, "{} vs {clean}", worn.volume_cm3);
        assert!(worn.volume_cm3 > clean * 0.7);
    }

    #[test]
    fn strands_seed_unchanged_by_refactor() {
        // Shapes saved before step 3 must still come out the same: the
        // default stand measured 649 cm³ at 1 mm then.
        let g = generate(&Params {
            resolution: 1.0,
            sharp_edges: false,
            ..Default::default()
        })
        .unwrap();
        assert!(
            (g.stats.volume_cm3 - 649.5).abs() < 3.0,
            "{}",
            g.stats.volume_cm3
        );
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
        // Settings saved when there was a mould option still load.
        let old: Params = toml::from_str("seed = 9\n[mould]\nenabled = true").unwrap();
        assert_eq!(old.seed, 9);
    }
}
