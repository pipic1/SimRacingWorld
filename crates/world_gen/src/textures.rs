//! Synthèse de textures PBR raccordables, en mémoire.
//!
//! Chaque matériau remplit une grille de [`Texel`] (couleur, relief, rugosité) à partir
//! de bruits périodiques ou de brins dessinés un à un ; les normales et l'occlusion
//! sont ensuite déduites du relief.
//!
//! Feuillages : `v = 1` est la base du rameau ou du brin, `v = 0` sa pointe.

use crate::MaterialId;
use crate::geom::{V3, lerp, smoothstep};
use crate::noise::{Rng, fbm, value, worley};
use rayon::prelude::*;
use std::f32::consts::{PI, TAU};

/// Trois images RGBA8 carrées de côté `size`, raccordables sur les deux axes.
#[derive(Debug, Clone)]
pub struct PbrTextures {
    pub size: u32,
    /// sRGB ; alpha = découpe pour les feuillages, 255 sinon.
    pub albedo: Vec<u8>,
    /// Espace tangent, linéaire, convention glTF/OpenGL (Y vers le haut).
    pub normal: Vec<u8>,
    /// Linéaire, convention glTF : R = occlusion, G = rugosité, B = métallicité.
    pub orm: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Texel {
    /// sRGB, 0 à 1.
    c: V3,
    /// Relief en mètres.
    h: f32,
    rough: f32,
    metal: f32,
    alpha: f32,
}

impl Texel {
    const fn new(c: V3, h: f32, rough: f32) -> Self {
        Self { c, h, rough, metal: 0.0, alpha: 1.0 }
    }
}

fn shade(c: V3, k: f32) -> V3 {
    c.map(|v| v * k)
}

fn blend(a: V3, b: V3, t: f32) -> V3 {
    std::array::from_fn(|k| lerp(a[k], b[k], t))
}

struct Canvas {
    n: usize,
    px: Vec<Texel>,
}

/// Brin effilé dessiné sur la toile, dimensions en fraction de texture.
struct Blade {
    at: [f32; 2],
    angle: f32,
    /// Variation d'angle sur la longueur.
    bend: f32,
    length: f32,
    width: f32,
    root: V3,
    tip: V3,
    /// Relief à la base et à la pointe.
    height: [f32; 2],
}

impl Canvas {
    fn fill(size: u32, f: impl Fn(f32, f32) -> Texel + Sync) -> Self {
        let n = size as usize;
        let px = (0..n * n)
            .into_par_iter()
            .map(|k| f((k % n) as f32 / n as f32, (k / n) as f32 / n as f32))
            .collect();
        Self { n, px }
    }

    /// Dessine un disque de rayon `r` pixels, raccordé aux bords.
    fn dab(&mut self, x: f32, y: f32, r: f32, c: V3, h: f32) {
        let n = self.n as i32;
        let r = r.max(0.5);
        for j in (y - r).ceil() as i32..=(y + r).floor() as i32 {
            for i in (x - r).ceil() as i32..=(x + r).floor() as i32 {
                if (i as f32 - x).hypot(j as f32 - y) <= r {
                    let p = &mut self.px[(j.rem_euclid(n) * n + i.rem_euclid(n)) as usize];
                    (p.c, p.h, p.alpha) = (c, h, 1.0);
                }
            }
        }
    }

    fn blade(&mut self, b: &Blade, wrap: bool) {
        let n = self.n as f32;
        let steps = ((b.length * n).ceil() as usize * 3 / 2).max(2);
        let (mut x, mut y) = (b.at[0] * n, b.at[1] * n);
        for s in 0..=steps {
            let t = s as f32 / steps as f32;
            let a = b.angle + b.bend * t;
            x += a.cos() * b.length * n / steps as f32;
            y += a.sin() * b.length * n / steps as f32;
            if !wrap && !(1.0..n - 1.0).contains(&y) {
                break;
            }
            let w = b.width * n * 0.5 * (1.0 - t * 0.85);
            self.dab(x, y, w, blend(b.root, b.tip, t), lerp(b.height[0], b.height[1], t));
        }
    }

