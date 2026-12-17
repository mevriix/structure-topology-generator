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
        Box::new(|cc| Ok(Box::new(app::App::new(cc)))),
    )
}
