//! Simple mode: a few sliders that each move several settings together.
//!
//! A [`Dial`] keeps nothing of its own. Its position is worked out from the
//! settings it moves, so presets, loaded files and changes made in advanced
//! mode all show up here, and everything done here can be fine-tuned there.
//!
//! No setting belongs to two dials, so moving one never moves another.

use eframe::egui::{self, RichText, Slider};
use stg_core::Params;
use stg_core::generator::{Sculpture, Style};
use stg_core::headphones::{Column, Headphones};
use stg_core::section::Profile;
use stg_core::weathering::Weathering;

use crate::panel::{Rows, curve_ui, defaults_of, model_size_ui, model_ui, product_ui};

/// Room for the words at either end of a dial.
const WORD_WIDTH: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dial {
    Weight,
    Energy,
    Edges,
    Detail,
    Age,
    Feet,
    Arms,
    /// The column of a headphone stand.
    Column,
}

impl Dial {
    /// Those that change the look between the plates.
    const LOOK: [Dial; 5] = [
        Dial::Weight,
        Dial::Energy,
        Dial::Edges,
        Dial::Detail,
        Dial::Age,
    ];

    /// Those that change how the shape meets the desk and what stands on it.
    fn ends(p: &Params) -> [Dial; 2] {
        if p.headphones.is_some() {
            [Dial::Column, Dial::Feet]
        } else {
            [Dial::Feet, Dial::Arms]
        }
    }

