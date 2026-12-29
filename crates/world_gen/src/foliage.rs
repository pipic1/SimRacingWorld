//! Textures de feuillage : planches de 2 × 2 rameaux dessinés aiguille par aiguille.
//!
//! Dans chaque case, la base du rameau est au milieu du bord bas et sa pointe en haut.
//! Le relief est porté par la couleur : les normales des houppiers viennent des sommets.

use crate::geom::{V2, V3, lerp, smoothstep};
use crate::noise::{Rng, mix};
use crate::textures::PbrTextures;
use rayon::prelude::*;
use std::f32::consts::{FRAC_PI_2, TAU};

/// Case d'une planche 2 × 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile(pub u8);

pub const SPRUCE: Tile = Tile(0);
pub const FIR: Tile = Tile(1);
pub const PINE: Tile = Tile(2);
pub const LARCH: Tile = Tile(3);

pub const BEECH: Tile = Tile(0);
pub const LOBED: Tile = Tile(1);
pub const BIRCH: Tile = Tile(2);
/// Massif compact, opaque au centre.
pub const SHRUB: Tile = Tile(3);

pub const MEADOW: Tile = Tile(0);
pub const TALL: Tile = Tile(1);
pub const FERN: Tile = Tile(2);
pub const WEEDS: Tile = Tile(3);

impl Tile {
    /// UV d'un point de la case : `s` de gauche à droite, `t` de la base à la pointe.
    pub fn uv(self, s: f32, t: f32) -> V2 {
        let at = [(self.0 % 2) as f32, (self.0 / 2) as f32];
        // Léger retrait : base et pointe restent dans leur rangée, repère du vent.
        let t = 0.003 + 0.994 * t;
        [(at[0] + s) * 0.5, (at[1] + 1.0 - t) * 0.5]
    }
}

/// Suréchantillonnage : les bords de la découpe restent nets et progressifs.
const FINE: usize = 2;

struct Art {
    n: usize,
    px: Vec<Option<V3>>,
}

#[derive(Clone, Copy)]
struct Stroke {
    at: V2,
    angle: f32,
    bend: f32,
    len: f32,
    width: [f32; 2],
    color: [V3; 2],
}

fn tone(c: V3, k: f32) -> V3 {
    c.map(|v| v * k)
}

fn blend(a: V3, b: V3, t: f32) -> V3 {
    std::array::from_fn(|k| lerp(a[k], b[k], t))
}

fn step(p: V2, angle: f32, len: f32) -> V2 {
    [p[0] + angle.cos() * len, p[1] + angle.sin() * len]
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Oval,
    Oak,
    Birch,
}

impl Art {
    fn put(&mut self, x: i32, y: i32, c: V3) {
        // Marge transparente : pas de débordement sur la case voisine après réduction.
        let (n, edge) = (self.n as i32, (self.n / 64).max(1) as i32);
        let foot = y < edge && (x - n / 2).abs() < n / 24;
        if x >= edge && x < n - edge && y >= 0 && y < n - edge && (y >= edge || foot) {
            self.px[((n - 1 - y) * n + x) as usize] = Some(c);
        }
    }

    fn dab(&mut self, p: V2, r: f32, c: V3) {
        let (x, y) = (p[0] * self.n as f32 - 0.5, p[1] * self.n as f32 - 0.5);
        for j in (y - r).ceil() as i32..=(y + r).floor() as i32 {
            for i in (x - r).ceil() as i32..=(x + r).floor() as i32 {
                if (i as f32 - x).hypot(j as f32 - y) <= r {
                    self.put(i, j, c);
                }
            }
        }
    }

    /// Trace un brin et renvoie ses points, pour y accrocher feuilles et ramilles.
    fn stroke(&mut self, s: &Stroke) -> Vec<(V2, f32)> {
        let n = self.n as f32;
        let steps = ((s.len * n).ceil() as usize).max(2);
        let mut p = s.at;
        let mut path = Vec::with_capacity(steps + 1);
        for k in 0..=steps {
            let t = k as f32 / steps as f32;
            let a = s.angle + s.bend * t;
            let r = lerp(s.width[0], s.width[1], t) * n * 0.5;
            self.dab(p, r.max(0.72), blend(s.color[0], s.color[1], t));
            path.push((p, a));
            p = step(p, a, s.len / steps as f32);
        }
        path
    }

