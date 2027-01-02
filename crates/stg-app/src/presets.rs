//! Presets: ready-made settings that come with the app, and the user's own.
//!
//! Your own presets are plain settings files in a folder the app keeps, so they
//! also work with "Load settings" and the command line. The file name is the
//! preset's name.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::{fs, thread};

use eframe::egui::{self, Color32};
use stg_core::{Params, generate, picture};

use crate::panel::primary_button;
use crate::simple::{heading, same_kind};

/// Name and settings of each ready-made preset.
const BUILT_IN: [(&str, &str); 21] = [
    ("Sinew cradle", include_str!("../presets/sinew-cradle.toml")),
    ("Shard crown", include_str!("../presets/shard-crown.toml")),
    ("Melted wax", include_str!("../presets/melted-wax.toml")),
    ("Swept blades", include_str!("../presets/swept-blades.toml")),
    ("Ribbed wave", include_str!("../presets/ribbed-wave.toml")),
    (
        "Strata into ribs",
        include_str!("../presets/strata-into-ribs.toml"),
    ),
    (
        "Leaning ribbon",
        include_str!("../presets/leaning-ribbon.toml"),
    ),
    ("Tall strands", include_str!("../presets/tall-strands.toml")),
    ("Bone foam", include_str!("../presets/bone-foam.toml")),
    ("Gyroid twist", include_str!("../presets/gyroid-twist.toml")),
    ("Basalt cliff", include_str!("../presets/basalt-cliff.toml")),
    ("Folded paper", include_str!("../presets/folded-paper.toml")),
    (
        "Split monolith",
        include_str!("../presets/split-monolith.toml"),
    ),
    (
        "Stacked slabs",
        include_str!("../presets/stacked-slabs.toml"),
    ),
    ("Ruin", include_str!("../presets/ruin.toml")),
    (
        "Twin ribbons",
        include_str!("../presets/headphones-ribbons.toml"),
    ),
    ("Trunk", include_str!("../presets/headphones-trunk.toml")),
    (
        "Hourglass",
        include_str!("../presets/headphones-hourglass.toml"),
    ),
    (
        "Lattice mast",
        include_str!("../presets/headphones-lattice.toml"),
    ),
    (
        "Block tower",
        include_str!("../presets/headphones-tower.toml"),
    ),
    ("Draped", include_str!("../presets/headphones-draped.toml")),
];

/// Pictures of the ready-made ones, below each other in the same order, as
/// drawing them takes seconds. The `preset_pictures` example makes this file.
const PICTURES: &[u8] = include_bytes!("../presets/pictures.png");

/// The ready-made ones offered as starting points in simple mode, each of a
/// different kind: first for speaker stands, then for headphone stands.
const LOOKS: [&str; 14] = [
    "Sinew cradle",
    "Melted wax",
    "Swept blades",
    "Bone foam",
    "Gyroid twist",
    "Folded paper",
    "Basalt cliff",
    "Stacked slabs",
    "Twin ribbons",
    "Trunk",
    "Hourglass",
    "Lattice mast",
    "Block tower",
    "Draped",
];

/// Pixels along each side of a card's picture; enough for a sharp card on a
/// high-density screen.
const PICTURE_SIZE: usize = 220;
/// Voxel size for the pictures, mm. Coarse, so that a page of them is quick.
const PICTURE_VOXEL: f32 = 2.0;
/// Longest name, in characters. Keeps file names well within every limit.
const MAX_NAME: usize = 60;
const COLUMNS: usize = 3;
const LOOK_COLUMNS: usize = 4;

struct Preset {
    name: String,
    params: Params,
    /// The file, for one of the user's own.
    path: Option<PathBuf>,
    picture: Option<egui::TextureHandle>,
}

/// What the user did in the presets view.
pub enum Action {
    Apply(Params),
    Undo,
    Say(String, bool),
}

pub struct Presets {
    pub open: bool,
    built_in: Vec<Preset>,
    mine: Vec<Preset>,
    /// Files in the folder that aren't settings, and why.
    unreadable: Vec<(String, String)>,
    /// Where the user's own are kept; `None` if the system has no such place.
    folder: Option<PathBuf>,
    /// What's typed as the name for a new preset.
    name: String,
    /// One of the user's own that's about to be deleted.
    deleting: Option<PathBuf>,
    /// Whether the pictures and the folder have been loaded yet.
    loaded: bool,
    tx: Sender<(Params, egui::ColorImage)>,
    rx: Receiver<(Params, egui::ColorImage)>,
}