    /// What it's like at 0 and at 1.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Dial::Weight => ("Airy", "Heavy"),
            Dial::Energy => ("Calm", "Wild"),
            Dial::Edges => ("Crisp", "Soft"),
            Dial::Detail => ("Plain", "Intricate"),
            Dial::Age => ("New", "Ancient"),
            Dial::Feet => ("Flat base", "Feet"),
            Dial::Arms => ("Flat top", "Arms"),
            Dial::Column => ("Slim", "Sturdy"),
        }
    }

    /// The settings this dial moves, in both styles if there are two.
    fn slots(self, p: &mut Params) -> Vec<Slot<'_>> {
        match self {
            Dial::Age => {
                // Slim columns would crumble to pieces.
                let deep = if p.headphones.is_some() { 0.5 } else { 1.0 };
                let to = |most: f32| [0.0, most * deep / 2.0, most * deep];
                let w = &mut p.weathering;
                return vec![
                    Slot::new("erosion depth", &mut w.erosion, to(3.5)),
                    Slot::new("pit size", &mut w.pitting, to(2.0)),
                    Slot::new("crack depth", &mut w.cracks, to(3.5)),
                    Slot::new("erosion size", &mut w.erosion_scale, [14.0, 16.0, 18.0]).follower(),
                    Slot::new("pit density", &mut w.pit_density, [0.25, 0.32, 0.4]).follower(),
                    Slot::new("crack width", &mut w.crack_width, [1.2, 1.6, 2.0]).follower(),
                ];
            }
            Dial::Feet => {
                let e = &mut p.bottom.end;
                return vec![
                    Slot::new("feet", &mut e.blend, [0.0, 0.5, 1.0]),
                    Slot::new("climb", &mut e.rise, [30.0, 45.0, 60.0]).follower(),
                    Slot::new("spread", &mut e.reach, [6.0, 12.0, 20.0]).follower(),
                ];
            }
            Dial::Arms => {
                let e = &mut p.top.end;
                return vec![
                    Slot::new("speaker arms", &mut e.blend, [0.0, 0.5, 1.0]),
                    Slot::new("height up sides", &mut e.rise, [35.0, 50.0, 75.0]).follower(),
                ];
            }
            Dial::Column => {
                let Some(h) = &mut p.headphones else {
                    return Vec::new();
                };
                let c = &mut h.column;
                let d = Column::default();
                return vec![
                    Slot::new("column width", &mut c.width, [30.0, d.width, 62.0]),
                    Slot::new("column depth", &mut c.depth, [28.0, d.depth, 56.0]),
                    Slot::new(
                        "widen at foot",
                        &mut c.flare_bottom,
                        [0.25, d.flare_bottom, 0.8],
                    )
                    .follower(),
                ];
            }
            _ => {}
        }
        let slim = p.headphones.is_some();
        let second = p.combine.as_mut().map(|c| &mut c.style);
        std::iter::once(&mut p.style)
            .chain(second)
            .flat_map(|style| {
                let kind = style.clone();
                let mut slots = self.style_slots(style);
                if slim {
                    self.fit(&mut slots, &kind);
                }
                slots
            })
            .collect()
    }

    /// Shrinks the ranges as much as the style's defaults shrink to suit the
    /// column of a headphone stand.
    fn fit(self, slots: &mut [Slot], style: &Style) {
        let mut wide = defaults_of(style, false);
        let mut slim = defaults_of(style, true);
        let (wide, slim) = (self.style_slots(&mut wide), self.style_slots(&mut slim));
        for ((slot, wide), slim) in slots.iter_mut().zip(wide).zip(slim) {
            if wide.get() > 0.0 {
                let by = slim.get() / wide.get();
                slot.at = slot.at.map(|v| v * by);
                match slot.name {
                    // Parts can't be thicker than half of the slimmest column,
                    // or too thin to print.
                    "thickness" => {
                        slot.at[0] = slot.at[0].max(2.5);
                        slot.at[2] = slot.at[2].min(10.8);
                    }
                    // More would close up the gaps in some shapes, leaving
                    // hollows inside.
                    "blend" => slot.at[2] = slot.at[2].min(9.0),
                    _ => {}
                }
            }
        }
    }

    /// The middle of each range is the style's own default wherever that
    /// isn't already at one end.
    fn style_slots(self, style: &mut Style) -> Vec<Slot<'_>> {
        match (style, self) {
            (Style::Strands(s), Dial::Weight) => vec![
                Slot::new("radius at bottom", &mut s.radius_bottom, [3.5, 7.0, 14.0]),
                Slot::new("radius at top", &mut s.radius_top, [2.5, 4.5, 10.0]),
            ],
            (Style::Strands(s), Dial::Energy) => vec![
                Slot::new("wander", &mut s.wander, [4.0, 25.0, 60.0]),
                Slot::new("twist", &mut s.twist_deg, [0.0, 40.0, 140.0]).either_way(),
            ],
            (Style::Strands(s), Dial::Edges) => {
                vec![Slot::new("blend", &mut s.blend, [1.0, 10.0, 26.0])]
            }
            (Style::Strands(s), Dial::Detail) => vec![
                Slot::new("wiggle", &mut s.wiggle, [0.0, 5.0, 10.0]),
                Slot::count("count", &mut s.count, [3, 7, 14]),
            ],

            (Style::Brutalist(b), Dial::Weight) => vec![
                Slot::new("pier size", &mut b.pier_size, [10.0, 18.0, 36.0]),
                Slot::new("slab thickness", &mut b.slab_thickness, [6.0, 10.0, 20.0]),
                Slot::new("slab size", &mut b.slab_scale, [0.7, 0.85, 1.05]),
            ],
            (Style::Brutalist(b), Dial::Energy) => vec![
                Slot::new("shift", &mut b.shift, [0.0, 12.0, 34.0]),
                Slot::new("random turn", &mut b.rotation_jitter, [0.0, 6.0, 22.0]),
            ],
            (Style::Brutalist(b), Dial::Edges) => {
                vec![
                    Slot::new("blend", &mut b.blend, [0.0, 10.0, 20.0]),
                    Slot::new("chamfer", &mut b.chamfer, [0.5, 1.5, 5.0]).follower(),
                ]
            }
            (Style::Brutalist(b), Dial::Detail) => vec![
                Slot::new("fins", &mut b.fins, [0.0, 0.25, 0.9]),
                Slot::count("levels", &mut b.levels, [1, 2, 5]),
                Slot::count("piers", &mut b.piers, [2, 4, 9]),
            ],

            (Style::Lattice(l), Dial::Weight) => vec![
                Slot::new(
                    "thickness at bottom",
                    &mut l.thickness_bottom,
                    [5.0, 9.0, 16.0],
                ),
                Slot::new("thickness at top", &mut l.thickness_top, [4.0, 7.0, 13.0]),
            ],
            (Style::Lattice(l), Dial::Energy) => vec![
                Slot::new("irregularity", &mut l.irregularity, [0.0, 0.15, 0.7]),
                Slot::new("twist", &mut l.twist_deg, [0.0, 40.0, 90.0]).either_way(),
            ],
            (Style::Lattice(l), Dial::Edges) => {
                vec![Slot::new("blend", &mut l.blend, [0.0, 3.0, 9.0])]
            }
            (Style::Lattice(l), Dial::Detail) => {
                let (w, h) = l.pattern.suggested_cell();
                let around = |size: f32| [size * 1.5, size, size * 0.65];
                vec![
                    Slot::new("cell width", &mut l.cell, around(w)),
                    Slot::new("cell height", &mut l.cell_height, around(h)),
                ]
            }

            (Style::Sculpture(a), dial) => {
                let base = Sculpture::new(a.shape);
                match dial {
                    Dial::Weight => {
                        let t = base.thickness;
                        vec![
                            Slot::new(
                                "thickness",
                                &mut a.thickness,
                                [t * 0.5, t, (t * 2.2).min(30.0)],
                            ),
                            Slot::new("openness", &mut a.openness, [1.0, 0.5, 0.05]),
                        ]
                    }
                    Dial::Energy => vec![
                        Slot::new("reach", &mut a.reach, [0.05, 0.5, 1.0]),
                        Slot::new("variation", &mut a.variation, [0.1, 0.6, 1.0]),
                    ],
                    Dial::Edges => {
                        let at = if base.blend > 0.0 {
                            [0.0, base.blend, base.blend * 2.0 + 4.0]
                        } else {
                            [0.0, 4.0, 8.0]
                        };
                        vec![Slot::new("blend", &mut a.blend, at)]
                    }
                    _ => {
                        // Stops short of the extremes, which look sparse or
                        // cramped.
                        let (lo, hi) = a.shape.counts().into_inner();
                        let part = |end: u32| {
                            (base.count as f32 + (end as f32 - base.count as f32) * 0.6).round()
                                as u32
                        };
                        let at = [part(lo), base.count, part(hi)];
                        vec![
                            Slot::new("detail", &mut a.detail, [0.0, 0.6, 1.0]),
                            Slot::count(a.shape.count_label(), &mut a.count, at),
                        ]
                    }
                }
            }
            // Handled by `slots`: they don't depend on the style.
            (_, Dial::Age | Dial::Feet | Dial::Arms | Dial::Column) => Vec::new(),
        }
    }

    /// Where the dial stands, from 0 to 1.
    fn read(self, p: &Params) -> f32 {
        let mut p = p.clone();
        let (sum, n) = self
            .slots(&mut p)
            .iter()
            .filter(|s| !s.follows)
            .fold((0.0, 0), |(sum, n), s| (sum + s.place(), n + 1));
        if n == 0 { 0.0 } else { sum / n as f32 }
    }

    /// Moves the dial. Every setting goes the same share of the way to its end
    /// of the range, so differences between them shrink but don't vanish until
    /// the end, and nothing jumps when a hand-tuned shape is first touched.
    fn turn(self, p: &mut Params, to: f32) {
        let from = self.read(p);
        let to = to.clamp(0.0, 1.0);
        for slot in &mut self.slots(p) {
            let at = slot.place();
            let new = if to >= from {
                at + (1.0 - at) * ((to - from) / (1.0 - from).max(1e-6)).min(1.0)
            } else {
                at * (to / from)
            };
            // Leaves a value beyond the range alone while pushed further out.
            if new != at {
                slot.set(new);
            }
        }
    }

    fn tip(self, p: &Params) -> String {
        let mut p = p.clone();
        let mut names: Vec<&str> = Vec::new();
        for slot in self.slots(&mut p) {
            if !names.contains(&slot.name) {
                names.push(slot.name);
            }
        }
        format!("Moves together: {}", names.join(", "))
    }
}