    /// Feuille attachée en `at`, nervures comprises.
    fn leaf(&mut self, at: V2, angle: f32, len: f32, shape: Shape, c: V3) {
        let n = self.n as f32;
        let (s, co) = angle.sin_cos();
        let center = step(at, angle, len * 0.5);
        let r = (len * n * 0.62).ceil() as i32 + 1;
        let (cx, cy) = ((center[0] * n) as i32, (center[1] * n) as i32);
        for j in -r..=r {
            for i in -r..=r {
                let d = [(cx + i) as f32 / n - at[0], (cy + j) as f32 / n - at[1]];
                let u = (d[0] * co + d[1] * s) / len;
                let v = (d[1] * co - d[0] * s) / len;
                if !(0.0..=1.0).contains(&u) {
                    continue;
                }
                let w = match shape {
                    Shape::Oval => 0.31 * (u.powf(0.8) * std::f32::consts::PI).sin().max(0.0),
                    Shape::Oak => {
                        let body = 0.33 * (u.powf(1.25) * std::f32::consts::PI).sin().max(0.0);
                        body * (0.72 + 0.34 * (u * 5.0 * TAU).cos().max(-0.7))
                    }
                    Shape::Birch => {
                        let saw = 1.0 + 0.12 * (u * 9.0 * TAU).sin();
                        0.42 * smoothstep(0.0, 0.3, u) * (1.0 - u).powf(0.9) * saw
                    }
                };
                if v.abs() < w.max(0.5 / (len * n)) {
                    let rib = 0.2 * smoothstep(0.035, 0.0, v.abs());
                    let veins = 0.07 * ((u - v.abs() * 0.8) * 7.0 * TAU).cos();
                    let fold = 0.09 * v.signum();
                    self.put(cx + i, cy + j, tone(c, 0.92 + rib + veins + fold + 0.12 * u));
                }
            }
        }
    }
}

const TWIG: V3 = [0.29, 0.22, 0.16];

fn wood(at: V2, angle: f32, bend: f32, len: f32, width: f32) -> Stroke {
    let color = [TWIG, blend(TWIG, [0.27, 0.27, 0.17], 0.6)];
    Stroke { at, angle, bend, len, width: [width, width * 0.35], color }
}

/// Garnit une ramille d'aiguilles des deux côtés.
fn comb(
    art: &mut Art,
    rng: &mut Rng,
    path: &[(V2, f32)],
    [gap, len, width, open]: [f32; 4],
    color: impl Fn(f32, f32) -> V3,
) {
    let count = (path.len() as f32 / art.n as f32 / gap).ceil().max(2.0) as usize;
    for k in 0..count {
        let t = k as f32 / (count - 1) as f32;
        let (p, a) = path[((path.len() - 1) as f32 * t) as usize];
        // Les aiguilles se referment autour du bourgeon.
        let open = open * lerp(1.0, 0.35, t.powi(4));
        for side in [-1.0f32, 1.0] {
            let c = color(t, rng.unit());
            art.stroke(&Stroke {
                at: p,
                angle: a + side * open * rng.range(0.7, 1.3),
                bend: -side * rng.range(0.0, 0.35),
                len: len * rng.range(0.75, 1.2),
                width: [width, width * 0.45],
                color: [tone(c, 0.72), tone(c, 1.12)],
            });
        }
    }
}

