//! Applying a style to a shape imported from a file.
//!
//! The style is built in full around the imported shape, as it would be between
//! two plates just outside of it. [`Molded`] then decides from place to place
//! whether the shape itself shows, the style, or both. It only ever looks at
//! distances, so any style, or two combined, works with any shape.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::depth::Distances;
use crate::ends::End;
use crate::generator::{Params, Style};
use crate::import;
use crate::local::Wrap;
use crate::noise::Perlin;
use crate::rng::Rng;
use crate::sculpture::smoothstep;
use crate::sdf::{Aabb, Node, smin};
use crate::section::{Profile, Section};
use crate::solid::{Repairs, Solid};
use crate::styles::half_extents;

/// What the style does to the imported shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Apply {
    /// The whole shape is made of the style.
    #[default]
    MadeOf,
    /// The style is cut into the surface, around a solid inside.
    Carved,
    /// The shape turns into the style as it rises.
    MeltUp,
    /// The shape is ripped open in patches, with the style inside.
    TornOpen,
    /// The style creeps up over the surface.
    Overgrown,
}

impl Apply {
    pub const ALL: [Apply; 5] = [
        Apply::MadeOf,
        Apply::Carved,
        Apply::MeltUp,
        Apply::TornOpen,
        Apply::Overgrown,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Apply::MadeOf => "Made of it",
            Apply::Carved => "Carved",
            Apply::MeltUp => "Melt up",
            Apply::TornOpen => "Torn open",
            Apply::Overgrown => "Overgrown",
        }
    }

    /// As it's called in settings files.
    pub fn key(self) -> &'static str {
        match self {
            Apply::MadeOf => "made_of",
            Apply::Carved => "carved",
            Apply::MeltUp => "melt_up",
            Apply::TornOpen => "torn_open",
            Apply::Overgrown => "overgrown",
        }
    }

    /// Whether [`Model::amount`] makes a difference.
    pub fn has_amount(self) -> bool {
        matches!(self, Apply::MeltUp | Apply::TornOpen | Apply::Overgrown)
    }

    /// Whether [`Model::depth`] makes a difference.
    pub fn has_depth(self) -> bool {
        matches!(self, Apply::Carved | Apply::Overgrown)
    }
}

/// An imported shape, to apply [`Params::style`] to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    /// An STL, OBJ or 3MF file.
    pub file: PathBuf,
    /// Length of its longest side before turning, mm. 0 keeps the file's size.
    pub size: f32,
    /// Turns about the X, Y and Z axes, in that order, degrees.
    pub turn_deg: [f32; 3],
    pub apply: Apply,
    /// How much of the shape the style takes over, 0 to 1.
    pub amount: f32,
    /// How deep the style is cut in, or how far it grows out, mm.
    pub depth: f32,
    /// How far the line between shape and style wanders, 0 (straight) to 1.
    pub wander: f32,
    /// Size of the style: 0.5 makes everything in it half as big.
    pub pattern: f32,
    /// Width of the style compared to the shape, which cuts off what sticks out.
    /// Around 1 the style's own outline shows more. Lattices have none, as they
    /// fill everything.
    pub fit: f32,
    /// Parts thinner than this stay solid, mm, so that ears and handles don't
    /// come off.
    pub thin: f32,
    /// Solid at the bottom, up to this height, mm.
    pub base: f32,
    /// Cut off this much at the bottom, mm, to stand flat.
    pub trim: f32,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            size: 0.0,
            turn_deg: [0.0; 3],
            apply: Apply::default(),
            amount: 0.5,
            depth: 4.0,
            wander: 0.5,
            pattern: 1.0,
            fit: 1.3,
            thin: 12.0,
            base: 2.0,
            trim: 0.0,
        }
    }
}

/// Size of the longest side that the styles' own sizes suit, mm.
const USUAL: f32 = 150.0;
/// Shapes with a longest side in this range keep their size when imported, mm.
const SENSIBLE: std::ops::RangeInclusive<f32> = 30.0..=250.0;
/// Smallest and largest [`Model::pattern`].
pub const PATTERN: std::ops::RangeInclusive<f32> = 0.2..=3.0;
/// Largest [`Model::size`], mm.
pub const MAX_SIZE: f32 = 1000.0;

