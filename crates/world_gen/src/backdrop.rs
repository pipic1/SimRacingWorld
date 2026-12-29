//! Montagnes à l'horizon : relief polaire décimé et texture unique calculée sur le
//! relief complet.
//!
//! La décimation (triangles rectangles emboîtés, sans fissure) borne l'erreur vue
//! depuis la route : lignes de crête fines, versants cachés grossiers.

use crate::geom::{V2, V3, cross, dot, lerp, normalize, smoothstep};
use crate::landscape::Climate;
use crate::noise::{fbm, value};
use crate::relief::Relief;
use crate::{Backdrop, BackdropSector, MeshData};
use rayon::prelude::*;
use std::f32::consts::TAU;
use track_core::Panorama;

/// Côté d'une tuile de décimation, en mailles.
const TILE: usize = 64;
const MAX_TRIANGLES: usize = 85_000;
/// Plus grande maille à l'approche du terrain détaillé.
const SEAM_EDGE: f32 = 90.0;

/// Grille de travail : anneaux du panorama, dédoublés, prolongés vers le centre.
struct Grid {
    center: V2,
    /// Azimuts (multiple de [`TILE`]) et anneaux (multiple de [`TILE`], plus un).
    na: usize,
    nr: usize,
    radii: Vec<f32>,
    /// Altitudes réelles, sans courbure.
    height: Vec<f32>,
    /// Pente en x et z.
    gradient: Vec<V2>,
    /// Creux local, normalisé.
    hollow: Vec<f32>,
    /// Enfouissement sous le terrain détaillé (0 dehors, 1 à une case du bord).
    buried: Vec<f32>,
}

impl Grid {
    fn new(relief: &Relief, pano: &Panorama) -> Self {
        let na = (pano.azimuths as usize).div_ceil(TILE).clamp(12, 48) * TILE;
        let mut radii: Vec<f32> = Vec::new();
        for w in pano.radii.windows(2) {
            radii.push(w[0]);
            if pano.radii.len() < 256 {
                radii.push((w[0] * w[1]).sqrt());
            }
        }
        radii.push(pano.radii[pano.radii.len() - 1]);
        // Vers le centre : compléter les tuiles et passer sous le terrain détaillé.
        let clear = relief.uncovered_distance(pano.center);
        let ratio = (radii[1] / radii[0]).max(1.01);
        let mut inner = radii[0];
        let mut head = Vec::new();
        while !(radii.len() + head.len() - 1).is_multiple_of(TILE)
            || (inner > clear && inner > 60.0)
        {
            inner /= ratio;
            head.push(inner);
        }
        head.reverse();
        head.extend(radii);
        let radii = head;
        let nr = radii.len();
        let center = pano.center;
        let place = |k: usize| {
            let (s, c) = ((k % na) as f32 / na as f32 * TAU).sin_cos();
            let r = radii[k / na];
            [center[0] + r * s, center[1] - r * c]
        };
        let (height, buried): (Vec<f32>, Vec<f32>) = (0..na * nr)
            .into_par_iter()
            .map(|k| {
                let p = place(k);
                (relief.natural(p[0], p[1]), relief.covered(p))
            })
            .unzip();
        let mut g = Self {
            center,
            na,
            nr,
            radii,
            height,
            gradient: Vec::new(),
            hollow: Vec::new(),
            buried,
        };
        g.gradient = (0..na * nr).into_par_iter().map(|k| g.slope_at(k % na, k / na)).collect();
        g.hollow = g.hollows();
        g
    }

    fn at(&self, a: usize, r: usize) -> usize {
        r.min(self.nr - 1) * self.na + a % self.na
    }

    fn slope_at(&self, a: usize, r: usize) -> V2 {
        let h = |a: usize, r: usize| self.height[self.at(a, r)];
        let (lo, hi) = (r.saturating_sub(1), (r + 1).min(self.nr - 1));
        let radial = (h(a, hi) - h(a, lo)) / (self.radii[hi] - self.radii[lo]);
        let arc = 2.0 * TAU / self.na as f32 * self.radii[r];
        let around = (h(a + 1, r) - h(a + self.na - 1, r)) / arc;
        let (s, c) = (a as f32 / self.na as f32 * TAU).sin_cos();
        [radial * s + around * c, -radial * c + around * s]
    }