/// Rameau d'épicéa : ramilles arquées et ramifiées, bouts plus clairs.
fn spruce(art: &mut Art, rng: &mut Rng) {
    let green = |out: f32| {
        move |t: f32, r: f32| {
            let c = blend([0.14, 0.2, 0.12], [0.24, 0.31, 0.15], 0.75 * out * t + 0.3 * r);
            tone(c, lerp(0.62, 1.12, out * 0.6 + 0.4 * t) * lerp(0.86, 1.14, r))
        }
    };
    let axis = art.stroke(&wood([0.5, 0.0], FRAC_PI_2, 0.0, 0.93, 0.014));
    let needles = [0.0062, 0.026, 0.0052, 0.85];
    for k in 0..40 {
        let y = 0.03 + 0.86 * (k as f32 + rng.range(-0.3, 0.3)).max(0.0) / 40.0;
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0 };
        let reach = 0.47 * (1.0 - y).powf(0.62) * smoothstep(-0.25, 0.22, y) + 0.03;
        let len = reach * rng.range(0.72, 1.08);
        let (at, a) = axis[((y / 0.93 * axis.len() as f32) as usize).min(axis.len() - 1)];
        let open = rng.range(0.85, 1.15);
        let lateral =
            art.stroke(&wood(at, a - side * open, side * rng.range(0.15, 0.5), len, 0.008));
        let subs = (len / 0.034) as usize;
        for s in 1..subs {
            let t = s as f32 / subs as f32;
            if rng.unit() < 0.1 {
                continue;
            }
            let (p, a) = lateral[(t * (lateral.len() - 1) as f32) as usize];
            let turn = if s % 2 == 0 { 0.8 } else { -0.8 };
            let l = rng.range(0.055, 0.1) * lerp(1.1, 0.55, t);
            let twig = art.stroke(&wood(p, a + turn, -0.3 * turn, l, 0.005));
            comb(art, rng, &twig, needles, green(0.35 + 0.65 * t));
        }
        comb(art, rng, &lateral, needles, green(0.8));
    }
    comb(art, rng, &axis, needles, green(0.9));
}

/// Rameau de sapin : peignes plats et réguliers, vert bleuté.
fn fir(art: &mut Art, rng: &mut Rng) {
    let green = |out: f32| {
        move |t: f32, r: f32| {
            let c = blend([0.115, 0.185, 0.125], [0.19, 0.275, 0.175], 0.6 * out * t + 0.4 * r);
            tone(c, lerp(0.66, 1.12, 0.5 * out + 0.5 * t) * lerp(0.88, 1.12, r))
        }
    };
    let axis = art.stroke(&wood([0.5, 0.0], FRAC_PI_2, 0.0, 0.92, 0.015));
    let needles = [0.0075, 0.034, 0.0066, 1.15];
    for k in 0..22 {
        let y = 0.05 + 0.84 * (k / 2) as f32 / 11.0 + rng.range(-0.012, 0.012);
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0 };
        let len = (0.45 * (1.0 - y).powf(0.75) + 0.05) * rng.range(0.82, 1.06);
        let (at, a) = axis[((y / 0.92 * axis.len() as f32) as usize).min(axis.len() - 1)];
        let lateral =
            art.stroke(&wood(at, a - side * rng.range(0.85, 1.0), side * 0.22, len, 0.01));
        let subs = (len / 0.09) as usize;
        for s in 1..=subs {
            let t = s as f32 / (subs + 1) as f32;
            let (p, a) = lateral[(t * (lateral.len() - 1) as f32) as usize];
            for turn in [0.85, -0.85] {
                let l = len * rng.range(0.26, 0.42) * (1.15 - t);
                let twig = art.stroke(&wood(p, a + turn, -0.35 * turn, l, 0.006));
                comb(art, rng, &twig, needles, green(0.4 + 0.5 * t));
            }
        }
        comb(art, rng, &lateral, needles, green(0.9));
    }
    comb(art, rng, &axis, needles, green(1.0));
}

/// Bouquet de pin : pousses en éventail et longues aiguilles.
fn pine(art: &mut Art, rng: &mut Rng) {
    for k in 0..30 {
        let layer = k as f32 / 30.0;
        let a = FRAC_PI_2 + rng.range(-1.25, 1.25) * lerp(1.0, 0.8, layer);
        let reach = lerp(0.62, 0.2, ((a - FRAC_PI_2) / 1.5).abs()) * rng.range(0.45, 1.1);
        let from = [0.5 + rng.range(-0.05, 0.05), rng.range(0.03, 0.3)];
        let shoot = art.stroke(&wood(from, a, rng.range(-0.4, 0.4), reach, 0.012));
        let tip = &shoot[shoot.len() * 45 / 100..];
        comb(art, rng, tip, [0.0055, 0.115, 0.0058, 0.75], |t, r| {
            let c = blend([0.17, 0.235, 0.15], [0.3, 0.37, 0.2], 0.55 * t + 0.35 * r);
            tone(c, lerp(0.5, 1.15, layer) * lerp(0.85, 1.15, r))
        });
        let (p, a) = shoot[shoot.len() - 1];
        art.stroke(&Stroke {
            at: p,
            angle: a,
            bend: 0.0,
            len: 0.03,
            width: [0.012, 0.006],
            color: [[0.42, 0.31, 0.19]; 2],
        });
    }
}

