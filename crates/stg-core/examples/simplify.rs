//! Shows how far a simplified mesh strays from the full one:
//!
//! ```sh
//! cargo run --release -p stg-core --example simplify -- 0.02,0.05 shape.toml...
//! ```
//!
//! Also takes binary STL files, and compares each with coarser voxels if given
//! a `.toml`.

use std::collections::HashMap;
use std::time::Instant;

use glam::{DVec3, IVec3, Vec3};
use rayon::prelude::*;
use stg_core::simplify::simplify;
use stg_core::{Mesh, Params, generate};

fn read_stl(path: &str) -> Mesh {
    let bytes = std::fs::read(path).expect("a file");
    let mut ids = HashMap::new();
    let mut mesh = Mesh::default();
    for t in bytes[84..].chunks_exact(50) {
        let corner = |i: usize| {
            let f = |k: usize| f32::from_le_bytes(t[k..k + 4].try_into().expect("4 bytes"));
            let at = 12 + i * 12;
            Vec3::new(f(at), f(at + 4), f(at + 8))
        };
        let ids = [0, 1, 2].map(|i| {
            let v = corner(i);
            *ids.entry(v.to_array().map(f32::to_bits))
                .or_insert_with(|| {
                    mesh.vertices.push(v);
                    mesh.vertices.len() as u32 - 1
                })
        });
        mesh.triangles.push(ids);
    }
    mesh
}

/// Triangles by the cubes they pass through.
struct Finder<'a> {
    mesh: &'a Mesh,
    cells: HashMap<IVec3, Vec<u32>>,
}

/// Distances further than this only count as this much, mm.
const FAR: f32 = 1.0;

fn distance(p: Vec3, [a, b, c]: [Vec3; 3]) -> f32 {
    let n = (b - a).cross(c - a);
    let inside = [(a, b), (b, c), (c, a)]
        .iter()
        .all(|(a, b)| n.cross(*b - *a).dot(p - *a) >= 0.0);
    if inside && n.length_squared() > 0.0 {
        return (n.normalize().dot(p - a)).abs();
    }
    [(a, b), (b, c), (c, a)]
        .iter()
        .map(|(a, b)| {
            let d = *b - *a;
            let t = ((p - *a).dot(d) / d.length_squared().max(1e-20)).clamp(0.0, 1.0);
            (p - *a - d * t).length()
        })
        .fold(f32::INFINITY, f32::min)
}

impl Finder<'_> {
    fn new(mesh: &Mesh) -> Finder<'_> {
        let mut cells: HashMap<IVec3, Vec<u32>> = HashMap::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            let v = t.map(|i| mesh.vertices[i as usize]);
            let lo = v[0].min(v[1]).min(v[2]).floor().as_ivec3();
            let hi = v[0].max(v[1]).max(v[2]).floor().as_ivec3();
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        let q = IVec3::new(x, y, z);
                        if hi != lo && distance(q.as_vec3() + 0.5, v) > 0.87 {
                            continue;
                        }
                        cells.entry(q).or_default().push(i as u32);
                    }
                }
            }
        }
        Finder { mesh, cells }
    }

    fn distance(&self, p: Vec3) -> f32 {
        let mut best = FAR;
        // First where it is, and only then all around.
        for reach in [0.0, 0.05, 0.2, 1.0] {
            let (lo, hi) = (
                (p - reach).floor().as_ivec3(),
                (p + reach).floor().as_ivec3(),
            );
            for x in lo.x..=hi.x {
                for y in lo.y..=hi.y {
                    for z in lo.z..=hi.z {
                        for &t in self.cells.get(&IVec3::new(x, y, z)).into_iter().flatten() {
                            let t = self.mesh.triangles[t as usize];
                            let v = t.map(|i| self.mesh.vertices[i as usize]);
                            best = best.min(distance(p, v));
                        }
                    }
                }
            }
            if best <= reach {
                break;
            }
        }
        best
    }
}

/// How many edges go through a triangle elsewhere in the mesh.
fn crossings(mesh: &Mesh) -> usize {
    let finder = Finder::new(mesh);
    let at = |i: u32| mesh.vertices[i as usize].as_dvec3();
    let crosses = |a: u32, b: u32, t: [u32; 3]| {
        if t.contains(&a) || t.contains(&b) {
            return false;
        }
        let (p, q, [x, y, z]) = (at(a), at(b), t.map(at));
        let side = |a: DVec3, b: DVec3, c: DVec3, d: DVec3| (b - a).cross(c - a).dot(d - a) > 0.0;
        side(x, y, z, p) != side(x, y, z, q)
            && side(p, q, x, y) == side(p, q, y, z)
            && side(p, q, y, z) == side(p, q, z, x)
    };
    let cells: Vec<&Vec<u32>> = finder.cells.values().collect();
    let mut found: Vec<(u32, u32, u32)> = cells
        .par_iter()
        .flat_map_iter(|list| {
            let mut out = Vec::new();
            for &i in *list {
                let [a, b, c] = mesh.triangles[i as usize];
                for (a, b) in [(a, b), (b, c), (c, a)].into_iter().filter(|(a, b)| a < b) {
                    let hits = list
                        .iter()
                        .filter(|j| crosses(a, b, mesh.triangles[**j as usize]));
                    out.extend(hits.map(|j| (a, b, *j)));
                }
            }
            out
        })
        .collect();
    found.par_sort_unstable();
    found.dedup();
    found.len()
}

