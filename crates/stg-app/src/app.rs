//! The window: parameters on the left, the 3D view on the right.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, RichText};
use eframe::wgpu;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use stg_core::Params;
use stg_core::generator::{Brutalist, Lattice, Pattern, Stats, Strands, Style, Tendrils};
use stg_core::mould::Mould;
use stg_core::section::{Profile, Section};
use stg_core::weathering::Weathering;

use crate::viewport::{Camera, Renderer};
use crate::worker::{Outcome, Worker};

const STORAGE_KEY: &str = "stg-settings";

/// What's remembered between launches.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    params: Params,
    /// Voxel size used for the live preview, mm.
    preview_resolution: f32,
    /// Voxel size used when exporting, mm.
    export_resolution: f32,
    /// Regenerate automatically whenever a parameter changes.
    auto_update: bool,
    last_folder: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            params: Params::default(),
            preview_resolution: 1.5,
            export_resolution: 0.5,
            auto_update: true,
            last_folder: None,
        }
    }
}

pub struct App {
    s: Settings,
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
    first_mesh: bool,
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
            worker: Worker::new(),
            renderer,
            camera: Camera::default(),
            texture: None,
            redraw: true,
            shown: None,
            stats: None,
            took: Duration::ZERO,
            pending: false,
            first_mesh: true,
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

    fn handle_results(&mut self, ctx: &egui::Context, device: &wgpu::Device) {
        for o in self.worker.poll() {
            match o {
                Outcome::Preview {
                    job,
                    params,
                    result,
                    took,
                } => match result {
                    Ok(g) if job == self.worker.latest => {
                        self.renderer.set_mesh(device, &g.mesh);
                        let fit = g.stats.fit;
                        self.renderer
                            .set_build_volume(device, fit.build_volume, fit.fits);
                        if self.first_mesh {
                            self.camera.frame(&g.stats.bounds);
                            self.first_mesh = false;
                        }
                        self.stats = Some(g.stats);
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

        ui.add_space(6.0);
        ui.heading("Structure Topology Generator");
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            let big = egui::vec2(140.0, 32.0);
            if ui
                .add_sized(
                    big,
                    egui::Button::new(RichText::new("🎲  New shape").strong()),
                )
                .on_hover_text("Random seed (Space)")
                .clicked()
            {
                self.new_shape(&ctx);
            }
            if ui
                .add_sized(big, egui::Button::new("⟳  Regenerate"))
                .on_hover_text("Same seed (R)")
                .clicked()
            {
                self.start_preview(&ctx);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Seed");
            changed |= ui
                .add(egui::DragValue::new(&mut self.s.params.seed).speed(0.2))
                .changed();
            if ui
                .small_button("◀")
                .on_hover_text("Previous seed")
                .clicked()
            {
                self.s.params.seed = self.s.params.seed.saturating_sub(1);
                changed = true;
            }
            if ui.small_button("▶").on_hover_text("Next seed").clicked() {
                self.s.params.seed = self.s.params.seed.wrapping_add(1);
                changed = true;
            }
            ui.checkbox(&mut self.s.auto_update, "Live")
                .on_hover_text("Regenerate whenever a setting changes");
        });
        ui.separator();

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let p = &mut self.s.params;
                egui::CollapsingHeader::new("Overall")
                    .default_open(true)
                    .show(ui, |ui| {
                        changed |= ui
                            .add(egui::Slider::new(&mut p.height, 30.0..=256.0).text("height (mm)"))
                            .changed();
                    });
                egui::CollapsingHeader::new("Bottom plate")
                    .default_open(true)
                    .show(ui, |ui| {
                        changed |= section_ui(ui, "bottom", &mut p.bottom);
                    });
                egui::CollapsingHeader::new("Top plate")
                    .default_open(true)
                    .show(ui, |ui| {
                        changed |= section_ui(ui, "top", &mut p.top);
                        if ui.small_button("Copy bottom plate shape").clicked() {
                            p.top.profile = p.bottom.profile.clone();
                            changed = true;
                        }
                    });
                egui::CollapsingHeader::new("Form")
                    .default_open(true)
                    .show(ui, |ui| {
                        changed |= style_ui(ui, &mut p.style);
                    });
                egui::CollapsingHeader::new("Mould")
                    .default_open(true)
                    .show(ui, |ui| {
                        changed |= mould_ui(ui, &mut p.mould);
                    });
                egui::CollapsingHeader::new("Weathering")
                    .default_open(false)
                    .show(ui, |ui| {
                        changed |= weathering_ui(ui, &mut p.weathering);
                    });
                egui::CollapsingHeader::new("Quality")
                    .default_open(false)
                    .show(ui, |ui| {
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut self.s.preview_resolution, 0.5..=4.0)
                                    .text("preview voxel (mm)"),
                            )
                            .on_hover_text("Bigger is faster but blockier")
                            .changed();
                        ui.add(
                            egui::Slider::new(&mut self.s.export_resolution, 0.25..=2.0)
                                .text("export voxel (mm)"),
                        )
                        .on_hover_text("0.5 mm is plenty for a 0.4 mm nozzle");
                        changed |= ui
                            .checkbox(&mut p.sharp_edges, "sharp edges")
                            .on_hover_text("Keep hard edges crisp (best for brutalist)")
                            .changed();
                    });
                ui.add_space(8.0);
                if ui.button("Reset all settings").clicked() {
                    *p = Params::default();
                    changed = true;
                }
            });