/// Rameau de mélèze : bois apparent et rosettes d'aiguilles tendres.
fn larch(art: &mut Art, rng: &mut Rng) {
    let axis = art.stroke(&wood([0.5, 0.0], FRAC_PI_2, 0.0, 0.93, 0.013));
    let mut twigs = vec![(axis.clone(), 1.0)];
    for k in 0..30 {
        let y = 0.04 + 0.86 * (k as f32 + rng.range(-0.3, 0.3)).max(0.0) / 30.0;
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0 };
        let len = (0.45 * (1.0 - y).powf(0.6) + 0.04) * rng.range(0.6, 1.08);
        let (at, a) = axis[((y / 0.93 * axis.len() as f32) as usize).min(axis.len() - 1)];
        let lateral =
            art.stroke(&wood(at, a - side * rng.range(0.8, 1.2), side * 0.3, len, 0.0075));
        for turn in [0.7, -0.7] {
            let (p, a) = lateral[(rng.range(0.3, 0.7) * (lateral.len() - 1) as f32) as usize];
            let l = len * rng.range(0.25, 0.45);
            twigs.push((art.stroke(&wood(p, a + turn, -0.2 * turn, l, 0.005)), 0.8));
        }
        twigs.push((lateral, 0.9));
    }
    for (path, bright) in twigs {
        let count = (path.len() as f32 / art.n as f32 / 0.021).ceil() as usize;
        for k in 0..count {
            let i = ((k as f32 + rng.range(0.1, 0.9)) / count as f32 * path.len() as f32) as usize;
            let (p, _) = path[i.min(path.len() - 1)];
            let c = blend([0.25, 0.34, 0.15], [0.39, 0.47, 0.2], rng.unit());
            let c = tone(c, bright * rng.range(0.78, 1.12));
            for j in 0..13 {
                art.stroke(&Stroke {
                    at: p,
                    angle: j as f32 / 13.0 * TAU + rng.range(-0.2, 0.2),
                    bend: rng.range(-0.3, 0.3),
                    len: rng.range(0.02, 0.034),
                    width: [0.0052, 0.003],
                    color: [tone(c, 0.7), tone(c, 1.1)],
                });
            }
        }
    }
}

struct Spray {
    laterals: usize,
    /// Écart entre feuilles et longueur d'une feuille.
    gap: f32,
    leaf: f32,
    shape: Shape,
    dark: V3,
    light: V3,
}

/// Rameau de feuillu : ramilles alternes, feuilles du fond plus sombres.
fn spray(art: &mut Art, rng: &mut Rng, s: &Spray) {
    let axis = art.stroke(&wood([0.5, 0.0], FRAC_PI_2, rng.range(-0.15, 0.15), 0.8, 0.014));
    let mut sites: Vec<(V2, f32)> = Vec::new();
    let mut laterals = Vec::new();
    for k in 0..s.laterals {
        let y = 0.05 + 0.68 * k as f32 / s.laterals as f32;
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0 };
        let reach = 0.44 * (1.0 - (y - 0.3).abs() * 0.9).max(0.2) - s.leaf * 0.5;
        let (at, a) = axis[(y / 0.8 * axis.len() as f32) as usize];
        laterals.push(wood(
            at,
            a - side * rng.range(0.7, 1.2),
            side * rng.range(0.0, 0.5),
            reach * rng.range(0.5, 1.2),
            0.008,
        ));
    }
    let paths: Vec<_> = laterals.iter().map(|l| art.stroke(l)).collect();
    for path in &paths {
        take_twig(art.n, &path[path.len() / 8..], s.gap, &mut sites, rng);
        let (p, a) = path[path.len() / 2];
        for turn in [0.8, -0.8] {
            let l = path.len() as f32 / art.n as f32 * rng.range(0.3, 0.5);
            let twig = art.stroke(&wood(p, a + turn, -0.2 * turn, l, 0.005));
            take_twig(art.n, &twig, s.gap, &mut sites, rng);
        }
    }
    take_twig(art.n, &axis[axis.len() / 5..], s.gap, &mut sites, rng);
    // Deux passes : un fond d'ombre décalé puis les feuilles éclairées.
    let count = sites.len();
    for (pass, dim) in [(0, 0.55f32), (1, 1.0)] {
        for i in 0..count {
            // Ordre pseudo-aléatoire stable, pour des recouvrements variés.
            let (p, a) = sites[(i * 7919 + 31) % count];
            let off = if pass == 0 { 0.03 } else { 0.0 };
            let at = [p[0] + rng.range(-off, off), p[1] + rng.range(-off, off)];
            let layer = i as f32 / count as f32;
            let c = blend(s.dark, s.light, rng.unit().powf(1.4));
            let k = dim * lerp(0.8, 1.1, layer) * rng.range(0.88, 1.12);
            art.leaf(at, a, s.leaf * rng.range(0.72, 1.12), s.shape, tone(c, k));
        }
    }
}