enum Value<'a> {
    Number(&'a mut f32),
    Count(&'a mut u32),
}

/// One setting moved by a dial.
struct Slot<'a> {
    name: &'static str,
    value: Value<'a>,
    /// Its value with the dial at 0, 0.5 and 1; either rising or falling.
    at: [f32; 3],
    /// Moved by the dial, but doesn't count towards where the dial stands.
    follows: bool,
    /// Negative values mirror positive ones, and stay negative.
    either_way: bool,
}

impl<'a> Slot<'a> {
    fn new(name: &'static str, value: &'a mut f32, at: [f32; 3]) -> Self {
        Self {
            name,
            value: Value::Number(value),
            at,
            follows: false,
            either_way: false,
        }
    }

    /// Whole numbers are too coarse to tell where the dial stands.
    fn count(name: &'static str, value: &'a mut u32, at: [u32; 3]) -> Self {
        Self {
            name,
            value: Value::Count(value),
            at: at.map(|v| v as f32),
            follows: true,
            either_way: false,
        }
    }

    fn follower(self) -> Self {
        Self {
            follows: true,
            ..self
        }
    }

    fn either_way(self) -> Self {
        Self {
            either_way: true,
            ..self
        }
    }

    fn get(&self) -> f32 {
        match &self.value {
            Value::Number(v) => **v,
            Value::Count(v) => **v as f32,
        }
    }