        if changed && self.s.auto_update {
            self.start_preview(&ctx);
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
                    s.concrete_cm3,
                    s.concrete_cm3 * 2.4 / 1000.0
                ));
                if self.shown.as_ref().is_some_and(|p| p.mould.enabled) {
                    ui.separator();
                    ui.label(format!("mould ≈ {:.0} g PLA", s.volume_cm3 * 1.24));
                }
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
            if ctx.input(|i| i.key_pressed(egui::Key::R)) {
                self.start_preview(&ctx);
            }
        }

        egui::Panel::left("params")
            .default_size(330.0)
            .min_size(280.0)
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

fn random_seed() -> u64 {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    stg_core::rng::Rng::new(t).next_u64() % 1_000_000
}

fn section_ui(ui: &mut egui::Ui, id: &str, s: &mut Section) -> bool {
    let mut changed = false;
    let kind = match s.profile {
        Profile::Circle { .. } => "Circle",
        Profile::Rect { .. } => "Rectangle",
        Profile::Polygon { .. } => "Polygon",
    };
    let r = s.profile.inradius();
    egui::ComboBox::from_id_salt(format!("{id}-shape"))
        .selected_text(kind)
        .show_ui(ui, |ui| {
            let options = [
                ("Circle", Profile::Circle { radius: r }),
                (
                    "Rectangle",
                    Profile::Rect {
                        width: 2.0 * r,
                        depth: 2.0 * r,
                        corner_radius: 5.0,
                    },
                ),
                (
                    "Polygon",
                    Profile::Polygon {
                        sides: 6,
                        radius: r / (std::f32::consts::PI / 6.0).cos(),
                    },
                ),
            ];
            for (name, p) in options {
                if ui.selectable_label(kind == name, name).clicked() && kind != name {
                    s.profile = p;
                    changed = true;
                }
            }
        });
    match &mut s.profile {
        Profile::Circle { radius } => {
            changed |= ui
                .add(egui::Slider::new(radius, 10.0..=128.0).text("radius"))
                .changed();
        }
        Profile::Rect {
            width,
            depth,
            corner_radius,
        } => {
            changed |= ui
                .add(egui::Slider::new(width, 20.0..=256.0).text("width"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(depth, 20.0..=256.0).text("depth"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(corner_radius, 0.0..=60.0).text("corner radius"))
                .changed();
        }
        Profile::Polygon { sides, radius } => {
            changed |= ui
                .add(egui::Slider::new(sides, 3..=12).text("sides"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(radius, 10.0..=128.0).text("radius"))
                .changed();
        }
    }
    changed |= ui
        .add(egui::Slider::new(&mut s.thickness, 2.0..=40.0).text("thickness"))
        .changed();
    changed |= ui
        .add(egui::Slider::new(&mut s.rotation_deg, -180.0..=180.0).text("rotation (°)"))
        .changed();
    ui.horizontal(|ui| {
        ui.label("offset");
        changed |= ui
            .add(
                egui::DragValue::new(&mut s.offset[0])
                    .speed(0.5)
                    .prefix("x ")
                    .suffix(" mm"),
            )
            .changed();
        changed |= ui
            .add(
                egui::DragValue::new(&mut s.offset[1])
                    .speed(0.5)
                    .prefix("y ")
                    .suffix(" mm"),
            )
            .changed();
    });
    changed
}

fn style_ui(ui: &mut egui::Ui, style: &mut Style) -> bool {
    let mut changed = false;
    let current = style.name();
    egui::ComboBox::from_id_salt("style")
        .selected_text(current)
        .show_ui(ui, |ui| {
            let options = [
                Style::Strands(Strands::default()),
                Style::Tendrils(Tendrils::default()),
                Style::Brutalist(Brutalist::default()),
                Style::Lattice(Lattice::default()),
            ];
            for o in options {
                let name = o.name();
                if ui.selectable_label(current == name, name).clicked() && current != name {
                    *style = o;
                    changed = true;
                }
            }
        });
    changed |= match style {
        Style::Strands(s) => strands_ui(ui, s),
        Style::Tendrils(t) => tendrils_ui(ui, t),
        Style::Brutalist(b) => brutalist_ui(ui, b),
        Style::Lattice(l) => lattice_ui(ui, l),
    };
    changed
}

fn tendrils_ui(ui: &mut egui::Ui, t: &mut Tendrils) -> bool {
    let mut c = false;
    let mut slider = |ui: &mut egui::Ui,
                      v: &mut f32,
                      r: std::ops::RangeInclusive<f32>,
                      label: &str,
                      tip: &str| {
        let resp = ui.add(egui::Slider::new(v, r).text(label));
        c |= if tip.is_empty() {
            resp
        } else {
            resp.on_hover_text(tip)
        }
        .changed();
    };
    slider(
        ui,
        &mut t.radius_bottom,
        2.0..=30.0,
        "stem thickness at bottom",
        "",
    );
    slider(
        ui,
        &mut t.radius_top,
        2.0..=30.0,
        "stem thickness at top",
        "",
    );
    slider(
        ui,
        &mut t.wander,
        0.0..=80.0,
        "wander",
        "How far stems bow sideways",
    );
    slider(ui, &mut t.wiggle, 0.0..=20.0, "wiggle", "");
    slider(ui, &mut t.twist_deg, -360.0..=360.0, "twist (°)", "");
    slider(ui, &mut t.branch_length, 5.0..=80.0, "branch length", "");
    slider(
        ui,
        &mut t.branch_ratio,
        0.2..=1.0,
        "branch thickness",
        "Relative to the stem",
    );
    slider(
        ui,
        &mut t.rise,
        -1.0..=1.0,
        "branch rise",
        "-1 droops, 0 level, 1 reaches up",
    );
    slider(ui, &mut t.curl, 0.0..=2.5, "curl (turns)", "");
    slider(ui, &mut t.curl_size, 3.0..=30.0, "curl size", "");
    slider(
        ui,
        &mut t.min_radius,
        1.0..=6.0,
        "thinnest tip",
        "Keep 2.5 mm or more so concrete fills it",
    );
    slider(
        ui,
        &mut t.blend,
        0.0..=30.0,
        "blend",
        "Fillet where parts meet",
    );
    slider(
        ui,
        &mut t.spread,
        0.0..=1.0,
        "spread",
        "0 = centre, 1 = plate edge",
    );
    c |= ui
        .add(egui::Slider::new(&mut t.stems, 1..=16).text("stems"))
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut t.branches, 0..=10).text("branches per stem"))
        .changed();
    c
}

fn brutalist_ui(ui: &mut egui::Ui, b: &mut Brutalist) -> bool {
    let mut c = false;
    c |= ui
        .add(egui::Slider::new(&mut b.levels, 0..=8).text("levels"))
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut b.piers, 0..=12).text("piers per level"))
        .changed();
    let mut slider = |ui: &mut egui::Ui,
                      v: &mut f32,
                      r: std::ops::RangeInclusive<f32>,
                      label: &str,
                      tip: &str| {
        let resp = ui.add(egui::Slider::new(v, r).text(label));
        c |= if tip.is_empty() {
            resp
        } else {
            resp.on_hover_text(tip)
        }
        .changed();
    };
    slider(ui, &mut b.pier_size, 4.0..=80.0, "pier size", "");
    slider(
        ui,
        &mut b.fins,
        0.0..=1.0,
        "fins",
        "Chance a pier becomes a long wall",
    );
    slider(ui, &mut b.slab_thickness, 2.0..=40.0, "slab thickness", "");
    slider(
        ui,
        &mut b.slab_scale,
        0.3..=1.5,
        "slab size",
        "Relative to the plates",
    );
    slider(
        ui,
        &mut b.shift,
        0.0..=60.0,
        "shift",
        "Random sideways offset per slab (cantilevers)",
    );
    slider(
        ui,
        &mut b.rotation_step,
        -45.0..=45.0,
        "rotation per level (°)",
        "",
    );
    slider(
        ui,
        &mut b.rotation_jitter,
        0.0..=45.0,
        "rotation jitter (°)",
        "",
    );
    slider(
        ui,
        &mut b.core,
        0.0..=150.0,
        "core width",
        "Solid central column; 0 = none",
    );
    slider(
        ui,
        &mut b.chamfer,
        0.0..=10.0,
        "chamfer",
        "Bevel on every edge",
    );
    slider(ui, &mut b.blend, 0.0..=20.0, "blend", "0 = hard joints");
    c |= ui
        .add(egui::Slider::new(&mut b.voids, 0..=8).text("voids"))
        .on_hover_text("Openings punched through")
        .changed();
    c
}