fn take_twig(n: usize, path: &[(V2, f32)], gap: f32, sites: &mut Vec<(V2, f32)>, rng: &mut Rng) {
    let count = (path.len() as f32 / n as f32 / gap) as usize + 1;
    for k in 0..=count {
        let (p, a) = path[k * (path.len() - 1) / count];
        let side = if k % 2 == 0 { 0.75 } else { -0.75 };
        sites.push((p, a + if k == count { 0.0 } else { side } + rng.range(-0.3, 0.3)));
    }
}

/// Massif de petites feuilles, plein au centre et déchiqueté au bord.
fn shrub(art: &mut Art, rng: &mut Rng) {
    let total = 1500;
    for i in 0..total {
        let layer = i as f32 / total as f32;
        let a = rng.range(0.0, TAU);
        let edge = 0.38 + 0.045 * (a * 5.0 + 1.0).sin() + 0.04 * (a * 11.0).cos();
        let r = edge * rng.unit().powf(0.55);
        let p = [0.5 + r * a.cos(), 0.47 + r * a.sin()];
        if i % 6 == 0 {
            art.stroke(&wood(p, a, 0.0, 0.07, 0.006));
        }
        let c = blend([0.165, 0.215, 0.11], [0.29, 0.34, 0.17], rng.unit().powf(1.6));
        let k = lerp(0.42, 1.12, layer) * rng.range(0.86, 1.14);
        let angle = a + rng.range(-1.2, 1.2);
        art.leaf(p, angle, rng.range(0.05, 0.085), Shape::Oval, tone(c, k));
    }
}

fn blades(art: &mut Art, rng: &mut Rng, count: usize, tall: bool) {
    for i in 0..count {
        let layer = i as f32 / count as f32;
        let x = 0.5 + rng.range(-0.44, 0.44) * rng.range(0.4, 1.0);
        let lean = -(x - 0.5) * 0.75 + rng.range(-0.22, 0.22);
        let r = rng.unit();
        let c = if r < if tall { 0.34 } else { 0.2 } {
            [0.44, 0.41, 0.25]
        } else {
            blend([0.2, 0.275, 0.115], [0.32, 0.375, 0.165], rng.unit())
        };
        let k = lerp(0.7, 1.08, layer) * rng.range(0.86, 1.14);
        let reach = 0.95 * (1.0 - 0.6 * ((x - 0.5) * 2.0).abs());
        let len = reach * if tall { rng.range(0.35, 1.0) } else { rng.range(0.3, 0.95) };
        let bend = lean * rng.range(0.3, 1.5);
        let width = if tall { rng.range(0.007, 0.012) } else { rng.range(0.01, 0.018) };
        let path = art.stroke(&Stroke {
            at: [x, 0.0],
            angle: FRAC_PI_2 + lean,
            bend,
            len,
            width: [width, width * 0.2],
            color: [tone(c, k * 0.5), tone(c, k * 1.15)],
        });
        // Épis des graminées hautes.
        if tall && len > 0.55 && i % 4 == 0 {
            let straw = tone([0.43, 0.385, 0.26], rng.range(0.8, 1.1));
            for j in 0..26 {
                let t = 0.72 + 0.28 * j as f32 / 26.0;
                let (p, a) = path[(t * (path.len() - 1) as f32) as usize];
                let turn = if j % 2 == 0 { 0.5 } else { -0.5 };
                art.stroke(&Stroke {
                    at: p,
                    angle: a + turn,
                    bend: 0.0,
                    len: 0.034 * (1.25 - (t - 0.72) * 3.0),
                    width: [0.007, 0.003],
                    color: [straw, tone(straw, 1.15)],
                });
            }
        }
    }
}