    /// Where the value is in its range, from 0 to 1.
    fn place(&self) -> f32 {
        let v = if self.either_way {
            self.get().abs()
        } else {
            self.get()
        };
        let [lo, mid, hi] = self.at;
        let share = |a: f32, b: f32| ((v - a) / (b - a)).clamp(0.0, 1.0);
        if (v - mid) * (hi - lo) <= 0.0 {
            0.5 * share(lo, mid)
        } else {
            0.5 + 0.5 * share(mid, hi)
        }
    }

    fn set(&mut self, place: f32) {
        let [lo, mid, hi] = self.at;
        let v = if place <= 0.5 {
            lo + (mid - lo) * place * 2.0
        } else {
            mid + (hi - mid) * (place * 2.0 - 1.0)
        };
        let mirrored = self.either_way && self.get().is_sign_negative();
        match &mut self.value {
            Value::Number(old) => **old = if mirrored { -v } else { v },
            Value::Count(old) => **old = v.round() as u32,
        }
    }
}

/// The dial moved last, and the settings from before that. Going back to where
/// it was then restores them exactly, even by way of either end.
struct Last {
    dial: Dial,
    before: Params,
    after: Params,
    /// Where the dial was put. Kept, as rounding would make it shiver.
    value: f32,
}

#[derive(Default)]
pub struct Simple {
    last: Option<Last>,
}

impl Simple {
    /// The last move, if nothing but the seed has changed since.
    fn last(&self, dial: Dial, p: &Params) -> Option<&Last> {
        self.last.as_ref().filter(|l| {
            let same_seed = Params {
                seed: p.seed,
                ..l.after.clone()
            };
            l.dial == dial && same_seed == *p
        })
    }

    fn read(&self, dial: Dial, p: &Params) -> f32 {
        self.last(dial, p).map_or_else(|| dial.read(p), |l| l.value)
    }

    fn turn(&mut self, dial: Dial, p: &mut Params, to: f32) {
        let before = self
            .last(dial, p)
            .map_or_else(|| p.clone(), |l| l.before.clone());
        let seed = p.seed;
        *p = Params {
            seed,
            ..before.clone()
        };
        dial.turn(p, to);
        self.last = Some(Last {
            dial,
            before,
            after: p.clone(),
            value: to,
        });
    }

    /// The sliders. Returns whether anything changed.
    pub fn ui(&mut self, ui: &mut egui::Ui, p: &mut Params) -> bool {
        let mut changed = false;
        heading(ui, "Look");
        for dial in Dial::LOOK {
            changed |= self.dial_ui(ui, dial, p);
        }
        if let Some(c) = &p.combine {
            ui.weak(format!(
                "Moves both styles: {} and {}. Change the mix under Advanced.",
                style_name(&p.style),
                style_name(&c.style)
            ));
        }
        if let Some(m) = &mut p.model {
            let mut rows = Rows::new(ui, &[]);
            rows.section("Size");
            model_size_ui(&mut rows, m);
            return changed | rows.changed;
        }
        heading(
            ui,
            if p.headphones.is_some() {
                "Stand"
            } else {
                "Ends"
            },
        );
        for dial in Dial::ends(p) {
            changed |= self.dial_ui(ui, dial, p);
        }
        let mut rows = Rows::new(ui, &[]);
        if let Some(h) = &mut p.headphones {
            curve_ui(&mut rows, &mut h.rest);
        }
        size_ui(&mut rows, p);
        changed | rows.changed
    }