/// What [`Model::open`] found in a file.
#[derive(Clone, Copy, Debug)]
pub struct Found {
    /// Its size as it is in the file, mm.
    pub size: Vec3,
    pub triangles: usize,
    pub repairs: Repairs,
}

impl Model {
    /// Settings that suit the shape in `file`. Reads the file, which can take a
    /// few seconds.
    pub fn open(file: &Path) -> Result<(Self, Found), String> {
        let solid = load(file)?;
        let size = solid.bounds().size();
        let longest = size.max_element();
        let found = Found {
            size,
            triangles: solid.mesh().triangles.len(),
            repairs: solid.repairs,
        };
        // Far too small or large usually means another unit than millimetres.
        let longest = if SENSIBLE.contains(&longest) {
            (longest * 100.0).round() / 100.0
        } else {
            USUAL
        };
        Ok((Self::sized(file.to_path_buf(), longest), found))
    }

    /// Settings that suit a shape of this size.
    fn sized(file: PathBuf, size: f32) -> Self {
        let suited = (size / USUAL * 20.0).round() / 20.0;
        Self {
            file,
            size,
            pattern: suited.clamp(0.3, 1.5),
            thin: (size * 0.08).round(),
            ..Default::default()
        }
    }

    /// The same shape in the same place, with all else back to what suits it.
    pub fn reset(&self) -> Self {
        let size = if self.size > 0.0 { self.size } else { USUAL };
        Self {
            size: self.size,
            turn_deg: self.turn_deg,
            ..Self::sized(self.file.clone(), size)
        }
    }

    /// Another file, with the style applied in the way it is now.
    pub fn replaced_by(&self, new: Model) -> Self {
        Self {
            apply: self.apply,
            amount: self.amount,
            wander: self.wander,
            fit: self.fit,
            ..new
        }
    }

    /// Picks a random way to apply the style.
    pub fn randomise(&mut self, seed: u64) {
        let mut r = Rng::new(seed).fork(0x30D);
        self.apply = Apply::ALL[(r.next_u64() % Apply::ALL.len() as u64) as usize];
        self.amount = r.range(0.35, 0.7);
        self.wander = r.range(0.2, 0.9);
    }

    /// Name of the file, to show.
    pub fn name(&self) -> String {
        let name = self.file.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// Find the file again for settings that were read from `folder`: it may be
    /// given relative to that, or have been moved along with them.
    pub(crate) fn find_from(&mut self, folder: &Path) {
        if self.file.as_os_str().is_empty() {
            return;
        }
        let here = folder.join(&self.file);
        if here.exists() {
            self.file = here;
        } else if let Some(name) = self.file.file_name() {
            let beside = folder.join(name);
            if beside.exists() {
                self.file = beside;
            }
        }
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.file.as_os_str().is_empty() {
            return Err("choose a file with the shape to apply the style to".into());
        }
        let within = |name: &str, v: f32, lo: f32, hi: f32| {
            // Not a number is never in range.
            if (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("{name} must be between {lo} and {hi}, not {v}"))
            }
        };
        if self.size != 0.0 {
            within("the size of the imported shape", self.size, 5.0, MAX_SIZE)?;
        }
        for v in self.turn_deg {
            within("the turn of the imported shape", v, -360.0, 360.0)?;
        }
        within("amount", self.amount, 0.0, 1.0)?;
        within("wander", self.wander, 0.0, 1.0)?;
        within("depth", self.depth, 0.0, 100.0)?;
        within("thin parts", self.thin, 0.0, MAX_SIZE)?;
        within("the cut at the bottom", self.trim, 0.0, MAX_SIZE)?;
        within("solid base", self.base, 0.0, MAX_SIZE)?;
        within("style width", self.fit, 0.5, 3.0)?;
        within(
            "pattern size",
            self.pattern,
            *PATTERN.start(),
            *PATTERN.end(),
        )
    }

