//! Prépare les éléments cartographiques : routes secondaires, eau, occupation du sol.

use crate::geom::{Polygon, V2, dist2, lerp, smoothstep};
use crate::path::{Node, Path, Section};
use crate::relief::{Lake, Relief};
use crate::survey::Survey;
use crate::terrain::LandCover;
use track_core::{BuildingKind, FeatureKind, LeafKind, RoofKind, SurfaceType, TrackProject};

/// Au-delà de cette distance à la spéciale, routes et ruisseaux sont ignorés.
const LINEAR_REACH: f32 = 450.0;

pub struct Building {
    pub ring: Polygon,
    pub height: f32,
    pub roof: RoofKind,
    pub kind: BuildingKind,
    pub wall_color: Option<[u8; 3]>,
    pub roof_color: Option<[u8; 3]>,
    pub id: i64,
}

/// Éléments cartographiques en coordonnées locales, géométries invalides écartées.
#[derive(Default)]
pub struct MapData {
    pub cover: LandCover,
    pub leaves: Vec<LeafKind>,
    pub buildings: Vec<Building>,
    pub hedges: Vec<Vec<V2>>,
    pub walls: Vec<(Vec<V2>, f32)>,
    pub fences: Vec<(Vec<V2>, f32)>,
    pub railways: Vec<Vec<V2>>,
    pub trees: Vec<V2>,
    pub lamps: Vec<V2>,
    pub signals: Vec<V2>,
    pub stops: Vec<V2>,
    pub bus_stops: Vec<V2>,
    pub crossings: Vec<V2>,
    pub poles: Vec<V2>,
    /// Localités nommées OSM (`place=village|hamlet|town|...`) : position et nom.
    pub places: Vec<(V2, String)>,
    roads: Vec<(Vec<V2>, f32, SurfaceType)>,
    streams: Vec<(Vec<V2>, f32)>,
    waters: Vec<Polygon>,
}

fn size_or(v: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { fallback }
}