    fn dial_ui(&mut self, ui: &mut egui::Ui, dial: Dial, p: &mut Params) -> bool {
        let (low, high) = dial.words();
        let mut value = self.read(dial, p);
        let tip = dial.tip(p);
        let moved = ui
            .horizontal(|ui| {
                let size = egui::vec2(WORD_WIDTH, ui.spacing().interact_size.y);
                let word = |ui: &mut egui::Ui, text: &str, layout| {
                    ui.allocate_ui_with_layout(size, layout, |ui| {
                        ui.set_min_width(WORD_WIDTH);
                        ui.label(text)
                    })
                    .inner
                };
                let gap = ui.spacing().item_spacing.x;
                ui.spacing_mut().slider_width =
                    (ui.available_width() - 2.0 * (WORD_WIDTH + gap)).max(40.0);
                let left = word(ui, low, egui::Layout::right_to_left(egui::Align::Center));
                let slider = ui.add(Slider::new(&mut value, 0.0..=1.0).show_value(false));
                let right = word(ui, high, egui::Layout::left_to_right(egui::Align::Center));
                left.on_hover_text(&tip);
                right.on_hover_text(&tip);
                slider.on_hover_text(&tip).changed()
            })
            .inner;
        if moved {
            self.turn(dial, p, value);
        }
        moved
    }
}

/// What to make, and for an imported shape the file and how the style is
/// applied. Returns whether the kind of thing changed, and whether anything did.
pub fn product(ui: &mut egui::Ui, p: &mut Params) -> (bool, bool) {
    let mut rows = Rows::new(ui, &[]);
    product_ui(&mut rows, p);
    let changed = rows.changed;
    if let Some(m) = &mut p.model {
        model_ui(&mut rows, m);
    }
    (changed, rows.changed)
}

/// Puts the sliders back: to those of `look`, or else to the style's defaults.
/// Sizes and the seed stay.
pub fn reset(p: &mut Params, look: Option<&Params>) {
    if let Some(look) = look {
        p.style = look.style.clone();
        p.combine = look.combine.clone();
        p.weathering = look.weathering.clone();
        p.top.end = look.top.end.clone();
        p.bottom.end = look.bottom.end.clone();
        p.headphones = look.headphones.clone();
        return;
    }
    let d = Params::default();
    let slim = p.headphones.is_some();
    p.style = defaults_of(&p.style, slim);
    if let Some(c) = &mut p.combine {
        c.style = defaults_of(&c.style, slim);
    }
    p.weathering = Weathering::default();
    p.top.end = d.top.end;
    p.bottom.end = d.bottom.end;
    if slim {
        p.headphones = Some(Headphones::default());
    }
}

/// Whether both make the same thing in the same kind of style, whatever the
/// settings.
pub fn same_kind(a: &Params, b: &Params) -> bool {
    let second = |p: &Params| p.combine.as_ref().map(|c| style_name(&c.style));
    a.headphones.is_some() == b.headphones.is_some()
        && style_name(&a.style) == style_name(&b.style)
        && second(a) == second(b)
}

/// The shape or pattern where the style has several.
fn style_name(style: &Style) -> &'static str {
    match style {
        Style::Sculpture(a) => a.shape.name(),
        Style::Lattice(l) => l.pattern.name(),
        _ => style.name(),
    }
}

pub fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).strong().size(14.0));
    ui.add_space(2.0);
}

/// Width and depth of an outline, mm; the same for round ones.
fn size_of(profile: &Profile) -> [f32; 2] {
    match *profile {
        Profile::Rect { width, depth, .. } => [width, depth],
        Profile::Circle { radius } | Profile::Polygon { radius, .. } => [2.0 * radius; 2],
    }
}

/// Scales an outline along one axis, or evenly if it can't be stretched.
fn scale(profile: &mut Profile, axis: usize, by: f32) {
    match profile {
        Profile::Rect { width, .. } if axis == 0 => *width *= by,
        Profile::Rect { depth, .. } => *depth *= by,
        Profile::Circle { radius } | Profile::Polygon { radius, .. } => *radius *= by,
    }
}

