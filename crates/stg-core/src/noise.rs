//! Seeded 3D noise for weathering: Perlin gradient noise, fractal sums and
//! cellular (Worley-style) points. Self-contained so results never change
//! with a dependency upgrade.

use glam::{Mat4, Vec3, Vec4};

use crate::rng::Rng;

/// Directions the noise can slope in: to the middle of each edge of a cube,
/// four of them twice.
const SLOPES: [Vec4; 16] = {
    const fn to(x: f32, y: f32, z: f32) -> Vec4 {
        Vec4::new(x, y, z, 0.0)
    }
    [
        to(1.0, 1.0, 0.0),
        to(-1.0, 1.0, 0.0),
        to(1.0, -1.0, 0.0),
        to(-1.0, -1.0, 0.0),
        to(1.0, 0.0, 1.0),
        to(-1.0, 0.0, 1.0),
        to(1.0, 0.0, -1.0),
        to(-1.0, 0.0, -1.0),
        to(0.0, 1.0, 1.0),
        to(0.0, -1.0, 1.0),
        to(0.0, 1.0, -1.0),
        to(0.0, -1.0, -1.0),
        to(1.0, 1.0, 0.0),
        to(0.0, -1.0, 1.0),
        to(-1.0, 1.0, 0.0),
        to(0.0, -1.0, -1.0),
    ]
};

/// Rounds down, both as whole numbers and not. Much quicker than the library's
/// for the processors we build for, and the same for anything within reach.
#[inline]
pub(crate) fn floor(p: Vec3) -> ([i32; 3], Vec3) {
    let down = |x: f32| {
        let i = x as i32;
        i - (i as f32 > x) as i32
    };
    let cell = [down(p.x), down(p.y), down(p.z)];
    (
        cell,
        Vec3::new(cell[0] as f32, cell[1] as f32, cell[2] as f32),
    )
}

/// Improved Perlin noise with a seeded permutation table.
#[derive(Clone)]
pub struct Perlin {
    perm: [u8; 512],
}

impl std::fmt::Debug for Perlin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Perlin")
    }
}

impl Perlin {
    pub fn new(seed: u64) -> Self {
        let mut p: [u8; 256] = std::array::from_fn(|i| i as u8);
        let mut rng = Rng::new(seed);
        for i in (1..256).rev() {
            let j = (rng.next_u64() % (i as u64 + 1)) as usize;
            p.swap(i, j);
        }
        let mut perm = [0u8; 512];
        for i in 0..512 {
            perm[i] = p[i & 255];
        }
        Self { perm }
    }

    /// Noise in roughly [-1, 1], zero at integer lattice points.
    pub fn noise(&self, p: Vec3) -> f32 {
        let (cell, f) = floor(p);
        let wrap = |c: i32| (c & 255) as usize;
        let (xi, yi, zi) = (wrap(cell[0]), wrap(cell[1]), wrap(cell[2]));
        let r = p - f;
        let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let (u, v, w) = (fade(r.x), fade(r.y), fade(r.z));
        let pm = &self.perm;
        let a = pm[xi] as usize + yi;
        let (aa, ab) = (pm[a] as usize + zi, pm[a + 1] as usize + zi);
        let b = pm[xi + 1] as usize + yi;
        let (ba, bb) = (pm[b] as usize + zi, pm[b + 1] as usize + zi);
        // Four corners at a time: those with the same X, in order of Y, then Z.
        let slope = |i: usize| SLOPES[(pm[i] & 15) as usize];
        let slopes = |x: f32, [a, b, c, d]: [usize; 4]| {
            let [a, b, c, d] = [slope(a), slope(b), slope(c), slope(d)];
            let by_axis = Mat4::from_cols(a, b, c, d).transpose();
            let y = Vec4::new(r.y, r.y - 1.0, r.y, r.y - 1.0);
            let z = Vec4::new(r.z, r.z, r.z - 1.0, r.z - 1.0);
            by_axis.x_axis * x + by_axis.y_axis * y + by_axis.z_axis * z
        };
        let low = slopes(r.x, [aa, ab, aa + 1, ab + 1]);
        let high = slopes(r.x - 1.0, [ba, bb, ba + 1, bb + 1]);
        let [n00, n10, n01, n11] = (low + u * (high - low)).to_array();
        let lerp = |t: f32, a: f32, b: f32| a + t * (b - a);
        lerp(w, lerp(v, n00, n10), lerp(v, n01, n11))
    }