    /// Altitude moyenne alentour moins altitude, rapportée à la taille du voisinage.
    fn hollows(&self) -> Vec<f32> {
        let (da, dr) = ((self.na / 170).max(2), 3);
        let rows: Vec<f32> = (0..self.na * self.nr)
            .into_par_iter()
            .map(|k| {
                let (a, r) = (k % self.na, k / self.na);
                (0..=2 * da).map(|d| self.height[self.at(a + self.na + d - da, r)]).sum::<f32>()
                    / (2 * da + 1) as f32
            })
            .collect();
        (0..self.na * self.nr)
            .into_par_iter()
            .map(|k| {
                let (a, r) = (k % self.na, k / self.na);
                let (lo, hi) = (r.saturating_sub(dr), (r + dr).min(self.nr - 1));
                let mean =
                    (lo..=hi).map(|q| rows[self.at(a, q)]).sum::<f32>() / (hi - lo + 1) as f32;
                let size = self.radii[r] * da as f32 * TAU / self.na as f32;
                ((mean - self.height[k]) / (0.35 * size)).clamp(-1.0, 1.0)
            })
            .collect()
    }

    /// Interpolation bilinéaire aux coordonnées `(azimut, anneau)` fractionnaires.
    fn blend<const N: usize>(&self, a: f32, r: f32, f: impl Fn(usize) -> [f32; N]) -> [f32; N] {
        let (ia, ir) = (a.floor(), r.floor());
        let (ta, tr) = (a - ia, r - ir);
        let (ia, ir) = (ia as usize, ir as usize);
        let q = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| f(self.at(ia + i, ir + j)));
        std::array::from_fn(|k| lerp(lerp(q[0][k], q[1][k], ta), lerp(q[2][k], q[3][k], ta), tr))
    }

    fn radius(&self, r: f32) -> f32 {
        let i = (r as usize).min(self.nr - 2);
        lerp(self.radii[i], self.radii[i + 1], r - i as f32)
    }

    /// Sommet du maillage, courbure et enfouissement compris.
    fn vertex(&self, k: usize) -> V3 {
        let (a, r) = (k % self.na, self.radii[k / self.na]);
        let (s, c) = (a as f32 / self.na as f32 * TAU).sin_cos();
        let b = self.buried[k];
        let sink = if b > 0.0 { 1.5 + 30.0 * b } else { 0.0 };
        [
            self.center[0] + r * s,
            self.height[k] - Panorama::curvature_drop(r) - sink,
            self.center[1] - r * c,
        ]
    }

    /// Normale adoucie pour l'ombrage du maillage décimé.
    fn normal(&self, k: usize) -> V3 {
        let (a, r) = (k % self.na, k / self.na);
        let mut g = [0.0; 2];
        for (da, dr, w) in
            [(0, 1, 2.0), (2, 1, 1.0), (self.na - 2, 1, 1.0), (0, 0, 1.0), (0, 2, 1.0)]
        {
            let q = self.gradient[self.at(a + da, (r + dr).saturating_sub(1))];
            g = [g[0] + q[0] * w / 6.0, g[1] + q[1] * w / 6.0];
        }
        normalize([-g[0], 1.0, -g[1]])
    }
}

/// Triangle d'une tuile : extrémités de l'hypoténuse puis angle droit.
type Tri = [[usize; 2]; 3];

fn mid(t: &Tri) -> [usize; 2] {
    [(t[0][0] + t[1][0]) / 2, (t[0][1] + t[1][1]) / 2]
}

fn children(t: &Tri) -> [Tri; 2] {
    let m = mid(t);
    [[t[2], t[0], m], [t[1], t[2], m]]
}

fn roots(ta: usize, tr: usize) -> [Tri; 2] {
    let (a, r) = (ta * TILE, tr * TILE);
    let (b, s) = (a + TILE, r + TILE);
    [[[a, r], [b, s], [b, r]], [[b, s], [a, r], [a, s]]]
}

struct Mesher<'a> {
    grid: &'a Grid,
    /// Erreur angulaire propagée des feuilles vers la racine.
    error: Vec<f32>,
}

