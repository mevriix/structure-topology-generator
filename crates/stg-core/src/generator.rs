//! Turns [`Params`] into a shape: two fixed plates plus a seeded form between them.

use serde::{Deserialize, Serialize};

use crate::lattice::lattice;
pub use crate::lattice::{Lattice, Pattern};
use crate::mesh::{Mesh, MeshSettings, mesh_sdf, solid_volume};
use crate::mould::Mould;
use crate::printer::{Fit, Printer};
use crate::rng::Rng;
use crate::sdf::{Aabb, Node};
use crate::section::{Profile, Section};
pub use crate::styles::{Brutalist, Strands, Tendrils};
use crate::styles::{brutalist, strands, tendrils};
use crate::weathering::Weathering;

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
    /// Optional erosion, pitting and cracks on top of the style.
    pub weathering: Weathering,
    /// Output a break-away mould around the shape instead of the shape.
    pub mould: Mould,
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
            mould: Mould::default(),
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
    /// Vine-like stems with branches that end in curls.
    Tendrils(Tendrils),
    /// Stacked slabs on piers and fins, hard edges.
    Brutalist(Brutalist),
    /// Repeating cells of bars or curved sheets.
    Lattice(Lattice),
}

impl Style {
    pub fn name(&self) -> &'static str {
        match self {
            Style::Strands(_) => "Strands",
            Style::Tendrils(_) => "Tendrils",
            Style::Brutalist(_) => "Brutalist",
            Style::Lattice(_) => "Lattice",
        }
    }
}

impl Default for Style {
    fn default() -> Self {
        Style::Strands(Strands::default())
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
        self.mould.validate()?;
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
            Style::Tendrils(t) => {
                if t.stems == 0 {
                    return Err("tendrils need at least one stem".into());
                }
                if t.radius_bottom <= 0.0 || t.radius_top <= 0.0 || t.min_radius <= 0.0 {
                    return Err("tendril radii must be positive".into());
                }
            }
            Style::Brutalist(b) => {
                if b.pier_size <= 0.0 || b.slab_thickness <= 0.0 || b.slab_scale <= 0.0 {
                    return Err("brutalist sizes must be positive".into());
                }
            }
            Style::Lattice(l) => l.validate(self)?,
        }
        Ok(())
    }

    /// What gets meshed: the shape, or its mould when that's enabled.
    pub fn build_output(&self) -> Result<Node, String> {
        let shape = self.build()?;
        if !self.mould.enabled {
            return Ok(shape);
        }
        let field = self.mould.field(&self.bottom);
        let mould = Node::Mould {
            base: Box::new(shape),
            field: Box::new(field),
        };
        // Turn it over: top plate's face on the bed, opening facing up.
        Ok(Node::TurnOver {
            base: Box::new(mould),
            height: self.height + self.mould.wall,
        })
    }

    /// Build the signed distance field of the shape (never the mould).
    pub fn build(&self) -> Result<Node, String> {
        self.validate()?;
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
            Style::Tendrils(t) => {
                let mut parts = vec![bottom, top];
                parts.extend(tendrils(self, t, &mut rng));
                Node::smooth_union(parts, t.blend)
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
        Ok(Node::intersect(
            shape,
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
    /// Volume of what was meshed (the shape, or the mould's plastic), cm³.
    pub volume_cm3: f32,
    /// Concrete needed to fill the shape, cm³.
    pub concrete_cm3: f32,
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
    let shape = params.build_output()?;
    // A wall thinner than about two voxels can't be captured by the grid and
    // comes out full of holes, so moulds force a finer voxel.
    let voxel = if params.mould.enabled {
        params.resolution.min(params.mould.wall * 0.45)
    } else {
        params.resolution
    };
    let out = mesh_sdf(
        &shape,
        MeshSettings {
            voxel,
            sharp: params.sharp_edges,
            ..Default::default()
        },
    );
    let mut mesh = out.mesh;
    // Weathering can cut off tiny loose crumbs; they'd be debris in a mould.
    let crumbs = mesh.remove_crumbs(0.01);
    mesh.drop_to_bed();
    let bounds = mesh.bounds();
    let stats = Stats {
        bounds,
        triangles: mesh.triangles.len(),
        volume_cm3: mesh.volume() / 1000.0,
        concrete_cm3: if params.mould.enabled {
            solid_volume(&params.build()?, params.resolution.max(1.5)) / 1000.0
        } else {
            mesh.volume() / 1000.0
        },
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
            Style::Tendrils(Tendrils::default()),
            Style::Brutalist(Brutalist::default()),
            Style::Lattice(Lattice::default()),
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
    fn mould_wraps_the_shape_and_opens_upward() {
        let shape = generate(&quick()).unwrap().stats;
        let mut p = quick();
        p.mould.enabled = true;
        let m = generate(&p).unwrap();
        let s = m.stats;
        assert_eq!(s.pieces, 1);
        // Grooves meeting the wall at grazing angles leave a few pinches;
        // slicers repair those, but there shouldn't be many.
        assert!(s.bad_edges * 500 < s.triangles, "{} bad edges", s.bad_edges);
        // Taller by one wall (closed end), wider by wall + rim.
        assert!(
            (s.bounds.size().z - (p.height + p.mould.wall)).abs() < 1.0,
            "{}",
            s.bounds.size().z
        );
        assert!(s.bounds.size().x > shape.bounds.size().x + 2.0 * p.mould.wall);
        // Thin shell: far less plastic than concrete, which matches the shape.
        assert!(
            s.volume_cm3 < shape.volume_cm3 * 0.5,
            "plastic {} concrete {}",
            s.volume_cm3,
            shape.volume_cm3
        );
        assert!((s.concrete_cm3 - shape.volume_cm3).abs() / shape.volume_cm3 < 0.03);
        // Open at the top: the middle of the top face is empty, the bottom closed.
        let node = p.build_output().unwrap();
        let top = node.bounds().max.z;
        assert!(node.eval(glam::Vec3::new(0.0, 0.0, top - 1.0)) > 0.0);
        assert!(node.eval(glam::Vec3::new(0.0, 0.0, p.mould.wall * 0.5)) < 0.0);
    }

    #[test]
    fn weathered_mould_is_sealed() {
        let mut p = quick();
        p.resolution = 1.5;
        p.style = Style::Brutalist(Brutalist::default());
        p.weathering = Weathering {
            erosion: 2.0,
            pitting: 1.5,
            pit_density: 0.4,
            cracks: 2.0,
            ..Default::default()
        };
        p.mould.enabled = true;
        let s = generate(&p).unwrap().stats;
        assert_eq!(s.pieces, 1);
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
