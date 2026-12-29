//! Fonction de relief final : relief naturel, puis cours d'eau, routes secondaires
//! et enfin plate-forme de la spéciale (prioritaire).

use crate::geom::{Polygon, V2, V3, lerp, seg_dist, smoothstep};
use crate::noise::fbm;
use crate::path::{Hit, Path};
use track_core::TrackProject;

/// Portée du terrassement de la spéciale autour de l'axe.
const REACH: f32 = 60.0;
const ROAD_REACH: f32 = 22.0;

/// Ruisseau : axe avec altitude de la surface de l'eau.
pub struct Stream {
    pub points: Vec<V3>,
    pub half: f32,
    pub min: V2,
    pub max: V2,
}

pub struct Lake {
    pub polygon: Polygon,
    pub level: f32,
}

pub struct Relief<'a> {
    pub project: &'a TrackProject,
    pub main: Path,
    pub roads: Vec<Path>,
    pub streams: Vec<Stream>,
    pub lakes: Vec<Lake>,
}

#[derive(Debug, Clone, Copy)]
pub struct Sample {
    /// Altitude du maillage de terrain (enfoncé sous les chaussées).
    pub height: f32,
    /// Altitude de la surface aménagée, sans enfoncement : sert aux normales.
    pub smooth: f32,
    /// Distance hors de l'emprise de la spéciale (bornée par la portée).
    pub outside: f32,
    /// Idem pour la route secondaire la plus proche.
    pub outside_road: f32,
}

#[derive(Default)]
pub struct Buffers {
    scratch: Vec<(u32, f32)>,
    hits: Vec<Hit>,
}

impl<'a> Relief<'a> {
    pub fn new(project: &'a TrackProject, main: Path) -> Self {
        Self { project, main, roads: Vec::new(), streams: Vec::new(), lakes: Vec::new() }
    }

    /// Relief naturel lissé (bicubique) : pas de facettes visibles entre mesures.
    pub fn natural(&self, x: f32, z: f32) -> f32 {
        let Some(t) = &self.project.terrain else { return 0.0 };
        let fx = ((x - t.min[0]) / t.cell).clamp(0.0, (t.nx - 1) as f32);
        let fz = ((z - t.min[1]) / t.cell).clamp(0.0, (t.nz - 1) as f32);
        let (ix, iz) = (fx.floor(), fz.floor());
        let weights = |t: f32| {
            let (t2, t3) = (t * t, t * t * t);
            [
                0.5 * (-t3 + 2.0 * t2 - t),
                0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
                0.5 * (-3.0 * t3 + 4.0 * t2 + t),
                0.5 * (t3 - t2),
            ]
        };
        let (wx, wz) = (weights(fx - ix), weights(fz - iz));
        let mut h = 0.0;
        for (j, wz) in wz.iter().enumerate() {
            let jz = (iz as i64 + j as i64 - 1).clamp(0, t.nz as i64 - 1) as usize;
            for (i, wx) in wx.iter().enumerate() {
                let jx = (ix as i64 + i as i64 - 1).clamp(0, t.nx as i64 - 1) as usize;
                h += wx * wz * t.heights[jz * t.nx as usize + jx];
            }
        }
        h
    }

    pub fn sample(&self, x: f32, z: f32, buf: &mut Buffers) -> Sample {
        let p = [x, z];
        let seed = self.project.seed;
        let bumps = 0.22 * fbm(seed ^ 11, x / 13.0, z / 13.0, 0, 3);
        let ground = self.with_water(p, self.natural(x, z));
        let road_edge = self.roads_shape(p, ground, buf);
        let (side, side_smooth, outside_road) = road_edge;
        let probe = self.main_shape(p, side, buf);
        let fade = smoothstep(0.8, 9.0, probe.outside) * smoothstep(0.3, 4.0, outside_road);
        let smooth = if side == side_smooth {
            probe.smooth
        } else {
            self.main_shape(p, side_smooth, buf).smooth
        };
        Sample {
            height: probe.height + bumps * fade,
            smooth: smooth + bumps * fade,
            outside: probe.outside,
            outside_road,
        }
    }