fn lattice_ui(ui: &mut egui::Ui, l: &mut Lattice) -> bool {
    let mut c = false;
    egui::ComboBox::from_id_salt("lattice-pattern")
        .selected_text(l.pattern.name())
        .show_ui(ui, |ui| {
            for p in Pattern::ALL {
                let tip = match p {
                    Pattern::Cross => "An X through every cell; lets air out when casting",
                    Pattern::Diamond => "Open and airy, four bars per joint",
                    Pattern::Octet => "Triangles everywhere: stiffest and densest",
                    Pattern::Cubic => "Upright posts and level beams",
                    Pattern::Gyroid => "One smooth, continuously curving sheet",
                    Pattern::Schwarz => "Rounded chambers joined by round openings",
                };
                let resp = ui
                    .selectable_label(l.pattern == p, p.name())
                    .on_hover_text(tip);
                if resp.clicked() && l.pattern != p {
                    // Patterns differ a lot in how busy a cell is, so
                    // start each at a size that suits it.
                    l.pattern = p;
                    (l.cell, l.cell_height) = p.suggested_cell();
                    c = true;
                }
            }
        });
    let mut slider = |ui: &mut egui::Ui,
                      v: &mut f32,
                      r: std::ops::RangeInclusive<f32>,
                      label: &str,
                      tip: &str| {
        let resp = ui.add(egui::Slider::new(v, r).text(label));
        c |= if tip.is_empty() {
            resp
        } else {
            resp.on_hover_text(tip)
        }
        .changed();
    };
    slider(ui, &mut l.cell, 12.0..=100.0, "cell width", "");
    slider(
        ui,
        &mut l.cell_height,
        12.0..=120.0,
        "cell height",
        "Taller than wide makes steeper bars, which print and fill better",
    );
    let tip = "Bar diameter or sheet thickness; keep 6 mm or more so concrete fills it";
    slider(
        ui,
        &mut l.thickness_bottom,
        2.0..=30.0,
        "thickness at bottom",
        tip,
    );
    slider(
        ui,
        &mut l.thickness_top,
        2.0..=30.0,
        "thickness at top",
        tip,
    );
    slider(
        ui,
        &mut l.irregularity,
        0.0..=1.0,
        "irregularity",
        "0 = perfectly regular; the seed changes how cells are distorted",
    );
    slider(
        ui,
        &mut l.waist,
        -0.5..=0.7,
        "waist",
        "Narrows the middle; negative bulges it out",
    );
    slider(ui, &mut l.twist_deg, -180.0..=180.0, "twist (°)", "");
    slider(
        ui,
        &mut l.blend,
        0.0..=15.0,
        "blend",
        "Fillet where parts meet",
    );
    c
}