impl Presets {
    pub fn new(folder: Option<PathBuf>) -> Self {
        let (tx, rx) = channel();
        Self {
            open: false,
            built_in: built_in(),
            mine: Vec::new(),
            unreadable: Vec::new(),
            folder,
            name: String::new(),
            deleting: None,
            loaded: false,
            tx,
            rx,
        }
    }

    /// Reads the user's folder again, keeping pictures that are still right.
    fn reload(&mut self) -> Result<(), String> {
        let old = std::mem::take(&mut self.mine);
        self.unreadable.clear();
        let Some(folder) = &self.folder else {
            return Ok(());
        };
        for (name, path) in files(folder)? {
            match read(&path) {
                Ok(params) => {
                    let same = old.iter().find(|p| p.params == params);
                    self.mine.push(Preset {
                        picture: same.and_then(|p| p.picture.clone()),
                        name,
                        params,
                        path: Some(path),
                    });
                }
                Err(e) => self.unreadable.push((name, e)),
            }
        }
        Ok(())
    }

    /// Gets the missing pictures on a separate thread: the ready-made ones from
    /// the app itself, then the user's own by drawing them one after another.
    fn draw_pictures(&self, ctx: &egui::Context) {
        let missing = |presets: &[Preset]| -> Vec<Params> {
            let missing = presets.iter().filter(|p| p.picture.is_none());
            missing.map(|p| p.params.clone()).collect()
        };
        let mine = missing(&self.mine);
        let load = self.built_in.iter().any(|p| p.picture.is_none());
        let built_in: Vec<Params> = self.built_in.iter().map(|p| p.params.clone()).collect();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        thread::spawn(move || {
            if load {
                for (params, rgb) in built_in.into_iter().zip(pictures()) {
                    let image = egui::ColorImage::from_rgb([PICTURE_SIZE; 2], &rgb);
                    if tx.send((params, image)).is_err() {
                        return; // the app is closing
                    }
                }
                ctx.request_repaint();
            }
            if mine.is_empty() {
                return;
            }
            // Leaves most of the processor to the shape that's being made.
            let cores = thread::available_parallelism().map_or(1, |n| n.get());
            let few = rayon::ThreadPoolBuilder::new()
                .num_threads((cores / 4).max(1))
                .build();
            let Ok(few) = few else {
                return;
            };
            for params in mine {
                // Without a picture, the card still has its name.
                let drawn = catch_unwind(AssertUnwindSafe(|| few.install(|| draw(&params))));
                let Ok(Ok(rgb)) = drawn else {
                    continue;
                };
                let image = egui::ColorImage::from_rgb([PICTURE_SIZE; 2], &rgb);
                if tx.send((params, image)).is_err() {
                    return; // the app is closing
                }
                ctx.request_repaint();
            }
        });
    }

    fn collect_pictures(&mut self, ctx: &egui::Context) {
        for (params, image) in self.rx.try_iter() {
            let texture = ctx.load_texture("preset", image, egui::TextureOptions::LINEAR);
            for p in self.mine.iter_mut().chain(&mut self.built_in) {
                if p.params == params {
                    p.picture = Some(texture.clone());
                }
            }
        }
    }

    /// Saves settings under the typed name, replacing any preset that has it.
    fn save(&mut self, params: &Params) -> Result<String, String> {
        let name = file_name(&self.name).ok_or("type a name for the preset first")?;
        params.validate()?;
        let folder = self
            .folder
            .as_ref()
            .ok_or("there's no folder to keep presets in")?;
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        // Finds the old file even if the capitals differ.
        let path = files(folder)?
            .into_iter()
            .find(|(n, _)| same_name(n, &name))
            .map(|(_, path)| path)
            .unwrap_or_else(|| folder.join(format!("{name}.toml")));
        let text = toml::to_string_pretty(params).map_err(|e| e.to_string())?;
        // Written beside it first, so a full disk can't ruin the old one.
        let part = path.with_extension("part");
        fs::write(&part, text)
            .and_then(|()| fs::rename(&part, &path))
            .map_err(|e| e.to_string())?;
        self.name.clear();
        self.reload()?;
        Ok(name)
    }

    /// Loads the user's own and starts on the pictures, the first time.
    fn prepare(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut action = None;
        if !self.loaded {
            self.loaded = true;
            if let Err(e) = self.reload() {
                action = Some(Action::Say(
                    format!("Couldn't read your presets: {e}"),
                    true,
                ));
            }
            self.draw_pictures(ctx);
        }
        self.collect_pictures(ctx);
        action
    }

