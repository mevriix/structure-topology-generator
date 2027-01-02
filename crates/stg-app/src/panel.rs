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
use stg_core::headphones::{self, Column, Curve, Headphones, Rest, fit_column};
use stg_core::model::{Apply, Model, PATTERN};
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
    /// Where an imported shape goes, instead of the three before.
    Shape,
    Finish,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
        Tab::Form,
        Tab::Mix,
        Tab::Top,
        Tab::Bottom,
        Tab::Position,
        Tab::Shape,
        Tab::Finish,
    ];

    /// Those that matter for what's being made.
    pub(crate) fn of(p: &Params) -> impl Iterator<Item = Tab> {
        let model = p.model.is_some();
        Self::ALL.into_iter().filter(move |tab| match tab {
            Tab::Top | Tab::Bottom | Tab::Position => !model,
            Tab::Shape => model,
            _ => true,
        })
    }

    /// This one, or another if it doesn't matter for what's being made.
    pub(crate) fn or_other(self, p: &Params) -> Tab {
        if Self::of(p).any(|tab| tab == self) {
            self
        } else {
            Tab::Form
        }
    }

    fn name(self) -> &'static str {
        match self {
            Tab::Form => "Form",
            Tab::Mix => "Mix",
            Tab::Top => "Top",
            Tab::Bottom => "Bottom",
            Tab::Position => "Position",
            Tab::Shape => "My shape",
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
            Tab::Shape => "My shape",
            Tab::Finish => "Finish",
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Tab::Form => "What to make, and in which style",
            Tab::Mix => "Combine the form with a second style",
            Tab::Top => "Top plate and speaker arms, or the headband rest",
            Tab::Bottom => "Bottom plate: size, shape and feet",
            Tab::Position => "Distance between the plates, and moving or tilting the top one",
            Tab::Shape => "Size and position of your shape, and which parts stay solid",
            Tab::Finish => "Weathering and mesh quality",
        }
    }
}

/// Mesh settings that belong to the app rather than to the shape.
pub struct Quality<'a> {
    pub preview: &'a mut f32,
    pub export: &'a mut f32,
    pub tolerance: &'a mut f32,
}

