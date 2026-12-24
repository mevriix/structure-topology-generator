//! Times every kind of shape and prints a fingerprint of its mesh, so a speed-up
//! can be checked to leave the result exactly as it was:
//!
//! ```sh
//! cargo run --release -p stg-core --example bench -- 1.0 [name filter]
//! ```

use std::time::Instant;

use stg_core::ends::End;
use stg_core::generator::{Brutalist, Lattice, Pattern, Sculpture, Shape, Strands, Style};
use stg_core::mesh::{MeshSettings, mesh_sdf};
use stg_core::weathering::Weathering;
use stg_core::{Mesh, Params, generate};

/// Depends on where every triangle is, but not on the order they're listed in.
fn fingerprint(m: &Mesh) -> u64 {
    let hash = |t: &[u32; 3]| {
        let bits = t.iter().flat_map(|&i| m.vertices[i as usize].to_array());
        let h = bits.fold(0xCBF2_9CE4_8422_2325, |h: u64, x| {
            (h ^ x.to_bits() as u64).wrapping_mul(0x0100_0000_01B3)
        });
        (h ^ h >> 32).wrapping_mul(0xD6E8_FEB8_6659_FD93)
    };
    m.triangles
        .iter()
        .fold(0, |sum, t| sum.wrapping_add(hash(t)))
}

fn cases() -> Vec<(String, Params)> {
    let mut styles = vec![
        ("strands".to_string(), Style::Strands(Strands::default())),
        (
            "brutalist".to_string(),
            Style::Brutalist(Brutalist::default()),
        ),
    ];
    styles.extend(Pattern::ALL.map(|q| (format!("{q:?}"), Style::Lattice(Lattice::new(q)))));
    styles.extend(Shape::ALL.map(|q| (format!("{q:?}"), Style::Sculpture(Sculpture::new(q)))));
    let mut out = Vec::new();
    for (name, style) in styles {
        let plain = Params {
            style,
            ..Default::default()
        };
        let mut flowing = plain.clone();
        flowing.bottom.end = End::feet(1.0);
        flowing.top.end = End::arms(1.0);
        let mut worn = plain.clone();
        worn.top_tilt_deg = [15.0, 8.0];
        worn.weathering = Weathering {
            erosion: 2.0,
            pitting: 1.5,
            cracks: 2.0,
            ..Default::default()
        };
        out.push((name.clone(), plain));
        out.push((format!("{name}+ends"), flowing));
        out.push((format!("{name}+worn"), worn));
    }
    out
}

fn main() {
    let mut args = std::env::args().skip(1);
    let voxel: f32 = args.next().map_or(1.0, |a| a.parse().expect("voxel size"));
    let filter = args.next().unwrap_or_default().to_lowercase();
    println!(
        "{:<22}{:>8}{:>8}{:>11}  fingerprint",
        "shape", "mesh ms", "all ms", "triangles"
    );
    let mut sum = 0.0;
    for (name, mut p) in cases() {
        if !name.to_lowercase().contains(&filter) {
            continue;
        }
        p.resolution = voxel;
        let shape = p.build().expect("valid settings");
        let settings = MeshSettings {
            voxel,
            sharp: p.sharp_edges,
            ..Default::default()
        };
        let start = Instant::now();
        std::hint::black_box(mesh_sdf(&shape, settings));
        let mesh = start.elapsed().as_secs_f64() * 1e3;
        let start = Instant::now();
        let g = generate(&p).expect("valid settings");
        let all = start.elapsed().as_secs_f64() * 1e3;
        sum += all;
        let hash = fingerprint(&g.mesh);
        println!(
            "{name:<22}{mesh:>8.0}{all:>8.0}{:>11}  {hash:016x}",
            g.stats.triangles
        );
    }
    println!("total {:.1} s", sum / 1e3);
}