    /// Feuille elliptique avec nervure.
    fn leaf(&mut self, at: [f32; 2], angle: f32, len: f32, c: V3, h: f32) {
        let n = self.n as f32;
        let (cx, cy, l) = (at[0] * n, at[1] * n, (len * n * 0.5).max(1.0));
        let (s, co) = angle.sin_cos();
        let r = l.ceil() as i32;
        for j in -r..=r {
            for i in -r..=r {
                let u = (i as f32 * co + j as f32 * s) / l;
                let v = (j as f32 * co - i as f32 * s) / l;
                let w = 0.52 * (1.0 - u * u).max(0.0) * (1.0 - 0.25 * u);
                if u.abs() < 1.0 && v.abs() < w {
                    let (x, y) = (cx as i32 + i, cy as i32 + j);
                    if x < 1 || y < 1 || x >= self.n as i32 - 1 || y >= self.n as i32 - 1 {
                        continue;
                    }
                    let rib = 1.0 - 0.16 * smoothstep(0.1, 0.0, v.abs()) + 0.1 * v.signum();
                    let p = &mut self.px[y as usize * self.n + x as usize];
                    p.c = shade(c, rib);
                    p.h = h + 0.004 * (1.0 - v.abs() / w.max(0.01));
                    p.alpha = 1.0;
                }
            }
        }
    }

    /// Ramène la couleur linéaire moyenne à `mean`.
    fn level(&mut self, mean: V3) {
        let n = self.px.len() as f32;
        for k in 0..3 {
            let now = self.px.iter().map(|p| p.c[k].max(0.0).powf(2.2)).sum::<f32>() / n;
            let gain = (mean[k] / now.max(1e-4)).powf(1.0 / 2.2);
            self.px.iter_mut().for_each(|p| p.c[k] *= gain);
        }
    }

    /// `strength` amplifie les normales sans changer les couleurs.
    fn finish(self, size: u32, tile: f32, strength: f32) -> PbrTextures {
        let n = self.n;
        let texel = tile / n as f32;
        let at = |i: usize, j: usize| self.px[(j % n) * n + i % n].h;
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let rows: Vec<[[u8; 4]; 3]> = (0..n * n)
            .into_par_iter()
            .map(|k| {
                let (i, j) = (k % n, k / n);
                let p = &self.px[k];
                let (e, w) = (at(i + 1, j), at(i + n - 1, j));
                let (s, t) = (at(i, j + 1), at(i, j + n - 1));
                let slope = |d: f32| {
                    let v = d / (2.0 * texel) * strength;
                    v / (1.0 + 0.35 * v.abs())
                };
                let (dx, dy) = (slope(e - w), slope(s - t));
                let l = (1.0 + dx * dx + dy * dy).sqrt();
                // Occlusion : creux par rapport au voisinage.
                let r = (n / 64).max(1);
                let around =
                    (at(i + r, j) + at(i + n - r, j) + at(i, j + r) + at(i, j + n - r)) * 0.25;
                let ao =
                    1.0 - ((around - p.h) / (r as f32 * texel) * strength * 0.8).clamp(0.0, 0.6);
                [
                    [byte(p.c[0]), byte(p.c[1]), byte(p.c[2]), byte(p.alpha)],
                    // `v` descend dans l'image, le Y tangent monte.
                    [byte(0.5 - 0.5 * dx / l), byte(0.5 + 0.5 * dy / l), byte(0.5 + 0.5 / l), 255],
                    [byte(ao), byte(p.rough), byte(p.metal), 255],
                ]
            })
            .collect();
        PbrTextures {
            size,
            albedo: rows.iter().flat_map(|r| r[0]).collect(),
            normal: rows.iter().flat_map(|r| r[1]).collect(),
            orm: rows.iter().flat_map(|r| r[2]).collect(),
        }
    }
}

/// Déterministe. `size` doit être une puissance de deux (16 à 2048).
pub fn synthesize(material: MaterialId, size: u32, seed: u64) -> PbrTextures {
    let size = size.clamp(1, 4096);
    let seed = crate::noise::mix(seed ^ ((material as u64 + 1) << 32));
    let (canvas, strength) = match material {
        MaterialId::Asphalt => (asphalt(size, seed), 0.9),
        MaterialId::Gravel => (gravel(size, seed), 1.0),
        MaterialId::Dirt => (dirt(size, seed), 1.0),
        MaterialId::Grass => (grass(size, seed), 0.35),
        MaterialId::Field => (field(size, seed), 0.7),
        MaterialId::Rock => (rock(size, seed), 1.0),
        MaterialId::DryStone => (dry_stone(size, seed), 0.8),
        MaterialId::Plaster => (plaster(size, seed), 1.0),
        MaterialId::RoofTile => (roof_tile(size, seed), 0.8),
        MaterialId::RoofSlate => (roof_slate(size, seed), 1.0),
        MaterialId::Bark => (bark(size, seed), 0.8),
        MaterialId::Leaves => (leaves(size, seed), 0.8),
        MaterialId::Needles => (needles(size, seed), 0.5),
        MaterialId::GrassBlades => (grass_blades(size, seed), 0.5),
        MaterialId::Metal => (metal(size, seed), 1.0),
        MaterialId::Water => (water(size, seed), 1.0),
        MaterialId::WhitePaint => (paint(size, seed, [0.84, 0.84, 0.81]), 1.0),
        MaterialId::RedPaint => (paint(size, seed, [0.66, 0.12, 0.09]), 1.0),
        MaterialId::Straw => (straw(size, seed), 0.4),
        MaterialId::Rubber => (rubber(size, seed), 1.0),
        MaterialId::Snow => (snow(size, seed), 0.6),
    };
    canvas.finish(size, material.tile_size(), strength)
}

/// Bruit fractal périodique sur la texture entière.
fn cloud(seed: u64, u: f32, v: f32, period: i32, octaves: u32) -> f32 {
    fbm(seed, u * period as f32, v * period as f32, period, octaves)
}

fn asphalt(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let coarse = worley(seed ^ 1, u, v, 190, 190, 1.0);
        let fine = worley(seed ^ 2, u, v, 340, 340, 1.0);
        let stone = smoothstep(0.62, 0.2, coarse.f1);
        let small = smoothstep(0.65, 0.25, fine.f1);
        let broad = cloud(seed ^ 3, u, v, 4, 5);
        let worn = smoothstep(-0.25, 0.45, cloud(seed ^ 4, u, v, 6, 4));
        let gray = 0.37 + 0.035 * broad + 0.03 * worn;
        let mut c = [gray, gray * 0.992, gray * 0.975];
        let tone = 0.86 + 0.28 * coarse.random(1);
        c = blend(shade(c, 0.86), shade(c, tone * 1.05), stone);
        c = shade(c, 0.94 + 0.12 * small * fine.random(2));
        let mut h = 0.0022 * stone * (0.5 + 0.5 * coarse.random(3)) + 0.0009 * small;
        // Fissures : frontières d'un Worley déformé, présentes par endroits.
        let (du, dv) = (cloud(seed ^ 5, u, v, 9, 4), cloud(seed ^ 6, u, v, 9, 4));
        let net = worley(seed ^ 7, u + 0.035 * du, v + 0.035 * dv, 5, 5, 1.0);
        let zone = smoothstep(0.02, 0.3, cloud(seed ^ 8, u, v, 3, 3));
        let crack = smoothstep(0.02, 0.006, net.edge()) * zone;
        c = shade(c, 1.0 - 0.34 * crack);
        h -= 0.006 * crack;
        Texel::new(c, h, 0.93 - 0.1 * worn * stone)
    })
}