impl MapData {
    pub fn new(project: &TrackProject) -> Self {
        let proj = project.projection();
        let mut m = Self::default();
        m.cover.survey = project.imagery.as_ref().and_then(Survey::read);
        for f in &project.features {
            let pts: Vec<V2> = f.geometry.iter().map(|p| proj.to_local(*p)).collect();
            if pts.len() < f.kind.min_points() || pts.iter().flatten().any(|v| !v.is_finite()) {
                continue;
            }
            if f.kind.is_area() {
                let Some(poly) = Polygon::new(pts) else { continue };
                match f.kind {
                    FeatureKind::Building { height, roof, kind, wall_color, roof_color } => {
                        m.buildings.push(Building {
                            ring: poly,
                            height: size_or(height, 6.0, 2.5, 60.0),
                            roof,
                            kind,
                            wall_color,
                            roof_color,
                            id: f.osm_id,
                        })
                    }
                    FeatureKind::Forest { leaf } => {
                        m.cover.forests.push(poly);
                        m.leaves.push(leaf);
                    }
                    FeatureKind::Field => m.cover.fields.push(poly),
                    FeatureKind::Meadow => m.cover.meadows.push(poly),
                    FeatureKind::Parking => m.cover.parkings.push(poly),
                    FeatureKind::Residential => m.cover.residential.push(poly),
                    _ => m.waters.push(poly),
                }
                continue;
            }
            match f.kind {
                FeatureKind::Road { width, surface } => {
                    m.roads.push((pts, size_or(width, 4.0, 1.5, 16.0), surface));
                }
                FeatureKind::Hedge => m.hedges.push(resample(&pts, 2.0)),
                FeatureKind::Wall { height } => {
                    m.walls.push((resample(&pts, 2.0), size_or(height, 1.2, 0.5, 6.0)));
                }
                FeatureKind::Fence { height } => {
                    m.fences.push((resample(&pts, 2.5), size_or(height, 1.3, 0.5, 4.0)));
                }
                FeatureKind::Railway => m.railways.push(resample(&pts, 3.0)),
                FeatureKind::Stream { width } => {
                    m.streams.push((pts, size_or(width, 2.0, 0.6, 12.0)))
                }
                FeatureKind::StreetLamp => m.lamps.push(pts[0]),
                FeatureKind::TrafficSignal => m.signals.push(pts[0]),
                FeatureKind::StopSign => m.stops.push(pts[0]),
                FeatureKind::BusStop => m.bus_stops.push(pts[0]),
                FeatureKind::Crossing => m.crossings.push(pts[0]),
                FeatureKind::UtilityPole => m.poles.push(pts[0]),
                FeatureKind::Place => {
                    if let Some(name) = f.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        m.places.push((pts[0], name.to_owned()));
                    }
                }
                _ => m.trees.push(pts[0]),
            }
        }
        // Limites relevées ou visibles sur la photo : rien à inventer.
        let surveyed = m.hedges.len() + m.walls.len() >= crate::parcels::SURVEYED;
        m.cover.plots = !surveyed && project.imagery.is_none();
        m
    }

    /// Ajoute l'eau puis les routes au relief (l'ordre compte : les routes enjambent
    /// les ruisseaux).
    pub fn shape(&self, relief: &mut Relief) {
        let guide = relief.main.outline(30.0);
        let near = |p: &V2| guide.iter().any(|q| dist2(*p, *q) < LINEAR_REACH);
        for ring in &self.waters {
            let mut level = f32::MAX;
            for (a, b) in ring.edges() {
                let n = (dist2(a, b) / 8.0).ceil().max(1.0) as usize;
                for k in 0..n {
                    let t = k as f32 / n as f32;
                    let p = [lerp(a[0], b[0], t), lerp(a[1], b[1], t)];
                    level = level.min(relief.natural(p[0], p[1]) - 0.25);
                    if let Some(h) = relief.main.nearest(p, 25.0) {
                        level = level.min(h.node.pos[1] - 0.9);
                    }
                }
            }
            relief.lakes.push(Lake { polygon: ring.clone(), level });
        }
        for (pts, width) in &self.streams {
            for run in runs(&resample(&smooth(pts), 4.0), |p| near(p)) {
                let mut y: Vec<f32> =
                    run.iter().map(|p| relief.natural(p[0], p[1]) - 0.35).collect();
                if y[0] < y[y.len() - 1] {
                    for i in (0..y.len() - 1).rev() {
                        y[i] = y[i].min(y[i + 1]);
                    }
                } else {
                    for i in 1..y.len() {
                        y[i] = y[i].min(y[i - 1]);
                    }
                }
                let sec = Section { crown: 0.0, shoulder: 0.0, ditch: false };
                relief.streams.push(Path::from_points(
                    &run,
                    &y,
                    width * 0.5,
                    SurfaceType::Dirt,
                    sec,
                ));
            }
        }
        for (pts, width, surface) in &self.roads {
            let line = resample(&smooth(pts), 1.5);
            let perimeter: f32 = line.windows(2).map(|w| dist2(w[0], w[1])).sum();
            let is_roundabout =
                pts.len() >= 6 && dist2(pts[0], pts[pts.len() - 1]) < 8.0 && perimeter < 280.0;
            // La spéciale emprunte souvent une route de la carte : ne pas la doubler
            // (sauf l'anneau d'un rond-point, conservé entier).
            let doubled = |i: usize| {
                if is_roundabout {
                    return false;
                }
                let p = line[i];
                let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
                let l = dist2(a, b).max(1e-3);
                let reach = 12.0 + width;
                relief.main.nearest(p, reach).is_some_and(|h| {
                    let f = h.node.forward;
                    let along = ((b[0] - a[0]) * f[0] + (b[1] - a[1]) * f[1]).abs() / l;
                    let clear = h.gap - h.node.half - width * 0.5;
                    clear < if along > 0.8 { 2.0 } else { f32::MIN }
                })
            };
            let kept: Vec<bool> = (0..line.len()).map(|i| near(&line[i]) && !doubled(i)).collect();
            let mut start = 0;
            while start < line.len() {
                let end = (start..line.len()).find(|i| !kept[*i]).unwrap_or(line.len());
                if end - start >= 5 {
                    let run = &line[start..end];
                    let raw: Vec<f32> = run.iter().map(|p| relief.natural(p[0], p[1])).collect();
                    let mut y = average(&average(&raw, 7), 7);
                    // Rejoint progressivement l'altitude de la spéciale au carrefour.
                    for (y, p) in y.iter_mut().zip(run) {
                        if let Some(h) = relief.main.nearest(*p, 45.0) {
                            let edge = h.node.half + relief.main.section.shoulder;
                            let l = h.lateral.clamp(-edge, edge);
                            let level = h.node.pos[1] + h.node.drop(&relief.main.section, l);
                            *y = lerp(level, *y, smoothstep(edge + 2.0, 42.0, h.gap));
                        }
                    }
                    let sec = Section { crown: 0.015, shoulder: 0.0, ditch: false };
                    relief.roads.push(Path::from_points(run, &y, width * 0.5, *surface, sec));
                }
                start = end + 1;
            }
        }
        fill_ditches(self, relief);
    }
}