    /// The starting points for simple mode, for the kind of stand being made.
    /// They leave the plates alone, and
    /// the outline stays on the one in use while its sliders are moved.
    pub fn looks_ui(&mut self, ui: &mut egui::Ui, current: &Params) -> Option<Action> {
        let mut action = self.prepare(ui.ctx());
        heading(ui, "Start from");
        let fitted = |p: &Preset| Params {
            // The column and rest are part of the look.
            headphones: p.params.headphones.clone(),
            ..fit(&p.params, current, true)
        };
        let headphones = current.headphones.is_some();
        let looks = self
            .looks()
            .filter(|p| p.params.headphones.is_some() == headphones);
        let on = |p: &Params| same_kind(p, current);
        if let Some(Click::Pick(p)) = cards(ui, looks, LOOK_COLUMNS, on, fitted) {
            action = Some(Action::Apply(p));
        }
        action
    }

    fn looks(&self) -> impl Iterator<Item = &Preset> {
        LOOKS
            .iter()
            .filter_map(|name| self.built_in.iter().find(|p| p.name == *name))
    }

    /// The starting point that `current` is a version of, if any.
    pub fn look_of(&self, current: &Params) -> Option<&Params> {
        self.looks()
            .map(|p| &p.params)
            .find(|p| same_kind(p, current))
    }

    /// The whole view. `keep_plates` leaves the user's own plates in place when
    /// a preset is picked.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        current: &Params,
        keep_plates: &mut bool,
        can_undo: bool,
    ) -> Option<Action> {
        let mut action = self.prepare(ui.ctx());

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.checkbox(keep_plates, "Keep my plates").on_hover_text(
                "Take only the style, feet and arms from a preset, and leave the size, shape and \
                 position of both plates as they are now",
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let undo = egui::Button::new("Undo preset");
                if ui
                    .add_enabled(can_undo, undo)
                    .on_hover_text("Back to the settings from before the last preset you picked")
                    .clicked()
                {
                    action = Some(Action::Undo);
                }
            });
        });

        heading(ui, "Your presets");
        if let Some(a) = self.save_row(ui, current) {
            action = Some(a);
        }
        if let Some(a) = self.delete_row(ui) {
            action = Some(a);
        }
        if self.mine.is_empty() && self.unreadable.is_empty() {
            ui.weak("None yet. Name the current settings above to keep them here.");
        }
        let fitted = |p: &Preset| fit(&p.params, current, *keep_plates);
        let on = |p: &Params| p == current;
        match cards(ui, self.mine.iter(), COLUMNS, on, fitted) {
            Some(Click::Pick(p)) => action = Some(Action::Apply(p)),
            Some(Click::Delete(path)) => self.deleting = Some(path),
            None => {}
        }
        for (name, why) in &self.unreadable {
            ui.weak(format!("✖ {name}: can't be read"))
                .on_hover_text(why);
        }

        // Speaker stands come first in the list.
        let split = self
            .built_in
            .partition_point(|p| p.params.headphones.is_none());
        let (speaker, headphone) = self.built_in.split_at(split);
        for (title, presets) in [
            ("Ready-made speaker stands", speaker),
            ("Ready-made headphone stands", headphone),
        ] {
            heading(ui, title);
            if let Some(Click::Pick(p)) = cards(ui, presets.iter(), COLUMNS, on, fitted) {
                action = Some(Action::Apply(p));
            }
        }
        action
    }

    fn save_row(&mut self, ui: &mut egui::Ui, current: &Params) -> Option<Action> {
        let typed = file_name(&self.name);
        let exists = typed
            .as_ref()
            .is_some_and(|n| self.mine.iter().any(|p| same_name(&p.name, n)));
        let mut save = false;
        let size = egui::vec2(ui.available_width(), 26.0);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(size, layout, |ui| {
            let (label, tip) = if exists {
                ("Replace", "You already have a preset with this name")
            } else {
                ("Save", "Keep the current settings and seed as a preset")
            };
            let button = primary_button(ui, label);
            save = ui
                .add_enabled(typed.is_some(), button)
                .on_hover_text(tip)
                .clicked();
            let resp = ui.add_sized(
                ui.available_size(),
                egui::TextEdit::singleline(&mut self.name)
                    .id(egui::Id::unique("preset-name"))
                    .hint_text("Name the current settings…")
                    .char_limit(MAX_NAME)
                    .align(egui::Align2::LEFT_CENTER),
            );
            // Enter saves a new one, but replacing takes the button.
            save |= resp.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && typed.is_some()
                && !exists;
        });
        ui.add_space(4.0);
        if !save {
            return None;
        }
        Some(match self.save(current) {
            Ok(name) => {
                self.draw_pictures(ui.ctx());
                Action::Say(format!("Saved preset “{name}”"), false)
            }
            Err(e) => Action::Say(format!("Couldn't save the preset: {e}"), true),
        })
    }

    /// Asks before deleting, since a deleted preset is gone for good.
    fn delete_row(&mut self, ui: &mut egui::Ui) -> Option<Action> {
        let path = self.deleting.clone()?;
        let Some(preset) = self.mine.iter().find(|p| p.path.as_ref() == Some(&path)) else {
            self.deleting = None;
            return None;
        };
        let name = preset.name.clone();
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Delete “{name}” for good?"));
            if ui.button("Delete").clicked() {
                self.deleting = None;
                let result = fs::remove_file(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|()| self.reload());
                action = Some(match result {
                    Ok(()) => Action::Say(format!("Deleted preset “{name}”"), false),
                    Err(e) => Action::Say(format!("Couldn't delete “{name}”: {e}"), true),
                });
            }
            if ui.button("Keep").clicked() {
                self.deleting = None;
            }
        });
        ui.add_space(4.0);
        action
    }
}