/// Couche de cailloux : `(couverture, relief 0..1, teinte)`.
fn pebbles(seed: u64, u: f32, v: f32, count: i32, keep: f32) -> (f32, f32, f32) {
    let w = 0.35 / count as f32;
    let (a, b) = (
        value(seed ^ 1, u * count as f32 * 2.0, v * count as f32 * 2.0, count * 2),
        value(seed ^ 2, u * count as f32 * 2.0, v * count as f32 * 2.0, count * 2),
    );
    let c = worley(seed, u + a * w * 0.5, v + b * w * 0.5, count, count, 0.95);
    if c.random(5) > keep {
        return (0.0, 0.0, 0.0);
    }
    let r = 0.32 + 0.22 * c.random(6);
    let d = (c.f1 / r).min(1.0);
    (smoothstep(1.0, 0.88, d), (1.0 - d * d).sqrt(), c.random(7))
}

fn gravel(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let broad = cloud(seed ^ 1, u, v, 5, 4);
        let grit = cloud(seed ^ 2, u, v, 64, 3);
        let mut c = shade([0.41, 0.375, 0.33], 1.0 + 0.1 * broad + 0.16 * grit);
        let mut h = 0.002 * grit;
        for (k, (count, keep, size_m)) in
            [(120, 0.85, 0.009), (70, 0.6, 0.015), (34, 0.3, 0.028)].into_iter().enumerate()
        {
            let (cover, dome, tone) = pebbles(seed ^ (10 + k as u64), u, v, count, keep);
            if cover > 0.0 {
                let gray = lerp(0.36, 0.62, tone);
                let warm = 0.04 * ((tone * 7.3).fract() - 0.3);
                let stone = [gray + warm, gray, gray - warm];
                let lit = 0.72 + 0.33 * dome + 0.08 * grit;
                c = blend(shade(c, 0.75), shade(stone, lit), cover);
                h = h.max(dome * size_m * 0.55);
            }
        }
        Texel::new(c, h, 0.95)
    })
}

