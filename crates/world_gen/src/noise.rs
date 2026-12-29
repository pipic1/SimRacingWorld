//! Hasard déterministe : hachage entier, bruit de valeur et générateur séquentiel.

pub fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Valeur dans `[0, 1[` attachée à une case entière.
pub fn hash2(seed: u64, x: i32, y: i32) -> f32 {
    let k = ((x as u32 as u64) << 32) | y as u32 as u64;
    (mix(mix(seed) ^ k) >> 40) as f32 / (1u64 << 24) as f32
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Bruit de valeur dans `[-1, 1]`. `period` > 0 le rend périodique (cases entières).
pub fn value(seed: u64, x: f32, y: f32, period: i32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (ix, iy) = (fx as i32, fy as i32);
    let (u, v) = (fade(x - fx), fade(y - fy));
    let at = |i: i32, j: i32| {
        if period > 0 {
            hash2(seed, i.rem_euclid(period), j.rem_euclid(period))
        } else {
            hash2(seed, i, j)
        }
    };
    let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * u;
    let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * u;
    (a + (b - a) * v) * 2.0 - 1.0
}

/// Somme d'octaves dans `[-1, 1]` ; `period` s'applique à la première octave.
pub fn fbm(seed: u64, x: f32, y: f32, period: i32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut total, mut f) = (0.0, 1.0, 0.0, 1.0);
    for o in 0..octaves {
        sum += amp * value(seed.wrapping_add(o as u64 * 7919), x * f, y * f, period << o);
        total += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / total
}

#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(mix(seed))
    }

    pub fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        (mix(self.0) >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}
