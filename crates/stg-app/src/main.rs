//! Desktop app: set parameters, press Generate, look at the shape, export it.

use stg_app::app;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Structure Topology Generator")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([800.0, 500.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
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
    )
}