/// Fronde de fougère : pennes découpées, de plus en plus courtes.
fn fern(art: &mut Art, rng: &mut Rng) {
    let stem = [[0.32, 0.27, 0.15], [0.3, 0.36, 0.16]];
    let axis = art.stroke(&Stroke {
        at: [0.5, 0.0],
        angle: FRAC_PI_2,
        bend: 0.0,
        len: 0.96,
        width: [0.016, 0.004],
        color: stem,
    });
    for k in 0..52 {
        let t = 0.1 + 0.89 * (k / 2) as f32 / 26.0;
        let side = if k % 2 == 0 { 1.0f32 } else { -1.0 };
        let (p, a) = axis[(t * (axis.len() - 1) as f32) as usize];
        let len = 0.44 * smoothstep(-0.12, 0.3, t) * (1.0 - t).powf(0.75) + 0.012;
        let c = blend([0.2, 0.275, 0.105], [0.33, 0.39, 0.165], rng.unit());
        let c = tone(c, lerp(0.75, 1.1, t) * rng.range(0.9, 1.1));
        let penna = art.stroke(&Stroke {
            at: p,
            angle: a - side * rng.range(1.15, 1.3),
            bend: side * 0.25,
            len: len * rng.range(0.92, 1.05),
            width: [0.007, 0.004],
            color: [c, c],
        });
        let teeth = (len / 0.0105) as usize;
        for j in 0..teeth {
            let u = j as f32 / teeth as f32;
            let (q, b) = penna[(u * (penna.len() - 1) as f32) as usize];
            for turn in [1.15, -1.15] {
                art.stroke(&Stroke {
                    at: q,
                    angle: b + turn,
                    bend: -0.3 * turn,
                    len: 0.021 * (1.05 - u),
                    width: [0.0095, 0.004],
                    color: [tone(c, 0.82), tone(c, 1.08)],
                });
            }
        }
    }
}

/// Herbes folles : feuilles larges, ombelles et boutons d'or.
fn weeds(art: &mut Art, rng: &mut Rng) {
    blades(art, rng, 45, false);
    for k in 0..15 {
        let x = 0.5 + rng.range(-0.3, 0.3);
        let len = rng.range(0.35, 0.86);
        let green = blend([0.2, 0.28, 0.12], [0.3, 0.37, 0.17], rng.unit());
        let stem = art.stroke(&Stroke {
            at: [x, 0.0],
            angle: FRAC_PI_2 - (x - 0.5) * 0.7,
            bend: rng.range(-0.3, 0.3),
            len,
            width: [0.011, 0.006],
            color: [tone(green, 0.6), green],
        });
        for j in 0..9 {
            let t = j as f32 / 10.0;
            let (p, a) = stem[(t * stem.len() as f32) as usize];
            let turn = if j % 2 == 0 { 0.95 } else { -0.95 };
            let c = tone(green, rng.range(0.7, 1.1) * lerp(0.65, 1.1, t));
            art.leaf(p, a + turn, 0.16 * (1.15 - t), Shape::Oval, c);
        }
        let (tip, a) = stem[stem.len() - 1];
        match k % 5 {
            0 | 1 => {
                for j in 0..15 {
                    let u = j as f32 / 14.0 - 0.5;
                    let q = step(tip, a - u * 2.2, 0.06);
                    art.stroke(&Stroke {
                        at: tip,
                        angle: a - u * 2.2,
                        bend: 0.0,
                        len: 0.06,
                        width: [0.004, 0.004],
                        color: [green; 2],
                    });
                    let r = 0.011 * art.n as f32;
                    art.dab(q, r, tone([0.8, 0.8, 0.72], rng.range(0.8, 1.0)));
                }
            }
            2 => {
                let r = 0.017 * art.n as f32;
                art.dab(tip, r, [0.78, 0.66, 0.16]);
            }
            _ => {}
        }
    }
}