fn dirt(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let broad = cloud(seed ^ 1, u, v, 4, 5);
        let clod = cloud(seed ^ 2, u, v, 28, 4);
        let grain = cloud(seed ^ 3, u, v, 128, 2);
        let damp = smoothstep(-0.1, 0.5, broad);
        let mut c = blend([0.45, 0.37, 0.28], [0.395, 0.32, 0.245], damp);
        c = shade(c, 1.0 + 0.22 * clod + 0.16 * grain);
        let mut h = 0.012 * clod + 0.0025 * grain;
        for (k, (count, keep)) in [(80, 0.3), (36, 0.16)].into_iter().enumerate() {
            let (cover, dome, tone) = pebbles(seed ^ (20 + k as u64), u, v, count, keep);
            let gray = lerp(0.36, 0.55, tone);
            c = blend(c, shade([gray, gray * 0.95, gray * 0.88], 0.72 + 0.35 * dome), cover);
            h += dome * cover * 0.4 / count as f32;
        }
        Texel::new(c, h, 0.95)
    })
}

fn grass(size: u32, seed: u64) -> Canvas {
    let mut canvas = Canvas::fill(size, |u, v| {
        let k = 1.0 + 0.3 * cloud(seed ^ 1, u, v, 40, 3);
        Texel::new(shade([0.2, 0.2, 0.115], k), 0.0, 0.95)
    });
    let mut rng = Rng::new(seed);
    let total = 26_000;
    for i in 0..total {
        let layer = i as f32 / total as f32;
        let at = [rng.unit(), rng.unit()];
        // Touffes : teinte et densité varient lentement.
        let clump = cloud(seed ^ 2, at[0], at[1], 7, 3);
        let yellow = smoothstep(0.1, 0.9, rng.unit() * 0.75 + 0.12 * clump);
        let green = blend([0.255, 0.35, 0.145], [0.415, 0.445, 0.215], yellow);
        let dead = rng.unit() < 0.05;
        let base = if dead { [0.5, 0.45, 0.29] } else { green };
        let k = lerp(0.62, 1.08, layer) * rng.range(0.85, 1.15) * (1.0 + 0.04 * clump);
        canvas.blade(
            &Blade {
                at,
                angle: rng.range(0.0, TAU),
                bend: rng.range(-0.9, 0.9),
                length: rng.range(0.014, 0.042),
                width: rng.range(0.0026, 0.0048),
                root: shade(base, k * 0.72),
                tip: shade(base, k * 1.12),
                height: [0.02 * layer, 0.03 * layer + 0.02],
            },
            true,
        );
    }
    // Les brins couvrent plus ou moins selon la taille : la moyenne est ramenée à la même.
    canvas.level(crate::landscape::GRASS);
    canvas
}

fn field(size: u32, seed: u64) -> Canvas {
    let mut canvas = Canvas::fill(size, |u, v| {
        let wave = 0.012 * cloud(seed ^ 1, u, v, 4, 3);
        let row = ((u + wave) * 14.0 * TAU).cos() * 0.5 + 0.5;
        let clod = cloud(seed ^ 2, u, v, 48, 4);
        let broad = cloud(seed ^ 3, u, v, 3, 4);
        let c = blend([0.30, 0.235, 0.175], [0.45, 0.36, 0.265], row);
        Texel::new(shade(c, 1.0 + 0.24 * clod + 0.1 * broad), 0.05 * row + 0.022 * clod, 0.96)
    });
    let mut rng = Rng::new(seed);
    // Chaume resté sur les rangs.
    for _ in 0..5200 {
        let row = (rng.unit() * 14.0).floor() / 14.0;
        let at = [row + rng.range(-0.016, 0.016), rng.unit()];
        let k = rng.range(0.75, 1.15);
        canvas.blade(
            &Blade {
                at,
                angle: rng.range(0.0, TAU),
                bend: rng.range(-0.4, 0.4),
                length: rng.range(0.008, 0.026),
                width: 0.0022,
                root: shade([0.5, 0.42, 0.26], k),
                tip: shade([0.62, 0.53, 0.34], k),
                height: [0.06, 0.07],
            },
            true,
        );
    }
    canvas
}

