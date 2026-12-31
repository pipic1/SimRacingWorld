//! Recalage d'un tracé sur les routes : graphe des routes embarquées d'abord,
//! serveur OSRM sinon.

use crate::{
    Config, GeoError, cache,
    geom::{dist, lerp, project_on_segment},
    http, overpass,
};
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
};
use track_core::{FeatureKind, LatLon, MapFeature, Projection, SurfaceType};

/// Point recalé sur une route, un circuit ou un chemin de randonnée, avec son revêtement OSM.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnappedPoint {
    pub pos: LatLon,
    pub surface: Option<SurfaceType>,
    pub width: Option<f32>,
}

/// Distance maximale entre un point de passage et une route embarquée.
const SNAP_RADIUS_M: f32 = 80.0;
const CANDIDATES: usize = 5;
/// Mètres d'itinéraire équivalant à un mètre d'écart au point de passage.
const OFFSET_COST: f32 = 4.0;
/// Aller-retour plus court que cela (point posé dans une impasse) : supprimé.
const MAX_SPUR_M: f32 = 150.0;

/// Itinéraire suivant les routes, circuits (`raceway`) et chemins de randonnée (`track`, `path`,
/// `bridleway`, `footway`), converti en points de contrôle.
pub fn snap_route(
    cfg: &Config,
    features: &[MapFeature],
    waypoints: &[LatLon],
) -> Result<Vec<LatLon>, GeoError> {
    Ok(snap_route_styled(cfg, features, waypoints)?.into_iter().map(|p| p.pos).collect())
}

/// Variante de [`snap_route`] qui conserve aussi le revêtement et la largeur OSM détectés
/// (pratique pour les chemins de randonnée en terre et les circuits `raceway`).
pub fn snap_route_styled(
    cfg: &Config,
    features: &[MapFeature],
    waypoints: &[LatLon],
) -> Result<Vec<SnappedPoint>, GeoError> {
    if waypoints.len() < 2 || waypoints.iter().any(|p| !p.is_valid()) {
        return Err(GeoError::Invalid("il faut au moins deux points valides"));
    }
    let proj = Projection::new(waypoints[0]);
    let fetched: Vec<MapFeature>;
    let (path, active_features): (Vec<[f32; 2]>, &[MapFeature]) =
        if let Some(path) = route_on_graph(&proj, features, waypoints) {
            (path, features)
        } else {
            // Interroge Overpass (routes + circuits `raceway` + chemins de randonnée) avant OSRM,
            // car OSRM ignore les circuits et les sentiers.
            fetched = overpass::fetch_routable_ways(cfg, waypoints).unwrap_or_default();
            if let Some(path) = route_on_graph(&proj, &fetched, waypoints) {
                (path, &fetched)
            } else {
                let osrm = osrm_route(cfg, waypoints)?
                    .iter()
                    .map(|p| proj.to_local(*p))
                    .collect();
                (osrm, &[])
            }
        };
    let points = control_points(&path);
    if points.len() < 2 {
        return Err(GeoError::NoRoute);
    }
    let styled = points
        .into_iter()
        .map(|p| {
            let (surface, width) = nearest_road_style(&proj, active_features, p);
            SnappedPoint { pos: proj.to_latlon(p), surface, width }
        })
        .collect();
    Ok(styled)
}

/// Retrouve le revêtement et la largeur de la voie OSM la plus proche d'un point recalé.
fn nearest_road_style(
    proj: &Projection,
    features: &[MapFeature],
    p: [f32; 2],
) -> (Option<SurfaceType>, Option<f32>) {
    let mut best: Option<(f32, SurfaceType, f32)> = None;
    for f in features {
        let FeatureKind::Road { width, surface } = f.kind else { continue };
        let pts: Vec<[f32; 2]> = f.geometry.iter().map(|g| proj.to_local(*g)).collect();
        for w in pts.windows(2) {
            let (_, d) = project_on_segment(p, w[0], w[1]);
            if d < 18.0 && best.is_none_or(|b| d < b.0) {
                best = Some((d, surface, width));
            }
        }
    }
    match best {
        Some((_, s, w)) => (Some(s), Some(w)),
        None => (None, None),
    }
}

struct Edge {
    nodes: [usize; 2],
    /// Points de passage projetés sur l'arête : `(t, nœud ajouté)`.
    splits: Vec<(f32, usize)>,
}