    /// Applique les ruisseaux et plans d'eau au relief.
    fn with_water(&self, p: V2, mut h: f32) -> f32 {
        for s in &self.streams {
            if (0..2).any(|k| p[k] < s.min[k] - 12.0 || p[k] > s.max[k] + 12.0) {
                continue;
            }
            let (mut best, mut level) = (f32::MAX, 0.0);
            for w in s.points.windows(2) {
                let (d, t) = seg_dist(p, [w[0][0], w[0][2]], [w[1][0], w[1][2]]);
                if d < best {
                    (best, level) = (d, lerp(w[0][1], w[1][1], t));
                }
            }
            let o = best - s.half;
            if o < 12.0 {
                let bank = o.max(0.0);
                let bed = level - 0.45 * smoothstep(0.6, -0.8, o);
                h = h.min(bed + bank * 0.9 + bank * bank * 0.1);
                // Berge minimale : l'eau ne flotte jamais au-dessus du pré voisin.
                h = h.max(lerp(level + 0.15, h, smoothstep(1.0, 9.0, bank)).min(bed + bank * 0.9));
            }
        }
        for l in &self.lakes {
            if !l.polygon.near(p, 25.0) {
                continue;
            }
            let d = l.polygon.sdf(p);
            if d < 0.0 {
                h = l.level + (d * 0.35).max(-2.0);
            } else if d < 25.0 {
                h = h
                    .min(l.level + d * 0.7)
                    .max(l.level + (d * 0.3).min(0.4) - d * 0.1)
                    .max(if d < 6.0 { l.level + d * 0.05 } else { f32::MIN });
            }
        }
        h
    }

    fn roads_shape(&self, p: V2, natural: f32, buf: &mut Buffers) -> (f32, f32, f32) {
        let mut out = (natural, natural, f32::MAX);
        for road in &self.roads {
            let s = shape(road, ROAD_REACH, 2.2, p, natural, buf);
            if s.outside < out.2 {
                out = (s.height, s.smooth, s.outside);
            }
        }
        out
    }

    /// Terrassement de la spéciale appliqué à une altitude naturelle donnée.
    pub fn main_shape(&self, p: V2, natural: f32, buf: &mut Buffers) -> Sample {
        shape(&self.main, REACH, 1.3, p, natural, buf)
    }
}

/// Talus : chaque tronçon voisin borne l'altitude entre remblai et déblai ; les
/// bornes sont combinées en privilégiant le tronçon le plus proche.
fn shape(path: &Path, reach: f32, margin: f32, p: V2, natural: f32, buf: &mut Buffers) -> Sample {
    path.branches(p, reach, &mut buf.scratch, &mut buf.hits);
    let sec = &path.section;
    let (mut sum, mut weight, mut outside, mut sunk) = (0.0, 0.0, reach, f32::MAX);
    for hit in &buf.hits {
        let n = &hit.node;
        let edge = n.half + sec.extra();
        let l = hit.lateral.clamp(-edge, edge);
        let y = n.pos[1] + n.drop(sec, l);
        let d = hit.outside.max(0.0);
        let fill = 0.5 * (d - 0.5).max(0.0) + 0.012 * d * d;
        let cut = 0.72 * (d - 0.6).max(0.0) + 0.02 * d * d;
        // Raccord adouci en limite de portée.
        let far = smoothstep(0.6 * reach, reach, hit.gap);
        let y = lerp(natural.clamp(y - fill, y + cut), natural, far);
        let w = (d + 0.3).powi(-3);
        sum += y * w;
        weight += w;
        outside = outside.min(hit.outside);
        if hit.outside <= 0.0 {
            for k in -2..=2 {
                let at = (l + k as f32 * 0.5 * margin).clamp(-edge, edge);
                sunk = sunk.min(n.pos[1] + n.drop(sec, at) - 0.06);
            }
        }
    }
    let smooth = if weight > 0.0 { sum / weight } else { natural };
    Sample { height: sunk.min(smooth), smooth, outside, outside_road: f32::MAX }
}
