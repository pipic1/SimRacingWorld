//! Lecture de la photo aérienne : où sont les arbres, les haies et les champs moissonnés.
//!
//! Vu du ciel, un houppier est sombre et grumeleux, un chaume est clair et tire sur le roux,
//! un pré est clair et vert. Seules les bottes et l'essence exacte ne se lisent pas : la photo
//! assemblée descend rarement sous un mètre par pixel.

use crate::aerial::{blur, light};
use crate::geom::{V2, V3, smoothstep};
use image::imageops::FilterType;
use track_core::AerialImagery;

/// Taille visée d'une maille (m) : assez fine pour isoler haies (4–6 m) et petits bosquets.
const CELL: f32 = 1.0;
const MAX_CELLS: u32 = 2048;

pub struct Survey {
    min: V2,
    size: V2,
    n: [usize; 2],
    /// Par maille : couvert arboré, chaume, part de feuillus, haie ou arbre isolé (0 à 1).
    cells: Vec<[f32; 4]>,
    /// Clarté linéaire brute par maille (pour détecter les bandes enherbées/clôturées en bord de route).
    luma: Vec<f32>,
    /// Teinte saisonnière déduite de la chrominance réelle des houppiers sur la photo (RGB linéaire).
    foliage_tint: [f32; 3],
    /// Arbres isolés repérés en plein champ/pré (coordonnées locales `[x, z]`).
    isolated: Vec<V2>,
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
        let cell_m = imagery.size[0] / n[0] as f32;
        let luma: Vec<f32> = colors.iter().map(|c| light(*c)).collect();
        let (cells, foliage_tint, isolated) =
            read_with_meta(&colors, n[0], n[1], cell_m, imagery.min, imagery.size);
        Some(Self { min: imagery.min, size: imagery.size, n, cells, luma, foliage_tint, isolated })
    }

    /// Multiplicateur RGB linéaire reflétant la saison/teinte réelle des houppiers de la photo.
    pub fn foliage_tint(&self) -> [f32; 3] {
        self.foliage_tint
    }

    /// Arbres solitaires détectés au milieu des prés/champs ouverts sur la photo.
    pub fn isolated_trees(&self) -> &[V2] {
        &self.isolated
    }

    fn luma_at(&self, p: V2) -> Option<f32> {
        let q: V2 = std::array::from_fn(|k| (p[k] - self.min[k]) / self.size[k]);
        if q.iter().any(|v| !(0.0..=1.0).contains(v)) {
            return None;
        }
        let g: V2 = std::array::from_fn(|k| {
            (q[k] * self.n[k] as f32 - 0.5).clamp(0.0, self.n[k] as f32 - 1.0)
        });
        let (i, j) = (g[0] as usize, g[1] as usize);
        let (u, v) = (g[0].fract(), g[1].fract());
        let at = |a: usize, b: usize| {
            self.luma[(j + b).min(self.n[1] - 1) * self.n[0] + (i + a).min(self.n[0] - 1)]
        };
        let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        Some((a * (1.0 - u) + b * u) * (1.0 - v) + (c * (1.0 - u) + d * u) * v)
    }

    /// Indice de clôture/bande non fauchée en bord de route (0 = champ ouvert jusqu'au bitume,
    /// 1 = bande sombre/roncière nette le long d'une clôture devant un pré/champ dégagé).
    pub fn verge_fence_signal(&self, edge_p: V2, field_p: V2) -> Option<f32> {
        let (edge_l, field_l) = (self.luma_at(edge_p)?, self.luma_at(field_p)?);
        let (edge_s, field_s) = (self.at(edge_p)?, self.at(field_p)?);
        // Forêt juste derrière la route : ce n'est pas une clôture de pâture.
        if field_s.wood > 0.30 {
            return Some(0.0);
        }
        let ratio = edge_l / field_l.max(0.02);
        // Bande non fauchée : un peu plus sombre (ou nettement plus verte) que le champ fauché.
        let dark_strip = smoothstep(0.98, 0.78, ratio);
        let scrub_strip =
            smoothstep(0.05, 0.26, edge_s.wood) * (1.0 - smoothstep(0.14, 0.30, field_s.wood));
        Some(dark_strip.max(scrub_strip))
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

#[cfg(test)]
fn read(colors: &[V3], width: usize, cell: f32) -> Vec<[f32; 4]> {
    let height = colors.len() / width.max(1);
    read_with_meta(
        colors,
        width,
        height,
        cell,
        [0.0, 0.0],
        [width as f32 * cell, height as f32 * cell],
    )
    .0
}

fn read_with_meta(
    colors: &[V3],
    width: usize,
    height: usize,
    cell: f32,
    min: V2,
    size: V2,
) -> (Vec<[f32; 4]>, [f32; 3], Vec<V2>) {
    let radius = |m: f32| (m / cell).round().max(1.0) as usize;
    let stats: Vec<V3> = colors
        .iter()
        .map(|c| {
            let l = light(*c);
            [l, l * l, c[0] - c[1]]
        })
        .collect();
    // Trois échelles : détail de cime (1 m), bosquet/haie (2,5 m) et massif boisé (5,5 m).
    let near = blur(&stats, width, radius(1.0));
    let micro = blur(&stats, width, radius(2.5));
    let around = blur(&stats, width, radius(5.5));
    let tones = blur(colors, width, radius(5.0));
    let mut sorted: Vec<f32> = near.iter().step_by(5).map(|s| s[0]).collect();
    sorted.sort_by(f32::total_cmp);
    // Clarté du terrain ouvert. Bornée : une photo toute boisée n'en contient pas.
    let open = sorted[sorted.len() * 4 / 5].clamp(0.13, 0.30);
    let raw: Vec<V3> = (0..colors.len())
        .map(|k| {
            let (n, m, a) = (near[k], micro[k], around[k]);
            let (l, mid, wide) = (n[0].max(1e-4), m[0].max(1e-4), a[0].max(1e-4));
            let red = n[2] / l;
            let tc = colors[k];
            let tl = light(tc).max(1e-4);
            // Excès de vert (ExG) normalisé sur le pixel courant : pas de bavage depuis un champ voisin.
            let exg = (2.0 * tc[1] - tc[0] - tc[2]) / tl;
            let grain_micro = (m[1] - m[0] * m[0]).max(0.0).sqrt() / mid;
            let grain_wide = (a[1] - a[0] * a[0]).max(0.0).sqrt() / wide;
            // 1. Cime sombre (conifères, ombres de houppier, bois denses).
            let dark = smoothstep(0.54, 0.27, l / open);
            // 2. Petit bosquet / haie arborée (5–12 m) : sombre et grumeleux à l'échelle 2,5 m,
            //    sans être noyé par les champs clairs voisins.
            let micro_mass =
                smoothstep(0.68, 0.36, mid / open) * smoothstep(0.10, 0.23, grain_micro);
            // 3. Massif forestier continu : cimes éclairées entourées d'ombres à l'échelle 5,5 m.
            let wide_mass =
                smoothstep(0.64, 0.38, wide / open) * smoothstep(0.14, 0.28, grain_wide);
            // 4. Houppier feuillu au soleil : plus sombre qu'un pré ET nettement plus vert saturé.
            let sunlit_canopy =
                smoothstep(0.66, 0.42, l / open) * smoothstep(0.22, 0.48, exg);
            // Un houppier a le vert dominant sur le rouge ET sur la moyenne rouge/bleu (ExG > 0) :
            // écarte sols bruns, asphalte gris-bleuté, toits en ardoise et ombres neutres.
            let green = smoothstep(0.0, 0.07, -red) * smoothstep(0.06, 0.20, exg);
            let wood = (dark.max(micro_mass).max(wide_mass).max(sunlit_canopy) * green)
                .clamp(0.0, 1.0);
            // Paille et terre sont jaunes ; une carrière ou un toit tire sur le mauve.
            let yellow = smoothstep(0.07, 0.15, (tones[k][1] - tones[k][2]) / wide);
            // Moyenne élargie : la compression de la photo mite les teintes par blocs.
            let warm = 0.3 * red + 0.7 * a[2] / wide;
            let straw = smoothstep(-0.01, 0.045, warm) * smoothstep(0.5, 0.7, l / open) * yellow;
            [wood, straw * (1.0 - wood), 0.0]
        })
        .collect();
    // Léger lissage (1 maille) pour gommer le bruit JPEG sans effacer les haies fines.
    let wood = blur(&raw, width, 1);
    // Un chemin ou un toit clair est trop étroit pour un champ.
    let broad = blur(&raw, width, radius(7.0));
    let core = blur(&raw, width, radius(10.0));
    // Les résineux tirent sur le bleu : comparés à la moyenne des bois de la même photo.
    let hue = |c: &V3| (c[1] - c[2]) / light(*c).max(1e-4);
    let mut hues: Vec<f32> = wood
        .iter()
        .zip(&tones)
        .step_by(7)
        .filter(|(w, _)| w[0] > 0.55)
        .map(|(_, c)| hue(c))
        .collect();
    hues.sort_by(f32::total_cmp);
    let middle = hues.get(hues.len() / 2).copied().unwrap_or(0.0);
    let cells: Vec<[f32; 4]> = (0..colors.len())
        .map(|k| {
            let straw = wood[k][1] * smoothstep(0.45, 0.65, broad[k][1]);
            let leafy = smoothstep(-0.18, 0.18, hue(&tones[k]) - middle);
            [wood[k][0], straw, leafy, smoothstep(0.72, 0.45, core[k][0])]
        })
        .collect();

    // Teinte saisonnière moyenne des houppiers vus sur la photo (été vert vs automne/hiver doré).
    let (mut sum, mut count) = ([0.0f64; 3], 0u32);
    for (k, c) in colors.iter().enumerate().step_by(5) {
        if wood[k][0] > 0.55 {
            sum[0] += c[0] as f64;
            sum[1] += c[1] as f64;
            sum[2] += c[2] as f64;
            count += 1;
        }
    }
    let foliage_tint = if count >= 24 {
        let g = (sum[1] / count as f64).max(1e-4) as f32;
        let rg = (sum[0] / count as f64) as f32 / g;
        let bg = (sum[2] / count as f64) as f32 / g;
        // Référence été feuillu sain : r/g ≈ 0.68, b/g ≈ 0.42.
        let warmth = ((rg - 0.68) / 0.34).clamp(-0.18, 0.48);
        let cool = ((bg - 0.42) / 0.35).clamp(-0.14, 0.14);
        [
            (1.0 + 0.42 * warmth - 0.10 * cool).clamp(0.80, 1.24),
            (1.0 - 0.06 * warmth).clamp(0.86, 1.08),
            (1.0 - 0.30 * warmth + 0.16 * cool).clamp(0.74, 1.12),
        ]
    } else {
        [1.0; 3]
    };

    // Arbres solitaires en plein pré/champ : pic local net entouré d'espace ouvert (core < 0,24).
    let mut isolated: Vec<V2> = Vec::new();
    if width >= 7 && height >= 7 {
        let step_px = (3.0 / cell).round().max(2.0) as usize;
        for y in step_px..height.saturating_sub(step_px) {
            for x in step_px..width.saturating_sub(step_px) {
                let k = y * width + x;
                let w = wood[k][0];
                if w < 0.54 || core[k][0] > 0.24 {
                    continue;
                }
                let mut peak = true;
                'nbr: for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        if dx == 0 && dy == 0 {
                            continue;
                        }
                        let nk = (y as i32 + dy) as usize * width + (x as i32 + dx) as usize;
                        if wood[nk][0] > w {
                            peak = false;
                            break 'nbr;
                        }
                    }
                }
                if !peak {
                    continue;
                }
                let p = [
                    min[0] + (x as f32 + 0.5) / width as f32 * size[0],
                    min[1] + (y as f32 + 0.5) / height as f32 * size[1],
                ];
                if isolated.iter().all(|q| (p[0] - q[0]).hypot(p[1] - q[1]) >= 14.0) {
                    isolated.push(p);
                    if isolated.len() >= 350 {
                        break;
                    }
                }
            }
            if isolated.len() >= 350 {
                break;
            }
        }
    }

    (cells, foliage_tint, isolated)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lin(rgb: [u8; 3]) -> V3 {
        rgb.map(|v| (v as f32 / 255.0).powf(2.2))
    }

    #[test]
    fn detects_small_copse_and_hedgerow_in_open_field() {
        let w = 80usize;
        let h = 80usize;
        // Champ clair/doré de fond (80 × 80 m à 1 m/px).
        let mut colors = vec![lin([175, 168, 128]); w * h];
        // Petit bosquet de 10 × 10 m au centre (x: 20..30, y: 20..30), vert foncé + texture.
        for y in 20..30 {
            for x in 20..30 {
                let shade = if (x + y) % 2 == 0 { [38, 72, 34] } else { [56, 98, 44] };
                colors[y * w + x] = lin(shade);
            }
        }
        // Haie arborée de 5 m de large (x: 10..70, y: 55..60).
        for y in 55..60 {
            for x in 10..70 {
                let shade = if (x * 3 + y) % 2 == 0 { [42, 78, 36] } else { [62, 106, 48] };
                colors[y * w + x] = lin(shade);
            }
        }
        // Route asphaltée grise (x: 65..71, y: 0..80) : ne doit pas être prise pour un bois.
        for y in 0..80 {
            for x in 65..71 {
                colors[y * w + x] = lin([90, 92, 95]);
            }
        }
        let cells = read(&colors, w, 1.0);
        let copse = cells[25 * w + 25];
        let hedge = cells[57 * w + 35];
        let field = cells[10 * w + 10];
        let road = cells[10 * w + 68];
        assert!(copse[0] > 0.65, "bosquet non détecté: {:?}", copse);
        assert!(copse[3] > 0.45, "bosquet devrait être étroit (narrow): {:?}", copse);
        assert!(hedge[0] > 0.60, "haie arborée non détectée: {:?}", hedge);
        assert!(hedge[3] > 0.55, "haie devrait être étroite (narrow): {:?}", hedge);
        assert!(field[0] < 0.08, "faux positif en champ ouvert: {:?}", field);
        assert!(road[0] < 0.08, "faux positif sur asphalte: {:?}", road);
    }

    #[test]
    fn detects_isolated_tree_and_seasonal_tint() {
        let w = 64usize;
        let h = 64usize;
        let mut colors = vec![lin([175, 170, 128]); w * h];
        // Arbre isolé de 4 × 4 m en plein pré (x: 30..34, y: 30..34).
        for y in 30..34 {
            for x in 30..34 {
                colors[y * w + x] = lin([40, 76, 34]);
            }
        }
        let (_, _, isolated) =
            read_with_meta(&colors, w, h, 1.0, [0.0, 0.0], [w as f32, h as f32]);
        assert!(
            isolated.iter().any(|p| (p[0] - 32.0).hypot(p[1] - 32.0) < 3.0),
            "arbre isolé manqué: {isolated:?}"
        );
        // Canopée d'automne plus chaude/dorée -> composante rouge > bleue.
        let mut autumn = vec![lin([170, 160, 122]); w * h];
        for y in 10..40 {
            for x in 10..40 {
                autumn[y * w + x] = lin([72, 82, 34]);
            }
        }
        let (_, tint, _) = read_with_meta(&autumn, w, h, 1.0, [0.0, 0.0], [w as f32, h as f32]);
        assert!(tint[0] > tint[2] + 0.08, "teinte automnale attendue: {tint:?}");
    }

    #[test]
    fn distinguishes_fenced_strip_from_open_verge() {
        let w = 48usize;
        let h = 48usize;
        // Champ clair des deux côtés.
        let mut colors = vec![lin([172, 164, 128]); w * h];
        // Route au centre (x: 21..27).
        for y in 0..h {
            for x in 21..27 {
                colors[y * w + x] = lin([92, 94, 96]);
            }
            // Côté gauche (rouge) : bande non fauchée sombre/verte de 2 m (x: 18..21).
            for x in 18..21 {
                colors[y * w + x] = lin([58, 86, 44]);
            }
            // Côté droit (bleu) : champ ras jusqu'au bord du bitume (x: 27..48).
        }
        let luma: Vec<f32> = colors.iter().map(|c| light(*c)).collect();
        let (cells, foliage_tint, isolated) =
            read_with_meta(&colors, w, h, 1.0, [0.0, 0.0], [w as f32, h as f32]);
        let s = Survey {
            min: [0.0, 0.0],
            size: [w as f32, h as f32],
            n: [w, h],
            cells,
            luma,
            foliage_tint,
            isolated,
        };
        let fenced = s.verge_fence_signal([19.5, 24.0], [12.0, 24.0]).unwrap();
        let open = s.verge_fence_signal([28.5, 24.0], [36.0, 24.0]).unwrap();
        assert!(fenced > 0.60, "côté clôturé non détecté: {fenced}");
        assert!(open < 0.12, "faux positif côté ouvert: {open}");
    }
}