    /// Read the file and put the shape where it goes.
    pub(crate) fn place(&self) -> Result<Placed, String> {
        let solid = load(&self.file)?;
        let own = solid.bounds();
        let longest = own.size().max_element();
        let scale = match self.size {
            0.0 => 1.0,
            size => size / longest,
        };
        if !(1.0..=MAX_SIZE).contains(&(longest * scale)) {
            return Err(format!(
                "{} is {longest} mm long as it is: set a size for it",
                self.name()
            ));
        }
        let [x, y, z] = self.turn_deg.map(f32::to_radians);
        let turn = Quat::from_rotation_z(z) * Quat::from_rotation_y(y) * Quat::from_rotation_x(x);
        let turned = solid.mesh().vertices.iter().map(|v| turn * *v * scale);
        let b = turned.fold(Aabb::EMPTY, |b, v| Aabb::new(b.min.min(v), b.max.max(v)));
        if self.trim >= b.size().z * 0.9 {
            return Err("the cut at the bottom leaves too little of the shape".into());
        }
        // In the middle of the bed, standing on it.
        let shift = -b.center().with_z(b.min.z + self.trim);
        Ok(Placed {
            solid,
            turn: turn.inverse(),
            scale,
            shift,
            bounds: Aabb::new((b.min + shift).with_z(0.0), b.max + shift),
        })
    }
}

struct Loaded {
    path: PathBuf,
    /// When it was last changed, and how long it is, to notice a new version.
    version: (Option<SystemTime>, u64),
    solid: Arc<Solid>,
}

/// The files read last, newest last, as every preview needs them again.
static FILES: Mutex<Vec<Loaded>> = Mutex::new(Vec::new());
const KEPT: usize = 3;

fn load(path: &Path) -> Result<Arc<Solid>, String> {
    let info =
        std::fs::metadata(path).map_err(|e| format!("can't open {}: {e}", path.display()))?;
    let version = (info.modified().ok(), info.len());
    let files = || FILES.lock().unwrap_or_else(PoisonError::into_inner);
    let known = |f: &Loaded| f.path == path && f.version == version;
    if let Some(found) = files().iter().find(|f| known(f)) {
        return Ok(found.solid.clone());
    }
    // Not held while reading: that shares its work with other threads, which
    // could be waiting for this very lock.
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mesh = import::read_file(path)?;
    let solid = Solid::new(mesh).map_err(|e| format!("can't use {name}: {e}"))?;
    let solid = Arc::new(solid);
    let mut files = files();
    files.retain(|f| f.path != path);
    if files.len() >= KEPT {
        files.remove(0);
    }
    files.push(Loaded {
        path: path.to_path_buf(),
        version,
        solid: solid.clone(),
    });
    Ok(solid)
}

/// An imported shape in its place: standing on Z = 0, around the Z axis.
#[derive(Clone, Debug)]
pub(crate) struct Placed {
    solid: Arc<Solid>,
    /// Back to how it is in the file.
    turn: Quat,
    scale: f32,
    shift: Vec3,
    bounds: Aabb,
}

impl Placed {
    fn eval(&self, p: Vec3, band: f32) -> (f32, f32) {
        let q = self.turn * (p - self.shift) / self.scale;
        let (d, off) = self.solid.eval(q, band / self.scale);
        // The bed cuts off what's below.
        ((d * self.scale).max(-p.z), off * self.scale)
    }

    /// Below 0 in thin parts, and a little way into what they join. Roughly in
    /// mm.
    fn thinness(&self, thin: &(Distances, f32), p: Vec3) -> f32 {
        let q = self.turn * (p - self.shift) / self.scale;
        (thin.0.at(q) - thin.1 * 2.2) * self.scale
    }

    pub fn bounds(&self) -> Aabb {
        self.bounds
    }
}

