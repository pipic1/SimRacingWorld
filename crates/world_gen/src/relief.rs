//! Fonction de relief final : relief naturel, puis cours d'eau, routes secondaires
//! et enfin plate-forme de la spéciale (prioritaire).

use crate::CHUNK_SIZE;
use crate::geom::{Polygon, V2, V3, chunk_of, lerp, normalize, smoothstep};
use crate::noise::fbm;
use crate::path::{Hit, Path};
use std::collections::BTreeMap;
use track_core::{Panorama, TrackProject};

/// Portée du terrassement de la spéciale autour de l'axe.
const REACH: f32 = 60.0;
const ROAD_REACH: f32 = 22.0;

pub struct Lake {
    pub polygon: Polygon,
    pub level: f32,
}

pub struct Relief<'a> {
    pub project: &'a TrackProject,
    pub main: Path,
    pub roads: Vec<Path>,
    /// Axes des ruisseaux ; l'altitude est celle de l'eau.
    pub streams: Vec<Path>,
    pub lakes: Vec<Lake>,
    /// Relief lointain, s'il est exploitable.
    pub panorama: Option<&'a Panorama>,
    /// Cases du terrain détaillé et distance de chacune à la spéciale.
    pub chunks: BTreeMap<(i32, i32), f32>,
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
        let chunks = crate::terrain::chunks(project, &main);
        let panorama = project.panorama.as_ref().filter(|p| p.is_consistent());
        Self {
            project,
            main,
            roads: Vec::new(),
            streams: Vec::new(),
            lakes: Vec::new(),
            panorama,
            chunks,
        }
    }

    /// Relief naturel. Près du bord des mesures et au-delà, passe progressivement au
    /// panorama lointain s'il existe.
    pub fn natural(&self, x: f32, z: f32) -> f32 {
        let (t, pano) = match (&self.project.terrain, self.panorama) {
            (Some(t), Some(p)) => (t, p),
            (Some(_), None) => return self.measured(x, z),
            (None, Some(p)) => return panorama_height(p, x, z),
            (None, None) => return 0.0,
        };
        let max = t.max();
        let inside = (x - t.min[0]).min(z - t.min[1]).min(max[0] - x).min(max[1] - z);
        let half = (max[0] - t.min[0]).min(max[1] - t.min[1]) * 0.5;
        let band = (0.1 * half).min(150.0);
        if inside >= band {
            return self.measured(x, z);
        }
        let (dx, dz) = (x - pano.center[0], z - pano.center[1]);
        if inside > 0.0 && dx.hypot(dz) < pano.radii[0] {
            return self.measured(x, z);
        }
        let far = panorama_height(pano, x, z);
        lerp(far, self.measured(x, z), smoothstep(0.0, band, inside))
    }

    /// Distance d'un point à la première case non couverte par le terrain détaillé.
    pub fn uncovered_distance(&self, p: V2) -> f32 {
        let (cx, cz) = chunk_of(p[0], p[1]);
        for ring in 0..200i32 {
            let hole = (-ring..=ring).any(|i| {
                [(i, -ring), (i, ring), (-ring, i), (ring, i)]
                    .iter()
                    .any(|(x, z)| !self.chunks.contains_key(&(cx + x, cz + z)))
            });
            if hole {
                return (ring - 1).max(0) as f32 * CHUNK_SIZE;
            }
        }
        200.0 * CHUNK_SIZE
    }

    /// 0 hors du terrain détaillé, jusqu'à 1 à une case du bord.
    pub fn covered(&self, p: V2) -> f32 {
        let (cx, cz) = chunk_of(p[0], p[1]);
        if !self.chunks.contains_key(&(cx, cz)) {
            return 0.0;
        }
        let mut gap = CHUNK_SIZE;
        for z in cz - 1..=cz + 1 {
            for x in cx - 1..=cx + 1 {
                if !self.chunks.contains_key(&(x, z)) {
                    let min = [x as f32 * CHUNK_SIZE, z as f32 * CHUNK_SIZE];
                    gap = gap.min(crate::terrain::rect_dist(min, CHUNK_SIZE, p));
                }
            }
        }
        // Jamais nul à l'intérieur, même contre le bord.
        (gap / CHUNK_SIZE).max(1e-3)
    }

    /// Distance approchée d'un point au terrain détaillé, plafonnée à 4 km.
    pub fn covered_gap(&self, p: V2) -> f32 {
        let gap = self.main.nearest_node(p) - 1200.0;
        gap.clamp(0.0, 4000.0)
    }

    /// Relief mesuré, lissé (bicubique) : pas de facettes visibles entre mesures.
    fn measured(&self, x: f32, z: f32) -> f32 {
        let Some(t) = &self.project.terrain else { return 0.0 };
        let fx = ((x - t.min[0]) / t.cell).clamp(0.0, (t.nx - 1) as f32);
        let fz = ((z - t.min[1]) / t.cell).clamp(0.0, (t.nz - 1) as f32);
        let (ix, iz) = (fx.floor(), fz.floor());
        let (wx, wz) = (cubic(fx - ix), cubic(fz - iz));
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
        let fade = smoothstep(0.3, 7.0, probe.outside) * smoothstep(0.2, 3.5, outside_road);
        // Au-delà du bord de route, de longues ondulations douces : un champ n'est jamais plat.
        let open = smoothstep(6.0, 24.0, probe.outside) * smoothstep(4.0, 16.0, outside_road);
        let swell = 0.18 * fbm(seed ^ 13, x / 34.0, z / 34.0, 0, 2);
        let smooth = if side == side_smooth {
            probe.smooth
        } else {
            self.main_shape(p, side_smooth, buf).smooth
        };
        let relief = bumps * fade + swell * open + self.crags(p, side - probe.smooth, probe.outside, outside_road);
        Sample {
            height: probe.height + relief,
            smooth: smooth + relief,
            outside: probe.outside,
            outside_road,
        }
    }

    /// Normale de la surface aménagée, mesurée comme celle des mailles fines du terrain.
    pub fn normal(&self, p: V2, buf: &mut Buffers) -> V3 {
        let mut h = |dx: f32, dz: f32| self.sample(p[0] + dx, p[1] + dz, buf).smooth;
        normalize([h(-1.0, 0.0) - h(1.0, 0.0), 2.0, h(0.0, -1.0) - h(0.0, 1.0)])
    }

    /// Arêtes et creux d'un talus entaillé : `carved` mètres ont été retirés au terrain.
    /// Nul au ras des chaussées, pour ne rien changer à la conduite.
    fn crags(&self, p: V2, carved: f32, outside: f32, outside_road: f32) -> f32 {
        let mask = smoothstep(0.6, 3.0, carved)
            * smoothstep(1.5, 3.0, outside)
            * smoothstep(1.0, 3.0, outside_road)
            * (1.0 - smoothstep(10.0, 15.0, outside));
        if mask <= 0.0 {
            return 0.0;
        }
        let ridge = |seed: u64, scale: f32| {
            1.0 - (2.0 * fbm(self.project.seed ^ seed, p[0] / scale, p[1] / scale, 0, 2))
                .abs()
                .min(1.0)
        };
        mask * (0.9 * (ridge(0xC1, 4.5) - 0.6) + 0.4 * (ridge(0xC2, 1.8) - 0.6))
    }

    /// Applique les ruisseaux et plans d'eau au relief.
    fn with_water(&self, p: V2, mut h: f32) -> f32 {
        for s in &self.streams {
            if !s.may_reach(p, 20.0) {
                continue;
            }
            let Some(hit) = s.nearest(p, hit_reach(s)) else { continue };
            let (o, level) = (hit.outside, hit.node.pos[1]);
            let bank = o.max(0.0);
            let bed = level - 0.45 * smoothstep(0.6, -0.8, o);
            h = h.min(bed + bank * 0.8 + bank * bank * 0.1);
            // Berge minimale : l'eau ne flotte jamais au-dessus du pré voisin.
            if o > 0.4 {
                h = h.max(level + (0.3 * (o - 0.4)).min(0.25) - smoothstep(3.0, 12.0, o) * 6.0);
            }
        }
        for l in &self.lakes {
            if !l.polygon.near(p, 30.0) {
                continue;
            }
            let d = l.polygon.sdf(p);
            if d < 0.0 {
                h = l.level + (d * 0.35).max(-2.0);
            } else if d < 30.0 {
                h = h.min(l.level + d * 0.7 + smoothstep(18.0, 30.0, d) * 60.0);
                h = h.max(l.level + (d * 0.3).min(0.5) - smoothstep(12.0, 30.0, d) * 20.0);
            }
        }
        h
    }

    fn roads_shape(&self, p: V2, natural: f32, buf: &mut Buffers) -> (f32, f32, f32) {
        let mut out = (natural, natural, f32::MAX);
        for road in self.roads.iter().filter(|r| r.may_reach(p, ROAD_REACH)) {
            let s = shape(road, self.project.seed, ROAD_REACH, 2.2, p, natural, buf);
            if s.outside < out.2 {
                out = (s.height, s.smooth, s.outside);
            }
        }
        out
    }

    /// Terrassement de la spéciale appliqué à une altitude naturelle donnée.
    pub fn main_shape(&self, p: V2, natural: f32, buf: &mut Buffers) -> Sample {
        shape(&self.main, self.project.seed, REACH, 1.3, p, natural, buf)
    }
}