fn rock(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let (du, dv) = (cloud(seed ^ 1, u, v, 6, 4), cloud(seed ^ 2, u, v, 6, 4));
        let block = worley(seed ^ 3, u + 0.05 * du, v + 0.05 * dv, 6, 8, 1.0);
        let facet = worley(seed ^ 4, u + 0.02 * dv, v + 0.02 * du, 17, 21, 1.0);
        let ridge = 1.0 - cloud(seed ^ 5, u, v, 10, 5).abs() * 2.0;
        let grain = cloud(seed ^ 6, u, v, 90, 3);
        let crack = 0.6 * smoothstep(0.07, 0.0, block.edge());
        let gray = 0.33 + 0.06 * (block.random(1) - 0.5) + 0.09 * (facet.random(1) - 0.5);
        let mut c = shade([gray, gray * 0.97, gray * 0.935], 0.92 + 0.12 * ridge + 0.13 * grain);
        // Lichens clairs et mousse dans les creux.
        let lichen = smoothstep(0.3, 0.42, cloud(seed ^ 7, u, v, 14, 4));
        c = blend(c, [0.52, 0.51, 0.45], 0.5 * lichen);
        let moss = smoothstep(0.15, 0.45, cloud(seed ^ 8, u, v, 7, 4));
        c = blend(c, [0.25, 0.265, 0.145], 0.55 * moss);
        c = shade(c, 1.0 - 0.55 * crack);
        let h = 0.05 * block.random(2) + 0.018 * facet.random(3) + 0.02 * ridge + 0.004 * grain
            - 0.07 * crack;
        Texel::new(c, h, 0.92)
    })
}

/// Neige de printemps tassée : ondulations molles, grain fin.
fn snow(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let drift = cloud(seed ^ 1, u, v, 3, 3);
        let ripple = cloud(seed ^ 2, u + 0.06 * drift, v, 14, 3);
        let grain = cloud(seed ^ 3, u, v, 110, 2);
        let k = 1.0 + 0.015 * drift + 0.02 * ripple + 0.025 * grain;
        let h = 0.05 * drift + 0.012 * ripple + 0.002 * grain;
        Texel::new(shade([0.905, 0.925, 0.955], k), h, 0.7)
    })
}

fn dry_stone(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let (du, dv) = (cloud(seed ^ 1, u, v, 12, 3), cloud(seed ^ 2, u, v, 12, 3));
        // Lits horizontaux de moellons allongés.
        let s = worley(seed ^ 3, u + 0.012 * du, v + 0.01 * dv, 6, 11, 0.85);
        let e = s.edge();
        let face = smoothstep(0.03, 0.2, e);
        let grain = cloud(seed ^ 4, u, v, 70, 3);
        let rough = cloud(seed ^ 5, u, v, 22, 4);
        let gray = lerp(0.29, 0.5, s.random(1));
        let warm = 0.05 * (s.random(2) - 0.2);
        let mut c = [gray + warm, gray, gray - warm * 0.9];
        c = shade(c, 1.0 + 0.14 * grain + 0.18 * rough);
        let lichen = smoothstep(0.32, 0.45, cloud(seed ^ 6, u, v, 16, 4));
        c = blend(c, [0.58, 0.565, 0.49], 0.45 * lichen);
        let moss = smoothstep(0.2, 0.5, cloud(seed ^ 7, u, v, 6, 4));
        c = blend(c, [0.29, 0.31, 0.16], 0.5 * moss);
        c = blend([0.085, 0.08, 0.07], c, smoothstep(0.02, 0.12, e));
        let h = face * (0.05 + 0.03 * s.random(3)) + 0.008 * rough + 0.002 * grain;
        Texel::new(c, h, 0.94)
    })
}

fn plaster(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let broad = cloud(seed ^ 1, u, v, 3, 5);
        let trowel = cloud(seed ^ 2, u, v, 20, 4);
        let grain = cloud(seed ^ 3, u, v, 150, 2);
        let k = 1.0 + 0.06 * broad + 0.05 * trowel + 0.07 * grain;
        let c = blend([0.74, 0.69, 0.6], [0.66, 0.63, 0.56], smoothstep(0.0, 0.6, broad));
        Texel::new(shade(c, k), 0.004 * trowel + 0.0016 * grain, 0.93)
    })
}