/// How far the style's plates stay outside of the shape, as a share of it.
const ROOM: f32 = 0.12;
/// Smallest space to build a style in, mm.
const SMALLEST: f32 = 70.0;
const PLATE: f32 = 4.0;

/// The space that the style is built in: between two plates, with the imported
/// shape well within.
pub(crate) fn frame(p: &Params, m: &Model, placed: &Placed) -> Params {
    let size = placed.bounds.size() * (1.0 + 2.0 * ROOM) / m.pattern;
    let size = size.max(Vec3::splat(SMALLEST));
    let plate = Section {
        end: End::default(),
        profile: Profile::Rect {
            width: size.x,
            depth: size.y,
            corner_radius: 0.0,
        },
        thickness: PLATE,
        offset: [0.0, 0.0],
        rotation_deg: 0.0,
    };
    Params {
        height: size.z + 2.0 * PLATE,
        top_tilt_deg: [0.0, 0.0],
        bottom: plate.clone(),
        top: plate,
        model: None,
        headphones: None,
        ..p.clone()
    }
}

/// Rounding where the shape is cut off, mm.
const ROUND: f32 = 3.0;
/// See [`Molded::recess`], as a share of the shape's size.
const RECESS: f32 = 0.04;
/// Fillet between the shape and the style, mm.
const FILLET: f32 = 3.0;

fn smax(a: f32, b: f32, k: f32) -> f32 {
    -smin(-a, -b, k)
}

/// From 0 to 1 as `d` goes from 0 to about the height of the step, so that its
/// sides slope enough to print.
fn ramp(d: f32, height: f32) -> f32 {
    smoothstep((d / (height * 0.8).max(0.1)).clamp(0.0, 1.0))
}

/// Where the shape is at each height, for styles to lean and narrow along with
/// it.
#[derive(Clone, Debug)]
struct Outline {
    /// Of the lowest level, and between levels.
    z: (f32, f32),
    /// The middle, and half the size relative to that of the style's space.
    levels: Vec<(Vec2, Vec2)>,
    /// Smallest and largest factor from distances in the style's space to real
    /// ones.
    scale: (f32, f32),
}

const LEVELS: usize = 40;
/// A style gets no narrower than this share of its full width.
const NARROWEST: f32 = 0.3;

impl Outline {
    /// `half` is half the size of the style's space.
    fn new(shape: &Placed, half: Vec2, fit: f32) -> Self {
        let b = shape.bounds;
        let step = (b.max.z - b.min.z) / (LEVELS - 1) as f32;
        let back = shape.turn.inverse();
        let mesh = shape.solid.mesh();
        let placed: Vec<Vec3> = mesh
            .vertices
            .iter()
            .map(|v| back * *v * shape.scale + shape.shift)
            .collect();
        // Where the sides of the triangles cross each level.
        let mut found = vec![(Vec2::INFINITY, Vec2::NEG_INFINITY); LEVELS];
        for t in &mesh.triangles {
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                let (a, b) = (placed[t[i] as usize], placed[t[j] as usize]);
                let (a, b) = if a.z < b.z { (a, b) } else { (b, a) };
                let from = (a.z / step).ceil().max(0.0) as usize;
                let to = ((b.z / step).floor() + 1.0).max(0.0) as usize;
                for (k, level) in found.iter_mut().enumerate().take(to).skip(from) {
                    let along = (k as f32 * step - a.z) / (b.z - a.z).max(1e-9);
                    let at = a.lerp(b, along.clamp(0.0, 1.0)).truncate();
                    *level = (level.0.min(at), level.1.max(at));
                }
            }
        }
        let widest = b.size().truncate() * 0.5;
        let mut levels: Vec<(Vec2, Vec2)> = found
            .iter()
            .map(|(lo, hi)| {
                if lo.x > hi.x {
                    (b.center().truncate(), widest)
                } else {
                    let half = ((*hi - *lo) * 0.5).max(widest * NARROWEST);
                    ((*lo + *hi) * 0.5, half)
                }
            })
            .collect();
        // Evenly, without jumps.
        for _ in 0..12 {
            let old = levels.clone();
            for (i, level) in levels.iter_mut().enumerate() {
                let (a, b) = (old[i.saturating_sub(1)], old[(i + 1).min(LEVELS - 1)]);
                level.0 = (a.0 + old[i].0 * 2.0 + b.0) * 0.25;
                level.1 = (a.1 + old[i].1 * 2.0 + b.1) * 0.25;
            }
        }
        for level in &mut levels {
            level.1 = level.1 * fit / half;
        }
        let least = levels.iter().map(|l| l.1.min_element());
        let least = least.fold(f32::INFINITY, f32::min);
        let most = levels.iter().map(|l| l.1.max_element()).fold(0.0, f32::max);
        // Leaning brings things closer together.
        let lean = levels.windows(2).map(|w| {
            let widen = ((w[1].1 - w[0].1) * half).abs();
            ((w[1].0 - w[0].0).abs() + widen).length() / step
        });
        let lean = lean.fold(0.0, f32::max);
        Self {
            z: (b.min.z, step),
            levels,
            scale: (least / (1.0 + lean), most),
        }
    }

    fn at(&self, z: f32) -> (Vec2, Vec2) {
        let t = ((z - self.z.0) / self.z.1).clamp(0.0, (LEVELS - 1) as f32);
        let i = (t as usize).min(LEVELS - 2);
        let (a, b) = (self.levels[i], self.levels[i + 1]);
        let f = t - i as f32;
        (a.0.lerp(b.0, f), a.1.lerp(b.1, f))
    }
}