fn mould_ui(ui: &mut egui::Ui, m: &mut Mould) -> bool {
    let mut c = ui
        .checkbox(&mut m.enabled, RichText::new("Show and export the mould").strong())
        .on_hover_text("A thin break-away shell, open at the bottom plate's underside, turned over for printing")
        .changed();
    ui.add_enabled_ui(m.enabled, |ui| {
        let mut slider = |ui: &mut egui::Ui,
                          v: &mut f32,
                          r: std::ops::RangeInclusive<f32>,
                          label: &str,
                          tip: &str| {
            let resp = ui.add(egui::Slider::new(v, r).text(label));
            c |= if tip.is_empty() {
                resp
            } else {
                resp.on_hover_text(tip)
            }
            .changed();
        };
        slider(
            ui,
            &mut m.wall,
            0.8..=4.0,
            "wall (mm)",
            "1.6 mm = four 0.4 mm perimeters",
        );
        slider(
            ui,
            &mut m.rim,
            0.0..=20.0,
            "rim (mm)",
            "Stiffening lip around the opening; 0 = none",
        );
        slider(ui, &mut m.rim_thickness, 1.0..=10.0, "rim thickness", "");
        slider(
            ui,
            &mut m.score_depth,
            0.0..=0.8,
            "score depth",
            "Fraction of the wall the grooves cut",
        );
        slider(ui, &mut m.score_width, 1.0..=4.0, "score width", "");
        c |= ui
            .add(egui::Slider::new(&mut m.score_lines, 0..=6).text("score lines"))
            .on_hover_text("Grooves on the outside that make the shell easier to break off")
            .changed();
    });
    c
}