impl<'a> Mesher<'a> {
    fn new(grid: &'a Grid, eye: f32, spread: f32) -> Self {
        let weight = visibility(grid, eye, spread);
        let mut levels: Vec<Vec<Tri>> = vec![
            (0..grid.na / TILE)
                .flat_map(|a| (0..(grid.nr - 1) / TILE).flat_map(move |r| roots(a, r)))
                .collect(),
        ];
        // 2 log2(TILE) divisions mènent aux demi-mailles, indivisibles.
        for _ in 0..2 * TILE.ilog2() - 1 {
            let last = &levels[levels.len() - 1];
            levels.push(last.iter().flat_map(children).collect());
        }
        let mut error = vec![0.0f32; grid.na * grid.nr];
        for (depth, level) in levels.iter().enumerate().rev() {
            let leaf = depth + 1 == levels.len();
            let found: Vec<(usize, f32)> = level
                .par_iter()
                .map(|t| {
                    let m = mid(t);
                    let k = grid.at(m[0], m[1]);
                    let [a, b] = [t[0], t[1]].map(|q| grid.at(q[0], q[1]));
                    let r = grid.radii[m[1]];
                    let flat = 0.5 * (grid.height[a] + grid.height[b]);
                    let mut e = (grid.height[k] - flat).abs() / r * weight[k];
                    if t[0][0].abs_diff(t[1][0]).max(t[0][1].abs_diff(t[1][1])) > TILE / 2 {
                        e = f32::MAX;
                    }
                    let near =
                        [k, a, b].iter().any(|q| grid.buried[*q] > 0.0) || r < 1.15 * grid.radii[0];
                    if near && [k, a, b].iter().any(|q| grid.buried[*q] < 1.0) {
                        let (p, q) = (grid.vertex(a), grid.vertex(b));
                        if (p[0] - q[0]).hypot(p[2] - q[2]) > SEAM_EDGE {
                            e = f32::MAX;
                        }
                    }
                    if !leaf {
                        for c in children(t) {
                            let q = mid(&c);
                            e = e.max(error[grid.at(q[0], q[1])]);
                        }
                    }
                    (k, e)
                })
                .collect();
            for (k, e) in found {
                error[k] = error[k].max(e);
            }
        }
        Self { grid, error }
    }

    fn splits(&self, t: &Tri, limit: f32) -> bool {
        let m = mid(t);
        t[0][0].abs_diff(t[1][0]) + t[0][1].abs_diff(t[1][1]) > 1
            && (t[0][0] + t[1][0]).is_multiple_of(2)
            && (t[0][1] + t[1][1]).is_multiple_of(2)
            && self.error[self.grid.at(m[0], m[1])] > limit
    }

    fn collect(&self, t: Tri, limit: f32, out: &mut Vec<Tri>) {
        if self.splits(&t, limit) {
            for c in children(&t) {
                self.collect(c, limit, out);
            }
        } else if t.iter().any(|q| self.grid.buried[self.grid.at(q[0], q[1])] < 1.0) {
            out.push(t);
        }
    }

    fn extract(&self, limit: f32) -> Vec<Vec<Tri>> {
        (0..self.grid.na / TILE)
            .into_par_iter()
            .map(|a| {
                let mut out = Vec::new();
                for r in 0..(self.grid.nr - 1) / TILE {
                    for t in roots(a, r) {
                        self.collect(t, limit, &mut out);
                    }
                }
                out
            })
            .collect()
    }

    /// Plus petite erreur tenant dans le budget.
    fn fit(&self) -> (f32, Vec<Vec<Tri>>) {
        let (mut lo, mut hi) = (1e-5f32, 0.2f32);
        for _ in 0..12 {
            let e = (lo * hi).sqrt();
            let n: usize = self.extract(e).iter().map(Vec::len).sum();
            if n > MAX_TRIANGLES { lo = e } else { hi = e }
        }
        (hi, self.extract(hi))
    }

    /// Normale interpolée du maillage décimé aux coordonnées de grille données.
    fn shading_normal(&self, a: f32, r: f32, limit: f32, normals: &[V3]) -> V3 {
        let (ta, tr) = (
            (a as usize / TILE).min(self.grid.na / TILE - 1),
            (r as usize / TILE).min((self.grid.nr - 1) / TILE - 1),
        );
        let p = [a, r];
        let side = |u: [usize; 2], v: [usize; 2]| {
            (v[0] as f32 - u[0] as f32) * (p[1] - u[1] as f32)
                - (v[1] as f32 - u[1] as f32) * (p[0] - u[0] as f32)
        };
        let [first, second] = roots(ta, tr);
        let mut t = if side(first[0], first[1]) <= 0.0 { first } else { second };
        while self.splits(&t, limit) {
            let m = mid(&t);
            let [l, r] = children(&t);
            // L'angle droit et le milieu séparent les deux enfants.
            t = if side(t[2], m) * side_of(t[2], m, t[0]) >= 0.0 { l } else { r };
        }
        let whole = side_of(t[0], t[1], t[2]);
        let w = [side(t[1], t[2]) / whole, side(t[2], t[0]) / whole, side(t[0], t[1]) / whole];
        let n = t.map(|q| normals[self.grid.at(q[0], q[1])]);
        normalize(std::array::from_fn(|k| (0..3).map(|i| w[i] * n[i][k]).sum()))
    }
}