/// An imported shape with a style applied to it.
#[derive(Clone, Debug)]
pub struct Molded {
    shape: Placed,
    /// The style, in the space of [`frame`].
    style: Node,
    /// Size of the style, and where the origin is in its space.
    pattern: f32,
    origin: Vec3,
    outline: Option<Outline>,
    apply: Apply,
    amount: f32,
    depth: f32,
    base: f32,
    thin: Option<(Distances, f32)>,
    noise: Perlin,
    /// Largest wander of the line between them, mm.
    wander: f32,
    /// Size of the wanderings, 1/mm.
    pitch: f32,
    /// How far in the style starts behind the holes in a torn shape, mm.
    recess: f32,
    /// Distances to the shape must be exact this close to it, mm.
    band: f32,
}

impl Molded {
    pub(crate) fn new(m: &Model, shape: Placed, style: Node, frame: &Params, r: &mut Rng) -> Self {
        let b = shape.bounds;
        // Everything scales with the shape.
        let size = (b.size().element_product()).cbrt();
        let middle = b.center().z / m.pattern;
        let keeps = m.thin > 0.0 && m.apply != Apply::Overgrown;
        Self {
            // A lattice is the same all over, but other styles have an outline of
            // their own.
            outline: (!matches!(frame.style, Style::Lattice(_)))
                .then(|| Outline::new(&shape, half_extents(&frame.bottom.profile), m.fit)),
            thin: keeps.then(|| shape.solid.thin(m.thin * 0.5 / shape.scale)),
            shape,
            style,
            pattern: m.pattern,
            origin: Vec3::Z * (frame.height * 0.5 - middle),
            apply: m.apply,
            amount: m.amount,
            depth: if m.apply.has_depth() { m.depth } else { 0.0 },
            base: m.base,
            noise: Perlin::new(r.next_u64()),
            wander: size * 0.35 * m.wander,
            pitch: 2.3 / size,
            recess: size * RECESS,
            band: m.depth.max(size * RECESS) + FILLET + ROUND + 1.0,
        }
    }

    /// Where `p` is in the space of the style.
    fn inner(&self, p: Vec3) -> Vec3 {
        self.measure(p).0
    }

    /// The same, and how big things are there compared to that space.
    fn measure(&self, p: Vec3) -> (Vec3, f32) {
        let mut q = p / self.pattern + self.origin;
        let Some(outline) = &self.outline else {
            return (q, self.pattern);
        };
        let (middle, scale) = outline.at(p.z);
        let flat = (p.truncate() - middle) / scale;
        (q.x, q.y) = (flat.x, flat.y);
        (q, scale.min_element().min(self.pattern))
    }

