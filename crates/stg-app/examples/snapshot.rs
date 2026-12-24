//! Render the viewport offscreen to a PNG, without opening a window.
//! Useful for checking the renderer on machines with no display:
//!
//!     cargo run --release -p stg-app --example snapshot -- out.png [seed]

use eframe::wgpu;
use stg_app::viewport::{Camera, Drawable, Renderer};
use stg_core::{Params, generate};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "snapshot.png".into());
    let seed = args.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let (w, h) = (1200u32, 800u32);

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .expect("no GPU adapter");
    eprintln!("adapter: {}", adapter.get_info().name);
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();

    let params = Params {
        seed,
        resolution: 1.0,
        ..Default::default()
    };
    let g = generate(&params).unwrap();
    let mut r = Renderer::new(&device);
    r.set_mesh(&device, &Drawable::new(&g.mesh));
    r.set_build_volume(&device, g.stats.fit.build_volume, g.stats.fit.fits);
    let mut cam = Camera::default();
    cam.frame(&g.stats.bounds);
    r.render(&device, &queue, &cam, [w, h]);

    // Copy the colour texture to a buffer (rows padded to 256 bytes).
    let padded = (w * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        r.color_texture().unwrap().as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in data.chunks(padded as usize) {
        rgba.extend_from_slice(&row[..(w * 4) as usize]);
    }

    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(&out).unwrap()),
        w,
        h,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    eprintln!("wrote {out}");
}