/// Altitude du panorama, cubique le long des rayons et des azimuts.
pub fn panorama_height(p: &Panorama, x: f32, z: f32) -> f32 {
    let (dx, dz) = (x - p.center[0], z - p.center[1]);
    let r = dx.hypot(dz).clamp(p.radii[0], p.radii[p.radii.len() - 1]);
    let i = p.radii.partition_point(|q| *q <= r).clamp(1, p.radii.len() - 1) - 1;
    let tr = ((r / p.radii[i]).ln() / (p.radii[i + 1] / p.radii[i]).ln()).clamp(0.0, 1.0);
    let a = dx.atan2(-dz) / std::f32::consts::TAU * p.azimuths as f32;
    let a = a.rem_euclid(p.azimuths as f32);
    let (ia, ta) = (a.floor(), a - a.floor());
    let (wr, wa) = (cubic(tr), cubic(ta));
    let mut h = 0.0;
    for (j, wr) in wr.iter().enumerate() {
        let ring = (i + j).saturating_sub(1).min(p.radii.len() - 1);
        for (k, wa) in wa.iter().enumerate() {
            h += wr * wa * p.height(ring, ia as u32 + p.azimuths + k as u32 - 1);
        }
    }
    h
}

/// Poids de Catmull-Rom.
fn cubic(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

fn hit_reach(stream: &Path) -> f32 {
    stream.nodes[0].half + 12.0
}

/// Longueur sur laquelle un déblai atteint sa pente (m).
const EASE: f32 = 1.5;

/// Rampe de pente 1 dont le départ s'arrondit sur `over` mètres.
fn eased(d: f32, over: f32) -> f32 {
    if d < over { d.max(0.0).powi(2) / (2.0 * over) } else { d - 0.5 * over }
}

/// Talus : chaque tronçon voisin borne l'altitude entre remblai et déblai ; les
/// bornes sont combinées en privilégiant le tronçon le plus proche.
fn shape(
    path: &Path,
    seed: u64,
    reach: f32,
    margin: f32,
    p: V2,
    natural: f32,
    buf: &mut Buffers,
) -> Sample {
    path.branches(p, reach, &mut buf.scratch, &mut buf.hits);
    // Le pied et la crête des talus ondulent de ±0,4 m. Le bruit tient au lieu, pas à la route :
    // les tronçons voisins restent d'accord entre eux.
    let sway = if buf.hits.iter().any(|h| h.outside > 0.0) {
        (0.8 * fbm(seed ^ 0x7A1, p[0] / 11.0, p[1] / 11.0, 0, 2)).clamp(-0.4, 0.4)
    } else {
        0.0
    };
    let sec = &path.section;
    let (mut sum, mut weight, mut outside, mut sunk) = (0.0, 0.0, reach, f32::MAX);
    for hit in &buf.hits {
        let n = &hit.node;
        let edge = n.half + sec.extra();
        let l = hit.lateral.clamp(-edge, edge);
        let y = n.pos[1] + n.drop(sec, l);
        let d = hit.outside.max(0.0);
        // Nul au ras de l'accotement, dont le bord reste en place.
        let o = d + sway * smoothstep(0.0, 1.2, d);
        let fill = 0.5 * (o - 0.5).max(0.0) + 0.012 * o * o;
        // La pente du déblai s'installe sur 1,5 m : une arête vive, en biais sur la grille de
        // 1 m, y dessinerait des dents de scie.
        let cut = 0.9 * eased(o, EASE) + 0.02 * o * o;
        // Raccord adouci en limite de portée.
        let far = smoothstep(0.6 * reach, reach, hit.gap);
        // Falaise : le déblai se redresse, et la roche fait une bosse derrière la crête.
        let cliff = n.cliff[(hit.lateral > 0.0) as usize];
        let (natural, cut) = if cliff > 0.0 {
            let bump = 2.4 * cliff * smoothstep(0.7, 2.6, natural - y) * smoothstep(14.0, 5.0, d);
            (natural + bump, lerp(cut, 2.7 * (o - 0.9).max(0.0), cliff))
        } else {
            (natural, cut)
        };
        let y = lerp(natural.clamp(y - fill, y + cut), natural, far);
        let w = (d + 0.3).powi(-3);
        sum += y * w;
        weight += w;
        outside = outside.min(hit.outside);
        // Au ras d'un accotement creusé, le terrain reste dessous : sa maille passerait sinon
        // par-dessus le creux, dont seul le rebord dépasserait.
        let beside = if sec.swale() { smoothstep(1.1, 0.6, hit.outside) } else { 0.0 };
        if hit.outside <= 0.0 || beside > 0.0 {
            let low = (-2..=2)
                .map(|k| (l + k as f32 * 0.5 * margin).clamp(-edge, edge))
                .map(|at| n.pos[1] + n.drop(sec, at) - 0.06)
                .fold(f32::MAX, f32::min);
            sunk = sunk.min(if hit.outside <= 0.0 { low } else { lerp(y, low.min(y), beside) });
        }
    }
    let smooth = if weight > 0.0 { sum / weight } else { natural };
    Sample { height: sunk.min(smooth), smooth, outside, outside_road: f32::MAX }
}