    /// Smallest and largest factor from distances in the style's space to real
    /// ones.
    fn scales(&self) -> (f32, f32) {
        match &self.outline {
            Some(o) => (o.scale.0.min(self.pattern), o.scale.1.max(self.pattern)),
            None => (self.pattern, self.pattern),
        }
    }

    fn stray(&self, p: Vec3) -> f32 {
        let q = p * self.pitch;
        self.noise.noise(q) + 0.2 * self.noise.noise(q * 2.7 + 9.0)
    }

    /// Below 0 where the shape stays as it is, and above where the style shows,
    /// roughly in mm.
    fn mask(&self, p: Vec3) -> f32 {
        let b = &self.shape.bounds;
        let edge = self.wander + ROUND;
        let level = (b.max.z + edge) + (b.min.z - b.max.z - 2.0 * edge) * self.amount;
        match self.apply {
            Apply::MeltUp => p.z - level + self.stray(p) * self.wander,
            Apply::TornOpen => (self.stray(p) + self.amount * 1.5 - 0.75) * 0.6 / self.pitch,
            _ => f32::INFINITY,
        }
    }

    pub fn bounds(&self) -> Aabb {
        let b = self.shape.bounds;
        match self.apply {
            Apply::Overgrown => {
                let b = b.expand(self.depth + FILLET);
                Aabb::new(b.min.with_z(0.0), b.max)
            }
            _ => b,
        }
    }
}

impl Wrap for Molded {
    fn base(&self) -> &Node {
        &self.style
    }

    fn eval_on(&self, p: Vec3, base: &dyn Fn(Vec3) -> f32) -> f32 {
        let (shape, _) = self.shape.eval(p, self.band);
        if shape > self.band {
            return shape - self.depth;
        }
        let style = || {
            let (q, scale) = self.measure(p);
            base(q) * scale
        };
        let sole = shape.max(p.z - self.base);
        if self.apply == Apply::Overgrown {
            let b = &self.shape.bounds;
            let high = b.max.z - b.min.z;
            // Thins out towards its upper edge.
            let top = high * self.amount * 1.3 + self.stray(p) * self.wander * 1.5;
            let deep = self.depth * ((top - p.z) / (high * 0.3)).clamp(0.0, 1.0);
            if deep <= 0.0 {
                return shape;
            }
            return (shape - deep * ramp(-style(), self.depth)).max(-p.z);
        }
        if self.apply == Apply::Carved {
            let mut deep = self.depth * ramp(style(), self.depth);
            if let Some(thin) = &self.thin {
                deep *= (self.shape.thinness(thin, p) / self.depth.max(0.1)).clamp(0.0, 1.0);
            }
            return (shape + deep).min(sole);
        }
        let mut body = style();
        if self.apply == Apply::TornOpen {
            // Set back, so that the holes show where the style is solid too.
            body = body.max(shape + self.recess);
        }
        let mask = self.mask(p);
        if mask < FILLET {
            body = smin(body, smax(shape, mask, ROUND), FILLET);
        }
        if let Some(thin) = &self.thin {
            body = smin(body, self.shape.thinness(thin, p), FILLET);
        }
        // Whatever happens inside, the outline is that of the shape.
        body.max(shape).min(sole)
    }

    fn range_on(&self, p: Vec3, base: &mut dyn FnMut(Vec3) -> (f32, f32)) -> (f32, f32) {
        let (d, off) = self.shape.eval(p, self.band);
        let style = base(self.inner(p));
        if self.apply == Apply::Overgrown {
            return (d - off - self.depth, d + off);
        }
        if self.apply == Apply::Carved {
            return (d - off, d + off + self.depth);
        }
        // Solid wherever the shape and the style both are.
        let (least, most) = self.scales();
        let by = if style.1 > 0.0 { most } else { least };
        let set_back = if self.apply == Apply::TornOpen {
            self.recess
        } else {
            0.0
        };
        let hi = (d + off + set_back).max(style.1 * by) + ROUND * 0.25;
        (d - off, hi)
    }