fn roof_tile(size: u32, seed: u64) -> Canvas {
    let (nx, ny) = (10, 6);
    Canvas::fill(size, |u, v| {
        let (x, y) = (u * nx as f32, v * ny as f32);
        let (col, row) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x.fract(), y.fract());
        let id = |k: u64| crate::noise::hash2(seed ^ k, col % nx, row % ny);
        // Tuile canal : dos bombé puis couvert, bas du rang qui recouvre le suivant.
        let round = (fx * PI).sin();
        let lip = smoothstep(0.0, 0.09, fy) * smoothstep(1.0, 0.965, fy);
        let grain = cloud(seed ^ 3, u, v, 80, 3);
        let stain = cloud(seed ^ 4, u, v, 5, 4);
        let hue = id(5);
        let mut c = blend([0.54, 0.29, 0.2], [0.65, 0.42, 0.29], hue);
        c = shade(c, 0.84 + 0.26 * id(6) + 0.12 * grain);
        c = blend(c, [0.33, 0.28, 0.23], 0.5 * smoothstep(0.1, 0.5, stain));
        c = shade(c, (0.42 + 0.58 * round.sqrt()) * (0.5 + 0.5 * lip));
        let h = 0.045 * round + 0.02 * fy + 0.01 * id(7) + 0.001 * grain;
        Texel::new(c, h, 0.9)
    })
}

fn roof_slate(size: u32, seed: u64) -> Canvas {
    let (nx, ny) = (9, 12);
    Canvas::fill(size, |u, v| {
        let y = v * ny as f32;
        let row = y.floor() as i32;
        let x = u * nx as f32 + 0.5 * (row % 2) as f32;
        let col = (x.floor() as i32).rem_euclid(nx);
        let (fx, fy) = (x.rem_euclid(1.0), y.fract());
        let id = |k: u64| crate::noise::hash2(seed ^ k, col, row % ny);
        let chip = 0.02 * cloud(seed ^ 3, u, v, 40, 3);
        let side = fx.min(1.0 - fx) + chip;
        let gap = smoothstep(0.012, 0.035, side) * smoothstep(1.0, 0.94, fy + chip);
        let grain = cloud(seed ^ 4, u, v, 60, 3);
        let gray = 0.255 + 0.1 * (id(5) - 0.5);
        let mut c = [gray * 0.96, gray, gray * 1.07];
        c = shade(c, 1.0 + 0.14 * grain);
        let lichen = smoothstep(0.38, 0.5, cloud(seed ^ 6, u, v, 14, 4));
        c = blend(c, [0.45, 0.45, 0.38], 0.4 * lichen);
        c = shade(c, 0.3 + 0.7 * gap);
        Texel::new(c, 0.012 * fy * gap + 0.003 * id(7) + 0.0008 * grain, 0.62 + 0.15 * lichen)
    })
}

/// Fibres étirées dans le sens de la hauteur, périodiques sur les deux axes.
fn fibers(seed: u64, u: f32, v: f32) -> f32 {
    (1..=3)
        .map(|o| {
            let (nx, ny) = (16 << o, 2 << o);
            let near = |j: i32| {
                let row = seed ^ ((j.rem_euclid(ny) as u64 + 1) << 8) ^ o as u64;
                value(row, u * nx as f32, 0.0, nx)
            };
            let y = v * ny as f32;
            let j = y.floor() as i32;
            lerp(near(j), near(j + 1), smoothstep(0.0, 1.0, y.fract())) / o as f32
        })
        .sum::<f32>()
        * 0.6
}

fn bark(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let warp = 0.06 * cloud(seed ^ 1, u, v, 4, 3);
        let plate = worley(seed ^ 2, u + warp, v, 9, 3, 0.9);
        let groove = smoothstep(0.24, 0.0, plate.edge());
        let fiber = fibers(seed ^ 3, u + warp, v);
        let c = blend([0.42, 0.365, 0.305], [0.33, 0.29, 0.25], plate.random(1));
        let mut c = shade(c, 1.0 + 0.24 * fiber);
        let moss = smoothstep(0.2, 0.5, cloud(seed ^ 4, u, v, 4, 4));
        c = blend(c, [0.3, 0.32, 0.18], 0.3 * moss);
        c = shade(c, 1.0 - 0.5 * groove);
        Texel::new(c, 0.02 * (1.0 - groove) + 0.006 * fiber, 0.95)
    })
}

fn clear(size: u32, c: V3) -> Canvas {
    // Le fond transparent garde la teinte moyenne : pas de liseré après réduction.
    Canvas::fill(size, |_, _| Texel { c, h: 0.0, rough: 0.85, metal: 0.0, alpha: 0.0 })
}

