//! The window: parameters on the left, the 3D view on the right.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32};
use eframe::wgpu;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use stg_core::Params;
use stg_core::generator::{Combine, Sculpture, Stats, Style};

use crate::panel::{self, Mode, Tab};
use crate::presets::{self, Presets};
use crate::simple::{self, Simple};
use crate::viewport::{Camera, Renderer};
use crate::worker::{Outcome, Worker};

/// Names the window and the folder that settings and presets are kept in.
pub const APP_NAME: &str = "Structure Topology Generator";
const STORAGE_KEY: &str = "stg-settings";

/// What's remembered between launches.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Settings {
    params: Params,
    /// Voxel size used for the live preview, mm.
    pub(crate) preview_resolution: f32,
    /// Voxel size used when exporting, mm.
    pub(crate) export_resolution: f32,
    /// Regenerate automatically whenever a parameter changes.
    auto_update: bool,
    last_folder: Option<PathBuf>,
    mode: Mode,
    /// The settings tab that's open in advanced mode.
    tab: Tab,
    /// Picking a preset leaves the plates as they are.
    keep_plates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            params: Params::default(),
            preview_resolution: 1.5,
            export_resolution: 0.5,
            auto_update: true,
            last_folder: None,
            mode: Mode::default(),
            tab: Tab::default(),
            keep_plates: false,
        }
    }
}

