//! The settings on the left: one tab per part of the shape, plus a search box
//! that finds a setting in any of them.
//!
//! Every setting goes through [`Rows`], which lays it out the same way
//! everywhere and hides it when it doesn't match the search. A new setting only
//! needs one `rows.slider(…)` call to show up in its tab and in the search.

use std::ops::RangeInclusive;

use eframe::egui::{self, Color32, DragValue, RichText, Slider, SliderClamping, emath::Numeric};
use serde::{Deserialize, Serialize};
use stg_core::Params;
use stg_core::generator::{
    Brutalist, Combine, Lattice, Pattern, Sculpture, Shape, Strands, Style, Way,
};
use stg_core::pose::MAX_TILT_DEG;
use stg_core::section::{Profile, Section};
use stg_core::weathering::Weathering;

use crate::app::random_seed;

/// Width of the setting names, so all sliders line up.
const LABEL_WIDTH: f32 = 108.0;
/// Width of the number boxes; fits "-99.5 mm".
const VALUE_WIDTH: f32 = 72.0;

/// How much of the settings is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    /// A few sliders that each move several settings; see [`crate::simple`].
    #[default]
    Simple,
    /// Every setting, in tabs.
    Advanced,
}

/// The switch between the modes. Returns whether it was clicked.
pub fn mode_switch(ui: &mut egui::Ui, current: &mut Mode) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let size = [(ui.available_width() - 4.0) / 2.0, 28.0];
        for (mode, name, tip) in [
            (
                Mode::Simple,
                "Simple",
                "A few sliders that each change several settings together",
            ),
            (Mode::Advanced, "Advanced", "Every setting on its own"),
        ] {
            let button = egui::Button::selectable(*current == mode, name).frame_when_inactive(true);
            if ui.add_sized(size, button).on_hover_text(tip).clicked() {
                *current = mode;
                clicked = true;
            }
        }
    });
    clicked
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Form,
    Mix,
    Top,
    Bottom,
    Position,
    Finish,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Form,
        Tab::Mix,
        Tab::Top,
        Tab::Bottom,
        Tab::Position,
        Tab::Finish,
    ];

    fn name(self) -> &'static str {
        match self {
            Tab::Form => "Form",
            Tab::Mix => "Mix",
            Tab::Top => "Top",
            Tab::Bottom => "Bottom",
            Tab::Position => "Position",
            Tab::Finish => "Finish",
        }
    }

    /// Spelled out for search results, where the tab bar gives no context.
    fn long_name(self) -> &'static str {
        match self {
            Tab::Form => "Form",
            Tab::Mix => "Second style",
            Tab::Top => "Top plate",
            Tab::Bottom => "Bottom plate",
            Tab::Position => "Plate positions",
            Tab::Finish => "Finish",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Tab::Form => "The kind of shape between the plates",
            Tab::Mix => "Combine the form with a second style",
            Tab::Top => "Top plate: size, shape and speaker arms",
            Tab::Bottom => "Bottom plate: size, shape and feet",
            Tab::Position => "Distance between the plates, and moving or tilting the top one",
            Tab::Finish => "Weathering and mesh quality",
        }
    }
}

/// Mesh settings that belong to the app rather than to the shape.
pub struct Quality<'a> {
    pub preview: &'a mut f32,
    pub export: &'a mut f32,
}

/// The row of tabs. Returns whether one was clicked.
pub fn tab_bar(ui: &mut egui::Ui, current: &mut Tab, searching: bool) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = egui::vec2(ui.available_width() / Tab::ALL.len() as f32, 30.0);
        for tab in Tab::ALL {
            let on = !searching && *current == tab;
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, tab.name()));
            let v = ui.visuals();
            let color = if on || resp.hovered() || resp.has_focus() {
                v.strong_text_color()
            } else {
                v.text_color()
            };
            let (line, width) = if on {
                (v.selection.bg_fill, 3.0)
            } else {
                (v.widgets.noninteractive.bg_stroke.color, 1.0)
            };
            let bar = egui::Rect::from_min_max(
                egui::pos2(rect.left(), rect.bottom() - width),
                rect.right_bottom(),
            );
            ui.painter().rect_filled(bar, 0.0, line);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tab.name(),
                egui::FontId::proportional(14.0),
                color,
            );
            if resp.on_hover_text(tab.tip()).clicked() {
                *current = tab;
                clicked = true;
            }
        }
    });
    clicked
}

/// The settings of `tab`, or everything matching `search` if that isn't empty.
/// Returns whether anything changed that needs a new preview.
pub fn settings(
    ui: &mut egui::Ui,
    tab: Tab,
    search: &str,
    p: &mut Params,
    mut quality: Quality,
) -> bool {
    let words = search_words(search);
    let mut rows = Rows::new(ui, &words);
    if words.is_empty() {
        tab_settings(&mut rows, tab, p, &mut quality);
        rows.ui.add_space(12.0);
        rows.ui.separator();
        rows.ui.horizontal(|ui| {
            if ui
                .button(format!("Reset {}", tab.long_name().to_lowercase()))
                .on_hover_text("Back to the defaults, for this tab only")
                .clicked()
            {
                reset(tab, p, &mut quality);
                rows.changed = true;
            }
            if ui
                .button("Reset everything")
                .on_hover_text("All tabs, except the mesh quality")
                .clicked()
            {
                *p = Params::default();
                rows.changed = true;
            }
        });
    } else {
        for tab in Tab::ALL {
            tab_settings(&mut rows, tab, p, &mut quality);
        }
        if rows.shown == 0 {
            rows.ui.add_space(8.0);
            rows.ui
                .label(format!("No setting matches “{}”.", search.trim()));
            rows.ui.weak(format!(
                "Only settings of the current form ({}) are searched. \
                 Feet, arms and weathering have more once they are turned up.",
                p.style.name()
            ));
        }
    }
    rows.changed
}

