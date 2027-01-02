//! Turns [`Params`] into a shape: two fixed plates plus a seeded form between them.

use std::path::Path;

use glam::{Quat, Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::combine::Combined;
pub use crate::combine::{Combine, Way};
use crate::depth::Filled;
use crate::ends::{self, End};
use crate::headphones::Headphones;
use crate::lattice::lattice;
pub use crate::lattice::{Lattice, Pattern};
use crate::limits;
use crate::mesh::{Mesh, MeshSettings, Stop, mesh_sdf_unless};
use crate::model::{self, Model, Molded};
use crate::pose::{self, Pose};
use crate::printer::{Fit, Printer};
use crate::rng::Rng;
use crate::sculpture::sculpture;
pub use crate::sculpture::{Sculpture, Shape};
use crate::sdf::{Aabb, Node};
use crate::section::{Profile, Section};
use crate::simplify;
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
    /// A second style to join with the first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub combine: Option<Combine>,
    /// Makes a headphone stand: a slim column with a rest for the headband in
    /// place of the top plate. Only the offset and rotation of [`Params::top`]
    /// count then, and `height` is that of the middle of the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headphones: Option<Headphones>,
    /// Applies the style to a shape from a file, in place of filling the space
    /// between two plates. Then nothing about the plates or height counts, nor
    /// does [`Params::headphones`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,
    /// Optional erosion, pitting and cracks on top of the style.
    pub weathering: Weathering,
    /// Keep hard edges crisp when meshing (dual contouring). Smooth styles
    /// look the same either way.
    pub sharp_edges: bool,
    /// Trim points and edges that taper to less than this width, mm, as they'd
    /// print badly. 0 keeps every point. Thin parts that join others stay.
    pub min_tip: f32,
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
                end: End::feet(0.0),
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
                end: End::arms(0.0),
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
            combine: None,
            headphones: None,
            model: None,
            weathering: Weathering::default(),
            sharp_edges: true,
            min_tip: 1.5,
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

    /// The same kind of style with its settings back at the defaults.
    pub fn defaults(&self) -> Style {
        match self {
            Style::Strands(_) => Style::Strands(Strands::default()),
            Style::Brutalist(_) => Style::Brutalist(Brutalist::default()),
            Style::Lattice(l) => Style::Lattice(Lattice::new(l.pattern)),
            Style::Sculpture(a) => Style::Sculpture(Sculpture::new(a.shape)),
        }
    }

    pub(crate) fn validate(&self, p: &Params) -> Result<(), String> {
        match self {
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
            Style::Lattice(l) => l.validate(p)?,
            Style::Sculpture(a) => a.validate(p)?,
        }
        Ok(())
    }

    /// The parts between the plates, and how far they blend into each other
    /// and into the plates.
    fn form(&self, p: &Params, rng: &mut Rng) -> (Vec<Node>, f32) {
        match self {
            Style::Strands(s) => (strands(p, s, rng), s.blend),
            Style::Brutalist(b) => {
                let (parts, voids) = brutalist(p, b, rng);
                let mut form = Node::smooth_union(parts, b.blend);
                if !voids.is_empty() {
                    form = Node::subtract(form, Node::union(voids));
                }
                (vec![form], b.blend)
            }
            Style::Lattice(l) => (vec![lattice(p, l, rng)], l.blend),
            Style::Sculpture(a) => (vec![sculpture(p, a, rng)], a.blend),
        }
    }

    /// How far its parts blend into each other and into the plates, mm.
    fn blend(&self) -> f32 {
        match self {
            Style::Strands(s) => s.blend,
            Style::Brutalist(b) => b.blend,
            Style::Lattice(l) => l.blend,
            Style::Sculpture(a) => a.blend,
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
    /// Call this on settings read from a file in `folder`, so that the imported
    /// shape they name, if any, is found again.
    pub fn find_files(&mut self, folder: &Path) {
        if let Some(m) = &mut self.model {
            m.find_from(folder);
        }
    }

    /// Distance between the facing sides of the plates (at the centre of the
    /// top plate, if it's tilted), mm.
    pub fn gap(&self) -> f32 {
        self.height - self.bottom.thickness - self.top_thickness()
    }

    /// Set the distance between the plates, keeping their thicknesses.
    pub fn set_gap(&mut self, gap: f32) {
        self.height = gap + self.bottom.thickness + self.top_thickness();
    }

    /// Thickness of whatever the form holds up: the top plate, or the rest of
    /// a headphone stand.
    fn top_thickness(&self) -> f32 {
        match &self.headphones {
            Some(h) => h.rest.thickness,
            None => self.top.thickness,
        }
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
        limits::check(self)?;
        self.validate_meshing()?;
        if let Some(m) = &self.model {
            // The rest takes reading the file, so it's done when building.
            return m.validate();
        }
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
        if let Some(h) = &self.headphones {
            h.validate(self)?;
            let mut placed = self.clone();
            placed.top = h.plate(&self.top);
            pose::validate(&placed)?;
            ends::validate(&placed)?;
            return h.slim(self).validate_styles();
        }
        pose::validate(self)?;
        ends::validate(self)?;
        self.validate_styles()
    }

    fn validate_meshing(&self) -> Result<(), String> {
        if !(0.1..=20.0).contains(&self.resolution) {
            return Err("resolution must be between 0.1 and 20 mm".into());
        }
        if !(0.0..=5.0).contains(&self.min_tip) {
            return Err("thinnest tip must be between 0 and 5 mm".into());
        }
        Ok(())
    }

    fn validate_styles(&self) -> Result<(), String> {
        self.style.validate(self)?;
        if let Some(c) = &self.combine {
            c.validate(self)?;
        }
        Ok(())
    }

    /// Build the signed distance field of the shape.
    pub fn build(&self) -> Result<Node, String> {
        self.validate()?;
        if let Some(m) = &self.model {
            return self.build_on_model(m);
        }
        let mut level = self.clone();
        let mut slide = Vec2::ZERO;
        if let Some(h) = &self.headphones {
            level.top = h.plate(&self.top);
            let shape = level.build_headphone_stand(h);
            slide = self.top.offset() - self.bottom.offset();
            return Ok(if self.is_tilted() || slide != Vec2::ZERO {
                Node::Pose(Box::new(Pose::new(shape, &level, slide)))
            } else {
                shape
            });
        }
        let second = self.combine.as_ref().map(|c| &c.style);
        if self.style.is_upright() || second.is_some_and(Style::is_upright) {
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

    /// Basalt's columns are packed tight, but their worn edges leave thin shafts
    /// between them. Gaps in the other styles are meant to be there.
    fn close_crevices(&self, shape: Node) -> Node {
        let packed = |s: &Style| matches!(s, Style::Sculpture(s) if s.shape == Shape::Basalt);
        if packed(&self.style) || self.combine.as_ref().is_some_and(|c| packed(&c.style)) {
            Node::Filled(Box::new(Filled::narrow(shape)))
        } else {
            shape
        }
    }

    /// The style applied to an imported shape.
    fn build_on_model(&self, m: &Model) -> Result<Node, String> {
        let placed = m.place()?;
        let top = placed.bounds().max.z;
        let frame = model::frame(self, m, &placed);
        frame.validate_styles()?;
        let mut rng = Rng::new(self.seed);
        let style = frame.form_alone(&mut rng, 0.0);
        let style = self.close_crevices(style);
        let mut r = rng.fork(0x30DE);
        let shape = Molded::new(m, placed, style, &frame, &mut r);
        let shape = Node::Molded(Box::new(shape));
        let w = &self.weathering;
        Ok(if w.is_active() {
            w.field(rng.fork(0xEA7).next_u64(), (0.0, top)).on(shape)
        } else {
            shape
        })
    }

    /// The style, or two combined, without any plates. Growth of the second has
    /// this much `room` around the first.
    fn form_alone(&self, rng: &mut Rng, room: f32) -> Node {
        let (form, blend) = self.style.form(self, rng);
        let form = Node::smooth_union(form, blend);
        let Some(c) = &self.combine else {
            return form;
        };
        let mut r = rng.fork(0xC0B1);
        let (other, other_blend) = c.style.form(self, &mut r);
        let mut roomy = self.clone();
        roomy.bottom.profile = self.bottom.profile.grown(room);
        Node::Combined(Box::new(Combined::new(
            &roomy,
            c,
            (form.clone(), form),
            Node::smooth_union(other, other_blend),
            &mut r.fork(1),
        )))
    }

    /// A headphone stand with its rest still level, straight above the base.
    fn build_headphone_stand(&self, h: &Headphones) -> Node {
        let mut rng = Rng::new(self.seed);
        let slim = h.slim(self);
        // Leaves room for growth on the outside of the column.
        let column = slim.form_alone(&mut rng, 8.0);
        let blend = self.style.blend();
        let rest = h.saddle(self);
        let column = h.flare(self, column);
        let shape = if self.bottom.end.is_flat() {
            let column = Node::intersect(
                column,
                Node::ZRange {
                    z0: self.bottom.thickness - 1.0,
                    z1: 1e6,
                },
            );
            Node::smooth_union(vec![plate(&self.bottom, 0.0), column], blend)
        } else {
            ends::grow(self, column)
        };
        let shape = self.close_crevices(shape);
        let shape = Node::intersect(shape, rest.below(h.rest.thickness * 0.4));
        let top = rest.below(0.0);
        let join = |shape: Node| {
            let rest = Node::Saddle(Box::new(rest.clone()));
            // The fillet mustn't raise bumps where the headband lies.
            Node::intersect(
                Node::smooth_union(vec![shape, rest], h.rest.blend),
                top.clone(),
            )
        };
        let w = &self.weathering;
        let shape = if w.is_active() {
            let field = w.field(rng.fork(0xEA7).next_u64(), (0.0, self.height));
            let weather = |base: Node| field.on(base);
            // The band lies on a curve, so all of the rest is kept smooth.
            if w.protect_faces {
                join(weather(shape))
            } else {
                weather(join(shape))
            }
        } else {
            join(shape)
        };
        Node::intersect(shape, Node::ZRange { z0: 0.0, z1: 1e6 })
    }

    /// The shape with its top plate still level.
    fn build_level(&self) -> Node {
        let mut rng = Rng::new(self.seed);
        // Flowing ends stand in for their plates.
        let flowing = [&self.bottom, &self.top].map(|s| !s.end.is_flat());
        let mut plates = Vec::new();
        if !flowing[0] {
            plates.push(plate(&self.bottom, 0.0));
        }
        if !flowing[1] {
            plates.push(plate(&self.top, self.height - self.top.thickness));
        }
        let (form, blend) = self.style.form(self, &mut rng);
        let shape = if let Some(c) = &self.combine {
            // Each style blends into the plates in its own way first.
            let whole = |form: Vec<Node>, blend: f32| {
                Node::smooth_union(plates.iter().cloned().chain(form).collect(), blend)
            };
            let mut r = rng.fork(0xC0B1);
            let (other, other_blend) = c.style.form(self, &mut r);
            let other = match c.way {
                // Growth starts from the plate, but doesn't thicken it.
                Way::Overgrown => Node::smooth_union(other, other_blend),
                _ => whole(other, other_blend),
            };
            let form = Node::Combined(Box::new(Combined::new(
                self,
                c,
                (whole(form.clone(), blend), Node::smooth_union(form, blend)),
                other,
                &mut r.fork(1),
            )));
            // Flat plates keep clean edges.
            let limit = |flat: bool, z: f32, open: f32| if flat { z } else { open };
            let form = Node::intersect(
                form,
                Node::ZRange {
                    z0: limit(!flowing[0], self.bottom.thickness - 1.0, -1e6),
                    z1: limit(!flowing[1], self.height - self.top.thickness + 1.0, 1e6),
                },
            );
            plates.push(if flowing == [false, false] {
                form
            } else {
                ends::grow(self, form)
            });
            Node::union(plates)
        } else {
            if flowing == [false, false] {
                plates.extend(form);
            } else {
                plates.push(ends::grow(self, Node::smooth_union(form, blend)));
            }
            Node::smooth_union(plates, blend)
        };
        let shape = self.close_crevices(shape);
        let shape = if self.weathering.is_active() {
            let field = self
                .weathering
                .field(rng.fork(0xEA7).next_u64(), (0.0, self.height));
            field.on(shape)
        } else {
            shape
        };
        // Trim so the outer faces stay flat and the overall height is exactly
        // what was asked for. Only arms go higher, around the speaker.
        let speaker = ends::speaker(self);
        let z1 = match &speaker {
            Some(s) => s.bounds().max.z,
            None => self.height,
        };
        let shape = Node::intersect(shape, Node::ZRange { z0: 0.0, z1 });
        match speaker {
            Some(s) => Node::subtract(shape, s),
            None => shape,
        }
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

/// Height of a speaker's centre above the surface it rests on, mm. A typical
/// 5-inch desktop monitor.
const SPEAKER_CENTRE: f32 = 130.0;

/// See [`Stats::steady`].
fn steadiness(p: &Params, mesh: &Mesh) -> f32 {
    let own = mesh.centroid();
    // Headphones hang from the rest, so their weight is straight under it.
    let load = if p.headphones.is_some() {
        0.0
    } else {
        SPEAKER_CENTRE
    };
    let seat = if p.model.is_some() {
        // Nothing stands on it.
        own
    } else {
        p.top.offset().extend(p.height - p.top_thickness())
            + p.top_turn() * Vec3::Z * (p.top_thickness() + load)
    };
    // Half planes along the edges of the footprint's outline, by direction.
    let floor: Vec<Vec2> = mesh
        .vertices
        .iter()
        .filter(|v| v.z < 0.5)
        .map(|v| v.truncate())
        .collect();
    (0..180)
        .into_par_iter()
        .map(|i| {
            let d = Vec2::from_angle(i as f32 * std::f32::consts::TAU / 180.0);
            let edge = floor
                .iter()
                .map(|q| q.dot(d))
                .fold(f32::NEG_INFINITY, f32::max);
            edge - seat.truncate().dot(d).max(own.truncate().dot(d))
        })
        .reduce(|| f32::INFINITY, f32::min)
}

/// A generated shape and its mesh.
pub struct Generated {
    pub shape: Node,
    pub mesh: Mesh,
    pub stats: Stats,
}

impl Generated {
    /// Leave out triangles that aren't needed to stay within `tolerance` mm of
    /// the surface: see [`simplify::simplify`]. 0 keeps them all.
    pub fn simplify(&mut self, tolerance: f32) {
        simplify::simplify(&mut self.mesh, tolerance);
        self.stats.triangles = self.mesh.triangles.len();
        self.stats.bad_edges = self.mesh.bad_edges();
        self.stats.bounds = self.mesh.bounds();
    }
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
    /// Small loose pieces that were deleted: under 1% of the main one, or 3% for
    /// an imported shape.
    pub crumbs_removed: usize,
    /// Voxel size actually used (it grows if the requested one would be too fine).
    pub voxel: f32,
    /// How far inside its footprint the weight stays, mm. Counts the stand
    /// itself and the speaker or headphones on it; negative means it falls over.
    pub steady: f32,
    pub fit: Fit,
}

/// Most grid points for one shape. Enough for 0.5 mm over a stand that fills a
/// P1S, and 0.25 mm over a mid-sized one. The memory needed goes by the surface:
/// usually well under 1 GB, but over 2 GB for a big foam. Beyond this the voxel
/// size grows, as [`Stats::voxel`] tells.
const MAX_POINTS: usize = 450_000_000;

/// Coarsest resolution at which gaps are worth filling, mm. Beyond this, the
/// mesh can't follow such narrow ones anyway.
const FINE: f32 = 1.5;

/// The shape to print: what [`Params::build`] makes, with the narrow gaps that
/// can't be seen filled in. Previews go without that, as it wouldn't show and
/// takes about half a second.
pub fn generate(params: &Params) -> Result<Generated, String> {
    let mut shape = params.build()?;
    if params.resolution <= FINE {
        shape = Node::Filled(Box::new(Filled::hidden(shape)));
    }
    let (mesh, stats) = realise(params, &shape, &|| false).expect("nothing stops it")?;
    Ok(Generated { shape, mesh, stats })
}

/// Mesh what `params` builds. The resolution, sharp edges and thinnest tip only
/// count here, so one shape will do for any of those. `None` soon after `stop`
/// says so.
pub fn realise(params: &Params, shape: &Node, stop: Stop) -> Option<Result<(Mesh, Stats), String>> {
    let out = mesh_sdf_unless(
        shape,
        MeshSettings {
            voxel: params.resolution,
            sharp: params.sharp_edges,
            min_tip: params.min_tip,
            max_points: MAX_POINTS,
        },
        stop,
    )?;
    let mut mesh = out.mesh;
    if mesh.triangles.is_empty() {
        return Some(Err(
            "nothing is left of the shape with these settings".into()
        ));
    }
    // Weathering can cut off tiny loose crumbs, and the surface of an imported
    // shape the ends of a style.
    let crumb = if params.model.is_some() { 0.03 } else { 0.01 };
    let (crumbs_removed, pieces) = mesh.remove_crumbs(crumb);
    mesh.drop_to_bed();
    let bounds = mesh.bounds();
    let stats = Stats {
        bounds,
        triangles: mesh.triangles.len(),
        volume_cm3: mesh.volume() / 1000.0,
        bad_edges: mesh.bad_edges(),
        pieces,
        crumbs_removed,
        voxel: out.voxel,
        steady: steadiness(params, &mesh),
        fit: params.printer.check(&bounds),
    };
    Some(Ok((mesh, stats)))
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
    fn stops_when_told_to() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let p = quick();
        let shape = p.build().unwrap();
        let run = |after: usize| {
            let asked = AtomicUsize::new(0);
            let stop = || asked.fetch_add(1, Relaxed) >= after;
            (realise(&p, &shape, &stop), asked.into_inner())
        };
        let (done, asked) = run(usize::MAX);
        let (mesh, _) = done.unwrap().unwrap();
        assert_eq!(mesh.vertices, generate(&p).unwrap().mesh.vertices);
        // However far it has got.
        for part in 0..20 {
            let after = asked * part / 20;
            assert!(run(after).0.is_none(), "after {after} of {asked}");
        }
    }

    #[test]
    fn fills_gaps_that_cannot_be_seen() {
        let p = Params {
            style: Style::Sculpture(Sculpture::new(Shape::Shards)),
            resolution: 1.5,
            ..Default::default()
        };
        let (_, plain) = realise(&p, &p.build().unwrap(), &|| false)
            .unwrap()
            .unwrap();
        let filled = generate(&p).unwrap().stats;
        let more = filled.volume_cm3 / plain.volume_cm3 - 1.0;
        assert!((0.0005..0.01).contains(&more), "{more}");
        assert!((filled.bounds.size() - plain.bounds.size()).length() < 0.1);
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
    fn weathering_leaves_joints_solid() {
        // A post sunk deep into a block: where its sides run through the block
        // there's no surface to wear away.
        let cuboid = |half: Vec3| Node::Cuboid {
            center: Vec3::ZERO,
            half,
            rotation: 0.0,
            chamfer: 0.0,
        };
        let block = cuboid(Vec3::splat(40.0));
        let weathering = Weathering {
            erosion: 3.5,
            pitting: 2.0,
            pit_density: 1.0,
            cracks: 3.5,
            protect_faces: false,
            ..Default::default()
        };
        let reach = weathering.max_depth() + 0.6;
        let parts = vec![cuboid(Vec3::new(10.0, 10.0, 60.0)), block.clone()];
        for base in [
            Node::union(parts.clone()),
            Node::smooth_union(parts.clone(), 3.0),
        ] {
            let worn = Node::Weather {
                base: Box::new(base),
                field: Box::new(weathering.field(1, (-60.0, 60.0))),
            };
            for i in 0..40 * 40 * 40 {
                let at = Vec3::new((i % 40) as f32, (i / 40 % 40) as f32, (i / 1600) as f32);
                let at = at * 2.0 - 39.0;
                if block.eval(at) < -reach {
                    assert!(worn.eval(at) < 0.0, "hollow at {at}");
                }
            }
        }
    }

    #[test]
    fn basalt_is_solid_inside() {
        let p = Params {
            style: Style::Sculpture(Sculpture::new(Shape::Basalt)),
            ..quick()
        };
        let shape = p.build().unwrap();
        // Half way up, hardly anything with solid material all round is hollow.
        let air = |q: Vec3| shape.eval(q) > 0.0;
        let (mut solid, mut hollow) = (0, 0);
        for i in 0..320 * 320 {
            let at = Vec3::new((i % 320) as f32 - 160.0, (i / 320) as f32 - 160.0, 100.0) * 0.5;
            let mut around = (0..18).map(|k| match k {
                16 => Vec3::Z,
                17 => -Vec3::Z,
                _ => Vec2::from_angle(k as f32 * std::f32::consts::TAU / 16.0).extend(0.0),
            });
            let boxed_in = around.all(|d| [4.0, 6.0, 8.0].iter().all(|s| !air(at + d * *s)));
            if boxed_in {
                solid += 1;
                hollow += air(at) as usize;
            }
        }
        assert!(solid > 5000, "only {solid} points");
        assert!(hollow < 10, "{hollow} of {solid} points are hollow");
    }

    #[test]
    fn deep_cracks_in_overlapping_blocks_generate() {
        // Used to panic in the mesher while depth in a union depended on the
        // order of its parts.
        let mut p = quick();
        p.style = Style::Sculpture(Sculpture::new(Shape::Fracture));
        p.weathering.erosion = 3.5;
        p.weathering.cracks = 3.5;
        p.resolution = 1.5;
        for seed in 2..=4 {
            assert!(generate(&Params { seed, ..p.clone() }).is_ok());
        }
    }

    #[test]
    fn thin_tips_are_only_trimmed() {
        // Foam has many wafer-thin rims round its holes.
        let made = |min_tip| {
            let p = Params {
                style: Style::Sculpture(Sculpture::new(Shape::Foam)),
                resolution: 1.0,
                min_tip,
                ..Default::default()
            };
            generate(&p).unwrap().stats
        };
        let (sharp, blunt) = (made(0.0), made(1.5));
        assert!(blunt.volume_cm3 < sharp.volume_cm3);
        assert!(blunt.volume_cm3 > sharp.volume_cm3 * 0.99);
        assert_eq!(blunt.pieces, 1);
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