/// Touffe de feuilles dense au centre et déchiquetée au bord.
fn leaves(size: u32, seed: u64) -> Canvas {
    let mut canvas = clear(size, [0.24, 0.29, 0.13]);
    let mut rng = Rng::new(seed);
    for k in 0..9 {
        let a = k as f32 / 9.0 * TAU + rng.range(-0.2, 0.2);
        canvas.blade(
            &Blade {
                at: [0.5, 0.5],
                angle: a,
                bend: rng.range(-0.5, 0.5),
                length: rng.range(0.3, 0.42),
                width: 0.014,
                root: [0.27, 0.22, 0.16],
                tip: [0.25, 0.24, 0.15],
                height: [0.0, 0.0],
            },
            false,
        );
    }
    let total = 620;
    for i in 0..total {
        let layer = i as f32 / total as f32;
        let a = rng.range(0.0, TAU);
        let lobe = 0.40 + 0.07 * (a * 3.0 + 1.0).sin() + 0.04 * (a * 7.0).cos();
        let r = rng.unit().powf(0.62) * lobe;
        let at = [0.5 + r * a.cos(), 0.5 + r * a.sin()];
        let yellow = rng.unit();
        let c = blend([0.2, 0.275, 0.105], [0.36, 0.40, 0.165], yellow * yellow);
        let k = lerp(0.55, 1.12, layer) * rng.range(0.88, 1.12);
        let angle = a + rng.range(-1.1, 1.1);
        canvas.leaf(at, angle, rng.range(0.055, 0.095), shade(c, k), 0.03 * layer);
    }
    canvas
}

/// Rameau de conifère : axe vertical, ramilles latérales garnies d'aiguilles.
fn needles(size: u32, seed: u64) -> Canvas {
    let mut canvas = clear(size, [0.15, 0.2, 0.115]);
    let mut rng = Rng::new(seed);
    let twig = [0.27, 0.21, 0.15];
    let needle = |canvas: &mut Canvas, rng: &mut Rng, at: [f32; 2], angle: f32, t: f32| {
        let k = lerp(0.62, 1.18, t) * rng.range(0.85, 1.15);
        let c = blend([0.13, 0.195, 0.115], [0.235, 0.295, 0.155], rng.unit() * t);
        canvas.blade(
            &Blade {
                at,
                angle: angle + rng.range(-0.3, 0.3),
                bend: rng.range(-0.25, 0.25),
                length: rng.range(0.045, 0.075),
                width: 0.0085,
                root: shade(c, k * 0.8),
                tip: shade(c, k * 1.15),
                height: [0.01 * t, 0.012 * t],
            },
            false,
        );
    };
    let axis = |canvas: &mut Canvas, at, angle, length, width| {
        canvas.blade(
            &Blade { at, angle, bend: 0.0, length, width, root: twig, tip: twig, height: [0.0; 2] },
            false,
        );
    };
    axis(&mut canvas, [0.5, 0.99], -PI * 0.5, 0.95, 0.018);
    for k in 0..13 {
        let y = 0.93 - k as f32 * 0.068;
        // Rameau en pointe : large à la base, étroit au bout.
        let reach = 0.43 * (1.0 - ((k as f32 - 1.5) / 12.5).max(0.0).powf(1.25)) + 0.05;
        for side in [-1.0f32, 1.0] {
            let slope = rng.range(0.45, 0.65);
            let angle = if side > 0.0 { -slope } else { PI + slope };
            let len = reach * rng.range(0.82, 1.05);
            axis(&mut canvas, [0.5, y], angle, len, 0.009);
            let count = (len * 130.0) as usize;
            for i in 0..count {
                let t = i as f32 / count as f32;
                let at = [0.5 + angle.cos() * len * t, y + angle.sin() * len * t];
                let spread = if i % 2 == 0 { 0.75 } else { -0.75 };
                needle(&mut canvas, &mut rng, at, angle + spread, t);
            }
        }
    }
    for i in 0..60 {
        let t = i as f32 / 60.0;
        let spread = if i % 2 == 0 { 0.7 } else { -0.7 };
        needle(&mut canvas, &mut rng, [0.5, 0.95 - 0.88 * t], -PI * 0.5 + spread, t);
    }
    canvas
}