fn search_words(search: &str) -> Vec<String> {
    search
        .to_lowercase()
        .split_whitespace()
        .map(String::from)
        .collect()
}

fn tab_settings(rows: &mut Rows, tab: Tab, p: &mut Params, quality: &mut Quality) {
    rows.tab = tab;
    match tab {
        Tab::Form => style_ui(rows, "Style", &mut p.style),
        Tab::Mix => combine_ui(rows, p),
        Tab::Top | Tab::Bottom => {
            // Thicker plates grow outwards, so the form between them keeps its
            // height.
            let gap = p.gap();
            if tab == Tab::Top {
                arms_ui(rows, &mut p.top);
                let bottom = p.bottom.profile.clone();
                section_ui(rows, &mut p.top, Some(bottom));
            } else {
                feet_ui(rows, &mut p.bottom);
                section_ui(rows, &mut p.bottom, None);
            }
            if p.gap() != gap {
                p.set_gap(gap);
            }
        }
        Tab::Position => positions_ui(rows, p),
        Tab::Finish => {
            weathering_ui(rows, &mut p.weathering);
            quality_ui(rows, p, quality);
        }
    }
}

/// Back to the defaults for one tab, leaving the others as they are.
fn reset(tab: Tab, p: &mut Params, quality: &mut Quality) {
    let d = Params::default();
    let gap = p.gap();
    match tab {
        // Keeps the kind of form, which is the choice people came for.
        Tab::Form => {
            p.style = defaults_of(&p.style);
        }
        Tab::Mix => {
            if let Some(c) = &mut p.combine {
                *c = Combine {
                    way: c.way,
                    style: defaults_of(&c.style),
                    ..Default::default()
                };
            }
        }
        // Where the plates are belongs to the Position tab.
        Tab::Top => {
            p.top = Section {
                offset: p.top.offset,
                ..d.top
            };
            p.set_gap(gap);
        }
        Tab::Bottom => {
            p.bottom = Section {
                offset: p.bottom.offset,
                ..d.bottom
            };
            p.set_gap(gap);
        }
        Tab::Position => {
            p.set_gap(d.gap());
            p.top.offset = p.bottom.offset;
            p.top_tilt_deg = [0.0, 0.0];
        }
        Tab::Finish => {
            let app = crate::app::Settings::default();
            p.weathering = d.weathering;
            p.sharp_edges = d.sharp_edges;
            p.min_tip = d.min_tip;
            *quality.preview = app.preview_resolution;
            *quality.export = app.export_resolution;
        }
    }
}

/// The same kind of style with its settings back at the defaults.
pub(crate) fn defaults_of(style: &Style) -> Style {
    match style {
        Style::Strands(_) => Style::Strands(Strands::default()),
        Style::Brutalist(_) => Style::Brutalist(Brutalist::default()),
        Style::Lattice(l) => {
            let (cell, cell_height) = l.pattern.suggested_cell();
            Style::Lattice(Lattice {
                pattern: l.pattern,
                cell,
                cell_height,
                ..Default::default()
            })
        }
        Style::Sculpture(a) => Style::Sculpture(Sculpture::new(a.shape)),
    }
}

/// Lays out settings one per row, and leaves out those that don't match the
/// search.
pub(crate) struct Rows<'a> {
    ui: &'a mut egui::Ui,
    /// Measured once, so a row that's too wide can't widen those after it.
    width: f32,
    words: &'a [String],
    tab: Tab,
    section: &'static str,
    /// The heading drawn last, so each appears once and only above a match.
    drawn: Option<(Tab, &'static str)>,
    shown: usize,
    pub(crate) changed: bool,
}

impl<'a> Rows<'a> {
    pub(crate) fn new(ui: &'a mut egui::Ui, words: &'a [String]) -> Self {
        Self {
            width: ui.available_width(),
            ui,
            words,
            tab: Tab::Form,
            section: "",
            drawn: None,
            shown: 0,
            changed: false,
        }
    }

    /// Starts a group; the heading appears with its first visible row.
    pub(crate) fn section(&mut self, name: &'static str) {
        self.section = name;
    }

