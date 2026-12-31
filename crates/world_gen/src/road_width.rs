//! Mesure automatique de la largeur de la chaussée (route ou chemin) depuis l'orthophoto
//! satellite embarquée dans le projet.

use image::RgbImage;
use track_core::{Centerline, TrackProject};

/// Résultat de l'ajustement des largeurs depuis l'image satellite.
#[derive(Debug, Clone)]
pub struct RoadWidthReport {
    /// Largeur estimée (m) pour chaque point de contrôle de `project.points`.
    pub widths: Vec<f32>,
    /// Nombre de points mesurés directement (les autres ont été interpolés sous couvert).
    pub measured: usize,
    pub min: f32,
    pub max: f32,
    pub median: f32,
}

const MIN_WIDTH: f32 = 2.5;
const MAX_WIDTH: f32 = 12.0;
const MAX_HALF_SCAN: f32 = 9.5;
const SCAN_STEP: f32 = 0.25;

/// Estime la largeur réelle de la route ou du chemin à chaque point de contrôle en
/// analysant des coupes transversales dans `project.imagery`.
///
/// Renvoie `None` si l'imagerie aérienne est absente, invalide ou si le tracé comporte
/// moins de 2 points.
pub fn match_road_widths(project: &TrackProject) -> Option<RoadWidthReport> {
    let imagery = project.imagery.as_ref().filter(|i| i.is_consistent())?;
    let n_pts = project.points.len();
    if n_pts < 2 {
        return None;
    }
    let img = image::load_from_memory(&imagery.jpeg).ok()?.to_rgb8();
    let sampler = AerialSampler {
        img,
        min: imagery.min,
        size: imagery.size,
    };

    let proj = project.projection();
    let locals: Vec<[f32; 2]> = project.points.iter().map(|p| proj.to_local(p.pos)).collect();
    let centerline = Centerline::build(project);

    let mut raw: Vec<Option<f32>> = Vec::with_capacity(n_pts);
    for i in 0..n_pts {
        let p = locals[i];
        let (fwd, right) = local_frame(&locals, i, project.closed);
        // Jusqu'à 5 coupes parallèles autour du point pour éliminer voitures, ombres ou accès.
        let mut samples = Vec::with_capacity(5);
        for offset in [-6.0f32, -3.0, 0.0, 3.0, 6.0] {
            let center = if let Some(ref line) = centerline {
                sample_along_centerline(line, p, fwd, offset)
            } else {
                [p[0] + fwd[0] * offset, p[1] + fwd[1] * offset]
            };
            if let Some(w) = measure_cross_section(&sampler, center, right) {
                samples.push(w);
            }
        }
        if samples.len() >= 2 {
            samples.sort_by(f32::total_cmp);
            raw.push(Some(samples[samples.len() / 2]));
        } else if samples.len() == 1 {
            raw.push(Some(samples[0]));
        } else {
            raw.push(None);
        }
    }

    let measured = raw.iter().filter(|w| w.is_some()).count();
    if measured == 0 {
        return None;
    }
    let mut valid: Vec<f32> = raw.iter().flatten().copied().collect();
    valid.sort_by(f32::total_cmp);
    let global_median = valid[valid.len() / 2];

    // Interpolation linéaire sur les tronçons masqués par la canopée.
    let mut filled = vec![global_median; n_pts];
    for i in 0..n_pts {
        if let Some(w) = raw[i] {
            filled[i] = w;
            continue;
        }
        let prev = (0..i).rev().find_map(|k| raw[k].map(|w| (i - k, w)));
        let next = (i + 1..n_pts).find_map(|k| raw[k].map(|w| (k - i, w)));
        filled[i] = match (prev, next) {
            (Some((da, wa)), Some((db, wb))) => {
                let t = da as f32 / (da + db) as f32;
                wa * (1.0 - t) + wb * t
            }
            (Some((_, w)), None) | (None, Some((_, w))) => w,
            (None, None) => global_median,
        };
    }

    // Filtre médian 3 points puis lissage doux pour des transitions naturelles.
    let med: Vec<f32> = (0..n_pts)
        .map(|i| {
            let a = filled[neighbor(i, -1, n_pts, project.closed)];
            let b = filled[i];
            let c = filled[neighbor(i, 1, n_pts, project.closed)];
            median3(a, b, c)
        })
        .collect();
    let widths: Vec<f32> = (0..n_pts)
        .map(|i| {
            let a = med[neighbor(i, -1, n_pts, project.closed)];
            let b = med[i];
            let c = med[neighbor(i, 1, n_pts, project.closed)];
            let smooth = (0.2 * a + 0.6 * b + 0.2 * c).clamp(MIN_WIDTH, MAX_WIDTH);
            (smooth * 10.0).round() / 10.0
        })
        .collect();

    let mut sorted = widths.clone();
    sorted.sort_by(f32::total_cmp);
    Some(RoadWidthReport {
        min: sorted[0],
        max: sorted[sorted.len() - 1],
        median: sorted[sorted.len() / 2],
        measured,
        widths,
    })
}