    fn spread(&self, _: Vec3, r: f32) -> f32 {
        r / self.scales().0
    }
}

#[cfg(test)]
mod tests {
    use rayon::prelude::*;

    use super::*;
    use crate::generator::{Combine, Lattice, Pattern, Sculpture, Shape};
    use crate::weathering::Weathering;
    use crate::{Mesh, export, generate};

    /// A file that's gone again after the test.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str, mesh: &Mesh) -> Self {
            let name = format!("stg-model-{}-{name}.stl", std::process::id());
            let path = std::env::temp_dir().join(name);
            export::write_file(mesh, &path, "test").unwrap();
            Self(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// A round body with a thin plate standing on top, like an ear.
    fn eared() -> Mesh {
        let body = Node::Sphere {
            center: Vec3::ZERO,
            radius: 40.0,
        };
        let ear = Node::Cuboid {
            center: Vec3::new(10.0, 0.0, 45.0),
            half: Vec3::new(3.0, 12.0, 25.0),
            rotation: 0.0,
            chamfer: 0.0,
        };
        let settings = crate::mesh::MeshSettings {
            voxel: 2.0,
            ..Default::default()
        };
        crate::mesh::mesh_sdf(&Node::union(vec![body, ear]), settings).mesh
    }

    fn styles() -> [Style; 6] {
        [
            Style::default(),
            Style::Lattice(Lattice::new(Pattern::Gyroid)),
            Style::Lattice(Lattice::new(Pattern::Cubic)),
            Style::Sculpture(Sculpture::new(Shape::Ribs)),
            Style::Sculpture(Sculpture::new(Shape::Strata)),
            Style::Sculpture(Sculpture::new(Shape::Foam)),
        ]
    }

    fn samples(file: &Path) -> Vec<Params> {
        let (model, _) = Model::open(file).unwrap();
        let mut out = Vec::new();
        for (i, style) in styles().into_iter().enumerate() {
            for (k, apply) in Apply::ALL.into_iter().enumerate() {
                let mut p = Params {
                    seed: (i * 5 + k) as u64,
                    style: style.clone(),
                    resolution: 2.0,
                    model: Some(Model {
                        apply,
                        turn_deg: if (i + k) % 3 == 1 {
                            [20.0, -30.0, 70.0]
                        } else {
                            [0.0; 3]
                        },
                        ..model.clone()
                    }),
                    ..Default::default()
                };
                if (i + k) % 4 == 2 {
                    p.combine = Some(Combine::random(k as u64));
                }
                if (i + k) % 4 == 3 {
                    p.weathering = Weathering {
                        erosion: 1.5,
                        cracks: 1.0,
                        ..Default::default()
                    };
                }
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn every_way_keeps_the_shape() {
        let file = Temp::new("ways", &eared());
        let plain = Solid::new(eared()).unwrap();
        let volume = plain.mesh().volume() / 1000.0;
        samples(&file.0).par_iter().for_each(|p| {
            let m = p.model.as_ref().unwrap();
            let s = generate(p).unwrap().stats;
            let grown = if m.apply == Apply::Overgrown {
                m.depth
            } else {
                0.0
            };
            let most = m.place().unwrap().bounds().expand(grown).size() + 1.0;
            assert!(
                s.bounds.size().cmple(most).all(),
                "{p:?}: {}",
                s.bounds.size()
            );
            // Changed, but still there.
            let share = s.volume_cm3 / volume;
            let fine = match m.apply {
                Apply::Overgrown => 0.9..1.4,
                Apply::Carved => 0.5..1.0,
                _ => 0.08..0.99,
            };
            assert!(fine.contains(&share), "{share} of it is left: {p:?}");
        });
    }

    #[test]
    fn ranges_are_safe() {
        let file = Temp::new("ranges", &eared());
        samples(&file.0).par_iter().for_each(|p| {
            let shape = p.build().unwrap();
            let b = shape.bounds().expand(5.0);
            for i in 0..1500u32 {
                let u = |k: u32| (i.wrapping_mul(k) % 997) as f32 / 997.0;
                let at = b.min + b.size() * Vec3::new(u(211), u(463), u(701));
                let (lo, hi) = shape.bound_range(at);
                // The mesher keeps more than this in hand as well.
                let free = lo.max(-hi) - 0.75;
                if free < 2.0 {
                    continue;
                }
                for k in 0..26 {
                    let d = [k % 3, k / 3 % 3, k / 9].map(|v| v as f32 - 1.0);
                    let q = at + Vec3::from(d).normalize_or(Vec3::Z) * free;
                    assert_eq!(shape.eval(q) > 0.0, lo > 0.0, "{at} ± {free}: {p:?}");
                }
            }
        });
    }

    #[test]
    fn thin_parts_stay_solid() {
        let file = Temp::new("thin", &eared());
        let (mut model, _) = Model::open(&file.0).unwrap();
        let ear = |model: &Model| {
            let p = Params {
                style: Style::Lattice(Lattice::new(Pattern::Cubic)),
                model: Some(model.clone()),
                ..Default::default()
            };
            let (shape, top) = (p.build().unwrap(), model.place().unwrap().bounds().max.z);
            let at = |i: i32| {
                Vec3::new(
                    10.0,
                    (i % 10) as f32 * 2.0 - 9.0,
                    top - 2.0 - (i / 10) as f32,
                )
            };
            (0..200).filter(|&i| shape.eval(at(i)) < 0.0).count()
        };
        model.thin = 12.0;
        assert_eq!(ear(&model), 200);
        model.thin = 0.0;
        assert!(ear(&model) < 150);
    }

    #[test]
    fn flattening_cuts_the_bottom_off() {
        let file = Temp::new("flat", &eared());
        let (mut model, found) = Model::open(&file.0).unwrap();
        model.apply = Apply::Carved;
        model.trim = 10.0;
        let p = Params {
            model: Some(model),
            resolution: 1.5,
            ..Default::default()
        };
        let s = generate(&p).unwrap().stats;
        assert!((s.bounds.size().z - (found.size.z - 10.0)).abs() < 1.0);
        assert!(s.steady > 10.0, "{}", s.steady);
    }

    #[test]
    fn settings_round_trip_and_files_are_found_again() {
        let file = Temp::new("found", &eared());
        let mut p = samples(&file.0).remove(3);
        let text = toml::to_string(&p).unwrap();
        assert_eq!(toml::from_str::<Params>(&text).unwrap(), p);
        // From another computer, with the shape beside the settings.
        let name = file.0.file_name().unwrap();
        p.model.as_mut().unwrap().file = Path::new("/somewhere/else").join(name);
        assert!(p.build().is_err());
        p.find_files(file.0.parent().unwrap());
        assert_eq!(p.model.as_ref().unwrap().file, file.0);
        assert!(p.build().is_ok());
    }

    #[test]
    fn bad_settings_are_refused() {
        let good = Model {
            file: "x.stl".into(),
            ..Default::default()
        };
        let valid = |m: Model| {
            let p = Params {
                model: Some(m),
                ..Default::default()
            };
            p.validate().is_ok()
        };
        assert!(valid(good.clone()));
        assert!(!valid(Model::default()), "no file chosen");
        let change: [fn(&mut Model); 7] = [
            |m| m.size = f32::NAN,
            |m| m.size = 1e6,
            |m| m.turn_deg[1] = f32::INFINITY,
            |m| m.amount = 2.0,
            |m| m.depth = -1.0,
            |m| m.pattern = 0.0,
            |m| m.fit = f32::NAN,
        ];
        for (i, change) in change.into_iter().enumerate() {
            let mut m = good.clone();
            change(&mut m);
            assert!(!valid(m), "{i}");
        }
    }
}