/// Comble les fossés au droit des carrefours, des villages (trottoirs/façades) et des parkings.
fn fill_ditches(map: &MapData, relief: &mut Relief) {
    let sec = relief.main.section;
    if !sec.ditch && !sec.swale() {
        return;
    }
    let mut open: [Vec<f32>; 2] = std::array::from_fn(|side| {
        let sign = if side == 0 { -1.0 } else { 1.0 };
        relief
            .main
            .nodes
            .iter()
            .map(|n| {
                let off = if sec.ditch { sec.shoulder + 1.0 } else { sec.shoulder * 0.55 };
                let p = n.at(&sec, sign * (n.half + off));
                let p = [p[0], p[2]];
                let crossed = relief.roads.iter().any(|r| {
                    r.may_reach(p, 12.0) && r.nearest(p, 14.0).is_some_and(|h| h.outside < 4.0)
                });
                let in_village = map
                    .cover
                    .residential
                    .iter()
                    .any(|r| r.near(p, 2.0) && r.sdf(p) < 2.0)
                    || map
                        .cover
                        .parkings
                        .iter()
                        .any(|r| r.near(p, 3.0) && r.sdf(p) < 3.0)
                    || map
                        .buildings
                        .iter()
                        .any(|b| b.ring.near(p, 10.5) && b.ring.sdf(p) < 10.5);
                if crossed || in_village { 0.0 } else { 1.0 }
            })
            .collect()
    });
    for side in &mut open {
        *side = average(side, 2);
    }
    for (i, n) in relief.main.nodes.iter_mut().enumerate() {
        n.ditch = [open[0][i], open[1][i]];
    }
}

fn average(v: &[f32], r: usize) -> Vec<f32> {
    (0..v.len())
        .map(|i| {
            let r = r.min(i).min(v.len() - 1 - i);
            v[i - r..=i + r].iter().sum::<f32>() / (2 * r + 1) as f32
        })
        .collect()
}

fn runs(line: &[V2], keep: impl Fn(&V2) -> bool) -> Vec<Vec<V2>> {
    let mut out = vec![Vec::new()];
    for p in line {
        if keep(p) {
            out.last_mut().expect("non vide").push(*p);
        } else if !out.last().expect("non vide").is_empty() {
            out.push(Vec::new());
        }
    }
    out.retain(|r| r.len() >= 3);
    out
}

/// Coins coupés deux fois (Chaikin), extrémités conservées.
fn smooth(pts: &[V2]) -> Vec<V2> {
    let mut cur = pts.to_vec();
    for _ in 0..2 {
        let mut next = vec![cur[0]];
        for w in cur.windows(2) {
            // Longs alignements préservés : on ne coupe que 6 m autour du sommet.
            let t = (6.0 / dist2(w[0], w[1]).max(1e-3)).min(0.25);
            let mix = |t: f32| [lerp(w[0][0], w[1][0], t), lerp(w[0][1], w[1][1], t)];
            next.extend([mix(t), mix(1.0 - t)]);
        }
        next.push(cur[cur.len() - 1]);
        cur = next;
    }
    cur
}

/// Points à pas constant (proche de `step`), extrémités comprises.
pub fn resample(pts: &[V2], step: f32) -> Vec<V2> {
    let total: f32 = pts.windows(2).map(|w| dist2(w[0], w[1])).sum();
    let n = (total / step).round().clamp(1.0, 50_000.0) as usize;
    let mut out = vec![pts[0]];
    let (mut done, mut k) = (0.0, 0);
    for i in 1..n {
        let d = total * i as f32 / n as f32;
        while k + 2 < pts.len() && done + dist2(pts[k], pts[k + 1]) < d {
            done += dist2(pts[k], pts[k + 1]);
            k += 1;
        }
        let t = ((d - done) / dist2(pts[k], pts[k + 1]).max(1e-6)).clamp(0.0, 1.0);
        out.push([lerp(pts[k][0], pts[k + 1][0], t), lerp(pts[k][1], pts[k + 1][1], t)]);
    }
    out.push(pts[pts.len() - 1]);
    out
}

impl Path {
    /// Axe à partir de points espacés régulièrement et de leurs altitudes.
    fn from_points(pts: &[V2], y: &[f32], half: f32, surface: SurfaceType, sec: Section) -> Self {
        let mut dist = 0.0;
        let nodes = (0..pts.len())
            .map(|i| {
                let (p, n) = (i.saturating_sub(1), (i + 1).min(pts.len() - 1));
                let l = dist2(pts[p], pts[n]).max(1e-6);
                let forward = [(pts[n][0] - pts[p][0]) / l, (pts[n][1] - pts[p][1]) / l];
                if i > 0 {
                    dist += dist2(pts[i - 1], pts[i]);
                }
                Node {
                    pos: [pts[i][0], y[i], pts[i][1]],
                    forward,
                    right: [-forward[1], forward[0]],
                    grade: (y[n] - y[p]) / l,
                    tan_bank: 0.0,
                    half,
                    dist,
                    surface,
                    ditch: [1.0; 2],
                    cliff: [0.0; 2],
                }
            })
            .collect();
        Path::new(nodes, false, sec)
    }
}