    /// Whether a row with this text should be drawn. Draws the heading first
    /// if it's still due.
    fn wants(&mut self, text: &str) -> bool {
        if !self.words.is_empty() {
            let all = format!("{} {} {text}", self.tab.long_name(), self.section).to_lowercase();
            if !self.words.iter().all(|w| all.contains(w.as_str())) {
                return false;
            }
        }
        self.shown += 1;
        if self.drawn != Some((self.tab, self.section)) {
            self.drawn = Some((self.tab, self.section));
            let title = if self.words.is_empty() {
                self.section.to_string()
            } else {
                format!("{} › {}", self.tab.long_name(), self.section)
            };
            self.ui.add_space(10.0);
            self.ui.label(RichText::new(title).strong().size(14.0));
            self.ui.add_space(2.0);
        }
        true
    }

    /// The name on the left, a slider filling the middle, the number on the
    /// right. Returns whether it changed.
    pub(crate) fn slider<N: Numeric>(
        &mut self,
        value: &mut N,
        range: RangeInclusive<N>,
        label: &str,
        unit: &str,
        tip: &str,
    ) -> bool {
        if !self.wants(&format!("{label} {tip}")) {
            return false;
        }
        // Filling from the left would look wrong when zero is in the middle.
        let width = self.width;
        let fill = range.start().to_f64() >= 0.0;
        let span = range.end().to_f64() - range.start().to_f64();
        let changed = self
            .ui
            .horizontal(|ui| {
                let height = ui.spacing().interact_size.y;
                let name = ui
                    .allocate_ui_with_layout(
                        egui::vec2(LABEL_WIDTH, height),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_width(LABEL_WIDTH);
                            ui.add(egui::Label::new(label).truncate())
                        },
                    )
                    .inner;
                let gap = ui.spacing().item_spacing.x;
                ui.spacing_mut().slider_width =
                    (width - LABEL_WIDTH - VALUE_WIDTH - 2.0 * gap).max(40.0);
                // Opening a tab mustn't alter a loaded value that's out of
                // range, so only edits are clamped.
                let rail = ui.add(
                    Slider::new(value, range.clone())
                        .show_value(false)
                        .clamping(SliderClamping::Edits)
                        .trailing_fill(fill),
                );
                // A separate number box keeps its width whatever it shows, so
                // rows can't outgrow the panel.
                let number = ui.add_sized(
                    [VALUE_WIDTH, height],
                    DragValue::new(value)
                        .range(range)
                        .clamp_existing_to_range(false)
                        .speed(span / 200.0)
                        .custom_formatter(move |v, _| short_number(v, span))
                        .suffix(unit),
                );
                let resp = rail | number;
                let resp = resp.labelled_by(name.id);
                if tip.is_empty() {
                    resp.changed()
                } else {
                    name.on_hover_text(tip);
                    resp.on_hover_text(tip).changed()
                }
            })
            .inner;
        self.changed |= changed;
        changed
    }

    /// A slider for a fraction, shown as a percentage.
    fn percent(&mut self, value: &mut f32, range: RangeInclusive<f32>, label: &str, tip: &str) {
        let mut percent = (*value * 100.0).round() as i32;
        let range = (range.start() * 100.0).round() as i32..=(range.end() * 100.0).round() as i32;
        if self.slider(&mut percent, range, label, "%", tip) {
            *value = percent as f32 / 100.0;
        }
    }

    /// Equal buttons in a grid, one of them selected. Returns the one clicked.
    fn choice<T: Copy + PartialEq>(
        &mut self,
        columns: usize,
        current: Option<T>,
        options: &[(T, &str, &str)],
    ) -> Option<T> {
        let text: String = options
            .iter()
            .map(|o| format!("{} {} ", o.1, o.2))
            .collect();
        if !self.wants(&text) {
            return None;
        }
        let width = self.width;
        let mut picked = None;
        self.ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
            let width = (width - 4.0 * (columns - 1) as f32) / columns as f32;
            for line in options.chunks(columns) {
                ui.horizontal(|ui| {
                    for &(option, name, tip) in line {
                        let on = current == Some(option);
                        let button = egui::Button::selectable(on, name)
                            .frame_when_inactive(true)
                            .truncate();
                        let mut resp = ui.add_sized([width, 26.0], button);
                        if !tip.is_empty() {
                            resp = resp.on_hover_text(tip);
                        }
                        if resp.clicked() && !on {
                            picked = Some(option);
                        }
                    }
                });
            }
        });
        self.ui.add_space(2.0);
        self.changed |= picked.is_some();
        picked
    }

    fn checkbox(&mut self, value: &mut bool, label: &str, tip: &str) {
        if self.wants(&format!("{label} {tip}")) {
            let mut resp = self.ui.checkbox(value, label);
            if !tip.is_empty() {
                resp = resp.on_hover_text(tip);
            }
            self.changed |= resp.changed();
        }
    }

    fn button(&mut self, label: &str, tip: &str) -> bool {
        let clicked = self.wants(&format!("{label} {tip}"))
            && self.ui.button(label).on_hover_text(tip).clicked();
        self.changed |= clicked;
        clicked
    }
}

/// As few digits as the setting needs: "9", "9.5", "-120", and "0.25" where
/// the whole range is small.
fn short_number(v: f64, span: f64) -> String {
    let decimals = match () {
        _ if span < 10.0 => 100.0,
        _ if v.abs() < 100.0 => 10.0,
        _ => 1.0,
    };
    // Adding zero turns "-0" into "0".
    format!("{}", (v * decimals).round() / decimals + 0.0)
}