/// The row of tabs. Returns whether one was clicked.
pub fn tab_bar(ui: &mut egui::Ui, p: &Params, current: &mut Tab, searching: bool) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = egui::vec2(ui.available_width() / Tab::of(p).count() as f32, 30.0);
        for tab in Tab::of(p) {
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
                let headphones = p.headphones.is_some();
                let model = p.model.as_ref().map(Model::reset);
                *p = Params::default();
                p.model = model;
                if headphones {
                    p.make_headphone_stand();
                }
                rows.changed = true;
            }
        });
    } else {
        let tabs: Vec<Tab> = Tab::of(p).collect();
        for tab in tabs {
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
        Tab::Form => {
            product_ui(rows, p);
            if let Some(h) = &mut p.headphones {
                column_ui(rows, &mut h.column);
            }
            if let Some(m) = &mut p.model {
                model_ui(rows, m);
            }
            style_ui(rows, "Style", &mut p.style, p.headphones.is_some());
        }
        Tab::Mix => combine_ui(rows, p),
        Tab::Top | Tab::Bottom => {
            // Thicker plates grow outwards, so the form between them keeps its
            // height.
            let gap = p.gap();
            if tab == Tab::Top
                && let Some(h) = &mut p.headphones
            {
                rest_ui(rows, &mut h.rest, &mut p.top.rotation_deg);
            } else if tab == Tab::Top {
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
        Tab::Shape => placing_ui(rows, p),
        Tab::Finish => {
            weathering_ui(rows, &mut p.weathering);
            quality_ui(rows, p, quality);
        }
    }
}

/// Back to the defaults for one tab, leaving the others as they are.
fn reset(tab: Tab, p: &mut Params, quality: &mut Quality) {
    let mut d = Params::default();
    let slim = p.headphones.is_some();
    if slim {
        d.height = headphones::HEIGHT;
        d.bottom = Headphones::base();
        d.headphones = Some(Headphones::default());
    }
    let gap = p.gap();
    match tab {
        // Keeps the kind of form, which is the choice people came for.
        Tab::Form => {
            p.style = defaults_of(&p.style, slim);
            if let Some(h) = &mut p.headphones {
                h.column = Column::default();
            }
            if let Some(m) = &mut p.model {
                let fresh = m.reset();
                (m.amount, m.depth, m.pattern) = (fresh.amount, fresh.depth, fresh.pattern);
            }
        }
        Tab::Shape => {
            if let Some(m) = &mut p.model {
                let fresh = m.reset();
                m.turn_deg = [0.0; 3];
                (m.thin, m.base, m.trim) = (fresh.thin, fresh.base, fresh.trim);
                (m.fit, m.wander) = (fresh.fit, fresh.wander);
            }
        }
        Tab::Mix => {
            if let Some(c) = &mut p.combine {
                *c = Combine {
                    way: c.way,
                    style: defaults_of(&c.style, slim),
                    ..Default::default()
                };
            }
        }
        // Where the plates are belongs to the Position tab.
        Tab::Top => {
            if let Some(h) = &mut p.headphones {
                h.rest = Rest::default();
            }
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
            *quality.tolerance = app.export_tolerance;
        }
    }
}

/// The same kind of style with its settings back at the defaults.
pub(crate) fn defaults_of(style: &Style, slim: bool) -> Style {
    let mut style = style.defaults();
    if slim {
        fit_column(&mut style);
    }
    style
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
    let headphones = p.headphones.is_some();
    let named = |plate, rest| if headphones { rest } else { plate };
    rows.section(named("Distance", "Height"));
    let mut gap = p.gap();
    if headphones {
        rows.slider(
            &mut p.height,
            120.0..=250.0,
            "Height",
            " mm",
            "From the desk to the middle of the headband rest",
        );
    } else if rows.slider(
        &mut gap,
        10.0..=240.0,
        "Distance apart",
        " mm",
        "Height between the facing sides of the plates, at the middle of the top one",
    ) {
        p.set_gap(gap);
    }

    rows.section(named("Move top plate", "Move headband rest"));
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

    rows.section(named("Tilt top plate", "Tilt headband rest"));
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

/// The kinds of thing to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Product {
    Speaker,
    Headphones,
    /// A style applied to an imported shape.
    Model,
}

impl Product {
    pub(crate) fn of(p: &Params) -> Self {
        match () {
            _ if p.model.is_some() => Product::Model,
            _ if p.headphones.is_some() => Product::Headphones,
            _ => Product::Speaker,
        }
    }
}

pub(crate) fn product_ui(rows: &mut Rows, p: &mut Params) {
    rows.section("What to make");
    let options = [
        (
            Product::Speaker,
            "Speaker stand",
            "Two plates with a form between them",
        ),
        (
            Product::Headphones,
            "Headphones",
            "A headphone stand: a slim column with a curved rest for the headband",
        ),
        (
            Product::Model,
            "My own shape",
            "Import a shape from a file and apply the style to it",
        ),
    ];
    if let Some(new) = rows.choice(3, Some(Product::of(p)), &options) {
        set_product(rows.ui.ctx(), p, new);
    }
}

/// Change what to make. Each kind keeps its own sizes while the app is open, so
/// switching back and forth loses nothing.
pub(crate) fn set_product(ctx: &egui::Context, p: &mut Params, new: Product) {
    let now = Product::of(p);
    if now == new {
        return;
    }
    let id = |kind: Product| egui::Id::unique(("other-product", kind));
    let (old, back) = ctx.data_mut(|d| {
        d.insert_temp(id(now), p.clone());
        (p.clone(), d.get_temp::<Params>(id(new)))
    });
    p.model = None;
    p.make_speaker_stand();
    match new {
        Product::Speaker => {}
        Product::Headphones => p.make_headphone_stand(),
        Product::Model => p.model = Some(Model::default()),
    }
    let Some(back) = back else {
        return;
    };
    p.model = back.model;
    p.height = back.height;
    p.top_tilt_deg = back.top_tilt_deg;
    p.top = back.top;
    p.bottom = back.bottom;
    p.headphones = back.headphones;
    // The styles too, unless another kind has been picked since.
    let same = |a: &Style, b: &Style| a.defaults() == b.defaults();
    if same(&old.style, &back.style) {
        p.style = back.style;
    }
    if let (Some(c), Some(b)) = (&mut p.combine, back.combine)
        && same(&c.style, &b.style)
    {
        c.style = b.style;
    }
}

/// Asks the app to let the user choose a file, as that takes a dialog.
pub(crate) const CHOOSE_FILE: &str = "choose-shape-file";

/// The imported shape, and how the style is applied to it.
pub(crate) fn model_ui(rows: &mut Rows, m: &mut Model) {
    rows.section("Your shape");
    let none = m.file.as_os_str().is_empty();
    if rows.wants("file open import choose stl obj 3mf model") {
        let mut tipped = false;
        let clicked = rows
            .ui
            .horizontal(|ui| {
                let text = if none {
                    "📂  Choose a file…"
                } else {
                    "📂  Change…"
                };
                let button = if none {
                    primary_button(ui, text)
                } else {
                    egui::Button::new(text)
                };
                let tip = "An STL, OBJ or 3MF file. You can also drop one on the window.";
                let clicked = ui.add(button).on_hover_text(tip).clicked();
                if !none {
                    let tip = "Tips it forwards by 90°, for files that lie on their back. \
                               Exact turns are on the My shape tab under Advanced.";
                    if ui.button("Tip over").on_hover_text(tip).clicked() {
                        // Kept within half a turn, like the slider.
                        let turned = m.turn_deg[0] + 90.0;
                        m.turn_deg[0] = if turned > 180.0 {
                            turned - 360.0
                        } else {
                            turned
                        };
                        tipped = true;
                    }
                }
                if none {
                    ui.weak("STL, OBJ or 3MF");
                } else {
                    ui.add(egui::Label::new(m.name()).truncate())
                        .on_hover_text(m.file.display().to_string());
                }
                clicked
            })
            .inner;
        rows.changed |= tipped;
        if clicked {
            rows.ui
                .data_mut(|d| d.insert_temp(egui::Id::unique(CHOOSE_FILE), true));
        }
    }
    rows.section("How the style is applied");
    let options = Apply::ALL.map(|a| {
        let tip = match a {
            Apply::MadeOf => "Your shape is built out of the style",
            Apply::Carved => "The style is cut into the surface, which stays solid inside",
            Apply::MeltUp => "Your shape turns into the style as it rises",
            Apply::TornOpen => "Your shape is ripped open in patches, with the style inside",
            Apply::Overgrown => "The style creeps up over the surface; lattices show best",
        };
        (a, a.name(), tip)
    });
    if let Some(a) = rows.choice(3, Some(m.apply), &options) {
        m.apply = a;
    }
    if m.apply.has_amount() {
        rows.percent(
            &mut m.amount,
            0.0..=1.0,
            "Amount",
            "How much of your shape the style takes over",
        );
    }
    if m.apply.has_depth() {
        rows.slider(
            &mut m.depth,
            0.5..=20.0,
            "Depth",
            " mm",
            "How far the style is cut in, or grows out",
        );
    }
    pattern_ui(rows, m);
}

fn pattern_ui(rows: &mut Rows, m: &mut Model) {
    rows.percent(
        &mut m.pattern,
        PATTERN,
        "Style size",
        "Scales everything in the style, thickness too",
    );
}

/// Where the imported shape goes, and which parts of it stay solid.
fn placing_ui(rows: &mut Rows, p: &mut Params) {
    let lattice = matches!(p.style, Style::Lattice(_));
    let Some(m) = &mut p.model else {
        return;
    };
    rows.section("Size and position");
    model_size_ui(rows, m);
    for (axis, label, tip) in [
        (
            0,
            "Tip forwards",
            "Many files lie on their back: try 90 or -90",
        ),
        (1, "Tip sideways", "Turns it about the front-to-back line"),
        (
            2,
            "Turn round",
            "Turns it on the spot, which also turns it in the style",
        ),
    ] {
        rows.slider(&mut m.turn_deg[axis], -180.0..=180.0, label, "°", tip);
    }
    rows.slider(
        &mut m.trim,
        0.0..=30.0,
        "Flatten bottom",
        " mm",
        "Cuts this much off the bottom, so that it stands flat",
    );
    rows.section("What stays solid");
    rows.slider(
        &mut m.thin,
        0.0..=60.0,
        "Thin parts",
        " mm",
        "Parts thinner than this stay as they are, so that ears or handles don't come off. \
         0 turns it off.",
    );
    rows.slider(
        &mut m.base,
        0.0..=40.0,
        "Base",
        " mm",
        "Solid at the bottom, up to this height",
    );
    rows.section("Style");
    if !lattice {
        rows.percent(
            &mut m.fit,
            0.7..=2.0,
            "Style width",
            "Compared to your shape. Less shows more of the style's own outline, more fills your \
             shape better.",
        );
    }
    if matches!(m.apply, Apply::MeltUp | Apply::TornOpen | Apply::Overgrown) {
        rows.percent(
            &mut m.wander,
            0.0..=1.0,
            "Wander",
            "How far the line between your shape and the style strays",
        );
    }
}

pub(crate) fn model_size_ui(rows: &mut Rows, m: &mut Model) {
    if m.file.as_os_str().is_empty() {
        return;
    }
    let old = m.size;
    if rows.slider(
        &mut m.size,
        20.0..=256.0,
        "Longest side",
        " mm",
        "Scales your shape evenly, and the style with it",
    ) && old > 0.0
    {
        // The look stays the same.
        let by = m.size / old;
        m.pattern = (m.pattern * by).clamp(*PATTERN.start(), *PATTERN.end());
        m.thin *= by;
    }
}

/// The slim part of a headphone stand.
fn column_ui(rows: &mut Rows, c: &mut Column) {
    rows.section("Column");
    let tip = "At the narrowest point";
    rows.slider(&mut c.width, 15.0..=100.0, "Width", " mm", tip);
    rows.slider(&mut c.depth, 15.0..=100.0, "Depth", " mm", tip);
    rows.percent(
        &mut c.flare_bottom,
        0.0..=1.0,
        "Widen at foot",
        "0 goes straight down, 100 spreads to the edge of the base",
    );
    rows.percent(
        &mut c.flare_top,
        0.0..=1.0,
        "Widen at top",
        "0 goes straight up, 100 spreads to the edge of the headband rest",
    );
    rows.percent(
        &mut c.waist,
        0.1..=0.9,
        "Waist height",
        "How far up the column is narrowest",
    );
    rows.percent(
        &mut c.roundness,
        0.0..=1.0,
        "Roundness",
        "0 is a square column, 100 a round one. Some styles show it more than others.",
    );
}

/// The ready-made curves for the headband rest.
pub(crate) fn curve_ui(rows: &mut Rows, r: &mut Rest) {
    rows.section("Headband rest");
    let options = Curve::ALL.map(|c| {
        let tip = match c {
            Curve::Arch => "Bends down at both ends, like the headband",
            Curve::Saddle => "Arched, with the front and back edges swept up",
            Curve::Cradle => "Arched, with a lip along the front and back",
            Curve::Dome => "Rounded over in every direction",
            Curve::Wings => "Arched, and wider at the ends",
            Curve::Bar => "A straight, level bar",
        };
        (c, c.name(), tip)
    });
    if let Some(c) = rows.choice(3, r.curve(), &options) {
        r.set_curve(c);
    }
}

/// What the headband lies on.
fn rest_ui(rows: &mut Rows, r: &mut Rest, turn: &mut f32) {
    curve_ui(rows, r);

    rows.section("Curves");
    let most = r.most_arch().floor();
    rows.slider(
        &mut r.arch,
        -most..=most,
        "Along the band",
        " mm",
        "How far the ends drop below the middle, to follow the curve of the headband. \
         Negative lifts the ends.",
    );
    let most = r.most_dish().floor();
    rows.slider(
        &mut r.dish,
        -most..=most,
        "Across the band",
        " mm",
        "Positive sweeps the front and back edges up, so the band settles in the middle. \
         Negative rounds them down.",
    );
    rows.slider(
        &mut r.lip,
        0.0..=25.0,
        "Lips",
        " mm",
        "Raised edges at the front and back that stop the band sliding off",
    );
    rows.percent(
        &mut r.flare,
        -0.6..=1.0,
        "Widen at ends",
        "Positive makes the ends wider than the middle, negative makes them narrower",
    );

    rows.section("Size");
    let tip = "Along the headband, left to right";
    if rows.slider(&mut r.length, 30.0..=200.0, "Length", " mm", tip) {
        r.arch = r.arch.clamp(-r.most_arch(), r.most_arch());
    }
    let tip = "Across the headband, front to back. Most bands are under 50 mm wide.";
    if rows.slider(&mut r.width, 15.0..=120.0, "Width", " mm", tip) {
        r.dish = r.dish.clamp(-r.most_dish(), r.most_dish());
    }
    rows.slider(&mut r.thickness, 3.0..=30.0, "Thickness", " mm", "");
    rows.slider(turn, -180.0..=180.0, "Rotation", "°", "");

    rows.section("Edges and underside");
    rows.percent(
        &mut r.roundness,
        0.0..=1.0,
        "Round corners",
        "Outline seen from above: 0 is square, 100 fully rounded",
    );
    rows.percent(
        &mut r.soft_edges,
        0.0..=1.0,
        "Soft edges",
        "Rounds the edges, so they don't press into soft headband pads",
    );
    rows.percent(
        &mut r.support,
        0.0..=1.0,
        "Fill underneath",
        "Fills in under the rest towards the column. 100 slopes at 45°, so the rest prints \
         without supports. 0 leaves a thin wing.",
    );
    rows.slider(
        &mut r.blend,
        0.0..=30.0,
        "Blend",
        " mm",
        "Fillet between the rest and the column",
    );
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

/// `slim` keeps the sizes of a newly picked style small enough for the column
/// of a headphone stand.
fn style_ui(rows: &mut Rows, heading: &'static str, style: &mut Style, slim: bool) {
    let before = style.defaults();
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
    if slim && style.defaults() != before {
        fit_column(style);
    }
}

/// A second style, and how it joins the first.
fn combine_ui(rows: &mut Rows, p: &mut Params) {
    let slim = p.headphones.is_some();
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
        Some(Some(way)) => {
            let new = p.combine.is_none();
            let c = p.combine.get_or_insert_default();
            c.way = way;
            if new && slim {
                fit_column(&mut c.style);
            }
        }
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
        if slim {
            fit_column(&mut c.style);
        }
    }
    style_ui(rows, "Second style", &mut c.style, slim);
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
    rows.slider(
        q.tolerance,
        0.0..=0.1,
        "Export tolerance",
        " mm",
        "How far the saved file may stray from the full mesh to use fewer \
         triangles. 0.02 mm can't be seen in a print; 0 keeps every triangle.",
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
            let (mut preview, mut export, mut tolerance) = (1.5, 0.5, 0.02);
            let mut q = Quality {
                preview: &mut preview,
                export: &mut export,
                tolerance: &mut tolerance,
            };
            let mut rows = Rows::new(ui, &words);
            let tabs: Vec<Tab> = Tab::of(p).collect();
            for t in tabs {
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
    fn drawing_a_headphone_stand_changes_nothing() {
        for style in all_styles() {
            let mut p = Params {
                style,
                ..Default::default()
            };
            p.make_headphone_stand();
            for curve in Curve::ALL {
                p.headphones.as_mut().unwrap().rest = Rest::new(curve);
                let before = p.clone();
                for tab in Tab::of(&before) {
                    assert!(draw(Some(tab), "", &mut p) > 0, "{tab:?} is empty");
                }
                assert_eq!(p, before);
            }
        }
    }

    #[test]
    fn a_headphone_stand_has_its_own_settings() {
        let mut p = Params::default();
        assert_eq!(draw(None, "headband", &mut p), 1, "only the choice");
        assert!(draw(None, "arms", &mut p) > 0);
        p.make_headphone_stand();
        assert!(draw(None, "headband", &mut p) > 3);
        assert!(draw(None, "column", &mut p) >= 6);
        assert_eq!(draw(None, "speaker arms", &mut p), 0);
        for tab in Tab::ALL {
            let (mut preview, mut export, mut tolerance) = (1.0, 1.0, 0.02);
            let mut q = Quality {
                preview: &mut preview,
                export: &mut export,
                tolerance: &mut tolerance,
            };
            reset(tab, &mut p, &mut q);
            assert!(p.headphones.is_some() && p.validate().is_ok(), "{tab:?}");
        }
        let mut fresh = Params::default();
        fresh.make_headphone_stand();
        assert_eq!(p, fresh);
    }

    #[test]
    fn an_imported_shape_has_its_own_settings() {
        for (style, apply) in all_styles().into_iter().zip(Apply::ALL.into_iter().cycle()) {
            let mut p = Params {
                style,
                model: Some(Model {
                    file: "shape.stl".into(),
                    size: 90.0,
                    apply,
                    ..Default::default()
                }),
                ..Default::default()
            };
            let before = p.clone();
            for tab in Tab::of(&before) {
                assert!(draw(Some(tab), "", &mut p) > 0, "{tab:?} is empty");
            }
            assert_eq!(p, before);
            assert_eq!(draw(None, "corner radius", &mut p), 0, "no plates");
            assert_eq!(Tab::Top.or_other(&p), Tab::Form);
        }
    }

    #[test]
    fn switching_products_loses_nothing() {
        let ctx = egui::Context::default();
        let mut p = Params {
            height: 77.0,
            ..Default::default()
        };
        let speaker = p.clone();
        set_product(&ctx, &mut p, Product::Model);
        p.model.as_mut().unwrap().file = "shape.stl".into();
        let model = p.clone();
        set_product(&ctx, &mut p, Product::Headphones);
        assert!(p.headphones.is_some() && p.model.is_none());
        set_product(&ctx, &mut p, Product::Model);
        assert_eq!(p, model);
        set_product(&ctx, &mut p, Product::Speaker);
        assert_eq!(p, speaker);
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
            for tab in Tab::of(&before) {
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
        assert_eq!(find("export"), 2);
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
        let (mut preview, mut export, mut tolerance) = (1.0, 1.0, 0.02);
        let mut q = Quality {
            preview: &mut preview,
            export: &mut export,
            tolerance: &mut tolerance,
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