    /// Fractal sum of `octaves` layers, normalised to roughly [-1, 1].
    pub fn fbm(&self, p: Vec3, octaves: u32) -> f32 {
        let (mut sum, mut amp, mut freq, mut norm) = (0.0, 1.0, 1.0, 0.0);
        for i in 0..octaves {
            // Offset each octave so lattice zeros don't line up.
            sum += amp * self.noise(p * freq + Vec3::splat(i as f32 * 17.13));
            norm += amp;
            amp *= 0.5;
            freq *= 2.0;
        }
        sum / norm
    }
}

fn hash3(x: i32, y: i32, z: i32, seed: u64) -> u64 {
    let mut h = seed
        ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ (z as u64).wrapping_mul(0x1656_67B1_9E37_79F9);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

/// Signed distance to a field of random spheres: each cube cell of side
/// `cell` holds a sphere with probability `density`, of radius up to `radius`
/// (which should be under half the cell size). Only spheres closer than `limit`
/// count; without any, that is what it gives.
pub fn sphere_field(p: Vec3, cell: f32, radius: f32, density: f32, seed: u64, limit: f32) -> f32 {
    let (base, floor) = floor(p / cell);
    let mut best = limit;
    // How far away the cells before, at and after this one are, squared.
    let near = p - floor * cell;
    let gaps = near.to_array().map(|x| {
        let gap = |d: f32| d.max(0.0) * d.max(0.0);
        [gap(x), 0.0, gap(cell - x)]
    });
    for dz in 0..3 {
        for dy in 0..3 {
            for dx in 0..3 {
                // Centres stay in their cells, so most are plainly too far.
                let reach = best + radius + 1e-3;
                if reach < 0.0 || gaps[0][dx] + gaps[1][dy] + gaps[2][dz] > reach * reach {
                    continue;
                }
                let [x, y, z] = [
                    base[0] + dx as i32 - 1,
                    base[1] + dy as i32 - 1,
                    base[2] + dz as i32 - 1,
                ];
                let mut r = Rng::new(hash3(x, y, z, seed));
                if r.f32() >= density {
                    continue;
                }
                let c = Vec3::new(x as f32, y as f32, z as f32);
                let centre = (c + Vec3::new(r.f32(), r.f32(), r.f32())) * cell;
                let rad = radius * r.range(0.5, 1.0);
                best = best.min((p - centre).length() - rad);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perlin_range_and_determinism() {
        let a = Perlin::new(3);
        let b = Perlin::new(3);
        let mut max = 0.0f32;
        for i in 0..5000 {
            let p = Vec3::new(i as f32 * 0.173, i as f32 * 0.091, i as f32 * 0.037);
            let v = a.fbm(p, 4);
            assert_eq!(v, b.fbm(p, 4));
            max = max.max(v.abs());
        }
        assert!(max <= 1.2 && max > 0.2, "max {max}");
    }

    #[test]
    fn perlin_zero_at_lattice() {
        assert_eq!(Perlin::new(1).noise(Vec3::new(3.0, 4.0, 5.0)), 0.0);
    }

    #[test]
    fn different_seeds_differ() {
        let p = Vec3::new(1.3, 2.7, 0.4);
        assert_ne!(Perlin::new(1).noise(p), Perlin::new(2).noise(p));
    }

    #[test]
    fn sphere_field_finds_spheres() {
        let inside = (0..2000)
            .filter(|&i| {
                sphere_field(
                    Vec3::new(i as f32 * 0.7, 0.0, 0.0),
                    8.0,
                    3.0,
                    1.0,
                    9,
                    f32::INFINITY,
                ) < 0.0
            })
            .count();
        assert!(inside > 50);
        let none = (0..500).all(|i| {
            sphere_field(
                Vec3::new(i as f32, 0.0, 0.0),
                8.0,
                3.0,
                0.0,
                9,
                f32::INFINITY,
            ) > 0.0
        });
        assert!(none);
    }
}