/// "limbs around" to "Limbs around".
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|first| first.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Where the plates sit relative to each other.
fn positions_ui(rows: &mut Rows, p: &mut Params) {
    rows.section("Distance");
    let mut gap = p.gap();
    if rows.slider(
        &mut gap,
        10.0..=240.0,
        "Distance apart",
        " mm",
        "Height between the facing sides of the plates, at the middle of the top one",
    ) {
        p.set_gap(gap);
    }

    rows.section("Move top plate");
    // Only the difference matters, so slide the top plate against the bottom.
    for (axis, label, tip) in [
        (0, "Left / right", "Positive moves it right"),
        (1, "Front / back", "Positive moves it back"),
    ] {
        let mut shift = p.top.offset[axis] - p.bottom.offset[axis];
        if rows.slider(&mut shift, -120.0..=120.0, label, " mm", tip) {
            p.top.offset[axis] = p.bottom.offset[axis] + shift;
        }
    }

    rows.section("Tilt top plate");
    for (axis, label, tip) in [
        (
            0,
            "Front / back",
            "Positive raises the back edge, so the top faces forwards",
        ),
        (
            1,
            "Left / right",
            "Positive raises the left edge, so the top faces right",
        ),
    ] {
        if rows.slider(&mut p.top_tilt_deg[axis], -45.0..=45.0, label, "°", tip) {
            // Both sliders at full would lean too far.
            let other = p.top_tilt_deg[1 - axis];
            let most = (MAX_TILT_DEG.powi(2) - other * other).max(0.0).sqrt();
            let most = most.floor();
            p.top_tilt_deg[axis] = p.top_tilt_deg[axis].clamp(-most, most);
        }
    }
    if rows.button(
        "Centre and level",
        "Put the top plate straight above the bottom one, level",
    ) {
        p.top.offset = p.bottom.offset;
        p.top_tilt_deg = [0.0, 0.0];
    }
}

/// How far the top plate gives way to arms that continue the form.
fn arms_ui(rows: &mut Rows, s: &mut Section) {
    rows.section("Speaker arms");
    let end = &mut s.end;
    rows.percent(
        &mut end.blend,
        0.0..=1.0,
        "Flat ↔ blended",
        "0 is a flat plate. Higher opens it into a cradle, with arms that rise around the \
         speaker. The size below is then the speaker's base.",
    );
    if end.is_flat() {
        return;
    }
    rows.slider(&mut end.limbs, 0..=8, "Arms", "", "How many");
    rows.slider(&mut end.rise, 0.0..=200.0, "Height up sides", " mm", "");
    rows.slider(
        &mut end.reach,
        0.0..=60.0,
        "Flare",
        " mm",
        "How far the arms lean outwards",
    );
    rows.percent(
        &mut end.place,
        0.0..=1.0,
        "Corners ↔ sides",
        "Where the arms stand: 0 is at the corners, 100 is at the middle of each side. Moves \
         nothing where a side has only one arm.",
    );
    rows.percent(
        &mut end.cover,
        0.0..=1.0,
        "Fill along sides",
        "0 is single arms. Higher fills in along the sides from each arm, up to a wall. The \
         front always stays clear.",
    );
}

/// How far the bottom plate gives way to feet that continue the form.
fn feet_ui(rows: &mut Rows, s: &mut Section) {
    rows.section("Feet");
    let end = &mut s.end;
    rows.percent(
        &mut end.blend,
        0.0..=1.0,
        "Flat ↔ blended",
        "0 is a flat plate. Higher opens it up and grows feet out of the form.",
    );
    if end.is_flat() {
        return;
    }
    rows.slider(&mut end.limbs, 0..=10, "Feet", "", "How many");
    rows.slider(
        &mut end.rise,
        0.0..=200.0,
        "Climb",
        " mm",
        "How high up the form the feet start",
    );
    rows.slider(
        &mut end.reach,
        0.0..=60.0,
        "Spread",
        " mm",
        "How far the feet reach outwards",
    );
}