/// `None` si un point est loin de toute route ou si le réseau n'est pas connexe.
fn route_on_graph(
    proj: &Projection,
    features: &[MapFeature],
    waypoints: &[LatLon],
) -> Option<Vec<[f32; 2]>> {
    let mut nodes: Vec<[f32; 2]> = Vec::new();
    let mut ids: HashMap<(i64, i64), usize> = HashMap::new();
    let mut edges: Vec<Edge> = Vec::new();
    for f in features.iter().filter(|f| matches!(f.kind, FeatureKind::Road { .. })) {
        let mut prev = None;
        for p in &f.geometry {
            // Précision native d'OSM : 1e-7 degré.
            let key = ((p.lat * 1e7).round() as i64, (p.lon * 1e7).round() as i64);
            let node = *ids.entry(key).or_insert_with(|| {
                nodes.push(proj.to_local(*p));
                nodes.len() - 1
            });
            if let Some(prev) = prev
                && prev != node
            {
                edges.push(Edge { nodes: [prev, node], splits: Vec::new() });
            }
            prev = Some(node);
        }
    }

    let mut candidates: Vec<Vec<(usize, f32)>> = Vec::new();
    for w in waypoints {
        let p = proj.to_local(*w);
        let mut near: Vec<(f32, f32, usize)> = edges
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let (t, d) = project_on_segment(p, nodes[e.nodes[0]], nodes[e.nodes[1]]);
                (d <= SNAP_RADIUS_M).then_some((d, t, i))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(CANDIDATES);
        let mut list = Vec::new();
        for (d, t, i) in near {
            let [a, b] = edges[i].nodes;
            nodes.push(lerp(nodes[a], nodes[b], t));
            edges[i].splits.push((t, nodes.len() - 1));
            list.push((nodes.len() - 1, d * OFFSET_COST));
        }
        candidates.push(list);
    }
    if candidates.iter().any(Vec::is_empty) {
        return None;
    }

    let mut graph: Vec<Vec<(usize, f32)>> = vec![Vec::new(); nodes.len()];
    for e in &mut edges {
        e.splits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let inner = e.splits.iter().map(|s| s.1);
        let chain: Vec<usize> = [e.nodes[0]].into_iter().chain(inner).chain([e.nodes[1]]).collect();
        for w in chain.windows(2) {
            let d = dist(nodes[w[0]], nodes[w[1]]);
            graph[w[0]].push((w[1], d));
            graph[w[1]].push((w[0], d));
        }
    }

    // Une étape par point : on part de tous les candidats atteints, avec leur coût.
    let mut costs = candidates[0].clone();
    let mut steps = Vec::new();
    for targets in &candidates[1..] {
        let (reached, previous) = dijkstra(&graph, &costs, targets);
        costs = targets
            .iter()
            .map(|(n, c)| (*n, reached[*n] + c))
            .filter(|(_, c)| c.is_finite())
            .collect();
        if costs.is_empty() {
            return None;
        }
        steps.push(previous);
    }
    let mut node = costs.iter().min_by(|a, b| a.1.total_cmp(&b.1))?.0;
    let mut path = vec![node];
    for previous in steps.iter().rev() {
        while let Some(p) = previous[node] {
            node = p;
            path.push(node);
        }
    }
    path.reverse();
    let mut path: Vec<[f32; 2]> = path.into_iter().map(|n| nodes[n]).collect();
    path.dedup_by(|a, b| dist(*a, *b) < 0.05);
    remove_spurs(&mut path);
    Some(path)
}

/// Coûts depuis un ensemble de départs pondérés ; s'arrête quand toutes les cibles sont fixées.
fn dijkstra(
    graph: &[Vec<(usize, f32)>],
    starts: &[(usize, f32)],
    targets: &[(usize, f32)],
) -> (Vec<f32>, Vec<Option<usize>>) {
    // Millimètres entiers : ordre total sans type flottant ordonné.
    let key = |c: f32| (c * 1000.0) as u64;
    let mut cost = vec![f32::INFINITY; graph.len()];
    let mut previous = vec![None; graph.len()];
    let mut done = vec![false; graph.len()];
    let mut heap = BinaryHeap::new();
    for &(n, c) in starts {
        cost[n] = c;
        heap.push(Reverse((key(c), n)));
    }
    let mut remaining = targets.len();
    while let Some(Reverse((_, n))) = heap.pop() {
        if std::mem::replace(&mut done[n], true) {
            continue;
        }
        if targets.iter().any(|t| t.0 == n) {
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
        for &(m, d) in &graph[n] {
            let c = cost[n] + d;
            if !done[m] && c < cost[m] {
                cost[m] = c;
                previous[m] = Some(n);
                heap.push(Reverse((key(c), m)));
            }
        }
    }
    (cost, previous)
}

/// Retire les courts allers-retours : une spéciale ne fait pas demi-tour sur place.
fn remove_spurs(path: &mut Vec<[f32; 2]>) {
    let same = |a: [f32; 2], b: [f32; 2]| dist(a, b) < 0.05;
    let mut i = 1;
    while i + 1 < path.len() {
        let mut k = 0;
        let mut length = 0.0;
        while k < i && i + k + 1 < path.len() && same(path[i - k - 1], path[i + k + 1]) {
            length += dist(path[i - k], path[i - k - 1]);
            k += 1;
        }
        let whole = k == i || i + k + 1 == path.len();
        if k > 0 && length <= MAX_SPUR_M && !whole {
            path.drain(i - k + 1..=i + k);
            i = (i - k).max(1);
        } else {
            i += 1;
        }
    }
}

fn osrm_route(cfg: &Config, waypoints: &[LatLon]) -> Result<Vec<LatLon>, GeoError> {
    if waypoints.len() > 100 {
        return Err(GeoError::Invalid("au plus 100 points de passage"));
    }
    let coords: Vec<_> = waypoints.iter().map(|p| format!("{:.6},{:.6}", p.lon, p.lat)).collect();
    let url = format!(
        "{}/route/v1/driving/{}?overview=full&geometries=geojson&continue_straight=true",
        cfg.endpoints.osrm.trim_end_matches('/'),
        coords.join(";")
    );
    let entry = cache::Entry {
        category: "osrm",
        key: &url,
        ttl: cache::DAY * 30,
        check: |b| parse_osrm(b).map(|_| ()),
    };
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, std::slice::from_ref(&url), 2, |u| http::get(cfg, u, 30))
    });
    match bytes {
        // OSRM répond 400 quand aucun itinéraire n'existe.
        Err(GeoError::Status { status: 400, .. }) => Err(GeoError::NoRoute),
        other => parse_osrm(&other?),
    }
}