enum Click {
    Pick(Params),
    Delete(PathBuf),
}

/// A grid of pictures with names. Those that are `on` are outlined.
fn cards<'a>(
    ui: &mut egui::Ui,
    presets: impl Iterator<Item = &'a Preset>,
    columns: usize,
    on: impl Fn(&Params) -> bool,
    fitted: impl Fn(&Preset) -> Params,
) -> Option<Click> {
    let mut click = None;
    let gap = 6.0;
    let presets: Vec<_> = presets.collect();
    let side = ((ui.available_width() - gap * (columns - 1) as f32) / columns as f32).floor();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(gap, gap);
        for line in presets.chunks(columns) {
            ui.horizontal_top(|ui| {
                for preset in line {
                    let params = fitted(preset);
                    if let Some(c) = card(ui, preset, side, on(&params)) {
                        click = Some(match c {
                            CardClick::Pick => Click::Pick(params),
                            CardClick::Delete(path) => Click::Delete(path),
                        });
                    }
                }
            });
        }
    });
    click
}

enum CardClick {
    Pick,
    Delete(PathBuf),
}

fn card(ui: &mut egui::Ui, preset: &Preset, side: f32, on: bool) -> Option<CardClick> {
    let mut click = None;
    let name_height = 18.0;
    let size = egui::vec2(side, side + name_height);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let resp = resp.on_hover_text(&preset.name);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, true, on, preset.name.as_str())
    });
    if resp.clicked() {
        click = Some(CardClick::Pick);
    }

    let square = egui::Rect::from_min_size(rect.min, egui::Vec2::splat(side));
    let v = ui.visuals();
    let (paper, text) = (Color32::from_rgb(238, 236, 232), v.text_color());
    let outline = if on {
        egui::Stroke::new(3.0, v.selection.bg_fill)
    } else if resp.hovered() || resp.has_focus() {
        egui::Stroke::new(2.0, v.strong_text_color())
    } else {
        v.widgets.noninteractive.bg_stroke
    };
    let painter = ui.painter();
    painter.rect_filled(square, 4.0, paper);
    if let Some(t) = &preset.picture {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(t.id(), square.shrink(2.0), uv, Color32::WHITE);
    }
    painter.rect_stroke(square, 4.0, outline, egui::StrokeKind::Inside);

    let below = egui::Rect::from_min_max(square.left_bottom(), rect.max);
    let mut job = egui::text::LayoutJob::simple_singleline(
        preset.name.clone(),
        egui::FontId::proportional(12.0),
        text,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(side);
    let galley = painter.layout_job(job);
    let at = below.center() - galley.size() * 0.5;
    painter.galley(at, galley, text);

    if let Some(path) = &preset.path {
        let corner = egui::Rect::from_min_size(
            square.right_top() + egui::vec2(-24.0, 4.0),
            egui::Vec2::splat(20.0),
        );
        if ui
            .put(corner, egui::Button::new("✖").small())
            .on_hover_text("Delete…")
            .clicked()
        {
            click = Some(CardClick::Delete(path.clone()));
        }
    }
    click
}