fn weathering_ui(ui: &mut egui::Ui, w: &mut Weathering) -> bool {
    let mut c = false;
    let mut slider = |ui: &mut egui::Ui,
                      v: &mut f32,
                      r: std::ops::RangeInclusive<f32>,
                      label: &str,
                      tip: &str| {
        let resp = ui.add(egui::Slider::new(v, r).text(label));
        c |= if tip.is_empty() {
            resp
        } else {
            resp.on_hover_text(tip)
        }
        .changed();
    };
    slider(ui, &mut w.erosion, 0.0..=6.0, "erosion depth", "0 = off");
    slider(
        ui,
        &mut w.erosion_scale,
        3.0..=60.0,
        "erosion size",
        "Small = gritty, large = melted",
    );
    slider(ui, &mut w.pitting, 0.0..=5.0, "pit size", "0 = off");
    slider(ui, &mut w.pit_density, 0.0..=1.0, "pit density", "");
    slider(ui, &mut w.cracks, 0.0..=8.0, "crack depth", "0 = off");
    slider(
        ui,
        &mut w.crack_width,
        0.5..=5.0,
        "crack width",
        "Below ~1 mm needs a fine export voxel",
    );
    slider(ui, &mut w.crack_scale, 10.0..=150.0, "crack spacing", "");
    c |= ui
        .checkbox(&mut w.protect_faces, "keep top and bottom faces flat")
        .changed();
    if ui.small_button("Preset: aged").clicked() {
        *w = Weathering {
            erosion: 1.5,
            pitting: 1.2,
            pit_density: 0.25,
            cracks: 1.5,
            crack_width: 1.5,
            ..Default::default()
        };
        c = true;
    }
    if ui.small_button("Preset: ruin").clicked() {
        *w = Weathering {
            erosion: 3.5,
            erosion_scale: 18.0,
            pitting: 2.0,
            pit_density: 0.4,
            cracks: 3.5,
            crack_width: 2.0,
            ..Default::default()
        };
        c = true;
    }
    if ui.small_button("Off").clicked() {
        *w = Weathering::default();
        c = true;
    }
    c
}

fn strands_ui(ui: &mut egui::Ui, s: &mut Strands) -> bool {
    let mut c = false;
    c |= ui
        .add(egui::Slider::new(&mut s.count, 1..=24).text("count"))
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.radius_bottom, 1.0..=30.0).text("thickness at bottom"))
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.radius_top, 1.0..=30.0).text("thickness at top"))
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.wander, 0.0..=80.0).text("wander"))
        .on_hover_text("How far strands bow sideways")
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.wiggle, 0.0..=20.0).text("wiggle"))
        .on_hover_text("Smaller waves along each strand")
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.twist_deg, -360.0..=360.0).text("twist (°)"))
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.blend, 0.0..=40.0).text("blend"))
        .on_hover_text("Fillet size where strands meet")
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.spread, 0.0..=1.0).text("spread"))
        .on_hover_text("0 = attach at the centre, 1 = at the edge")
        .changed();
    c |= ui
        .add(egui::Slider::new(&mut s.segments, 4..=64).text("smoothness"))
        .changed();
    c
}
