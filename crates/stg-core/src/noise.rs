//! Seeded 3D noise for weathering: Perlin gradient noise, fractal sums and
//! cellular (Worley-style) points. Self-contained so results never change
//! with a dependency upgrade.

use glam::Vec3;

use crate::rng::Rng;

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
        let f = p.floor();
        let (xi, yi, zi) = (
            (f.x as i32 & 255) as usize,
            (f.y as i32 & 255) as usize,
            (f.z as i32 & 255) as usize,
        );
        let r = p - f;
        let fade = |t: f32| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
        let (u, v, w) = (fade(r.x), fade(r.y), fade(r.z));
        let pm = &self.perm;
        let a = pm[xi] as usize + yi;
        let (aa, ab) = (pm[a] as usize + zi, pm[a + 1] as usize + zi);
        let b = pm[xi + 1] as usize + yi;
        let (ba, bb) = (pm[b] as usize + zi, pm[b + 1] as usize + zi);
        let g = |h: u8, x: f32, y: f32, z: f32| {
            let h = h & 15;
            let u = if h < 8 { x } else { y };
            let v = if h < 4 {
                y
            } else if h == 12 || h == 14 {
                x
            } else {
                z
            };
            (if h & 1 == 0 { u } else { -u }) + (if h & 2 == 0 { v } else { -v })
        };
        let lerp = |t: f32, a: f32, b: f32| a + t * (b - a);
        let (x, y, z) = (r.x, r.y, r.z);
        lerp(
            w,
            lerp(
                v,
                lerp(u, g(pm[aa], x, y, z), g(pm[ba], x - 1.0, y, z)),
                lerp(u, g(pm[ab], x, y - 1.0, z), g(pm[bb], x - 1.0, y - 1.0, z)),
            ),
            lerp(
                v,
                lerp(
                    u,
                    g(pm[aa + 1], x, y, z - 1.0),
                    g(pm[ba + 1], x - 1.0, y, z - 1.0),
                ),
                lerp(
                    u,
                    g(pm[ab + 1], x, y - 1.0, z - 1.0),
                    g(pm[bb + 1], x - 1.0, y - 1.0, z - 1.0),
                ),
            ),
        )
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
/// (which should be under half the cell size).
pub fn sphere_field(p: Vec3, cell: f32, radius: f32, density: f32, seed: u64) -> f32 {
    let q = p / cell;
    let base = q.floor();
    let mut best = f32::INFINITY;
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let c = base + Vec3::new(dx as f32, dy as f32, dz as f32);
                let mut r = Rng::new(hash3(c.x as i32, c.y as i32, c.z as i32, seed));
                if r.f32() >= density {
                    continue;
                }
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
            .filter(|&i| sphere_field(Vec3::new(i as f32 * 0.7, 0.0, 0.0), 8.0, 3.0, 1.0, 9) < 0.0)
            .count();
        assert!(inside > 50);
        let none =
            (0..500).all(|i| sphere_field(Vec3::new(i as f32, 0.0, 0.0), 8.0, 3.0, 0.0, 9) > 0.0);
        assert!(none);
    }
}