/// Points spread evenly over the surface.
fn spread(mesh: &Mesh, count: usize) -> Vec<Vec3> {
    let areas: Vec<f64> = mesh
        .triangles
        .iter()
        .scan(0.0, |sum, t| {
            let [a, b, c] = t.map(|i| mesh.vertices[i as usize]);
            *sum += (b - a).cross(c - a).length() as f64;
            Some(*sum)
        })
        .collect();
    let mut rng = stg_core::rng::Rng::new(1);
    let mut random = || (rng.next_u64() >> 40) as f32 / (1u64 << 24) as f32;
    let total = areas.last().copied().unwrap_or(0.0);
    (0..count)
        .map(|i| {
            let at = (i as f64 + 0.5) / count as f64 * total;
            let t = areas.partition_point(|a| *a < at);
            let [a, b, c] = mesh.triangles[t].map(|i| mesh.vertices[i as usize]);
            let (mut u, mut v) = (random(), random());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            a + (b - a) * u + (c - a) * v
        })
        .collect()
}

/// Mean, 99.9th percentile and furthest distance between two surfaces, mm.
fn strays(a: &Mesh, b: &Mesh) -> [f32; 3] {
    let one_way = |from: &Mesh, to: &Finder| {
        let mut points = spread(from, 300_000);
        points.extend(
            from.vertices
                .iter()
                .step_by(from.vertices.len() / 300_000 + 1),
        );
        points
            .par_iter()
            .map(|p| to.distance(*p))
            .collect::<Vec<f32>>()
    };
    let mut all = one_way(a, &Finder::new(b));
    all.extend(one_way(b, &Finder::new(a)));
    all.par_sort_unstable_by(f32::total_cmp);
    [
        all.iter().sum::<f32>() / all.len() as f32,
        all[all.len() * 999 / 1000],
        all[all.len() - 1],
    ]
}

fn report(what: &str, full: &Mesh, m: &Mesh, secs: f32) {
    let [mean, most, max] = strays(full, m);
    println!(
        "  {what:<16}{:>9} triangles {:>5.1}%  mean {mean:.4}  99.9% {most:.4}  max {max:.4} mm  \
         volume {:+.4}%  bad edges {}  pieces {}  crossings {}  {secs:.1} s",
        m.triangles.len(),
        100.0 * m.triangles.len() as f32 / full.triangles.len() as f32,
        100.0 * (m.volume() / full.volume() - 1.0),
        m.bad_edges(),
        m.components(),
        crossings(m),
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let tolerances = args.next().expect("tolerances");
    for path in args {
        let mut params = None;
        let start = Instant::now();
        let full = if path.ends_with(".stl") {
            read_stl(&path)
        } else {
            let text = std::fs::read_to_string(&path).expect("a file");
            let p: Params = toml::from_str(&text).expect("settings");
            let p = Params {
                resolution: 0.5,
                ..p
            };
            let mesh = generate(&p).expect("valid settings").mesh;
            params = Some(p);
            mesh
        };
        println!(
            "{path}: {} triangles, bad edges {}, pieces {}, crossings {}, {:.1} s",
            full.triangles.len(),
            full.bad_edges(),
            full.components(),
            crossings(&full),
            start.elapsed().as_secs_f32()
        );
        for tol in tolerances.split(',') {
            let mut m = full.clone();
            let start = Instant::now();
            simplify(&mut m, tol.parse().expect("a number"));
            let secs = start.elapsed().as_secs_f32();
            report(&format!("within {tol}"), &full, &m, secs);
        }
        if let Some(p) = params.filter(|_| std::env::var_os("COARSER").is_some()) {
            for resolution in [1.0, 1.5] {
                let start = Instant::now();
                let p = Params {
                    resolution,
                    ..p.clone()
                };
                let m = generate(&p).expect("valid settings").mesh;
                let secs = start.elapsed().as_secs_f32();
                report(&format!("voxel {resolution}"), &full, &m, secs);
            }
        }
    }
}