fn side_of(u: [usize; 2], v: [usize; 2], p: [usize; 2]) -> f32 {
    let f = |a: usize, b: usize| a as f32 - b as f32;
    f(v[0], u[0]) * f(p[1], u[1]) - f(v[1], u[1]) * f(p[0], u[0])
}

/// Poids de l'erreur : fort sur les crêtes qui se découpent, faible sur ce que des
/// reliefs plus proches cachent. `spread` = étendue de la route autour du centre.
fn visibility(g: &Grid, eye: f32, spread: f32) -> Vec<f32> {
    let mut out = vec![0.0; g.na * g.nr];
    for a in 0..g.na {
        let angle = |r: usize| {
            (g.height[g.at(a, r)] - Panorama::curvature_drop(g.radii[r]) - eye) / g.radii[r]
        };
        let sky = (0..g.nr).map(angle).fold(f32::MIN, f32::max);
        let mut top = f32::MIN;
        for r in 0..g.nr {
            let now = angle(r);
            let slack = 0.006 + 0.15 * spread / g.radii[r];
            let hidden = smoothstep(slack, slack + 0.05, top - now);
            let crest = now >= top && r + 1 < g.nr && angle(r + 1) < now;
            let boost = if now > sky - 0.0015 {
                3.5
            } else if crest {
                2.0
            } else {
                1.0
            };
            out[r * g.na + a] = lerp(boost, 0.06, hidden);
            top = top.max(now);
        }
    }
    // Une crête est rarement alignée sur un anneau : on épaissit d'un azimut.
    let wide = |k: usize| {
        let (a, r) = (k % g.na, k / g.na);
        out[k].max(out[g.at(a + 1, r)]).max(out[g.at(a + g.na - 1, r)])
    };
    (0..out.len()).map(wide).collect()
}

/// `None` sans panorama exploitable.
pub fn build(relief: &Relief, size: [u32; 2]) -> Option<Backdrop> {
    let pano = relief.project.panorama.as_ref().filter(|p| p.is_consistent())?;
    let grid = Grid::new(relief, pano);
    let nodes = &relief.main.nodes;
    let eye = nodes.iter().map(|n| n.pos[1]).sum::<f32>() / nodes.len() as f32 + 2.0;
    let spread = nodes
        .iter()
        .map(|n| (n.pos[0] - grid.center[0]).hypot(n.pos[2] - grid.center[1]))
        .fold(0.0, f32::max);
    let mesher = Mesher::new(&grid, eye, spread);
    let (limit, tiles) = mesher.fit();
    let normals: Vec<V3> = (0..grid.na * grid.nr).into_par_iter().map(|k| grid.normal(k)).collect();
    let group = tiles.len().div_ceil(24);
    let sectors =
        tiles.par_chunks(group).filter_map(|part| sector(&grid, part, &normals)).collect();
    let size = [size[0].clamp(64, 8192), size[1].clamp(32, 4096)];
    let (albedo, normal) = textures(relief, &grid, &mesher, limit, &normals, size);
    Some(Backdrop { sectors, texture_size: size, albedo, normal })
}

fn sector(grid: &Grid, tiles: &[Vec<Tri>], normals: &[V3]) -> Option<BackdropSector> {
    let mut ids = std::collections::HashMap::new();
    let mut mesh = MeshData::default();
    for t in tiles.iter().flatten() {
        for q in t {
            // L'azimut n'est pas réduit : le raccord garde `u = 1`.
            let id = *ids.entry(*q).or_insert_with(|| {
                let k = grid.at(q[0], q[1]);
                mesh.positions.push(grid.vertex(k));
                mesh.normals.push(normals[k]);
                mesh.uvs
                    .push([q[0] as f32 / grid.na as f32, 1.0 - q[1] as f32 / (grid.nr - 1) as f32]);
                mesh.positions.len() as u32 - 1
            });
            mesh.indices.push(id);
        }
    }
    if mesh.indices.is_empty() {
        return None;
    }
    for t in mesh.indices.chunks_mut(3) {
        let [a, b, c] = [t[0], t[1], t[2]].map(|k| mesh.positions[k as usize]);
        if (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]) < 0.0 {
            t.swap(1, 2);
        }
    }
    let n = mesh.positions.len() as f32;
    let origin: V3 = std::array::from_fn(|k| {
        (mesh.positions.iter().map(|p| p[k] as f64).sum::<f64>() / n as f64).round() as f32
    });
    for p in &mut mesh.positions {
        *p = std::array::from_fn(|k| p[k] - origin[k]);
    }
    Some(BackdropSector { origin, mesh })
}