/// Outline and size of a plate. `copy` is the other plate's outline, if this
/// one offers to copy it.
fn section_ui(rows: &mut Rows, s: &mut Section, copy: Option<Profile>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Circle,
        Rectangle,
        Polygon,
    }
    rows.section("Shape and size");
    let kind = match s.profile {
        Profile::Circle { .. } => Kind::Circle,
        Profile::Rect { .. } => Kind::Rectangle,
        Profile::Polygon { .. } => Kind::Polygon,
    };
    let r = s.profile.inradius();
    let options = [
        (Kind::Rectangle, "Rectangle", ""),
        (Kind::Circle, "Circle", ""),
        (Kind::Polygon, "Polygon", ""),
    ];
    if let Some(kind) = rows.choice(3, Some(kind), &options) {
        s.profile = match kind {
            Kind::Circle => Profile::Circle { radius: r },
            Kind::Rectangle => Profile::Rect {
                width: 2.0 * r,
                depth: 2.0 * r,
                corner_radius: 5.0,
            },
            Kind::Polygon => Profile::Polygon {
                sides: 6,
                radius: r / (std::f32::consts::PI / 6.0).cos(),
            },
        };
    }
    match &mut s.profile {
        Profile::Circle { radius } => {
            rows.slider(radius, 10.0..=128.0, "Radius", " mm", "");
        }
        Profile::Rect {
            width,
            depth,
            corner_radius,
        } => {
            rows.slider(width, 20.0..=256.0, "Width", " mm", "Left to right");
            rows.slider(depth, 20.0..=256.0, "Depth", " mm", "Front to back");
            rows.slider(corner_radius, 0.0..=60.0, "Corner radius", " mm", "");
        }
        Profile::Polygon { sides, radius } => {
            rows.slider(sides, 3..=12, "Sides", "", "");
            rows.slider(radius, 10.0..=128.0, "Radius", " mm", "Centre to corner");
        }
    }
    rows.slider(&mut s.thickness, 2.0..=40.0, "Thickness", " mm", "");
    rows.slider(&mut s.rotation_deg, -180.0..=180.0, "Rotation", "°", "");
    if let Some(profile) = copy
        && rows.button(
            "Copy bottom plate",
            "Same outline and size as the bottom plate",
        )
    {
        s.profile = profile;
    }
}

fn style_ui(rows: &mut Rows, heading: &'static str, style: &mut Style) {
    rows.section(heading);
    let styles = [
        Style::Strands(Strands::default()),
        Style::Brutalist(Brutalist::default()),
        Style::Lattice(Lattice::default()),
        Style::Sculpture(Sculpture::default()),
    ];
    let options: Vec<_> = styles.iter().map(|s| (s.name(), s.name(), "")).collect();
    if let Some(name) = rows.choice(4, Some(style.name()), &options)
        && let Some(s) = styles.into_iter().find(|s| s.name() == name)
    {
        *style = s;
    }
    match style {
        Style::Strands(s) => strands_ui(rows, s),
        Style::Brutalist(b) => brutalist_ui(rows, b),
        Style::Lattice(l) => lattice_ui(rows, l),
        Style::Sculpture(a) => sculpture_ui(rows, a),
    }
}

/// A second style, and how it joins the first.
fn combine_ui(rows: &mut Rows, p: &mut Params) {
    rows.section("Combine two styles");
    let mut options = vec![(None, "Off", "Just the style on the Form tab")];
    options.extend(Way::ALL.map(|way| {
        let tip = match way {
            Way::MeltUp => "The first style turns into the second as it rises",
            Way::MeltAcross => "The first style turns into the second from side to side",
            Way::TornOpen => "The first style is ripped open, with the second inside",
            Way::Overgrown => "The second style creeps up over the first; lattices show best",
        };
        (Some(way), way.name(), tip)
    }));
    let current = p.combine.as_ref().map(|c| c.way);
    match rows.choice(3, Some(current), &options) {
        Some(Some(way)) => p.combine.get_or_insert_default().way = way,
        Some(None) => p.combine = None,
        None => {}
    }
    let Some(c) = &mut p.combine else {
        return;
    };
    let (amount, softness) = match c.way {
        Way::MeltUp | Way::MeltAcross => (
            "How much of the shape is the second style",
            "0 changes over abruptly, 100 melts all the way through",
        ),
        Way::TornOpen => (
            "How big the tears are",
            "0 leaves sharp joints, 100 fillets the styles together",
        ),
        Way::Overgrown => (
            "How high and how thick the second style grows",
            "0 leaves sharp joints, 100 fillets the styles together",
        ),
    };
    rows.percent(&mut c.amount, 0.0..=1.0, "Amount", amount);
    rows.percent(&mut c.softness, 0.0..=1.0, "Softness", softness);
    rows.percent(
        &mut c.wander,
        0.0..=1.0,
        "Wander",
        "How far the line between the styles strays",
    );
    if c.way == Way::MeltAcross {
        rows.slider(
            &mut c.direction_deg,
            -180.0..=180.0,
            "Direction",
            "°",
            "Which side the second style is on: 0 is right, 90 back, -90 front",
        );
    }
    if rows.button(
        "Swap the two styles",
        "Trade places with the style on the Form tab",
    ) {
        std::mem::swap(&mut p.style, &mut c.style);
    }
    if rows.button("Randomise", "A random second style, joined in a random way") {
        *c = Combine::random(random_seed());
    }
    style_ui(rows, "Second style", &mut c.style);
}