struct AerialSampler {
    img: RgbImage,
    min: [f32; 2],
    size: [f32; 2],
}

impl AerialSampler {
    /// Couleur sRGB `[0..1]` interpolée bilinéairement aux coordonnées locales `[x, z]`.
    fn sample(&self, p: [f32; 2]) -> Option<[f32; 3]> {
        let u = (p[0] - self.min[0]) / self.size[0];
        let v = (p[1] - self.min[1]) / self.size[1];
        if !(0.0..=1.0).contains(&u) || !(0.0..=1.0).contains(&v) {
            return None;
        }
        let (w, h) = (self.img.width() as f32, self.img.height() as f32);
        let fx = (u * w - 0.5).clamp(0.0, (w - 1.0).max(0.0));
        let fy = (v * h - 0.5).clamp(0.0, (h - 1.0).max(0.0));
        let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
        let (x1, y1) = ((x0 + 1).min(self.img.width() - 1), (y0 + 1).min(self.img.height() - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        let px = |x, y| self.img.get_pixel(x, y).0.map(|c| c as f32 / 255.0);
        let (c00, c10, c01, c11) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
        Some(std::array::from_fn(|k| {
            let top = c00[k] + (c10[k] - c00[k]) * tx;
            let bot = c01[k] + (c11[k] - c01[k]) * tx;
            top + (bot - top) * ty
        }))
    }
}

/// Mesure la largeur sur une coupe perpendiculaire à l'axe en `center`.
fn measure_cross_section(sampler: &AerialSampler, center: [f32; 2], right: [f32; 2]) -> Option<f32> {
    let half_steps = (MAX_HALF_SCAN / SCAN_STEP).round() as i32;
    let total = (2 * half_steps + 1) as usize;
    let mut cols = Vec::with_capacity(total);
    for k in -half_steps..=half_steps {
        let d = k as f32 * SCAN_STEP;
        let p = [center[0] + right[0] * d, center[1] + right[1] * d];
        cols.push(sampler.sample(p)?);
    }

    // Couleur médiane de la bande centrale (±1,0 m) : représente la chaussée, insensible aux
    // lignes blanches ou petites taches.
    let core_r = (1.0 / SCAN_STEP).round() as i32;
    let mid = half_steps as usize;
    let mut ch = [Vec::new(), Vec::new(), Vec::new()];
    for k in -core_r..=core_r {
        let c = cols[(mid as i32 + k) as usize];
        for i in 0..3 {
            ch[i].push(c[i]);
        }
    }
    let road_rgb: [f32; 3] = std::array::from_fn(|i| {
        ch[i].sort_by(f32::total_cmp);
        ch[i][ch[i].len() / 2]
    });
    let road_green = green_excess(road_rgb);

    // Distance perceptuelle + écart de verdure (sépare nettement bitume/terre des accotements).
    let diff: Vec<f32> = cols
        .iter()
        .map(|&c| color_distance(c, road_rgb, road_green))
        .collect();

    // Gradient local centré (±1 pas = 0,5 m) pour repérer précisément la transition route/bord.
    let grad: Vec<f32> = (0..total)
        .map(|k| {
            let a = cols[k.saturating_sub(1)];
            let b = cols[(k + 1).min(total - 1)];
            color_distance(a, b, green_excess(b))
        })
        .collect();

    let mut core_diffs: Vec<f32> = (-core_r..=core_r)
        .map(|k| diff[(mid as i32 + k) as usize])
        .collect();
    core_diffs.sort_by(f32::total_cmp);
    let road_var = core_diffs[core_diffs.len() / 2].max(0.032);

    // Contraste de référence sur les bas-côtés (5,5..9,5 m) pour détecter les coupes sous forêt.
    let mut verge_diffs = Vec::new();
    let near_verge = (5.5 / SCAN_STEP).round() as i32;
    for k in near_verge..=half_steps {
        verge_diffs.push(diff[(mid as i32 - k) as usize]);
        verge_diffs.push(diff[(mid as i32 + k) as usize]);
    }
    verge_diffs.sort_by(f32::total_cmp);
    let verge_p75 = verge_diffs[(verge_diffs.len() * 3) / 4];
    if verge_p75 < 0.06 {
        // Contraste trop faible (forêt dense recouvrant route et bas-côtés).
        return None;
    }

    let thresh = (road_var * 2.1).max(0.065).min(verge_p75 * 0.50);
    let left = scan_side(&cols, &diff, &grad, mid, -1, thresh, road_rgb)?;
    let right_w = scan_side(&cols, &diff, &grad, mid, 1, thresh, road_rgb)?;
    let width = left + right_w;
    if !(MIN_WIDTH * 0.85..=MAX_WIDTH * 1.15).contains(&width) {
        return None;
    }
    Some(width.clamp(MIN_WIDTH, MAX_WIDTH))
}

fn scan_side(
    cols: &[[f32; 3]],
    diff: &[f32],
    grad: &[f32],
    mid: usize,
    step: isize,
    thresh: f32,
    road_rgb: [f32; 3],
) -> Option<f32> {
    let min_steps = (0.75 / SCAN_STEP).round() as isize;
    let max_steps = (8.0 / SCAN_STEP).round() as isize;
    let mut streak = 0u32;
    let mut cross_step = None;
    for s in min_steps..=max_steps {
        let idx = (mid as isize + step * s) as usize;
        if idx >= diff.len() {
            break;
        }
        // Ignore une fine bande blanche de marquage routier (neutre et plus claire que la chaussée).
        let c = cols[idx];
        let is_paint = is_road_marking(c, road_rgb);
        if diff[idx] > thresh && !is_paint {
            streak += 1;
            if streak >= 2 {
                cross_step = Some(s - 1);
                break;
            }
        } else {
            streak = 0;
        }
    }
    let s0 = cross_step?;
    // Affinage par barycentre du pic de gradient dans ±0,5 m autour du franchissement :
    // évite le biais vers l'intérieur sur les transitions franches.
    let lo = (s0 - 2).max(min_steps);
    let hi = (s0 + 2).min(max_steps);
    let mut best_g = 0.0f32;
    for s in lo..=hi {
        let idx = (mid as isize + step * s) as usize;
        if idx < grad.len() {
            best_g = best_g.max(grad[idx]);
        }
    }
    let (mut sum_s, mut sum_w) = (0.0f32, 0.0f32);
    for s in lo..=hi {
        let idx = (mid as isize + step * s) as usize;
        if idx < grad.len() && grad[idx] >= best_g * 0.85 {
            sum_s += s as f32 * grad[idx];
            sum_w += grad[idx];
        }
    }
    let exact_s = if sum_w > 0.0 { sum_s / sum_w } else { s0 as f32 };
    Some(exact_s * SCAN_STEP)
}

fn green_excess(c: [f32; 3]) -> f32 {
    c[1] - 0.5 * (c[0] + c[2])
}

fn color_distance(a: [f32; 3], b: [f32; 3], green_b: f32) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    let dgreen = green_excess(a) - green_b;
    (0.30 * dr * dr + 0.59 * dg * dg + 0.11 * db * db + 0.90 * dgreen * dgreen).sqrt()
}

fn is_road_marking(c: [f32; 3], road: [f32; 3]) -> bool {
    let lum = 0.30 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let road_lum = 0.30 * road[0] + 0.59 * road[1] + 0.11 * road[2];
    let chroma = (c[0] - c[1]).abs().max((c[1] - c[2]).abs()).max((c[0] - c[2]).abs());
    lum > (road_lum + 0.18).max(0.62) && chroma < 0.08 && green_excess(c) < 0.02
}

fn local_frame(pts: &[[f32; 2]], i: usize, closed: bool) -> ([f32; 2], [f32; 2]) {
    let n = pts.len();
    let prev = pts[neighbor(i, -1, n, closed)];
    let next = pts[neighbor(i, 1, n, closed)];
    let (dx, dz) = (next[0] - prev[0], next[1] - prev[1]);
    let len = dx.hypot(dz).max(1e-4);
    let fwd = [dx / len, dz / len];
    let right = [-fwd[1], fwd[0]];
    (fwd, right)
}

fn sample_along_centerline(line: &Centerline, p: [f32; 2], fwd: [f32; 2], offset: f32) -> [f32; 2] {
    let target = [p[0] + fwd[0] * offset, p[1] + fwd[1] * offset];
    let mut best = target;
    let mut best_d2 = f32::MAX;
    for s in &line.samples {
        let dx = s.pos[0] - target[0];
        let dz = s.pos[2] - target[1];
        let d2 = dx * dx + dz * dz;
        if d2 < best_d2 {
            best_d2 = d2;
            best = [s.pos[0], s.pos[2]];
        }
    }
    if best_d2 < 9.0 { best } else { target }
}

fn neighbor(i: usize, delta: isize, n: usize, closed: bool) -> usize {
    if closed {
        (i as isize + delta).rem_euclid(n as isize) as usize
    } else {
        (i as isize + delta).clamp(0, n as isize - 1) as usize
    }
}

fn median3(a: f32, b: f32, c: f32) -> f32 {
    a.max(b).min(a.min(b).max(c))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgb};
    use std::io::Cursor;
    use track_core::{AerialImagery, LatLon, SplinePoint};