fn textures(
    relief: &Relief,
    grid: &Grid,
    mesher: &Mesher,
    limit: f32,
    normals: &[V3],
    [w, h]: [u32; 2],
) -> (Vec<u8>, Vec<u8>) {
    // Au loin, un massif sans aucun arbre ne serait pas crédible.
    let near = Climate::new(relief.project);
    let distant = Climate { forest_density: near.forest_density.max(0.5), ..near };
    let texels: Vec<[[u8; 4]; 2]> = (0..w * h)
        .into_par_iter()
        .map(|k| {
            let u = ((k % w) as f32 + 0.5) / w as f32;
            let v = ((k / w) as f32 + 0.5) / h as f32;
            let (a, r) = (u * grid.na as f32, (1.0 - v) * (grid.nr - 1) as f32);
            let (s, c) = (u * TAU).sin_cos();
            let radius = grid.radius(r);
            let p = [grid.center[0] + radius * s, grid.center[1] - radius * c];
            let [height, gx, gz, hollow, buried] = grid.blend(a, r, |k| {
                let g = grid.gradient[k];
                [grid.height[k], g[0], g[1], grid.hollow[k], grid.buried[k]]
            });
            if buried >= 1.0 {
                return [[90, 100, 60, 255], [128, 128, 255, 255]];
            }
            let grain = radius * TAU / w as f32;
            let far = smoothstep(800.0, 3500.0, relief.covered_gap(p));
            let climate = Climate {
                forest_density: lerp(near.forest_density, distant.forest_density, far),
                ..near
            };
            let cover = climate.cover(p, height, [gx, gz], hollow, 1.6 * grain);
            let mut color = climate.color(&cover, p, height, [gx, gz], 1.6 * grain, far);

            // Relief fin sous la maille, en coordonnées conformes (azimut, log du rayon) :
            // même finesse apparente à toute distance.
            let q = [u * w as f32 / 9.0, radius.ln() / TAU * w as f32 / 9.0];
            let period = (w / 9) as i32;
            let q = [q[0] * period as f32 / (w as f32 / 9.0), q[1]];
            let bump = |d: V2| {
                let f = fbm(climate.seed ^ 0x91, q[0] + d[0], q[1] + d[1], period, 2);
                let ridge = value(
                    climate.seed ^ 0x92,
                    q[0] * 0.5 + d[0] * 0.5,
                    q[1] * 0.5 + d[1] * 0.5,
                    period / 2,
                );
                f - 0.8 * ridge.abs()
            };
            let (e, base) = (0.25, bump([0.0, 0.0]));
            let detail = [(bump([e, 0.0]) - base) / e, (bump([0.0, e]) - base) / e];
            let soft = 1.0 - cover.snow;
            let strength = lerp(0.07, 0.0, cover.snow)
                + soft * (0.5 * cover.rock + 0.22 * cover.forest + 0.14 * cover.scree)
                + 0.05 * cover.snow;
            let rough = [detail[0] * strength, detail[1] * strength];
            let g = [gx + rough[0] * c + rough[1] * s, gz + rough[0] * s - rough[1] * c];
            let world = normalize([-g[0], 1.0, -g[1]]);

            let shadow =
                1.0 - 0.42 * smoothstep(0.0, 0.9, hollow) + 0.1 * smoothstep(0.0, -0.8, hollow);
            let cavity = 1.0 + 0.4 * strength * base;
            color = color.map(|v| v * shadow * cavity);

            let n = mesher.shading_normal(a, r, limit, normals);
            let [t, b] = frame(n, [c, 0.0, s]);
            let local = normalize([dot(world, t), dot(world, b), dot(world, n).max(0.05)]);
            let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            let srgb = |v: f32| {
                let v = v.clamp(0.0, 1.0);
                byte(if v < 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 })
            };
            let [nx, ny, nz] = local.map(|v| byte(v * 0.5 + 0.5));
            [[srgb(color[0]), srgb(color[1]), srgb(color[2]), 255], [nx, ny, nz, 255]]
        })
        .collect();
    (texels.iter().flat_map(|t| t[0]).collect(), texels.iter().flat_map(|t| t[1]).collect())
}

/// Tangente (azimut croissant) et bitangente (vers l'horizon, `v` décroissant) : celles
/// que MikkTSpace déduit des UV.
fn frame(n: V3, along: V3) -> [V3; 2] {
    let rise = -dot(n, along) / n[1].max(0.05);
    let t = normalize([along[0], rise, along[2]]);
    [t, cross(n, t)]
}