fn brutalist_ui(rows: &mut Rows, b: &mut Brutalist) {
    rows.section("Slabs");
    rows.slider(&mut b.levels, 0..=8, "Levels", "", "How many slabs");
    rows.slider(&mut b.slab_thickness, 2.0..=40.0, "Thickness", " mm", "");
    rows.percent(
        &mut b.slab_scale,
        0.3..=1.5,
        "Size",
        "Relative to the plates",
    );
    rows.slider(
        &mut b.shift,
        0.0..=60.0,
        "Shift",
        " mm",
        "Random sideways offset per slab (cantilevers)",
    );
    rows.slider(
        &mut b.rotation_step,
        -45.0..=45.0,
        "Turn per level",
        "°",
        "Rotation of each slab from the one below",
    );
    rows.slider(
        &mut b.rotation_jitter,
        0.0..=45.0,
        "Random turn",
        "°",
        "Rotation jitter: how unevenly the slabs turn",
    );

    rows.section("Piers");
    rows.slider(&mut b.piers, 0..=12, "Piers per level", "", "");
    rows.slider(&mut b.pier_size, 4.0..=80.0, "Size", " mm", "");
    rows.percent(
        &mut b.fins,
        0.0..=1.0,
        "Fins",
        "Chance a pier becomes a long wall",
    );
    rows.slider(
        &mut b.core,
        0.0..=150.0,
        "Core width",
        " mm",
        "Solid central column; 0 = none",
    );

    rows.section("Edges and openings");
    rows.slider(&mut b.voids, 0..=8, "Voids", "", "Openings punched through");
    rows.slider(
        &mut b.chamfer,
        0.0..=10.0,
        "Chamfer",
        " mm",
        "Bevel on every edge",
    );
    rows.slider(&mut b.blend, 0.0..=20.0, "Blend", " mm", "0 = hard joints");
}

fn lattice_ui(rows: &mut Rows, l: &mut Lattice) {
    rows.section("Pattern");
    let options = Pattern::ALL.map(|p| {
        let tip = match p {
            Pattern::Cross => "An X through every cell; lets air out when casting",
            Pattern::Diamond => "Open and airy, four bars per joint",
            Pattern::Octet => "Triangles everywhere: stiffest and densest",
            Pattern::Cubic => "Upright posts and level beams",
            Pattern::Gyroid => "One smooth, continuously curving sheet",
            Pattern::Schwarz => "Rounded chambers joined by round openings",
        };
        (p, p.name(), tip)
    });
    if let Some(p) = rows.choice(3, Some(l.pattern), &options) {
        // Patterns differ a lot in how busy a cell is, so start each at a
        // size that suits it.
        l.pattern = p;
        (l.cell, l.cell_height) = p.suggested_cell();
    }

    rows.section("Cells");
    rows.slider(&mut l.cell, 12.0..=100.0, "Width", " mm", "");
    rows.slider(
        &mut l.cell_height,
        12.0..=120.0,
        "Height",
        " mm",
        "Taller than wide makes steeper bars, which print and fill better",
    );
    rows.percent(
        &mut l.irregularity,
        0.0..=1.0,
        "Irregularity",
        "0 = perfectly regular; the seed changes how cells are distorted",
    );

    rows.section("Thickness");
    let tip = "Bar diameter or sheet thickness; keep 6 mm or more so concrete fills it";
    rows.slider(&mut l.thickness_bottom, 2.0..=30.0, "At bottom", " mm", tip);
    rows.slider(&mut l.thickness_top, 2.0..=30.0, "At top", " mm", tip);
    rows.slider(
        &mut l.blend,
        0.0..=15.0,
        "Blend",
        " mm",
        "Fillet where parts meet",
    );

    rows.section("Overall outline");
    rows.percent(
        &mut l.waist,
        -0.5..=0.7,
        "Waist",
        "Narrows the middle; negative bulges it out",
    );
    rows.slider(&mut l.twist_deg, -180.0..=180.0, "Twist", "°", "");
}

fn sculpture_ui(rows: &mut Rows, a: &mut Sculpture) {
    rows.section("Shape");
    let options = Shape::ALL.map(|s| {
        let tip = match s {
            Shape::Sinew => "Crossing limbs that web together, laced with strands",
            Shape::Blades => "Folded blades sweeping round a spine",
            Shape::Pores => "A billowing skin with tilted mouths and small holes",
            Shape::Sweeps => "Twisting shells between scooped hollows",
            Shape::Ribs => "A cage of thin ribs that rolls like a wave",
            Shape::Carved => "A leaning monolith, carved again and again",
            Shape::Stacked => "Tilted blocks of all sizes wedged together",
            Shape::Strata => "Flowing layers, each with its own outline",
            Shape::Rupture => "A hard block split open by something soft",
            Shape::Fold => "A creased, faceted skin like folded paper",
            Shape::Shards => "A burst of pointed crystals",
            Shape::Drape => "Heavy cloth gathered at the waist",
            Shape::Basalt => "Hexagonal columns stepping up and hanging down",
            Shape::Fracture => "A block broken into shifted chunks",
            Shape::Pebbles => "Smooth stones piled and pressed together",
            Shape::Foam => "An irregular, bone-like web",
            Shape::Drip => "Melted wax and stalactites",
            Shape::Ribbon => "Wide flat bands sweeping round each other",
        };
        (s, s.name(), tip)
    });
    if let Some(shape) = rows.choice(4, Some(a.shape), &options) {
        *a = Sculpture::new(shape);
    }

    rows.section("Character");
    let shape = a.shape;
    rows.slider(
        &mut a.count,
        shape.counts(),
        &sentence(shape.count_label()),
        "",
        "How many",
    );
    rows.slider(
        &mut a.thickness,
        2.0..=30.0,
        "Thickness",
        " mm",
        "Limbs, skins, ribs and layers; thin parts are harder to cast",
    );
    rows.percent(
        &mut a.openness,
        0.0..=1.0,
        "Openness",
        "0 = heavy, 100 = airy",
    );
    rows.percent(
        &mut a.reach,
        0.0..=1.0,
        "Reach",
        "How far parts lean, twist, bulge or fling out",
    );
    rows.percent(
        &mut a.variation,
        0.0..=1.0,
        "Variation",
        "How much each seed changes sizes and positions",
    );
    rows.percent(&mut a.detail, 0.0..=1.0, "Detail", shape.detail_hint());
    rows.slider(
        &mut a.blend,
        0.0..=40.0,
        "Blend",
        " mm",
        "Fillet where parts meet; 0 = hard joints",
    );
    if rows.button(
        "Randomise these settings",
        "Random character, keeping the kind of shape",
    ) {
        *a = Sculpture::random_settings(shape, random_seed());
    }
}