/// Assemble une planche de cases carrées, avec un fond transparent de teinte moyenne.
fn sheet(size: u32, seed: u64, draw: impl Fn(usize, &mut Art, &mut Rng) + Sync) -> PbrTextures {
    let size = size as usize;
    let cell = (size / 2).max(1);
    let tiles: Vec<Vec<[u8; 4]>> = (0..4)
        .into_par_iter()
        .map(|k| {
            let n = cell * FINE;
            let mut art = Art { n, px: vec![None; n * n] };
            draw(k, &mut art, &mut Rng::new(mix(seed ^ (k as u64 + 1))));
            reduce(&art.px, [n, n])
        })
        .collect();
    let mut albedo = vec![0; size * size * 4];
    for (k, tile) in tiles.iter().enumerate() {
        blit(&mut albedo, size, tile, cell, [k % 2 * cell, k / 2 * cell]);
    }
    flat(size, albedo)
}

/// Copie une case de largeur `width` dans l'image, à la position donnée.
pub fn blit(image: &mut [u8], size: usize, tile: &[[u8; 4]], width: usize, at: [usize; 2]) {
    for (j, row) in tile.chunks_exact(width).enumerate() {
        let o = ((at[1] + j) * size + at[0]) * 4;
        if o + width * 4 <= image.len() {
            image[o..o + width * 4].copy_from_slice(row.as_flattened());
        }
    }
}

/// Réduit de moitié : l'alpha devient la part couverte, les vides prennent la teinte
/// moyenne pour ne pas laisser de liseré.
pub fn reduce(px: &[Option<V3>], [w, h]: [usize; 2]) -> Vec<[u8; 4]> {
    let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
    for c in px.iter().flatten() {
        sum = std::array::from_fn(|k| sum[k] + c[k]);
        count += 1.0;
    }
    let mean = sum.map(|v| v / count.max(1.0));
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut out = Vec::with_capacity(w * h / (FINE * FINE));
    for j in 0..h / FINE {
        for i in 0..w / FINE {
            let (mut c, mut a) = ([0.0f32; 3], 0.0f32);
            for y in 0..FINE {
                for x in 0..FINE {
                    if let Some(p) = px[(j * FINE + y) * w + i * FINE + x] {
                        c = std::array::from_fn(|k| c[k] + p[k]);
                        a += 1.0;
                    }
                }
            }
            let c = if a > 0.0 { c.map(|v| v / a) } else { mean };
            let a = a / (FINE * FINE) as f32;
            out.push([byte(c[0]), byte(c[1]), byte(c[2]), byte(a)]);
        }
    }
    out
}

/// Complète un albédo par des normales planes et une matière mate uniforme.
pub fn flat(size: usize, albedo: Vec<u8>) -> PbrTextures {
    let n = size * size;
    PbrTextures {
        size: size as u32,
        albedo,
        normal: [128, 128, 255, 255].repeat(n),
        orm: [255, 215, 0, 255].repeat(n),
    }
}

pub fn needles(size: u32, seed: u64) -> PbrTextures {
    sheet(size, seed, |k, art, rng| match Tile(k as u8) {
        SPRUCE => spruce(art, rng),
        FIR => fir(art, rng),
        PINE => pine(art, rng),
        _ => larch(art, rng),
    })
}

pub fn leaves(size: u32, seed: u64) -> PbrTextures {
    sheet(size, seed, |k, art, rng| {
        let s = match Tile(k as u8) {
            BEECH => Spray {
                laterals: 20,
                gap: 0.036,
                leaf: 0.076,
                shape: Shape::Oval,
                dark: [0.195, 0.25, 0.125],
                light: [0.315, 0.375, 0.19],
            },
            LOBED => Spray {
                laterals: 15,
                gap: 0.055,
                leaf: 0.115,
                shape: Shape::Oak,
                dark: [0.19, 0.24, 0.12],
                light: [0.305, 0.355, 0.18],
            },
            BIRCH => Spray {
                laterals: 15,
                gap: 0.036,
                leaf: 0.056,
                shape: Shape::Birch,
                dark: [0.235, 0.285, 0.14],
                light: [0.37, 0.405, 0.205],
            },
            _ => return shrub(art, rng),
        };
        spray(art, rng, &s);
    })
}

pub fn grass(size: u32, seed: u64) -> PbrTextures {
    sheet(size, seed, |k, art, rng| match Tile(k as u8) {
        MEADOW => blades(art, rng, 150, false),
        TALL => blades(art, rng, 120, true),
        FERN => fern(art, rng),
        _ => weeds(art, rng),
    })
}