/// The settings that picking `preset` gives.
fn fit(preset: &Params, current: &Params, keep_plates: bool) -> Params {
    let mut p = Params {
        // These say how it's made rather than what it looks like.
        resolution: current.resolution,
        printer: current.printer.clone(),
        ..preset.clone()
    };
    // Presets for stands give their style to an imported shape.
    if keep_plates || (current.model.is_some() && preset.model.is_none()) {
        p.model = current.model.clone();
    }
    if p.model.is_some() {
        p.headphones = None;
    }
    if keep_plates {
        p.height = current.height;
        p.top_tilt_deg = current.top_tilt_deg;
        // A headphone stand stays one.
        p.headphones = current.headphones.clone();
        if preset.headphones.is_none() {
            p.fit_styles();
        }
        for (plate, mine) in [(&mut p.top, &current.top), (&mut p.bottom, &current.bottom)] {
            let end = plate.end.clone();
            *plate = mine.clone();
            plate.end = end;
        }
    }
    p
}

/// Draws the picture for a card, as rows of RGB bytes.
fn draw(params: &Params) -> Result<Vec<u8>, String> {
    let coarse = Params {
        resolution: PICTURE_VOXEL,
        ..params.clone()
    };
    let g = generate(&coarse)?;
    Ok(picture::render(&g.mesh, PICTURE_SIZE, true))
}

/// The picture of each ready-made preset that comes with the app.
fn pictures() -> Vec<Vec<u8>> {
    let sheet = eframe::icon_data::from_png_bytes(PICTURES).expect("the pictures are a valid PNG");
    let rgb = |rgba: &[u8]| {
        let (pixels, _) = rgba.as_chunks::<4>();
        pixels
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b])
            .collect()
    };
    sheet
        .rgba
        .chunks_exact(PICTURE_SIZE * PICTURE_SIZE * 4)
        .map(rgb)
        .collect()
}

/// Draws the pictures of the ready-made presets again: their width in pixels,
/// and rows of RGB bytes.
pub fn draw_built_in() -> Result<(usize, Vec<u8>), String> {
    let drawn: Result<Vec<_>, _> = built_in().iter().map(|p| draw(&p.params)).collect();
    Ok((PICTURE_SIZE, drawn?.concat()))
}

fn built_in() -> Vec<Preset> {
    BUILT_IN
        .iter()
        .map(|(name, text)| Preset {
            name: name.to_string(),
            params: toml::from_str(text).expect("the built-in presets are valid"),
            path: None,
            picture: None,
        })
        .collect()
}

fn read(path: &Path) -> Result<Params, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let params: Params = toml::from_str(&text).map_err(|e| e.to_string())?;
    params.validate()?;
    Ok(params)
}

