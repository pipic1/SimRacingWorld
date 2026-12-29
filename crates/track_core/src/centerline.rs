use crate::{SurfaceType, TrackProject};
use std::collections::HashMap;

/// Échantillon de l'axe de la route.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackSample {
    /// Distance depuis le départ, en mètres (à plat).
    pub distance: f32,
    pub pos: [f32; 3],
    /// Direction de marche horizontale unitaire `[x, z]`.
    pub forward: [f32; 2],
    /// Vecteur horizontal unitaire vers la droite `[x, z]`.
    pub right: [f32; 2],
    /// Pente dans le sens de marche (m/m).
    pub grade: f32,
    /// Courbure signée en 1/m, positive pour un virage à droite.
    pub curvature: f32,
    /// Dévers en radians, positif si le bord droit est plus bas.
    pub banking: f32,
    pub width: f32,
    pub surface: SurfaceType,
}

impl TrackSample {
    /// Point de la chaussée à `lateral` mètres de l'axe (positif = droite).
    pub fn offset(&self, lateral: f32) -> [f32; 3] {
        [
            self.pos[0] + self.right[0] * lateral,
            self.pos[1] - lateral * self.banking.tan(),
            self.pos[2] + self.right[1] * lateral,
        ]
    }

    /// Cap depuis le nord, sens horaire, en radians.
    pub fn heading(&self) -> f32 {
        self.forward[0].atan2(-self.forward[1])
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nearest {
    /// Indice du segment `[index, index + 1]` (modulo si fermé).
    pub index: usize,
    /// Interpolation dans le segment, 0 à 1.
    pub t: f32,
    pub distance: f32,
    /// Écart latéral signé, positif à droite.
    pub lateral: f32,
    /// Distance horizontale réelle à l'axe, extrémités comprises.
    pub gap: f32,
}

/// Axe de la route échantillonné à pas régulier : base de la génération, des
/// statistiques, du chronométrage et de l'export.
#[derive(Debug, Clone)]
pub struct Centerline {
    pub samples: Vec<TrackSample>,
    pub closed: bool,
    pub length: f32,
    pub step: f32,
    grid: HashMap<(i32, i32), Vec<u32>>,
}

const GRID_CELL: f32 = 24.0;

impl Centerline {
    pub const DEFAULT_STEP: f32 = 2.0;

    /// `None` si le tracé a moins de deux points distincts (trois si fermé).
    pub fn build(project: &TrackProject) -> Option<Self> {
        Self::build_with_step(project, Self::DEFAULT_STEP)
    }

    pub fn build_with_step(project: &TrackProject, step: f32) -> Option<Self> {
        let proj = project.projection();
        // Points confondus écartés : ils rendraient la spline dégénérée.
        let mut ctrl: Vec<(usize, [f32; 2])> = Vec::new();
        for (i, p) in project.points.iter().enumerate() {
            if !p.pos.is_valid() {
                return None;
            }
            let xz = proj.to_local(p.pos);
            if ctrl.last().is_none_or(|(_, q)| dist(*q, xz) > 0.5) {
                ctrl.push((i, xz));
            }
        }
        let closed = project.closed;
        if closed && ctrl.len() > 1 && dist(ctrl[0].1, ctrl[ctrl.len() - 1].1) <= 0.5 {
            ctrl.pop();
        }
        if ctrl.len() < if closed { 3 } else { 2 } {
            return None;
        }

        let dense = dense_curve(&ctrl.iter().map(|c| c.1).collect::<Vec<_>>(), closed);
        let total = dense.last()?.dist;
        let segments = ((total / step).round() as usize).max(if closed { 3 } else { 1 });
        let step = total / segments as f32;
        let count = if closed { segments } else { segments + 1 };

        // Rééchantillonnage à pas constant.
        let mut raw = Vec::with_capacity(count);
        let mut k = 0;
        for i in 0..count {
            let d = (i as f32 * step).min(total);
            while k + 2 < dense.len() && dense[k + 1].dist < d {
                k += 1;
            }
            let (a, b) = (&dense[k], &dense[k + 1]);
            let t = ((d - a.dist) / (b.dist - a.dist).max(1e-6)).clamp(0.0, 1.0);
            raw.push((d, lerp2(a.xz, b.xz, t), a.param + (b.param - a.param) * t));
        }

        let at = |i: isize| wrap(i, count, closed);
        let interp = |param: f32, f: &dyn Fn(usize) -> f32| {
            let seg = param.floor();
            let i = seg as usize;
            let a = f(ctrl[wrap(i as isize, ctrl.len(), closed)].0);
            let b = f(ctrl[wrap(i as isize + 1, ctrl.len(), closed)].0);
            a + (b - a) * smoothstep(param - seg)
        };

        let mut heights: Vec<f32> =
            raw.iter().map(|(_, [x, z], _)| project.terrain_height(*x, *z)).collect();
        let window = (project.elevation.smoothing_m.max(0.0) / step).round() as usize;
        // Trois moyennes glissantes ≈ filtre gaussien.
        for _ in 0..3 {
            heights = box_filter(&heights, window / 2, closed);
        }
        for (h, (_, _, param)) in heights.iter_mut().zip(&raw) {
            *h += interp(*param, &|i| project.points[i].height_offset);
        }
        let max_rise = (project.elevation.max_grade_pct.max(1.0) / 100.0) * step;
        limit_grade(&mut heights, max_rise, closed);

        let mut samples: Vec<TrackSample> = Vec::with_capacity(count);
        for (i, &(distance, [x, z], param)) in raw.iter().enumerate() {
            let i = i as isize;
            let (p, n) = (at(i - 1), at(i + 1));
            let d = [raw[n].1[0] - raw[p].1[0], raw[n].1[1] - raw[p].1[1]];
            let len = d[0].hypot(d[1]).max(1e-6);
            let forward = [d[0] / len, d[1] / len];
            let ctrl_index = ctrl[wrap(param.floor() as isize, ctrl.len(), closed)].0;
            let span = if closed || (i > 0 && i as usize + 1 < count) { 2.0 } else { 1.0 };
            samples.push(TrackSample {
                distance,
                pos: [x, heights[i as usize], z],
                forward,
                right: [-forward[1], forward[0]],
                grade: (heights[n] - heights[p]) / (span * step),
                curvature: 0.0,
                banking: 0.0,
                width: interp(param, &|i| {
                    project.points[i].width.unwrap_or(project.biome.road_width)
                })
                .max(2.0),
                surface: project.points[ctrl_index].surface.unwrap_or(project.biome.road_surface),
            });
        }

        let curvature: Vec<f32> = (0..count as isize)
            .map(|i| {
                let (p, n) = (at(i - 2), at(i + 2));
                let (a, b) = (samples[p].forward, samples[n].forward);
                let cross = a[0] * b[1] - a[1] * b[0];
                let dot = a[0] * b[0] + a[1] * b[1];
                let hops = if closed { 4 } else { n - p };
                cross.atan2(dot) / (hops.max(1) as f32 * step)
            })
            .collect();
        let max_bank = project.elevation.max_banking_deg.to_radians();
        let auto: Vec<f32> =
            curvature.iter().map(|c| (c * 40.0).clamp(-1.0, 1.0) * max_bank).collect();
        let auto = box_filter(&auto, (10.0 / step) as usize, closed);
        for (i, s) in samples.iter_mut().enumerate() {
            s.curvature = curvature[i];
            // Interpole entre dévers forcé et automatique d'un point à l'autre.
            s.banking = interp(raw[i].2, &|c| {
                project.points[c].banking_deg.map_or(auto[i], f32::to_radians)
            });
        }

        let mut line = Self { samples, closed, length: total, step, grid: HashMap::new() };
        for i in 0..line.segment_count() {
            let p = line.samples[i].pos;
            let key = ((p[0] / GRID_CELL).floor() as i32, (p[2] / GRID_CELL).floor() as i32);
            line.grid.entry(key).or_default().push(i as u32);
        }
        Some(line)
    }

    pub fn segment_count(&self) -> usize {
        if self.closed { self.samples.len() } else { self.samples.len() - 1 }
    }

    /// Point de l'axe le plus proche à moins de `max_gap` mètres.
    pub fn nearest(&self, x: f32, z: f32, max_gap: f32) -> Option<Nearest> {
        let reach = ((max_gap + self.step) / GRID_CELL).ceil() as i32;
        let (cx, cz) = ((x / GRID_CELL).floor() as i32, (z / GRID_CELL).floor() as i32);
        let mut best: Option<Nearest> = None;
        let mut consider = |i: usize| {
            let n = self.project_on(i, x, z);
            if n.gap <= max_gap && best.is_none_or(|b| n.gap < b.gap) {
                best = Some(n);
            }
        };
        // Grande portée : balayer les segments coûte moins que balayer les cases.
        if (2 * reach as i64 + 1).pow(2) > self.segment_count() as i64 {
            (0..self.segment_count()).for_each(&mut consider);
        } else {
            for gz in cz - reach..=cz + reach {
                for gx in cx - reach..=cx + reach {
                    for &i in self.grid.get(&(gx, gz)).into_iter().flatten() {
                        consider(i as usize);
                    }
                }
            }
        }
        best
    }

    fn project_on(&self, i: usize, x: f32, z: f32) -> Nearest {
        let a = &self.samples[i];
        let b = &self.samples[(i + 1) % self.samples.len()];
        let (dx, dz) = (b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]);
        let len2 = (dx * dx + dz * dz).max(1e-9);
        let t = (((x - a.pos[0]) * dx + (z - a.pos[2]) * dz) / len2).clamp(0.0, 1.0);
        let (ex, ez) = (x - (a.pos[0] + dx * t), z - (a.pos[2] + dz * t));
        let gap = ex.hypot(ez);
        let side = dx * ez - dz * ex;
        Nearest {
            index: i,
            t,
            distance: a.distance + self.step * t,
            lateral: gap.copysign(side),
            gap,
        }
    }

    /// Échantillon interpolé à une distance donnée (bouclée si fermé, bornée sinon).
    pub fn sample_at(&self, distance: f32) -> TrackSample {
        let d = if self.closed {
            distance.rem_euclid(self.length)
        } else {
            distance.clamp(0.0, self.length)
        };
        let f = d / self.step;
        let i = (f as usize).min(self.segment_count() - 1);
        self.interpolate(i, (f - i as f32).clamp(0.0, 1.0))
    }

    pub fn interpolate(&self, index: usize, t: f32) -> TrackSample {
        let a = &self.samples[index];
        let b = &self.samples[(index + 1) % self.samples.len()];
        let mix = |u: f32, v: f32| u + (v - u) * t;
        let f = [mix(a.forward[0], b.forward[0]), mix(a.forward[1], b.forward[1])];
        let len = f[0].hypot(f[1]).max(1e-6);
        let forward = [f[0] / len, f[1] / len];
        TrackSample {
            distance: a.distance + self.step * t,
            pos: std::array::from_fn(|k| mix(a.pos[k], b.pos[k])),
            forward,
            right: [-forward[1], forward[0]],
            grade: mix(a.grade, b.grade),
            curvature: mix(a.curvature, b.curvature),
            banking: mix(a.banking, b.banking),
            width: mix(a.width, b.width),
            surface: a.surface,
        }
    }
}

struct Dense {
    xz: [f32; 2],
    dist: f32,
    /// Indice du point de contrôle + fraction.
    param: f32,
}

/// Catmull-Rom centripète : ni boucle ni rebroussement entre points serrés.
fn dense_curve(ctrl: &[[f32; 2]], closed: bool) -> Vec<Dense> {
    let n = ctrl.len();
    let get = |i: isize| -> [f32; 2] {
        if closed {
            ctrl[i.rem_euclid(n as isize) as usize]
        } else if i < 0 {
            [2.0 * ctrl[0][0] - ctrl[1][0], 2.0 * ctrl[0][1] - ctrl[1][1]]
        } else if i as usize >= n {
            let (a, b) = (ctrl[n - 1], ctrl[n - 2]);
            [2.0 * a[0] - b[0], 2.0 * a[1] - b[1]]
        } else {
            ctrl[i as usize]
        }
    };
    let mut out = vec![Dense { xz: ctrl[0], dist: 0.0, param: 0.0 }];
    for seg in 0..if closed { n } else { n - 1 } {
        let i = seg as isize;
        let p = [get(i - 1), get(i), get(i + 1), get(i + 2)];
        let mut t = [0.0f32; 4];
        for k in 1..4 {
            t[k] = t[k - 1] + dist(p[k - 1], p[k]).sqrt().max(1e-3);
        }
        let steps = ((dist(p[1], p[2]) / 0.5).ceil() as usize).clamp(4, 4000);
        for s in 1..=steps {
            let u = s as f32 / steps as f32;
            let tt = t[1] + (t[2] - t[1]) * u;
            let mix =
                |a: [f32; 2], b: [f32; 2], ta: f32, tb: f32| lerp2(a, b, (tt - ta) / (tb - ta));
            let a1 = mix(p[0], p[1], t[0], t[1]);
            let a2 = mix(p[1], p[2], t[1], t[2]);
            let a3 = mix(p[2], p[3], t[2], t[3]);
            let b1 = mix(a1, a2, t[0], t[2]);
            let b2 = mix(a2, a3, t[1], t[3]);
            let xz = mix(b1, b2, t[1], t[2]);
            let last = out.last().expect("non vide");
            let dist = last.dist + dist(last.xz, xz);
            out.push(Dense { xz, dist, param: seg as f32 + u });
        }
    }
    out
}

fn wrap(i: isize, len: usize, closed: bool) -> usize {
    if closed { i.rem_euclid(len as isize) as usize } else { i.clamp(0, len as isize - 1) as usize }
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Moyenne glissante ; la fenêtre rétrécit symétriquement près des extrémités.
fn box_filter(v: &[f32], half: usize, closed: bool) -> Vec<f32> {
    let n = v.len();
    (0..n)
        .map(|i| {
            let h =
                if closed { half.min((n - 1) / 2) } else { half.min(i).min(n - 1 - i) } as isize;
            let sum: f64 = (-h..=h).map(|k| v[wrap(i as isize + k, n, closed)] as f64).sum();
            (sum / (2 * h + 1) as f64) as f32
        })
        .collect()
}

/// Moyenne des enveloppes supérieure et inférieure à pente bornée : le résultat
/// respecte la pente maximale tout en équilibrant déblais et remblais.
fn limit_grade(h: &mut [f32], max_rise: f32, closed: bool) {
    let n = h.len();
    let (mut upper, mut lower) = (h.to_vec(), h.to_vec());
    let turns = if closed { 2 } else { 1 };
    for k in 1..n * turns {
        let (i, p) = (k % n, (k - 1) % n);
        upper[i] = upper[i].max(upper[p] - max_rise);
        lower[i] = lower[i].min(lower[p] + max_rise);
    }
    for k in (0..n * turns - 1).rev() {
        let (i, q) = (k % n, (k + 1) % n);
        upper[i] = upper[i].max(upper[q] - max_rise);
        lower[i] = lower[i].min(lower[q] + max_rise);
    }
    for i in 0..n {
        h[i] = 0.5 * (upper[i] + lower[i]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LatLon, SplinePoint, TerrainGrid};

    fn project(points: &[[f32; 2]], closed: bool) -> TrackProject {
        let mut p = TrackProject::new("t", LatLon::new(45.87, 3.035));
        let proj = p.projection();
        p.points = points.iter().map(|xz| SplinePoint::new(proj.to_latlon(*xz))).collect();
        p.closed = closed;
        p
    }

    #[test]
    fn straight_line_has_exact_length_and_axes() {
        // Plein nord : z décroît, la droite est à l'est.
        let c = Centerline::build(&project(&[[0.0, 0.0], [0.0, -100.0]], false)).unwrap();
        assert!((c.length - 100.0).abs() < 0.05);
        let s = c.sample_at(50.0);
        assert!((s.forward[1] + 1.0).abs() < 1e-3 && (s.right[0] - 1.0).abs() < 1e-3);
        assert!(s.heading().abs() < 1e-3);
        let n = c.nearest(3.0, -40.0, 10.0).unwrap();
        assert!((n.lateral - 3.0).abs() < 0.05 && (n.distance - 40.0).abs() < 0.1);
        assert!(c.nearest(30.0, -40.0, 10.0).is_none());
    }

    #[test]
    fn closed_circle_has_constant_positive_curvature_when_clockwise() {
        let r = 80.0f32;
        let pts: Vec<_> = (0..16)
            .map(|i| {
                let a = i as f32 / 16.0 * std::f32::consts::TAU;
                [r * a.sin(), -r * a.cos()]
            })
            .collect();
        let c = Centerline::build(&project(&pts, true)).unwrap();
        assert!((c.length - std::f32::consts::TAU * r).abs() < 3.0);
        for s in &c.samples {
            assert!((s.curvature - 1.0 / r).abs() < 0.004, "{}", s.curvature);
            assert!(s.banking > 0.0);
        }
        let (a, b) = (c.sample_at(-1.0), c.sample_at(c.length - 1.0));
        assert!(dist([a.pos[0], a.pos[2]], [b.pos[0], b.pos[2]]) < 0.01);
    }

    #[test]
    fn grade_is_limited_on_a_cliff() {
        let mut p = project(&[[0.0, 0.0], [0.0, -400.0]], false);
        p.terrain = Some(TerrainGrid::from_fn([-100.0, -500.0], 10.0, 21, 61, |_, z| {
            if z < -200.0 { 60.0 } else { 0.0 }
        }));
        p.elevation.max_grade_pct = 12.0;
        let c = Centerline::build(&p).unwrap();
        for w in c.samples.windows(2) {
            assert!((w[1].pos[1] - w[0].pos[1]).abs() <= 0.12 * c.step + 1e-3);
        }
    }

    #[test]
    fn nearest_agrees_with_brute_force_and_offset() {
        let c = Centerline::build(&project(
            &[[0.0, 0.0], [120.0, -60.0], [80.0, -200.0], [260.0, -240.0]],
            false,
        ))
        .unwrap();
        for i in 5..40 {
            let s = c.sample_at(i as f32 * 8.0);
            for lat in [-6.0, 4.0] {
                let p = s.offset(lat);
                let n = c.nearest(p[0], p[2], 12.0).unwrap();
                assert!((n.lateral - lat).abs() < 0.3, "{} vs {lat}", n.lateral);
            }
        }
    }

    #[test]
    fn degenerate_input_is_rejected() {
        assert!(Centerline::build(&project(&[], false)).is_none());
        assert!(Centerline::build(&project(&[[0.0, 0.0], [0.1, 0.0]], false)).is_none());
        assert!(Centerline::build(&project(&[[0.0, 0.0], [50.0, 0.0]], true)).is_none());
    }
}