pub struct App {
    s: Settings,
    /// What's typed in the "find a setting" box.
    search: String,
    presets: Presets,
    simple: Simple,
    /// Settings from before each preset that was picked, latest last.
    before_presets: Vec<Params>,
    worker: Worker,
    renderer: Renderer,
    camera: Camera,
    texture: Option<egui::TextureId>,
    redraw: bool,
    /// Parameters of the shape currently on screen.
    shown: Option<Params>,
    stats: Option<Stats>,
    took: Duration,
    /// A parameter changed while a preview was running.
    pending: bool,
    /// Fit the next finished shape in the view.
    frame_next: bool,
    message: Option<(String, bool)>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, initial: Option<Result<Params, String>>) -> Self {
        let rs = cc
            .wgpu_render_state
            .as_ref()
            .expect("the app needs the wgpu renderer");
        let s: Settings = cc
            .storage
            .and_then(|st| eframe::get_value(st, STORAGE_KEY))
            .unwrap_or_default();
        let mut renderer = Renderer::new(&rs.device);
        let p = &s.params.printer;
        renderer.set_build_volume(&rs.device, Vec3::from(p.build_volume), true);
        let mut app = Self {
            s,
            search: String::new(),
            presets: Presets::new(eframe::storage_dir(APP_NAME).map(|d| d.join("presets"))),
            simple: Simple::default(),
            before_presets: Vec::new(),
            worker: Worker::new(),
            renderer,
            camera: Camera::default(),
            texture: None,
            redraw: true,
            shown: None,
            stats: None,
            took: Duration::ZERO,
            pending: false,
            frame_next: true,
            message: None,
        };
        match initial {
            Some(Ok(p)) => app.s.params = p,
            Some(Err(e)) => app.message = Some((format!("Couldn't open settings: {e}"), true)),
            None => {}
        }
        app.start_preview(&cc.egui_ctx);
        app
    }

    fn preview_params(&self) -> Params {
        Params {
            resolution: self.s.preview_resolution,
            ..self.s.params.clone()
        }
    }

    fn start_preview(&mut self, ctx: &egui::Context) {
        if self.worker.previews_running > 0 {
            self.pending = true;
            return;
        }
        self.pending = false;
        if let Err(e) = self.s.params.validate() {
            self.message = Some((e, true));
            return;
        }
        self.worker.preview(self.preview_params(), ctx);
    }

    fn new_shape(&mut self, ctx: &egui::Context) {
        self.s.params.seed = random_seed();
        self.start_preview(ctx);
    }

    fn random_shape(&mut self, ctx: &egui::Context) {
        self.s.params.seed = random_seed();
        self.s.params.style = Style::Sculpture(Sculpture::random(self.s.params.seed));
        // Only mixes in a second style for those who already use one.
        if self.s.params.combine.is_some() {
            self.s.params.combine = Some(Combine::random(self.s.params.seed));
        }
        self.s.params.fit_styles();
        self.start_preview(ctx);
    }

    fn preset_action(&mut self, action: presets::Action, ctx: &egui::Context) {
        let params = match action {
            presets::Action::Apply(p) => {
                self.before_presets.push(self.s.params.clone());
                p
            }
            presets::Action::Undo => match self.before_presets.pop() {
                Some(p) => p,
                None => return,
            },
            presets::Action::Say(text, error) => {
                self.message = Some((text, error));
                return;
            }
        };
        self.s.params = params;
        self.frame_next = true;
        self.start_preview(ctx);
    }

    fn handle_results(&mut self, ctx: &egui::Context, device: &wgpu::Device) {
        for o in self.worker.poll() {
            match o {
                Outcome::Preview {
                    job,
                    params,
                    result,
                    took,
                } => match result {
                    Ok((mesh, stats)) if job == self.worker.latest => {
                        self.renderer.set_mesh(device, &mesh);
                        let fit = stats.fit;
                        self.renderer
                            .set_build_volume(device, fit.build_volume, fit.fits);
                        if self.frame_next {
                            self.camera.frame(&stats.bounds);
                            self.frame_next = false;
                        }
                        self.stats = Some(stats);
                        self.shown = Some(params);
                        self.took = took;
                        self.redraw = true;
                        self.message = None;
                    }
                    Ok(_) => {} // superseded by a newer job
                    Err(e) => self.message = Some((e, true)),
                },
                Outcome::Exported { path, result, took } => {
                    self.message = Some(match result {
                        Ok(s) => (
                            format!(
                                "Saved {} ({} triangles, {:.1}s)",
                                path.file_name().unwrap_or_default().to_string_lossy(),
                                s.triangles,
                                took.as_secs_f32()
                            ),
                            false,
                        ),
                        Err(e) => (format!("Export failed: {e}"), true),
                    });
                }
            }
        }
        if self.pending && self.worker.previews_running == 0 {
            self.start_preview(ctx);
        }
    }

    fn export(&mut self, ctx: &egui::Context) {
        let p = &self.s.params;
        let mut dialog = rfd::FileDialog::new()
            .add_filter("3MF (Bambu Studio)", &["3mf"])
            .add_filter("STL", &["stl"])
            .set_file_name(format!("shape-seed-{}.3mf", p.seed));
        if let Some(dir) = &self.s.last_folder {
            dialog = dialog.set_directory(dir);
        }
        if let Some(mut path) = dialog.save_file() {
            if stg_core::export::Format::from_path(&path).is_none() {
                path.set_extension("3mf");
            }
            self.s.last_folder = path.parent().map(Into::into);
            let params = Params {
                resolution: self.s.export_resolution,
                ..p.clone()
            };
            self.message = Some((format!("Exporting at {:.2} mm…", params.resolution), false));
            self.worker.export(params, path, ctx);
        }
    }

    fn save_settings_file(&mut self) {
        let mut dialog = rfd::FileDialog::new()
            .add_filter("Settings", &["toml"])
            .set_file_name(format!("shape-seed-{}.toml", self.s.params.seed));
        if let Some(dir) = &self.s.last_folder {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.save_file() {
            self.s.last_folder = path.parent().map(Into::into);
            self.message = Some(
                match toml::to_string_pretty(&self.s.params)
                    .map_err(|e| e.to_string())
                    .and_then(|t| std::fs::write(&path, t).map_err(|e| e.to_string()))
                {
                    Ok(()) => ("Settings saved".into(), false),
                    Err(e) => (format!("Couldn't save: {e}"), true),
                },
            );
        }
    }

    fn load_settings_file(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new().add_filter("Settings", &["toml"]);
        if let Some(dir) = &self.s.last_folder {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.s.last_folder = path.parent().map(Into::into);
            let loaded = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| toml::from_str::<Params>(&t).map_err(|e| e.to_string()));
            match loaded {
                Ok(p) => {
                    self.s.params = p;
                    self.start_preview(ctx);
                }
                Err(e) => self.message = Some((format!("Couldn't load: {e}"), true)),
            }
        }
    }

    fn side_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut changed = false;

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let half = egui::vec2((ui.available_width() - gap) / 2.0, 34.0);
            let new = panel::primary_button(ui, "🎲  New shape");
            if ui
                .add_sized(half, new)
                .on_hover_text("Same settings, random seed (Space)")
                .clicked()
            {
                self.new_shape(&ctx);
            }
            if ui
                .add_sized(half, egui::Button::new("✨  Surprise me"))
                .on_hover_text(
                    "Random sculpted shape, settings and seed (B). With a second style on the \
                     Mix tab, that is random too.",
                )
                .clicked()
            {
                self.random_shape(&ctx);
            }
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label("Seed");
            if ui
                .small_button("◀")
                .on_hover_text("Previous seed")
                .clicked()
            {
                self.s.params.seed = self.s.params.seed.saturating_sub(1);
                changed = true;
            }
            changed |= ui
                .add(egui::DragValue::new(&mut self.s.params.seed).speed(0.2))
                .changed();
            if ui.small_button("▶").on_hover_text("Next seed").clicked() {
                self.s.params.seed = self.s.params.seed.wrapping_add(1);
                changed = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.s.auto_update, "Live")
                    .on_hover_text("Regenerate whenever a setting changes");
                if ui
                    .button("Regenerate")
                    .on_hover_text("Same seed (R)")
                    .clicked()
                {
                    self.start_preview(&ctx);
                }
            });
        });
        ui.add_space(6.0);
        if changed && self.s.auto_update {
            self.start_preview(&ctx);
        }
        let mut changed = false;

        if panel::mode_switch(ui, &mut self.s.mode) {
            self.search.clear();
            self.presets.open = false;
        }
        ui.add_space(4.0);
        let searching = !self.search.trim().is_empty();
        ui.horizontal(|ui| {
            let on = self.presets.open && !searching;
            let button = egui::Button::selectable(on, "★  Presets").frame_when_inactive(true);
            if ui
                .add_sized([96.0, 26.0], button)
                .on_hover_text("Ready-made settings, and your own saved ones")
                .clicked()
            {
                self.presets.open = !on;
                self.search.clear();
            }
            self.search_box(ui);
        });
        ui.add_space(4.0);
        let searching = !self.search.trim().is_empty();
        let show_presets = self.presets.open && !searching;
        if self.s.mode == Mode::Advanced
            && panel::tab_bar(ui, &mut self.s.tab, searching || show_presets)
        {
            self.search.clear();
            self.presets.open = false;
        }
        if show_presets {
            let action = egui::ScrollArea::vertical()
                .id_salt("presets")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width() - 8.0);
                    let can_undo = !self.before_presets.is_empty();
                    let keep = &mut self.s.keep_plates;
                    self.presets.ui(ui, &self.s.params, keep, can_undo)
                })
                .inner;
            if let Some(action) = action {
                self.preset_action(action, &ctx);
            }
            return;
        }

        // Searching looks through every setting, whatever the mode.
        if self.s.mode == Mode::Simple && !searching {
            self.simple_settings(ui);
            return;
        }

        // Each tab keeps its own scroll position.
        let id = (self.s.tab, searching);
        let headphones = self.s.params.headphones.is_some();
        egui::ScrollArea::vertical()
            .id_salt(format!("settings-{id:?}"))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Room for the scroll bar beside the number boxes.
                ui.set_max_width(ui.available_width() - 8.0);
                changed |= panel::settings(
                    ui,
                    self.s.tab,
                    &self.search,
                    &mut self.s.params,
                    panel::Quality {
                        preview: &mut self.s.preview_resolution,
                        export: &mut self.s.export_resolution,
                    },
                );
                ui.add_space(8.0);
            });
        // The other kind of stand is a very different size.
        self.frame_next |= self.s.params.headphones.is_some() != headphones;

        if changed && self.s.auto_update {
            self.start_preview(&ctx);
        }
    }

    fn simple_settings(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut action = None;
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("simple")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Room for the scroll bar beside the number boxes.
                ui.set_max_width(ui.available_width() - 8.0);
                changed = simple::product(ui, &mut self.s.params);
                // The other kind of stand is a very different size.
                self.frame_next |= changed;
                action = self.presets.looks_ui(ui, &self.s.params);
                changed |= self.simple.ui(ui, &mut self.s.params);
                ui.add_space(12.0);
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .button("Reset sliders")
                        .on_hover_text("Look and ends back to how they started; the size stays")
                        .clicked()
                    {
                        let look = self.presets.look_of(&self.s.params);
                        simple::reset(&mut self.s.params, look);
                        changed = true;
                    }
                    let undo = egui::Button::new("Undo pick");
                    if ui
                        .add_enabled(!self.before_presets.is_empty(), undo)
                        .on_hover_text(
                            "Back to the settings from before the last picture you picked",
                        )
                        .clicked()
                    {
                        action = Some(presets::Action::Undo);
                    }
                });
                ui.add_space(8.0);
            });
        if let Some(action) = action {
            self.preset_action(action, &ctx);
        } else if changed && self.s.auto_update {
            self.start_preview(&ctx);
        }
    }

    fn search_box(&mut self, ui: &mut egui::Ui) {
        let focus = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F));
        let mut clear = false;
        // Right to left, so the text field takes whatever the button leaves.
        let size = egui::vec2(ui.available_width(), 26.0);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            if !self.search.is_empty() {
                clear = ui.button("✖").on_hover_text("Clear (Esc)").clicked();
            }
            // A fixed id keeps the focus when the button appears.
            let resp = ui.add_sized(
                ui.available_size(),
                egui::TextEdit::singleline(&mut self.search)
                    .id(egui::Id::unique("find-setting"))
                    .hint_text("🔍  Find a setting…")
                    .align(egui::Align2::LEFT_CENTER),
            );
            if focus {
                resp.request_focus();
            }
            clear |= resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if clear {
            self.search.clear();
        }
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            if ui.button("💾  Export STL / 3MF…").clicked() {
                self.export(&ctx);
            }
            if ui.button("Save settings…").clicked() {
                self.save_settings_file();
            }
            if ui.button("Load settings…").clicked() {
                self.load_settings_file(&ctx);
            }
            ui.separator();
            if self.worker.busy() {
                ui.spinner();
            }
            if let Some(s) = &self.stats {
                let size = s.fit.size;
                ui.label(format!("{:.0} × {:.0} × {:.0} mm", size.x, size.y, size.z));
                ui.separator();
                ui.label(format!(
                    "{:.0} cm³ concrete ({:.1} kg)",
                    s.volume_cm3,
                    s.volume_cm3 * 2.4 / 1000.0
                ));
                ui.separator();
                if s.fit.fits {
                    ui.colored_label(
                        Color32::from_rgb(40, 140, 60),
                        format!("✔ fits {}", self.s.params.printer.name),
                    );
                } else {
                    ui.colored_label(
                        Color32::from_rgb(200, 40, 40),
                        format!("✖ too big for {}", self.s.params.printer.name),
                    );
                }
                if s.steady < 5.0 {
                    ui.separator();
                    ui.colored_label(Color32::from_rgb(200, 40, 40), "✖ may tip over")
                        .on_hover_text(
                            "The weight on top would sit too close to the edge of the base. \
                             Move or tilt the top less, or widen the base.",
                        );
                }
                if s.pieces > 1 {
                    ui.separator();
                    ui.colored_label(
                        Color32::from_rgb(200, 40, 40),
                        format!("✖ {} separate pieces", s.pieces),
                    )
                    .on_hover_text(
                        "Some parts aren't connected (voids or cracks can cut them off)",
                    );
                }
                ui.separator();
                ui.weak(format!(
                    "{} tris, {:.2}s",
                    s.triangles,
                    self.took.as_secs_f32()
                ));
            }
            if let Some(shown) = &self.shown
                && (shown.seed != self.s.params.seed || !same_shape(shown, &self.s.params))
            {
                ui.separator();
                ui.colored_label(
                    Color32::from_rgb(190, 120, 0),
                    "settings changed: press Regenerate",
                );
            }
        });
        if let Some((m, err)) = &self.message {
            let c = if *err {
                Color32::from_rgb(200, 40, 40)
            } else {
                ui.visuals().text_color()
            };
            ui.colored_label(c, m);
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui, frame: &eframe::Frame) {
        let Some(rs) = frame.wgpu_render_state() else {
            return;
        };
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());

        // Camera controls: left-drag orbit, right/middle-drag or shift-drag pan,
        // scroll or pinch to zoom, double-click to frame the shape.
        let shift = ui.input(|i| i.modifiers.shift);
        let d = resp.drag_delta();
        if d != egui::Vec2::ZERO {
            if resp.dragged_by(egui::PointerButton::Primary) && !shift {
                self.camera.orbit(d.x, d.y);
            } else {
                self.camera.pan(d.x, d.y, rect.height());
            }
            self.redraw = true;
        }
        if resp.hovered() {
            let (scroll, zoom) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            if scroll != 0.0 || zoom != 1.0 {
                self.camera.zoom((-scroll * 0.002).exp() / zoom);
                self.redraw = true;
            }
        }
        if resp.double_clicked()
            && let Some(s) = &self.stats
        {
            self.camera.frame(&s.bounds);
            self.redraw = true;
        }

        let ppp = ui.ctx().pixels_per_point();
        let px = [
            (rect.width() * ppp).round() as u32,
            (rect.height() * ppp).round() as u32,
        ];
        if self.redraw || self.texture.is_none() {
            let recreated = self
                .renderer
                .render(&rs.device, &rs.queue, &self.camera, px);
            if let Some(view) = self.renderer.color_view() {
                let mut r = rs.renderer.write();
                match self.texture {
                    Some(id) if recreated => r.update_egui_texture_from_wgpu_texture(
                        &rs.device,
                        view,
                        wgpu::FilterMode::Linear,
                        id,
                    ),
                    None => {
                        self.texture = Some(r.register_native_texture(
                            &rs.device,
                            view,
                            wgpu::FilterMode::Linear,
                        ))
                    }
                    _ => {}
                }
            }
            self.redraw = false;
        }
        if let Some(id) = self.texture {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            ui.painter().image(id, rect, uv, Color32::WHITE);
        }
        ui.painter().text(
            rect.left_bottom() + egui::vec2(10.0, -10.0),
            egui::Align2::LEFT_BOTTOM,
            "drag: orbit   shift/right-drag: pan   scroll: zoom   double-click: frame",
            egui::FontId::proportional(12.0),
            Color32::from_white_alpha(170),
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(rs) = frame.wgpu_render_state() {
            let device = rs.device.clone();
            self.handle_results(&ctx, &device);
        }
        // Keyboard shortcuts when no text field has focus.
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.new_shape(&ctx);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::B)) {
                self.random_shape(&ctx);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::R)) {
                self.start_preview(&ctx);
            }
        }

        egui::Panel::left("params")
            .default_size(340.0)
            .min_size(300.0)
            .max_size(520.0)
            .show(ui, |ui| self.side_panel(ui));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.add_space(4.0);
            self.bottom_bar(ui);
            ui.add_space(4.0);
        });
        egui::CentralPanel::no_frame().show(ui, |ui| self.viewport(ui, frame));
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self.s);
    }
}

/// Same parameters apart from preview resolution.
fn same_shape(a: &Params, b: &Params) -> bool {
    let mut a = a.clone();
    a.resolution = b.resolution;
    a == *b
}

pub(crate) fn random_seed() -> u64 {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    stg_core::rng::Rng::new(t).next_u64() % 1_000_000
}