/// The size of the whole thing. The bottom plate keeps its proportion to the
/// top one.
fn size_ui(rows: &mut Rows, p: &mut Params) {
    rows.section("Size");
    if p.headphones.is_some() {
        headphone_size_ui(rows, p);
        return;
    }
    let stretches = matches!(p.top.profile, Profile::Rect { .. });
    let axes = [
        (0, "Width", "Left to right, where the speaker stands"),
        (1, "Depth", "Front to back, where the speaker stands"),
    ];
    for (axis, name, tip) in axes.into_iter().take(if stretches { 2 } else { 1 }) {
        let old = size_of(&p.top.profile)[axis];
        let ratio = size_of(&p.bottom.profile)[axis] / old;
        // Neither plate may leave 20 to 256 mm.
        let (least, most) = (20.0 / ratio.min(1.0), 256.0 / ratio.max(1.0));
        let mut new = old;
        if rows.slider(&mut new, least..=most.max(least), name, " mm", tip) {
            scale(&mut p.top.profile, axis, new / old);
            scale(&mut p.bottom.profile, axis, new / old);
        }
    }
    let plates = p.bottom.thickness + p.top.thickness;
    rows.slider(
        &mut p.height,
        plates + 10.0..=250.0,
        "Height",
        " mm",
        "From the desk to the speaker",
    );
}