fn parse_osrm(bytes: &[u8]) -> Result<Vec<LatLon>, GeoError> {
    #[derive(serde::Deserialize)]
    struct Reply {
        code: String,
        #[serde(default)]
        routes: Vec<Route>,
    }
    #[derive(serde::Deserialize)]
    struct Route {
        geometry: Geometry,
    }
    #[derive(serde::Deserialize)]
    struct Geometry {
        coordinates: Vec<[f64; 2]>,
    }
    let reply: Reply = serde_json::from_slice(bytes).map_err(|e| GeoError::decode("OSRM", e))?;
    let route = reply.routes.into_iter().next().filter(|_| reply.code == "Ok");
    let line = route.ok_or(GeoError::NoRoute)?.geometry.coordinates;
    let points: Vec<_> = line.iter().map(|c| LatLon::new(c[1], c[0])).collect();
    if points.len() < 2 || points.iter().any(|p| !p.is_valid()) {
        return Err(GeoError::decode("OSRM", "géométrie inutilisable"));
    }
    Ok(points)
}

/// Points de contrôle d'une ligne dense : 20 à 60 m d'écart selon la courbure, jusqu'à
/// 10 m dans une épingle, où la spline couperait sinon le virage.
pub fn control_points(path: &[[f32; 2]]) -> Vec<[f32; 2]> {
    const STEP: f32 = 2.0;
    let line = smooth(&resample(path, STEP));
    if line.len() < 3 {
        return path.to_vec();
    }
    let heading = |i: usize| {
        let (a, b) = (line[i.saturating_sub(1)], line[(i + 1).min(line.len() - 1)]);
        (b[1] - a[1]).atan2(b[0] - a[0])
    };
    let mut out = vec![line[0]];
    let (mut run, mut turn) = (0.0, 0.0f32);
    for i in 1..line.len() - 1 {
        run += dist(line[i - 1], line[i]);
        let d = heading(i) - heading(i - 1);
        turn += d.sin().atan2(d.cos()).abs();
        let enough = run >= 60.0
            || (run >= 20.0 && turn >= 18f32.to_radians())
            || (run >= 10.0 && turn >= 40f32.to_radians());
        let remaining = (line.len() - 1 - i) as f32 * STEP;
        if enough && remaining >= 10.0 {
            out.push(line[i]);
            (run, turn) = (0.0, 0.0);
        }
    }
    out.push(line[line.len() - 1]);
    out
}

/// Points équidistants (à la dernière maille près), extrémités comprises.
fn resample(path: &[[f32; 2]], step: f32) -> Vec<[f32; 2]> {
    let (Some(first), Some(last)) = (path.first(), path.last()) else { return Vec::new() };
    let mut out = vec![*first];
    let mut offset = step;
    for w in path.windows(2) {
        let len = dist(w[0], w[1]);
        while offset <= len {
            out.push(lerp(w[0], w[1], offset / len));
            offset += step;
        }
        offset -= len;
    }
    if out.len() > 1 && dist(out[out.len() - 1], *last) < 0.5 {
        out.pop();
    }
    out.push(*last);
    out
}

/// Arrondit les angles des lignes brisées OSM (portée ≈ 5 m), extrémités fixes.
fn smooth(line: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut cur = line.to_vec();
    for _ in 0..4 {
        let src = cur.clone();
        for i in 1..src.len().saturating_sub(1) {
            for k in 0..2 {
                cur[i][k] = (src[i - 1][k] + 2.0 * src[i][k] + src[i + 1][k]) * 0.25;
            }
        }
    }
    cur
}