/// Name and path of every preset file in a folder, by name. A folder that
/// doesn't exist yet has none.
fn files(folder: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out: Vec<_> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
        })
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), p)))
        .collect();
    out.sort_by_key(|(name, _)| name.to_lowercase());
    Ok(out)
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Makes a typed name safe as a file name on Windows, macOS and Linux.
/// `None` if nothing is left of it.
fn file_name(typed: &str) -> Option<String> {
    let clean: String = typed
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(MAX_NAME)
        .collect();
    let mut name = clean.trim_matches([' ', '.']).to_string();
    // Windows keeps these for devices, whatever comes after a dot.
    let first = name.split('.').next().unwrap_or("").trim().to_uppercase();
    let numbered = |s: &str| {
        first
            .strip_prefix(s)
            .is_some_and(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()))
    };
    if ["CON", "PRN", "AUX", "NUL"].contains(&first.as_str()) || numbered("COM") || numbered("LPT")
    {
        name.insert(0, '_');
    }
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for each test, removed afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("stg-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ready_made_presets_are_sound() {
        let pictures = pictures();
        assert_eq!(pictures.len(), BUILT_IN.len());
        for (p, picture) in built_in().into_iter().zip(pictures) {
            let coarse = Params {
                resolution: PICTURE_VOXEL,
                ..p.params
            };
            let g = generate(&coarse).unwrap();
            let s = g.stats;
            assert!(s.fit.fits, "{} doesn't fit the printer", p.name);
            assert_eq!(s.pieces, 1, "{} is in pieces", p.name);
            assert!(s.steady >= 5.0, "{} may tip over: {}", p.name, s.steady);
            // A few pixels can differ from one kind of computer to another.
            let now = picture::render(&g.mesh, PICTURE_SIZE, true);
            let differs = now
                .iter()
                .zip(&picture)
                .filter(|(a, b)| a.abs_diff(**b) > 24);
            let share = differs.count() as f32 / now.len() as f32;
            assert!(
                share < 0.01,
                "the picture of {} is out of date: run the preset_pictures example",
                p.name
            );
        }
    }

    #[test]
    fn simple_mode_starts_from_different_kinds() {
        let presets = Presets::new(None);
        assert_eq!(presets.looks().count(), LOOKS.len(), "a name is wrong");
        for look in presets.looks() {
            // Or two pictures would be outlined at once.
            assert_eq!(presets.look_of(&look.params), Some(&look.params));
        }
    }

    #[test]
    fn saved_presets_come_back_the_same() {
        let folder = Folder::new("round-trip");
        let mut mine = Presets::new(Some(folder.0.clone()));
        mine.reload().unwrap();
        assert!(mine.mine.is_empty(), "no folder yet");
        for p in built_in() {
            mine.name = p.name.clone();
            mine.save(&p.params).unwrap();
            let saved = mine.mine.iter().find(|m| m.name == p.name).unwrap();
            assert_eq!(saved.params, p.params);
        }
        assert_eq!(mine.mine.len(), BUILT_IN.len());
    }

    #[test]
    fn saving_under_the_same_name_replaces() {
        let folder = Folder::new("replace");
        let mut mine = Presets::new(Some(folder.0.clone()));
        for (name, seed) in [("Desk v1.2", 1), ("desk V1.2", 2), ("Desk v1.3", 3)] {
            mine.name = name.into();
            let p = Params {
                seed,
                ..Default::default()
            };
            mine.save(&p).unwrap();
        }
        let found: Vec<_> = mine
            .mine
            .iter()
            .map(|p| (p.name.as_str(), p.params.seed))
            .collect();
        assert_eq!(found, [("Desk v1.2", 2), ("Desk v1.3", 3)]);
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2, "left-overs");
    }

    #[test]
    fn a_broken_file_does_not_hide_the_others() {
        let folder = Folder::new("broken");
        let mut mine = Presets::new(Some(folder.0.clone()));
        mine.name = "Good".into();
        mine.save(&Params::default()).unwrap();
        fs::write(folder.0.join("Bad.toml"), "height = \"tall\"").unwrap();
        fs::write(folder.0.join("notes.txt"), "not a preset").unwrap();
        mine.reload().unwrap();
        assert_eq!(mine.mine.len(), 1);
        assert_eq!(mine.unreadable.len(), 1);
        assert_eq!(mine.unreadable[0].0, "Bad");
    }

    #[test]
    fn names_are_safe_file_names() {
        let name = |s| file_name(s).unwrap_or_default();
        assert_eq!(name("  Desk stand  "), "Desk stand");
        assert_eq!(name("a/b\\c: 50%?"), "a-b-c- 50%-");
        assert_eq!(name("../../etc"), "-..-etc");
        assert_eq!(name("Béton brut"), "Béton brut");
        assert_eq!(name("con"), "_con");
        assert_eq!(name("COM1.old"), "_COM1.old");
        assert_eq!(name("Comet"), "Comet");
        assert_eq!(name(&"x".repeat(300)).len(), MAX_NAME);
        assert_eq!(file_name(" .. "), None);
    }

    #[test]
    fn keeping_plates_takes_the_rest_from_the_preset() {
        let mut current = Params::default();
        current.top.thickness = 14.0;
        current.top.offset = [12.0, 0.0];
        current.top_tilt_deg = [5.0, 0.0];
        current.resolution = 0.7;
        let preset = &built_in()[0].params;

        let p = fit(preset, &current, true);
        assert_eq!(p.style, preset.style);
        assert_eq!(p.top.end, preset.top.end);
        assert_eq!(p.top.profile, current.top.profile);
        assert_eq!(p.top.thickness, 14.0);
        assert_eq!(p.top.offset, [12.0, 0.0]);
        assert_eq!((p.height, p.top_tilt_deg), (current.height, [5.0, 0.0]));

        // A headphone stand stays one, in the style of the preset.
        let mut stand = current.clone();
        stand.make_headphone_stand();
        let p = fit(preset, &stand, true);
        assert_eq!(p.headphones, stand.headphones);
        assert_eq!(p.style.defaults(), preset.style.defaults());
        assert!(p.validate().is_ok());

        let p = fit(preset, &current, false);
        assert_eq!(p.top, preset.top);
        assert_eq!(p.height, preset.height);
        assert_eq!(p.resolution, 0.7);
    }
}