/// The rest's own size is left to the curves; only the base and height matter
/// for where the stand goes.
fn headphone_size_ui(rows: &mut Rows, p: &mut Params) {
    let stretches = matches!(p.bottom.profile, Profile::Rect { .. });
    let axes = [
        (0, "Base width", "Left to right on the desk"),
        (1, "Base depth", "Front to back on the desk"),
    ];
    for (axis, name, tip) in axes.into_iter().take(if stretches { 2 } else { 1 }) {
        let old = size_of(&p.bottom.profile)[axis];
        let mut new = old;
        if rows.slider(&mut new, 60.0..=256.0, name, " mm", tip) {
            scale(&mut p.bottom.profile, axis, new / old);
        }
    }
    rows.slider(
        &mut p.height,
        120.0..=250.0,
        "Height",
        " mm",
        "From the desk to the middle of the headband rest",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use stg_core::generate;
    use stg_core::generator::{Brutalist, Combine, Lattice, Pattern, Shape, Strands};

    const ALL: [Dial; 8] = [
        Dial::Weight,
        Dial::Energy,
        Dial::Edges,
        Dial::Detail,
        Dial::Age,
        Dial::Feet,
        Dial::Arms,
        Dial::Column,
    ];

    fn every_kind() -> Vec<Params> {
        let mut styles = vec![
            Style::Strands(Strands::default()),
            Style::Brutalist(Brutalist::default()),
        ];
        styles.extend(Pattern::ALL.map(|p| Style::Lattice(Lattice::new(p))));
        styles.extend(Shape::ALL.map(|s| Style::Sculpture(Sculpture::new(s))));
        let mut all: Vec<_> = styles
            .into_iter()
            .map(|style| Params {
                style,
                resolution: 2.5,
                ..Default::default()
            })
            .collect();
        all.push(Params {
            combine: Some(Combine::random(3)),
            ..all[0].clone()
        });
        all
    }

    fn every_headphone_stand() -> Vec<Params> {
        let mut all = every_kind();
        all.iter_mut().for_each(Params::make_headphone_stand);
        all
    }

    #[test]
    fn headphone_stands_start_in_the_middle() {
        for p in every_headphone_stand() {
            for dial in [Dial::Weight, Dial::Column] {
                let at = dial.read(&p);
                let kind = style_name(&p.style);
                assert!((at - 0.5).abs() < 0.1, "{kind} {dial:?}: {at}");
            }
        }
    }

    #[test]
    fn a_dial_stays_where_it_is_put_and_moves_no_other() {
        for start in every_kind().into_iter().chain(every_headphone_stand()) {
            let kind = style_name(&start.style);
            let without = start.headphones.is_none().then_some(Dial::Column);
            for dial in ALL.into_iter().filter(|&d| Some(d) != without) {
                for to in [0.0, 0.2, 0.5, 0.77, 1.0] {
                    let mut p = start.clone();
                    dial.turn(&mut p, to);
                    let got = dial.read(&p);
                    assert!((got - to).abs() < 1e-3, "{kind} {dial:?}: {got}, not {to}");
                    for other in ALL.into_iter().filter(|&o| o != dial) {
                        assert_eq!(
                            other.read(&p),
                            other.read(&start),
                            "{kind}: {dial:?} moved {other:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn going_back_restores_hand_tuned_settings() {
        let mut p = Params {
            style: Style::Sculpture(Sculpture {
                thickness: 9.0,
                openness: 0.9,
                count: 6,
                ..Sculpture::new(Shape::Sinew)
            }),
            ..Default::default()
        };
        let start = p.clone();
        let mut simple = Simple::default();
        let at = simple.read(Dial::Weight, &p);
        for to in [0.3, 1.0, 0.0, 0.6] {
            simple.turn(Dial::Weight, &mut p, to);
            assert_ne!(p, start);
            assert_eq!(simple.read(Dial::Weight, &p), to);
        }
        // A new seed in between is kept.
        p.seed = 99;
        simple.turn(Dial::Weight, &mut p, at);
        assert_eq!(p, Params { seed: 99, ..start });
    }

    #[test]
    fn a_change_elsewhere_is_never_undone() {
        let mut p = Params::default();
        let mut simple = Simple::default();
        simple.turn(Dial::Weight, &mut p, 0.9);
        p.height = 200.0;
        simple.turn(Dial::Weight, &mut p, 0.4);
        assert_eq!(p.height, 200.0);
    }

    #[test]
    fn a_twist_keeps_its_direction() {
        let mut p = Params {
            style: Style::Strands(Strands {
                twist_deg: -40.0,
                ..Default::default()
            }),
            ..Default::default()
        };
        Dial::Energy.turn(&mut p, 0.9);
        let Style::Strands(s) = &p.style else {
            unreachable!()
        };
        assert!(s.twist_deg < -40.0, "{}", s.twist_deg);
    }

    #[test]
    fn values_beyond_a_dial_are_not_pulled_back_when_pushed_out() {
        let mut p = Params::default();
        if let Style::Strands(s) = &mut p.style {
            s.radius_bottom = 25.0;
        }
        Dial::Weight.turn(&mut p, 0.95);
        let Style::Strands(s) = &p.style else {
            unreachable!()
        };
        assert_eq!(s.radius_bottom, 25.0);
        assert!(s.radius_top > 4.5);
    }

    #[test]
    fn the_ends_of_every_dial_make_sound_shapes() {
        let mut bad = Vec::new();
        for start in every_kind().into_iter().chain(every_headphone_stand()) {
            // Not the age, which is slow, and looks the same on every style.
            let column = start.headphones.is_some().then_some(Dial::Column);
            for dial in [Dial::Weight, Dial::Energy, Dial::Edges, Dial::Detail]
                .into_iter()
                .chain(column)
            {
                for to in [0.0, 1.0] {
                    let mut p = start.clone();
                    dial.turn(&mut p, to);
                    let thing = if p.headphones.is_some() {
                        "headphone "
                    } else {
                        ""
                    };
                    let name = format!("{thing}{} {dial:?} at {to}", style_name(&p.style));
                    match generate(&p).map(|g| g.stats) {
                        Err(e) => bad.push(format!("{name}: {e}")),
                        Ok(s) if s.pieces != 1 => bad.push(format!("{name}: {} pieces", s.pieces)),
                        Ok(s) if !s.fit.fits => bad.push(format!("{name}: too big")),
                        Ok(_) => {}
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn drawing_changes_nothing() {
        for start in every_kind().into_iter().chain(every_headphone_stand()) {
            let mut p = start.clone();
            let mut changed = false;
            egui::__run_test_ui(|ui| changed |= Simple::default().ui(ui, &mut p));
            assert!(!changed);
            assert_eq!(p, start);
        }
    }

    #[test]
    fn resetting_keeps_the_size() {
        let look = Params {
            style: Style::Lattice(Lattice::default()),
            ..Default::default()
        };
        let mut p = Params {
            height: 200.0,
            ..look.clone()
        };
        for dial in ALL {
            dial.turn(&mut p, 0.9);
        }
        let mut by_default = p.clone();
        reset(&mut p, Some(&look));
        reset(&mut by_default, None);
        let expected = Params {
            height: 200.0,
            ..look
        };
        assert_eq!(p, expected);
        assert_eq!(by_default, expected);
    }
}