fn grass_blades(size: u32, seed: u64) -> Canvas {
    let mut canvas = clear(size, [0.33, 0.36, 0.17]);
    let mut rng = Rng::new(seed);
    for i in 0..130 {
        let layer = i as f32 / 130.0;
        let x = 0.5 + rng.range(-0.44, 0.44) * rng.range(0.5, 1.0);
        let lean = (x - 0.5) * 0.9 + rng.range(-0.3, 0.3);
        let dry = rng.unit() < 0.22;
        let c = if dry { [0.5, 0.48, 0.28] } else { [0.285, 0.385, 0.155] };
        let k = lerp(0.72, 1.1, layer) * rng.range(0.85, 1.15);
        let reach = 0.92 * (1.0 - 0.75 * (x - 0.5).abs() * 2.0);
        canvas.blade(
            &Blade {
                at: [x, 0.985],
                angle: -PI * 0.5 + lean,
                bend: lean * rng.range(0.2, 1.2),
                length: reach * rng.range(0.45, 1.0),
                width: rng.range(0.014, 0.026),
                root: shade(c, k * 0.6),
                tip: shade(c, k * 1.2),
                height: [0.02 * layer, 0.02 * layer],
            },
            false,
        );
    }
    canvas
}

fn metal(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let flake = worley(seed ^ 1, u, v, 26, 26, 1.0).random(1);
        let broad = cloud(seed ^ 2, u, v, 4, 4);
        let k = 0.6 + 0.05 * (flake - 0.5) + 0.05 * broad;
        let rust = smoothstep(0.36, 0.55, cloud(seed ^ 3, u, v, 8, 4));
        let c = blend([k, k * 1.005, k * 1.01], [0.42, 0.29, 0.2], 0.4 * rust);
        let mut t = Texel::new(c, 0.0004 * broad, 0.48 + 0.1 * flake + 0.3 * rust);
        t.metal = 0.85 * (1.0 - 0.7 * rust);
        t
    })
}

fn water(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let swell = cloud(seed ^ 1, u, v, 9, 4);
        let ripple = cloud(seed ^ 2, u, v, 34, 3);
        let c = shade([0.155, 0.2, 0.19], 1.0 + 0.12 * swell);
        Texel::new(c, 0.03 * swell + 0.008 * ripple, 0.08)
    })
}

fn paint(size: u32, seed: u64, c: V3) -> Canvas {
    Canvas::fill(size, |u, v| {
        let grain = cloud(seed ^ 1, u, v, 90, 3);
        let broad = cloud(seed ^ 2, u, v, 5, 4);
        // Pastille sans écaille au centre, où `props` prend ses teintes unies.
        let clean = smoothstep(0.04, 0.07, (u - 0.5).hypot(v - 0.5));
        let chip = clean * smoothstep(0.42, 0.5, cloud(seed ^ 3, u, v, 26, 4));
        let c = blend(shade(c, 1.0 + 0.05 * grain + 0.06 * broad), [0.42, 0.41, 0.4], 0.6 * chip);
        Texel::new(c, 0.0008 * (1.0 - chip) + 0.0004 * grain, 0.6 + 0.25 * chip)
    })
}

fn straw(size: u32, seed: u64) -> Canvas {
    let mut canvas = Canvas::fill(size, |_, _| Texel::new([0.32, 0.26, 0.15], 0.0, 0.92));
    let mut rng = Rng::new(seed);
    for i in 0..5200 {
        let layer = i as f32 / 5200.0;
        let k = lerp(0.6, 1.08, layer) * rng.range(0.82, 1.15);
        let c = shade([0.68, 0.585, 0.385], k);
        canvas.blade(
            &Blade {
                at: [rng.unit(), rng.unit()],
                angle: rng.range(-0.5, 0.5) + if rng.unit() < 0.15 { 1.5 } else { 0.0 },
                bend: rng.range(-0.2, 0.2),
                length: rng.range(0.06, 0.2),
                width: 0.006,
                root: shade(c, 0.85),
                tip: c,
                height: [0.014 * layer, 0.016 * layer],
            },
            true,
        );
    }
    canvas
}

fn rubber(size: u32, seed: u64) -> Canvas {
    Canvas::fill(size, |u, v| {
        let grain = cloud(seed ^ 1, u, v, 60, 3);
        let dust = smoothstep(0.0, 0.6, cloud(seed ^ 2, u, v, 5, 4));
        // Sculptures en chevron.
        let x = (u * 16.0 + ((v * 8.0).fract() - 0.5).abs() * 1.6).fract();
        let tread = smoothstep(0.08, 0.16, x) * smoothstep(0.92, 0.84, x);
        let c = blend([0.115, 0.113, 0.11], [0.26, 0.245, 0.22], 0.35 * dust);
        Texel::new(shade(c, (0.6 + 0.4 * tread) * (1.0 + 0.1 * grain)), 0.006 * tread, 0.85)
    })
}
