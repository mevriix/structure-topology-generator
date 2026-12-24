//! PNG previews, so a shape can be checked without opening a slicer.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use anyhow::Result;
use stg_core::{Mesh, picture};

/// Render a three-quarter view with simple lighting.
pub fn render_png(mesh: &Mesh, size: u32, path: &Path) -> Result<()> {
    let rgb = picture::render(mesh, size as usize, false);
    let mut enc = png::Encoder::new(BufWriter::new(File::create(path)?), size, size);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&rgb)?;
    Ok(())
}