fn strands_ui(rows: &mut Rows, s: &mut Strands) {
    rows.section("Strands");
    rows.slider(&mut s.count, 1..=24, "Count", "", "How many");
    rows.slider(
        &mut s.radius_bottom,
        1.0..=30.0,
        "Radius at bottom",
        " mm",
        "Thickness at the bottom plate",
    );
    rows.slider(
        &mut s.radius_top,
        1.0..=30.0,
        "Radius at top",
        " mm",
        "Thickness at the top plate",
    );
    rows.percent(
        &mut s.spread,
        0.0..=1.0,
        "Spread",
        "0 = attach at the centre, 100 = at the edge",
    );

    rows.section("Movement");
    rows.slider(
        &mut s.wander,
        0.0..=80.0,
        "Wander",
        " mm",
        "How far strands bow sideways",
    );
    rows.slider(
        &mut s.wiggle,
        0.0..=20.0,
        "Wiggle",
        " mm",
        "Smaller waves along each strand",
    );
    rows.slider(&mut s.twist_deg, -360.0..=360.0, "Twist", "°", "");

    rows.section("Surface");
    rows.slider(
        &mut s.blend,
        0.0..=40.0,
        "Blend",
        " mm",
        "Fillet size where strands meet",
    );
    rows.slider(
        &mut s.segments,
        4..=64,
        "Smoothness",
        "",
        "How finely each strand's curve is drawn",
    );
}

fn weathering_ui(rows: &mut Rows, w: &mut Weathering) {
    #[derive(Clone, Copy, PartialEq)]
    enum Preset {
        Off,
        Aged,
        Ruin,
    }
    fn preset(p: Preset) -> Weathering {
        match p {
            Preset::Off => Weathering::default(),
            Preset::Aged => Weathering {
                erosion: 1.5,
                pitting: 1.2,
                pit_density: 0.25,
                cracks: 1.5,
                crack_width: 1.5,
                ..Default::default()
            },
            Preset::Ruin => Weathering {
                erosion: 3.5,
                erosion_scale: 18.0,
                pitting: 2.0,
                pit_density: 0.4,
                cracks: 3.5,
                crack_width: 2.0,
                ..Default::default()
            },
        }
    }
    rows.section("Weathering");
    let current = if w.is_active() {
        [Preset::Aged, Preset::Ruin]
            .into_iter()
            .find(|&p| preset(p) == *w)
    } else {
        Some(Preset::Off)
    };
    let options = [
        (Preset::Off, "Off", "No weathering"),
        (Preset::Aged, "Aged", "Preset: worn, with a few cracks"),
        (Preset::Ruin, "Ruin", "Preset: heavily eroded and cracked"),
    ];
    if let Some(p) = rows.choice(3, current, &options) {
        *w = preset(p);
    }
    // Size and spacing do nothing until there is some depth.
    rows.slider(
        &mut w.erosion,
        0.0..=6.0,
        "Erosion depth",
        " mm",
        "0 = off. Turn up to set its size.",
    );
    if w.erosion > 0.0 {
        rows.slider(
            &mut w.erosion_scale,
            3.0..=60.0,
            "Erosion size",
            " mm",
            "Small = gritty, large = melted",
        );
    }
    rows.slider(
        &mut w.pitting,
        0.0..=5.0,
        "Pit size",
        " mm",
        "0 = off. Turn up to set the density.",
    );
    if w.pitting > 0.0 {
        rows.percent(&mut w.pit_density, 0.0..=1.0, "Pit density", "");
    }
    rows.slider(
        &mut w.cracks,
        0.0..=8.0,
        "Crack depth",
        " mm",
        "0 = off. Turn up to set width and spacing.",
    );
    if w.cracks > 0.0 {
        rows.slider(
            &mut w.crack_width,
            0.5..=5.0,
            "Crack width",
            " mm",
            "Below ~1 mm needs a fine export voxel",
        );
        rows.slider(&mut w.crack_scale, 10.0..=150.0, "Crack spacing", " mm", "");
    }
    if w.is_active() {
        rows.checkbox(
            &mut w.protect_faces,
            "Keep top and bottom faces flat",
            "Weathers only the sides",
        );
    }
}

