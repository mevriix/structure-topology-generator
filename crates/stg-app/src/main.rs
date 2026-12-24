//! Desktop app: set parameters, press Generate, look at the shape, export it.

// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use stg_app::app;

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
        .expect("the built-in icon is a valid PNG");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Structure Topology Generator")
            .with_icon(icon)
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([800.0, 500.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let result = eframe::run_native(
        "Structure Topology Generator",
        options,
        Box::new(|cc| {
            // `stg-app some-shape.toml` opens with those settings, e.g. the
            // sidecar saved next to an export.
            let initial = std::env::args().nth(1).map(|path| {
                let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
                toml::from_str(&text).map_err(|e: toml::de::Error| e.to_string())
            });
            Ok(Box::new(app::App::new(cc, initial)))
        }),
    );
    // Without a console, a failed start (say, no usable graphics driver) would
    // otherwise look like nothing happened.
    if let Err(e) = &result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Structure Topology Generator")
            .set_description(format!("The app couldn't start: {e}"))
            .show();
    }
    result
}