    fn synthetic_project(
        width_fn: impl Fn(f32) -> f32,
        road_rgb: [u8; 3],
        verge_rgb: [u8; 3],
        white_line: bool,
        occluded_z: Option<(f32, f32)>,
    ) -> TrackProject {
        // Image 400×400 px couvrant 200×200 m (0,5 m/px), centrée sur (0, 0).
        let (w, h) = (400u32, 400u32);
        let min = [-100.0f32, -100.0];
        let size = [200.0f32, 200.0];
        let mut img = RgbImage::new(w, h);
        for py in 0..h {
            let z = min[1] + (py as f32 + 0.5) / h as f32 * size[1];
            let half = width_fn(z) * 0.5;
            let canopy = occluded_z.is_some_and(|(a, b)| z >= a && z <= b);
            for px in 0..w {
                let x = min[0] + (px as f32 + 0.5) / w as f32 * size[0];
                let col = if canopy {
                    [38, 62, 34]
                } else if white_line && x.abs() < 0.15 {
                    [235, 235, 235]
                } else if x.abs() <= half {
                    road_rgb
                } else {
                    verge_rgb
                };
                img.put_pixel(px, py, Rgb(col));
            }
        }
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), ImageFormat::Png).unwrap();
        let origin = LatLon { lat: 45.73, lon: 2.97 };
        let mut project = TrackProject::new("test", origin);
        let proj = project.projection();
        for k in -6..=6 {
            let z = k as f32 * 10.0;
            project.points.push(SplinePoint::new(proj.to_latlon([0.0, z])));
        }
        project.imagery = Some(AerialImagery { min, size, dimensions: [w, h], jpeg: png });
        project
    }

    #[test]
    fn detects_asphalt_road_width_ignoring_white_centerline() {
        let project = synthetic_project(|_| 7.2, [105, 108, 112], [72, 116, 54], true, None);
        let report = match_road_widths(&project).expect("largeurs détectées");
        assert_eq!(report.widths.len(), project.points.len());
        assert!((report.median - 7.2).abs() <= 0.6, "médiane attendue ~7.2 m, eu {}", report.median);
    }

    #[test]
    fn detects_narrow_dirt_track_in_meadow() {
        let project = synthetic_project(|_| 3.4, [168, 146, 112], [78, 122, 58], false, None);
        let report = match_road_widths(&project).expect("largeurs détectées");
        assert!((report.median - 3.4).abs() <= 0.6, "médiane attendue ~3.4 m, eu {}", report.median);
    }

    #[test]
    fn interpolates_width_across_tree_canopy_occlusion() {
        let project = synthetic_project(
            |_| 6.0,
            [102, 104, 108],
            [68, 112, 50],
            false,
            Some((-15.0, 15.0)),
        );
        let report = match_road_widths(&project).expect("largeurs détectées");
        assert!(report.measured < project.points.len());
        for w in &report.widths {
            assert!((*w - 6.0).abs() <= 0.7, "largeur interpolée attendue ~6.0 m, eu {w}");
        }
    }
}