fn quality_ui(rows: &mut Rows, p: &mut Params, q: &mut Quality) {
    rows.section("Printing");
    rows.slider(
        &mut p.min_tip,
        0.0..=4.0,
        "Thinnest tip",
        " mm",
        "Points and edges that taper to less than this are blunted, as they'd \
         print badly. 0 keeps every point. Thin strands and skins stay.",
    );
    rows.section("Mesh quality");
    rows.slider(
        q.preview,
        0.5..=4.0,
        "Preview voxel",
        " mm",
        "Resolution on screen. Bigger is faster but blockier.",
    );
    // Only used when exporting, so the preview needn't be rebuilt.
    let changed = rows.changed;
    rows.slider(
        q.export,
        0.25..=2.0,
        "Export voxel",
        " mm",
        "Resolution of the saved file. 0.5 mm is plenty for a 0.4 mm nozzle.",
    );
    rows.changed = changed;
    rows.checkbox(
        &mut p.sharp_edges,
        "Sharp edges",
        "Keep hard edges crisp (best for brutalist)",
    );
}

/// A button that stands out as the main thing to press.
pub fn primary_button(ui: &egui::Ui, text: &str) -> egui::Button<'static> {
    let s = ui.visuals().selection;
    let color: Color32 = s.stroke.color;
    egui::Button::new(RichText::new(text).strong().color(color)).fill(s.bg_fill)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws the panel once; returns how many rows it had.
    fn draw(tab: Option<Tab>, search: &str, p: &mut Params) -> usize {
        let words = search_words(search);
        let mut shown = 0;
        egui::__run_test_ui(|ui| {
            let (mut preview, mut export) = (1.5, 0.5);
            let mut q = Quality {
                preview: &mut preview,
                export: &mut export,
            };
            let mut rows = Rows::new(ui, &words);
            for t in Tab::ALL {
                if tab.is_none_or(|tab| tab == t) {
                    tab_settings(&mut rows, t, p, &mut q);
                }
            }
            assert!(!rows.changed, "drawing alone changed a setting");
            shown = rows.shown;
        });
        shown
    }

    fn all_styles() -> Vec<Style> {
        let mut all = vec![
            Style::Strands(Strands::default()),
            Style::Brutalist(Brutalist::default()),
            Style::Lattice(Lattice::default()),
        ];
        all.extend(Shape::ALL.map(|s| Style::Sculpture(Sculpture::new(s))));
        all
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(short_number(9.0, 100.0), "9");
        assert_eq!(short_number(9.46, 100.0), "9.5");
        assert_eq!(short_number(-119.7, 240.0), "-120");
        assert_eq!(short_number(-0.01, 240.0), "0");
        assert_eq!(short_number(0.25, 1.75), "0.25");
    }

    #[test]
    fn drawing_changes_nothing() {
        for style in all_styles() {
            let mut p = Params {
                style,
                ..Default::default()
            };
            p.top.end.blend = 0.5;
            p.bottom.end.blend = 0.5;
            p.weathering.cracks = 1.0;
            p.combine = Some(Combine {
                way: Way::MeltAcross,
                style: p.style.clone(),
                ..Default::default()
            });
            let before = p.clone();
            for tab in Tab::ALL {
                assert!(draw(Some(tab), "", &mut p) > 0, "{tab:?} is empty");
            }
            assert_eq!(p, before);
        }
    }

    #[test]
    fn search_finds_settings_in_any_tab() {
        let mut p = Params {
            style: Style::Brutalist(Brutalist::default()),
            ..Default::default()
        };
        let mut find = |s: &str| draw(None, s, &mut p);
        assert_eq!(find("chamfer"), 1);
        assert_eq!(find("Corner RADIUS"), 2, "one per plate");
        assert_eq!(find("bottom corner radius"), 1);
        assert_eq!(find("export"), 1);
        assert!(find("feet") >= 1, "found even while the plate is flat");
        assert!(find("tilt") >= 2);
        assert_eq!(find("no such thing"), 0);
        assert_eq!(find("torn open"), 1);
        p.combine = Some(Combine {
            style: Style::Brutalist(Brutalist::default()),
            ..Default::default()
        });
        assert_eq!(draw(None, "chamfer", &mut p), 2, "one per style");
        assert_eq!(draw(None, "second style chamfer", &mut p), 1);
    }

    #[test]
    fn reset_leaves_other_tabs_alone() {
        let mut p = Params::default();
        p.top.offset[0] = 30.0;
        p.top.thickness = 20.0;
        p.bottom.thickness = 20.0;
        p.set_gap(200.0);
        let (mut preview, mut export) = (1.0, 1.0);
        let mut q = Quality {
            preview: &mut preview,
            export: &mut export,
        };
        reset(Tab::Top, &mut p, &mut q);
        assert_eq!(p.top.thickness, Params::default().top.thickness);
        assert_eq!(p.bottom.thickness, 20.0);
        assert_eq!(p.top.offset[0], 30.0);
        assert!((p.gap() - 200.0).abs() < 0.01);
        reset(Tab::Position, &mut p, &mut q);
        assert_eq!(p.top.offset[0], p.bottom.offset[0]);
        assert!((p.gap() - Params::default().gap()).abs() < 0.01);
    }
}
