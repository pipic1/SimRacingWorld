//! Lecture de la photo aérienne : où sont les arbres, les haies et les champs moissonnés.
//!
//! Vu du ciel, un houppier est sombre et grumeleux, un chaume est clair et tire sur le roux,
//! un pré est clair et vert. Seules les bottes et l'essence exacte ne se lisent pas : la photo
//! assemblée descend rarement sous un mètre par pixel.

use crate::aerial::{blur, light};
use crate::geom::{V2, V3, smoothstep};
use image::imageops::FilterType;
use track_core::AerialImagery;

/// Taille visée d'une maille (m).
const CELL: f32 = 1.2;
const MAX_CELLS: u32 = 2048;

pub struct Survey {
    min: V2,
    size: V2,
    n: [usize; 2],
    /// Par maille : couvert arboré, chaume, part de feuillus, haie ou arbre isolé (0 à 1).
    cells: Vec<[f32; 4]>,
}

/// Ce que la photo montre en un point.
#[derive(Debug, Clone, Copy)]
pub struct Seen {
    pub wood: f32,
    pub straw: f32,
    pub leafy: f32,
    /// Couvert étroit : haie, bosquet ou arbre seul, par opposition au cœur d'un bois.
    pub narrow: f32,
}

impl Survey {
    pub fn read(imagery: &AerialImagery) -> Option<Self> {
        if !imagery.is_consistent() {
            return None;
        }
        let img = image::load_from_memory(&imagery.jpeg).ok()?.to_rgb8();
        let n: [u32; 2] = std::array::from_fn(|k| {
            let own = [img.width(), img.height()][k];
            ((imagery.size[k] / CELL) as u32).clamp(8, MAX_CELLS).min(own)
        });
        let img = image::imageops::resize(&img, n[0], n[1], FilterType::Triangle);
        let colors: Vec<V3> =
            img.pixels().map(|p| p.0.map(|v| (v as f32 / 255.0).powf(2.2))).collect();
        let n = n.map(|v| v as usize);
        let cells = read(&colors, n[0], imagery.size[0] / n[0] as f32);
        Some(Self { min: imagery.min, size: imagery.size, n, cells })
    }

    /// `None` hors de la photo.
    pub fn at(&self, p: V2) -> Option<Seen> {
        let q: V2 = std::array::from_fn(|k| (p[k] - self.min[k]) / self.size[k]);
        if q.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return None;
        }
        let g: V2 = std::array::from_fn(|k| {
            (q[k] * self.n[k] as f32 - 0.5).clamp(0.0, self.n[k] as f32 - 1.0)
        });
        let (i, j) = (g[0] as usize, g[1] as usize);
        let (u, v) = (g[0].fract(), g[1].fract());
        let cell = |a: usize, b: usize| {
            self.cells[(j + b).min(self.n[1] - 1) * self.n[0] + (i + a).min(self.n[0] - 1)]
        };
        let (a, b, c, d) = (cell(0, 0), cell(1, 0), cell(0, 1), cell(1, 1));
        let [wood, straw, leafy, narrow] = std::array::from_fn(|k| {
            (a[k] * (1.0 - u) + b[k] * u) * (1.0 - v) + (c[k] * (1.0 - u) + d[k] * u) * v
        });
        Some(Seen { wood, straw, leafy, narrow })
    }
}

fn read(colors: &[V3], width: usize, cell: f32) -> Vec<[f32; 4]> {
    let radius = |m: f32| (m / cell).round().max(1.0) as usize;
    let stats: Vec<V3> = colors
        .iter()
        .map(|c| {
            let l = light(*c);
            [l, l * l, c[0] - c[1]]
        })
        .collect();
    let (near, around) = (blur(&stats, width, radius(1.5)), blur(&stats, width, radius(5.0)));
    let tones = blur(colors, width, radius(5.0));
    let mut sorted: Vec<f32> = near.iter().step_by(5).map(|s| s[0]).collect();
    sorted.sort_by(f32::total_cmp);
    // Clarté du terrain ouvert. Bornée : une photo toute boisée n'en contient pas.
    let open = sorted[sorted.len() * 4 / 5].clamp(0.13, 0.30);
    let raw: Vec<V3> = near
        .iter()
        .zip(&around)
        .enumerate()
        .map(|(k, (n, a))| {
            let (l, wide) = (n[0].max(1e-4), a[0].max(1e-4));
            let red = n[2] / l;
            let grain = (a[1] - a[0] * a[0]).max(0.0).sqrt() / wide;
            let dark = smoothstep(0.48, 0.26, l / open);
            // Dans un bois, les cimes éclairées restent entourées d'ombres.
            let mass = smoothstep(0.62, 0.38, wide / open) * smoothstep(0.16, 0.30, grain);
            // Un houppier reste plus vert que rouge : écarte sols bruns, asphalte et ombres neutres.
            let green = smoothstep(-0.04, 0.06, -red);
            let wood = (dark.max(mass) * green).clamp(0.0, 1.0);
            // Paille et terre sont jaunes ; une carrière ou un toit tire sur le mauve.
            let yellow = smoothstep(0.07, 0.15, (tones[k][1] - tones[k][2]) / wide);
            // Moyenne élargie : la compression de la photo mite les teintes par blocs.
            let warm = 0.3 * red + 0.7 * a[2] / wide;
            let straw = smoothstep(-0.01, 0.045, warm) * smoothstep(0.5, 0.7, l / open) * yellow;
            [wood, straw * (1.0 - wood), 0.0]
        })
        .collect();
    let wood = blur(&raw, width, 1);
    // Un chemin ou un toit clair est trop étroit pour un champ.
    let broad = blur(&raw, width, radius(7.0));
    let core = blur(&raw, width, radius(11.0));
    // Les résineux tirent sur le bleu : comparés à la moyenne des bois de la même photo.
    let hue = |c: &V3| (c[1] - c[2]) / light(*c).max(1e-4);
    let mut hues: Vec<f32> = wood
        .iter()
        .zip(&tones)
        .step_by(7)
        .filter(|(w, _)| w[0] > 0.6)
        .map(|(_, c)| hue(c))
        .collect();
    hues.sort_by(f32::total_cmp);
    let middle = hues.get(hues.len() / 2).copied().unwrap_or(0.0);
    (0..colors.len())
        .map(|k| {
            let straw = wood[k][1] * smoothstep(0.45, 0.65, broad[k][1]);
            let leafy = smoothstep(-0.18, 0.18, hue(&tones[k]) - middle);
            [wood[k][0], straw, leafy, smoothstep(0.72, 0.5, core[k][0])]
        })
        .collect()
}
