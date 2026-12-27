//! Draws the pictures of the ready-made presets that are built into the app. Run
//! this after changing or adding one:
//!
//!     cargo run --release -p stg-app --example preset_pictures

use std::fs::File;

fn main() {
    let (width, rgb) = stg_app::presets::draw_built_in().expect("the presets are valid");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/presets/pictures.png");
    let height = rgb.len() / 3 / width;
    let mut enc = png::Encoder::new(File::create(path).unwrap(), width as u32, height as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    enc.write_header().unwrap().write_image_data(&rgb).unwrap();
    println!("wrote {path}");
}
