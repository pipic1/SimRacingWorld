//! Lecture des éléments OpenStreetMap autour d'une spéciale via Overpass.

use crate::{
    Config, GeoError, Rect, cache,
    geom::{self, Vertex},
    http,
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use track_core::{
    BuildingKind, FeatureKind, LatLon, LeafKind, MapFeature, Projection, RoofKind, SurfaceType,
    TrackProject,
};

/// Marge autour du tracé, en mètres.
pub const MARGIN_M: f32 = 500.0;
pub const MAX_AREA_KM2: f32 = 400.0;
const TREE_ROW_SPACING_M: f32 = 6.0;

/// Classes `highway` importées : routes, circuits (`raceway`), pistes (`track`)
/// et chemins de randonnée (`path`, `bridleway`, `footway`).
const HIGHWAY_REGEX: &str = "^((motorway|trunk|primary|secondary|tertiary)(_link)?|unclassified|residential|living_street|service|raceway|track|path|bridleway|footway|road)$";

/// Requête pour l'emprise `area` (repère local de `origin`).
pub fn build_query(origin: LatLon, area: &Rect) -> String {
    let proj = Projection::new(origin);
    let (nw, se) = (proj.to_latlon(area.min), proj.to_latlon(area.max));
    format!(
        "[out:json][timeout:90][maxsize:134217728][bbox:{:.5},{:.5},{:.5},{:.5}];(\
way[\"highway\"~\"{HIGHWAY_REGEX}\"][\"area\"!=\"yes\"][\"footway\"!~\"^(sidewalk|crossing)$\"][\"indoor\"!=\"yes\"];\
way[\"building\"];\
way[\"building:part\"];\
relation[\"type\"=\"multipolygon\"][\"building\"];\
relation[\"type\"=\"multipolygon\"][\"building:part\"];\
way[\"barrier\"~\"^(hedge|wall|dry_stone_wall|retaining_wall|fence)$\"];\
way[\"landuse\"~\"^(forest|farmland|orchard|vineyard|meadow|grass|reservoir|residential|commercial|industrial|retail)$\"];\
relation[\"type\"=\"multipolygon\"][\"landuse\"~\"^(forest|farmland|orchard|vineyard|meadow|grass|reservoir|residential|commercial|industrial|retail)$\"];\
way[\"amenity\"=\"parking\"];\
relation[\"type\"=\"multipolygon\"][\"amenity\"=\"parking\"];\
way[\"natural\"~\"^(wood|scrub|water|grassland|tree_row)$\"];\
relation[\"type\"=\"multipolygon\"][\"natural\"~\"^(wood|scrub|water|grassland)$\"];\
way[\"railway\"~\"^(rail|light_rail|tram)$\"];\
node[\"natural\"=\"tree\"];\
node[\"highway\"~\"^(street_lamp|traffic_signals|stop|give_way|bus_stop|crossing)$\"];\
node[\"power\"=\"pole\"];\
node[\"place\"~\"^(village|hamlet|town|suburb|city)$\"][\"name\"];\
way[\"waterway\"~\"^(river|stream|canal|ditch|drain|riverbank)$\"];\
);out geom qt;",
        se.lat, nw.lon, nw.lat, se.lon
    )
}

/// Circuit automobile/rallycross/karting extrait d'OpenStreetMap (`highway=raceway`).
#[derive(Debug, Clone)]
pub struct OsmCircuit {
    pub name: String,
    pub points: Vec<LatLon>,
    pub width: f32,
    pub surface: SurfaceType,
    pub length_m: f32,
    pub closed: bool,
}

/// Télécharge uniquement le graphe routier/pistes/circuits/chemins autour de `waypoints`
/// pour permettre le recalage avant même le téléchargement complet du décor 3D.
pub fn fetch_routable_ways(cfg: &Config, waypoints: &[LatLon]) -> Result<Vec<MapFeature>, GeoError> {
    if waypoints.is_empty() {
        return Ok(Vec::new());
    }
    let origin = waypoints[0];
    let proj = Projection::new(origin);
    let mut min = [f32::MAX; 2];
    let mut max = [f32::MIN; 2];
    for p in waypoints {
        let q = proj.to_local(*p);
        for k in 0..2 {
            min[k] = min[k].min(q[k]);
            max[k] = max[k].max(q[k]);
        }
    }
    let span = (max[0] - min[0]).hypot(max[1] - min[1]);
    let margin = (0.25 * span).clamp(350.0, 1500.0);
    let area = Rect {
        min: [min[0] - margin, min[1] - margin],
        max: [max[0] + margin, max[1] + margin],
    };
    if area.area_km2() > MAX_AREA_KM2 {
        return Err(GeoError::AreaTooLarge(area.area_km2(), MAX_AREA_KM2));
    }
    let (nw, se) = (proj.to_latlon(area.min), proj.to_latlon(area.max));
    let query = format!(
        "[out:json][timeout:30][maxsize:33554432][bbox:{:.5},{:.5},{:.5},{:.5}];(\
way[\"highway\"~\"{HIGHWAY_REGEX}\"][\"area\"!=\"yes\"][\"footway\"!~\"^(sidewalk|crossing)$\"][\"indoor\"!=\"yes\"];\
);out geom qt;",
        se.lat, nw.lon, nw.lat, se.lon
    );
    let entry = cache::Entry {
        category: "overpass_ways",
        key: &query,
        ttl: cache::DAY * 7,
        check: check_reply,
    };
    let form = format!("data={}", percent_encode(&query));
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, &cfg.endpoints.overpass, 2, |url| {
            let reply = http::post(cfg, url, "application/x-www-form-urlencoded", &form, 35)?;
            check_reply(&reply)?;
            Ok(reply)
        })
    })?;
    let mut temp = TrackProject::new("route", origin);
    temp.points = waypoints.iter().map(|p| track_core::SplinePoint::new(*p)).collect();
    parse(&bytes, &temp, &area)
}

/// Recherche les circuits OSM (`highway=raceway`) autour de `center` dans un rayon `radius_m`.
pub fn fetch_circuits(
    cfg: &Config,
    center: LatLon,
    radius_m: f32,
) -> Result<Vec<OsmCircuit>, GeoError> {
    if !center.is_valid() {
        return Err(GeoError::Invalid("position invalide"));
    }
    let r = radius_m.clamp(300.0, 12_000.0).round() as u32;
    let query = format!(
        "[out:json][timeout:30][maxsize:16777216];(\
way(around:{r},{:.5},{:.5})[\"highway\"=\"raceway\"][\"area\"!=\"yes\"];\
);out geom qt;",
        center.lat, center.lon
    );
    let entry = cache::Entry {
        category: "overpass_circuits",
        key: &query,
        ttl: cache::DAY * 7,
        check: check_reply,
    };
    let form = format!("data={}", percent_encode(&query));
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, &cfg.endpoints.overpass, 2, |url| {
            let reply = http::post(cfg, url, "application/x-www-form-urlencoded", &form, 35)?;
            check_reply(&reply)?;
            Ok(reply)
        })
    })?;
    parse_circuits(&bytes, center)
}

/// Assemble les tronçons `highway=raceway` d'une réponse Overpass en circuits exploitables.
pub fn parse_circuits(bytes: &[u8], center: LatLon) -> Result<Vec<OsmCircuit>, GeoError> {
    let reply = read_reply(bytes)?;
    let proj = Projection::new(center);
    struct Seg {
        width: f32,
        surface: SurfaceType,
        pts: Vec<Vertex>,
    }
    let mut groups: HashMap<String, Vec<Seg>> = HashMap::new();
    for e in reply.elements.iter().filter(|e| e.kind == "way") {
        if e.tags.get("highway").map(String::as_str) != Some("raceway") {
            continue;
        }
        // Écarte les voies de stands pour ne pas brouiller la boucle principale.
        let service = e.tags.get("service").map(String::as_str).unwrap_or("");
        let sub = e.tags.get("raceway").map(String::as_str).unwrap_or("");
        if matches!(service, "pit_lane" | "pitlane" | "parking_aisle")
            || matches!(sub, "pit_lane" | "pitlane")
        {
            continue;
        }
        let pts: Vec<Vertex> = e
            .geometry
            .iter()
            .flatten()
            .map(|c| LatLon::new(c.lat, c.lon))
            .filter(LatLon::is_valid)
            .map(|p| Vertex::new(&proj, p))
            .collect();
        if pts.len() < 2 {
            continue;
        }
        let name = e
            .tags
            .get("name")
            .or_else(|| e.tags.get("alt_name"))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Circuit OSM #{}", e.id));
        let width = road_width("raceway", &e.tags);
        let surface = road_surface("raceway", &e.tags);
        groups.entry(name).or_default().push(Seg { width, surface, pts });
    }

    let mut circuits: Vec<(OsmCircuit, f32)> = Vec::new();
    for (group_name, segs) in groups {
        let width = segs.iter().map(|s| s.width).sum::<f32>() / segs.len() as f32;
        let surface = segs[0].surface;
        let chains = stitch_chains(segs.into_iter().map(|s| s.pts).collect());
        let multi = chains.len() > 1;
        for (idx, (raw, closed)) in chains.into_iter().enumerate() {
            let mut local: Vec<[f32; 2]> = raw.iter().map(|v| v.xz).collect();
            local.dedup_by(|a, b| geom::dist(*a, *b) < 0.25);
            if local.len() < 3 {
                continue;
            }
            let length_m: f32 = local.windows(2).map(|w| geom::dist(w[0], w[1])).sum::<f32>()
                + if closed { geom::dist(local[local.len() - 1], local[0]) } else { 0.0 };
            if length_m < 180.0 {
                continue;
            }
            let ctrl = if closed {
                let mut looped = local.clone();
                looped.push(local[0]);
                let mut c = crate::snap::control_points(&looped);
                if c.len() > 3 && geom::dist(c[0], c[c.len() - 1]) < 5.0 {
                    c.pop();
                }
                c
            } else {
                crate::snap::control_points(&local)
            };
            if ctrl.len() < 3 {
                continue;
            }
            let d_center = ctrl.iter().map(|p| p[0].hypot(p[1])).fold(f32::MAX, f32::min);
            let name = if multi { format!("{group_name} ({})", idx + 1) } else { group_name.clone() };
            let points = ctrl.into_iter().map(|p| proj.to_latlon(p)).collect();
            circuits.push((
                OsmCircuit { name, points, width, surface, length_m, closed },
                d_center,
            ));
        }
    }
    // Boucles fermées les plus longues et proches en premier (ex. grand circuit avant karting).
    circuits.sort_by(|(a, da), (b, db)| {
        b.closed
            .cmp(&a.closed)
            .then_with(|| b.length_m.total_cmp(&a.length_m))
            .then_with(|| da.total_cmp(db))
    });
    Ok(circuits.into_iter().map(|(c, _)| c).collect())
}

/// Raccorde les tronçons partageant une extrémité (< 1,5 m) en boucles fermées ou lignes continues.
fn stitch_chains(mut parts: Vec<Vec<Vertex>>) -> Vec<(Vec<Vertex>, bool)> {
    const SNAP: f32 = 1.5;
    let mut out = Vec::new();
    parts.retain(|p| p.len() >= 2);
    while let Some(mut chain) = parts.pop() {
        loop {
            let start = chain[0].xz;
            let end = chain[chain.len() - 1].xz;
            if chain.len() >= 4 && geom::dist(start, end) <= SNAP {
                chain.pop();
                out.push((chain, true));
                break;
            }
            // Cherche un tronçon qui prolonge la fin ou le début de la chaîne.
            if let Some(k) = parts.iter().position(|p| {
                geom::dist(p[0].xz, end) <= SNAP || geom::dist(p[p.len() - 1].xz, end) <= SNAP
            }) {
                let mut next = parts.swap_remove(k);
                if geom::dist(next[0].xz, end) > SNAP {
                    next.reverse();
                }
                chain.extend(next.into_iter().skip(1));
                continue;
            }
            if let Some(k) = parts.iter().position(|p| {
                geom::dist(p[0].xz, start) <= SNAP || geom::dist(p[p.len() - 1].xz, start) <= SNAP
            }) {
                let mut prev = parts.swap_remove(k);
                if geom::dist(prev[prev.len() - 1].xz, start) > SNAP {
                    prev.reverse();
                }
                prev.pop();
                prev.extend(chain);
                chain = prev;
                continue;
            }
            let closed = chain.len() >= 4 && geom::dist(start, end) <= 12.0;
            out.push((chain, closed));
            break;
        }
    }
    out
}

/// Télécharge et convertit les éléments autour du tracé de `project`.
pub fn fetch_features(cfg: &Config, project: &TrackProject) -> Result<Vec<MapFeature>, GeoError> {
    let area =
        Rect::around_track(project, MARGIN_M).ok_or(GeoError::Invalid("tracé sans point"))?;
    if area.area_km2() > MAX_AREA_KM2 {
        return Err(GeoError::AreaTooLarge(area.area_km2(), MAX_AREA_KM2));
    }
    let query = build_query(project.origin, &area);
    let entry =
        cache::Entry { category: "overpass", key: &query, ttl: cache::DAY * 7, check: check_reply };
    let form = format!("data={}", percent_encode(&query));
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, &cfg.endpoints.overpass, 3, |url| {
            let reply = http::post(cfg, url, "application/x-www-form-urlencoded", &form, 120)?;
            check_reply(&reply)?;
            Ok(reply)
        })
    })?;
    parse(&bytes, project, &area)
}

fn percent_encode(s: &str) -> String {
    s.bytes().fold(String::with_capacity(s.len() * 2), |mut out, b| {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
        out
    })
}

#[derive(Deserialize)]
struct Reply {
    elements: Vec<Element>,
    /// Overpass signale ici ses dépassements, avec un statut HTTP 200.
    remark: Option<String>,
}

#[derive(Deserialize)]
struct Element {
    #[serde(rename = "type")]
    kind: String,
    id: i64,
    lat: Option<f64>,
    lon: Option<f64>,
    #[serde(default)]
    tags: HashMap<String, String>,
    #[serde(default)]
    nodes: Vec<i64>,
    #[serde(default)]
    geometry: Vec<Option<Coord>>,
    #[serde(default)]
    members: Vec<Member>,
}

#[derive(Deserialize)]
struct Member {
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "ref")]
    id: i64,
    #[serde(default)]
    role: String,
    #[serde(default)]
    geometry: Vec<Option<Coord>>,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
struct Coord {
    lat: f64,
    lon: f64,
}

fn read_reply(bytes: &[u8]) -> Result<Reply, GeoError> {
    let reply: Reply =
        serde_json::from_slice(bytes).map_err(|e| GeoError::decode("Overpass", e))?;
    match &reply.remark {
        // Résultat tronqué : traité comme une surcharge passagère.
        Some(r) if r.contains("error") => {
            Err(GeoError::Network { host: "Overpass".into(), reason: r.clone() })
        }
        _ => Ok(reply),
    }
}

fn check_reply(bytes: &[u8]) -> Result<(), GeoError> {
    read_reply(bytes).map(|_| ())
}

/// Convertit une réponse `out geom` d'Overpass, découpée à `area`.
pub fn parse(
    bytes: &[u8],
    project: &TrackProject,
    area: &Rect,
) -> Result<Vec<MapFeature>, GeoError> {
    let reply = read_reply(bytes)?;
    let proj = project.projection();
    let verts = |g: &[Option<Coord>]| -> Vec<Vertex> {
        g.iter()
            .flatten()
            .map(|c| LatLon::new(c.lat, c.lon))
            .filter(LatLon::is_valid)
            .map(|p| Vertex::new(&proj, p))
            .collect()
    };

    // Un nœud partagé par deux routes est un carrefour : la simplification le garde.
    let mut uses: HashMap<i64, u32> = HashMap::new();
    for e in reply.elements.iter().filter(|e| e.tags.contains_key("highway")) {
        for n in &e.nodes {
            *uses.entry(*n).or_default() += 1;
        }
    }
    // Ancien balisage : le contour porte les mêmes attributs que sa relation.
    let mut covered = HashSet::new();
    for e in reply.elements.iter().filter(|e| e.kind == "relation") {
        if let Some(kind) = classify(&e.tags) {
            let kind = std::mem::discriminant(&kind);
            covered.extend(e.members.iter().filter(|m| m.role != "inner").map(|m| (m.id, kind)));
        }
    }

    let mut out = Collector { proj, area, features: Vec::new() };
    for e in &reply.elements {
        if e.kind == "node" {
            if let (Some(lat), Some(lon)) = (e.lat, e.lon) {
                let v = Vertex::new(&proj, LatLon::new(lat, lon));
                let hw = e.tags.get("highway").map(String::as_str);
                let place = e.tags.get("place").map(String::as_str);
                let kind = if e.tags.get("natural").is_some_and(|t| t == "tree") {
                    Some(FeatureKind::Tree)
                } else if e.tags.get("power").is_some_and(|t| t == "pole") {
                    Some(FeatureKind::UtilityPole)
                } else if matches!(place, Some("village" | "hamlet" | "town" | "suburb" | "city"))
                    && e.tags.get("name").is_some_and(|n| !n.trim().is_empty())
                {
                    Some(FeatureKind::Place)
                } else {
                    match hw {
                        Some("street_lamp") => Some(FeatureKind::StreetLamp),
                        Some("traffic_signals") => Some(FeatureKind::TrafficSignal),
                        Some("stop" | "give_way") => Some(FeatureKind::StopSign),
                        Some("bus_stop") => Some(FeatureKind::BusStop),
                        Some("crossing") => Some(FeatureKind::Crossing),
                        _ => None,
                    }
                };
                if let Some(kind) = kind {
                    let name = if kind == FeatureKind::Place {
                        e.tags.get("name").map(|s| s.trim().to_owned())
                    } else {
                        None
                    };
                    out.point_named(e.id, kind, v, name);
                }
            }
            continue;
        }
        if e.kind == "way" && e.tags.get("natural").is_some_and(|v| v == "tree_row") {
            let line = verts(&e.geometry);
            // Alignement d'arbres + socle de haie bocagère continue au pied.
            out.line(e.id, FeatureKind::Hedge, &line, |_| false);
            for v in space_out(&proj, &line, TREE_ROW_SPACING_M) {
                out.tree(e.id, v);
            }
            continue;
        }
        let Some(kind) = classify(&e.tags) else { continue };
        match e.kind.as_str() {
            "way" if kind.is_area() => {
                let mut ring = verts(&e.geometry);
                let closed = ring.len() > 3 && ring[0].geo == ring[ring.len() - 1].geo;
                if closed && !covered.contains(&(e.id, std::mem::discriminant(&kind))) {
                    ring.pop();
                    out.area(e.id, refine_building(kind, &e.tags, &ring), ring, &[]);
                }
            }
            "way" => {
                let line = verts(&e.geometry);
                let aligned = e.nodes.len() == line.len();
                let keep =
                    |i: usize| aligned && uses.get(&e.nodes[i]).is_some_and(|count| *count > 1);
                out.line(e.id, kind, &line, keep);
            }
            "relation" if kind.is_area() => {
                let rings = |inner: bool| {
                    let parts = e
                        .members
                        .iter()
                        .filter(|m| m.kind == "way" && (m.role == "inner") == inner)
                        .map(|m| verts(&m.geometry))
                        .collect();
                    assemble_rings(parts)
                };
                let holes = rings(true);
                for ring in rings(false) {
                    out.area(e.id, refine_building(kind, &e.tags, &ring), ring, &holes);
                }
            }
            _ => {}
        }
    }
    Ok(cap(out.features, project))
}

struct Collector<'a> {
    proj: Projection,
    area: &'a Rect,
    features: Vec<MapFeature>,
}

impl Collector<'_> {
    fn push(&mut self, osm_id: i64, kind: FeatureKind, pts: &[Vertex]) {
        self.push_named(osm_id, kind, pts, None);
    }

    fn push_named(
        &mut self,
        osm_id: i64,
        kind: FeatureKind,
        pts: &[Vertex],
        name: Option<String>,
    ) {
        if pts.len() >= kind.min_points() {
            let geometry = pts.iter().map(|v| v.geo).collect();
            self.features.push(MapFeature { osm_id, kind, geometry, name });
        }
    }

    fn point(&mut self, id: i64, kind: FeatureKind, v: Vertex) {
        self.point_named(id, kind, v, None);
    }

    fn point_named(&mut self, id: i64, kind: FeatureKind, v: Vertex, name: Option<String>) {
        if v.geo.is_valid() && self.area.contains(v.xz) {
            self.push_named(id, kind, &[v], name);
        }
    }

    fn tree(&mut self, id: i64, v: Vertex) {
        self.point(id, FeatureKind::Tree, v);
    }

    fn line(&mut self, id: i64, kind: FeatureKind, pts: &[Vertex], keep: impl Fn(usize) -> bool) {
        let tolerance = if matches!(kind, FeatureKind::Stream { .. }) { 1.0 } else { 0.4 };
        let line = geom::simplify(pts, tolerance, keep);
        for part in geom::clip_line(&self.proj, &line, self.area) {
            self.push(id, kind, &part);
        }
    }

    fn area(&mut self, id: i64, kind: FeatureKind, ring: Vec<Vertex>, holes: &[Vec<Vertex>]) {
        if let FeatureKind::Building { .. } = kind {
            // Un bâtiment ne se coupe pas : gardé entier (y compris petites annexes accolées >= 3 m²).
            let ring = geom::simplify_ring(&ring, 0.2);
            if ring.iter().all(|v| self.area.contains(v.xz))
                && geom::signed_area(&ring).abs() >= 3.0
            {
                self.push(id, kind, &ring);
            }
            return;
        }
        let mut outer = geom::simplify_ring(&ring, 2.0);
        // Clairières : utiles aux surfaces semées ; un plan d'eau est maillé, donc sans trou.
        if kind != FeatureKind::Water {
            for hole in holes {
                let hole = geom::simplify_ring(hole, 2.0);
                if hole.len() >= 3
                    && geom::signed_area(&hole).abs() > 300.0
                    && geom::point_in_ring(hole[0].xz, &ring)
                {
                    geom::cut_hole(&mut outer, &hole);
                }
            }
        }
        let clipped = geom::clip_ring(&self.proj, &outer, self.area);
        if geom::signed_area(&clipped).abs() >= 20.0 {
            self.push(id, kind, &clipped);
        }
    }
}

/// Raccorde les tronçons par leurs extrémités ; les anneaux restés ouverts sont ignorés.
fn assemble_rings(mut parts: Vec<Vec<Vertex>>) -> Vec<Vec<Vertex>> {
    let mut rings = Vec::new();
    parts.retain(|p| p.len() >= 2);
    while let Some(mut ring) = parts.pop() {
        loop {
            let end = ring[ring.len() - 1].geo;
            if ring[0].geo == end {
                ring.pop();
                if ring.len() >= 3 {
                    rings.push(ring);
                }
                break;
            }
            let next = parts.iter().position(|p| p[0].geo == end || p[p.len() - 1].geo == end);
            let Some(k) = next else { break };
            let mut part = parts.swap_remove(k);
            if part[0].geo != end {
                part.reverse();
            }
            ring.extend(part.into_iter().skip(1));
        }
    }
    rings
}

/// Points régulièrement espacés le long d'une ligne.
fn space_out(proj: &Projection, line: &[Vertex], spacing: f32) -> Vec<Vertex> {
    let mut out = Vec::new();
    let mut offset = 0.0;
    for w in line.windows(2) {
        let len = geom::dist(w[0].xz, w[1].xz);
        while offset < len {
            let xz = geom::lerp(w[0].xz, w[1].xz, offset / len);
            out.push(Vertex::new(proj, proj.to_latlon(xz)));
            offset += spacing;
        }
        offset -= len;
    }
    out
}

/// `None` = élément sans équivalent dans la génération (clôtures légères, tunnels…).
fn classify(tags: &HashMap<String, String>) -> Option<FeatureKind> {
    let tag = |k: &str| tags.get(k).map(String::as_str);
    if tag("tunnel").is_some_and(|v| v != "no") || tag("location") == Some("underground") {
        return None;
    }
    if let Some(class) = tag("highway") {
        if class == "steps"
            || tag("indoor") == Some("yes")
            || matches!(tag("footway"), Some("sidewalk" | "crossing"))
        {
            return None;
        }
        return Some(FeatureKind::Road {
            width: road_width(class, tags),
            surface: road_surface(class, tags),
        });
    }
    if tag("building").or_else(|| tag("building:part")).is_some_and(|v| v != "no") {
        return Some(building(tags));
    }
    match tag("barrier") {
        Some("hedge") => return Some(FeatureKind::Hedge),
        Some("wall" | "dry_stone_wall" | "retaining_wall") => {
            let height = tag("height").and_then(parse_metres).unwrap_or(1.1);
            return Some(FeatureKind::Wall { height: height.clamp(0.3, 6.0) });
        }
        // Une clôture opaque devient un mur ; un grillage reste une clôture légère.
        Some("fence") => {
            let solid = matches!(tag("fence_type"), Some("wood" | "concrete" | "panel" | "slate"));
            let height = tag("height").and_then(parse_metres).unwrap_or(1.6).clamp(0.3, 4.0);
            return Some(if solid {
                FeatureKind::Wall { height }
            } else {
                FeatureKind::Fence { height }
            });
        }
        _ => {}
    }
    if let Some("rail" | "light_rail" | "tram") = tag("railway") {
        return Some(FeatureKind::Railway);
    }
    if tag("amenity") == Some("parking") && tag("parking") != Some("underground") {
        return Some(FeatureKind::Parking);
    }
    match tag("waterway") {
        Some("riverbank") => return Some(FeatureKind::Water),
        Some(class) => {
            let default = match class {
                "river" => 8.0,
                "canal" => 7.0,
                "stream" => 1.6,
                _ => 0.8,
            };
            let width = tag("width").and_then(parse_metres).unwrap_or(default);
            return Some(FeatureKind::Stream { width: width.clamp(0.4, 60.0) });
        }
        None => {}
    }
    match (tag("natural"), tag("landuse")) {
        (Some("water"), _) | (_, Some("reservoir")) => Some(FeatureKind::Water),
        (Some("wood"), _) | (_, Some("forest")) => Some(FeatureKind::Forest {
            // `wood` : ancienne étiquette, encore portée par des bois jamais retouchés.
            leaf: match tag("leaf_type").or(tag("wood")) {
                Some("broadleaved" | "deciduous") => LeafKind::Broadleaved,
                Some("needleleaved" | "coniferous") => LeafKind::Needleleaved,
                _ => LeafKind::Mixed,
            },
        }),
        // Bosquets, friches arborées et fourrés cartographiés sur OSM.
        (Some("scrub"), _) => Some(FeatureKind::Forest { leaf: LeafKind::Broadleaved }),
        (_, Some("farmland" | "orchard" | "vineyard")) => Some(FeatureKind::Field),
        (Some("grassland"), _) | (_, Some("meadow" | "grass")) => Some(FeatureKind::Meadow),
        (_, Some("residential" | "commercial" | "industrial" | "retail")) => {
            Some(FeatureKind::Residential)
        }
        _ => None,
    }
}

fn road_width(class: &str, tags: &HashMap<String, String>) -> f32 {
    let explicit = ["width", "est_width"].iter().find_map(|k| parse_metres(tags.get(*k)?));
    let lanes = || tags.get("lanes")?.parse::<f32>().ok().map(|n| n * 3.0);
    let default = match class {
        "motorway" => 10.5,
        "raceway" => 10.0,
        "trunk" => 9.0,
        "primary" => 7.0,
        "secondary" => 6.2,
        "tertiary" => 5.6,
        "residential" | "living_street" => 5.0,
        "service" => 3.5,
        "track" | "bridleway" => 3.0,
        "path" => 2.8,
        "footway" => 2.6,
        c if c.ends_with("_link") => 5.0,
        _ => 4.8,
    };
    explicit.or_else(lanes).unwrap_or(default).clamp(2.0, 20.0)
}

fn road_surface(class: &str, tags: &HashMap<String, String>) -> SurfaceType {
    use SurfaceType::*;
    if let Some(s) = tags.get("surface") {
        // Valeurs composées : « concrete:plates », « gravel;ground ».
        match s.split([':', ';']).next().unwrap_or_default().trim() {
            "gravel" | "fine_gravel" | "compacted" | "pebblestone" => return Gravel,
            "unpaved" | "ground" | "dirt" | "earth" | "mud" | "sand" | "clay" | "rock" => {
                return Dirt;
            }
            "grass" => return Grass,
            "paved" | "asphalt" | "concrete" | "chipseal" | "paving_stones" | "sett"
            | "cobblestone" | "unhewn_cobblestone" => return Asphalt,
            _ => {}
        }
    }
    match (class, tags.get("tracktype").map(String::as_str)) {
        ("track", Some("grade1")) => Asphalt,
        ("track", Some("grade4")) => Dirt,
        ("track", Some("grade5")) => Grass,
        ("track", _) => Gravel,
        ("path" | "bridleway" | "footway", _) => Dirt,
        _ => Asphalt,
    }
}

fn building(tags: &HashMap<String, String>) -> FeatureKind {
    let class = tags.get("building").or_else(|| tags.get("building:part")).map_or("yes", String::as_str);
    let level_count = |k: &str| tags.get(k)?.trim().parse::<f32>().ok();
    let from_levels = level_count("building:levels")
        .map(|n| n * 3.0 + level_count("roof:levels").unwrap_or(0.0) * 2.0);
    let default = match class {
        "garage" | "garages" | "shed" | "hut" | "carport" | "greenhouse" | "kiosk" => 2.8,
        "church" | "cathedral" | "apartments" | "hotel" => 13.0,
        "chapel" | "industrial" | "warehouse" | "barn" | "farm_auxiliary" => 7.0,
        _ => 6.0,
    };
    let height = tags.get("height").and_then(|h| parse_metres(h)).or(from_levels);
    let roof = match tags.get("roof:shape").map(String::as_str) {
        Some("flat") => RoofKind::Flat,
        Some("hipped" | "half-hipped" | "pyramidal" | "mansard" | "dome") => RoofKind::Hipped,
        Some(_) => RoofKind::Gabled,
        None if matches!(class, "industrial" | "warehouse" | "garages" | "carport" | "retail") => {
            RoofKind::Flat
        }
        None => RoofKind::Gabled,
    };
    let kind = match class {
        "apartments" | "dormitory" | "residential" | "hotel" => BuildingKind::Apartments,
        "commercial" | "retail" | "supermarket" | "office" => BuildingKind::Commercial,
        "industrial" | "warehouse" | "manufacture" | "barn" | "hangar" | "service" => {
            BuildingKind::Industrial
        }
        "church" | "cathedral" | "chapel" => BuildingKind::Church,
        "garage" | "garages" | "carport" | "shed" | "hut" => BuildingKind::Garage,
        _ if tags.contains_key("shop") => BuildingKind::Commercial,
        _ => BuildingKind::House,
    };
    let wall_color = tags.get("building:colour").and_then(|c| parse_osm_color(c)).or_else(|| {
        match tags.get("building:material").map(String::as_str) {
            Some("brick") => Some([168, 92, 68]),
            Some("wood") => Some([138, 102, 72]),
            Some("metal") => Some([168, 174, 180]),
            _ => None,
        }
    });
    let roof_color =
        tags.get("roof:colour").and_then(|c| parse_osm_color(c)).or_else(|| {
            match tags.get("roof:material").map(String::as_str) {
                Some("slate") => Some([72, 78, 88]),
                Some("metal") => Some([120, 128, 136]),
                Some("copper") => Some([108, 148, 132]),
                Some("roof_tiles") => Some([158, 92, 66]),
                _ => None,
            }
        });
    FeatureKind::Building {
        height: height.unwrap_or(default).clamp(2.2, 120.0),
        roof,
        kind,
        wall_color,
        roof_color,
    }
}

/// Sans indication, un petit bâtiment est une dépendance et un très grand a un toit plat.
fn refine_building(
    kind: FeatureKind,
    tags: &HashMap<String, String>,
    ring: &[Vertex],
) -> FeatureKind {
    let FeatureKind::Building { mut height, mut roof, kind: mut bkind, wall_color, roof_color } =
        kind
    else {
        return kind;
    };
    let area = geom::signed_area(ring).abs();
    let has = |k: &str| tags.contains_key(k);
    if area < 35.0 && !has("height") && !has("building:levels") {
        height = height.min(2.8);
        if bkind == BuildingKind::House {
            bkind = BuildingKind::Garage;
        }
    }
    if area > 900.0 && !has("roof:shape") {
        roof = RoofKind::Flat;
        if bkind == BuildingKind::House {
            bkind = BuildingKind::Industrial;
        }
    }
    FeatureKind::Building { height, roof, kind: bkind, wall_color, roof_color }
}

/// Couleur OSM (`#rrggbb`, `#rgb` ou nom CSS courant) en sRGB `[r, g, b]`.
fn parse_osm_color(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        return match hex.len() {
            6 => Some([
                u8::from_str_radix(&hex[0..2], 16).ok()?,
                u8::from_str_radix(&hex[2..4], 16).ok()?,
                u8::from_str_radix(&hex[4..6], 16).ok()?,
            ]),
            3 => {
                let d = |i| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|v| v * 17);
                Some([d(0)?, d(1)?, d(2)?])
            }
            _ => None,
        };
    }
    Some(match s.as_str() {
        "white" => [240, 238, 232],
        "ivory" | "cream" => [236, 228, 206],
        "beige" | "sand" => [218, 202, 172],
        "tan" | "ochre" => [198, 162, 118],
        "yellow" => [226, 206, 128],
        "orange" | "terracotta" => [196, 118, 76],
        "red" | "brick" => [166, 78, 62],
        "brown" => [124, 92, 68],
        "lightgrey" | "lightgray" => [196, 198, 200],
        "grey" | "gray" => [146, 148, 152],
        "darkgrey" | "darkgray" | "slate" => [88, 94, 102],
        "black" => [48, 50, 54],
        "blue" => [86, 118, 156],
        "green" => [88, 128, 92],
        _ => return None,
    })
}

/// « 5 », « 5.5 m », « 5,5 », « 18' », « 18 ft ».
fn parse_metres(s: &str) -> Option<f32> {
    let s = s.trim().replace(',', ".");
    let end = s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len());
    let value: f32 = s[..end].parse().ok()?;
    let metres = match s[end..].trim_start() {
        "" => value,
        u if u.starts_with("ft") || u.starts_with('\'') => value * 0.3048,
        u if u.starts_with('m') && !u.starts_with("mi") => value,
        _ => return None,
    };
    (metres > 0.0).then_some(metres)
}

/// Borne le nombre d'éléments par famille en gardant les plus proches du tracé.
fn cap(features: Vec<MapFeature>, project: &TrackProject) -> Vec<MapFeature> {
    let proj = project.projection();
    let track: Vec<[f32; 2]> = project.points.iter().map(|p| proj.to_local(p.pos)).collect();
    let gap = |f: &MapFeature| {
        let near = |p: [f32; 2]| match track.as_slice() {
            [only] => geom::dist(p, *only),
            pts => pts
                .windows(2)
                .map(|w| geom::project_on_segment(p, w[0], w[1]).1)
                .fold(f32::INFINITY, f32::min),
        };
        f.geometry.iter().map(|g| near(proj.to_local(*g))).fold(f32::INFINITY, f32::min)
    };
    const FAMILIES: usize = 7;
    let family = |k: &FeatureKind| match k {
        FeatureKind::Road { .. } => (0, 6_000),
        FeatureKind::Building { .. } => (1, 10_000),
        FeatureKind::Tree => (2, 15_000),
        FeatureKind::Hedge | FeatureKind::Wall { .. } | FeatureKind::Fence { .. } => (3, 4_000),
        FeatureKind::Parking | FeatureKind::Residential | FeatureKind::Place => (4, 2_000),
        FeatureKind::StreetLamp
        | FeatureKind::TrafficSignal
        | FeatureKind::StopSign
        | FeatureKind::BusStop
        | FeatureKind::Crossing
        | FeatureKind::UtilityPole => (5, 4_000),
        _ => (6, 4_000),
    };
    let mut groups: [Vec<MapFeature>; FAMILIES] = Default::default();
    for f in features {
        groups[family(&f.kind).0].push(f);
    }
    for group in &mut groups {
        let Some(max) = group.first().map(|f| family(&f.kind).1) else { continue };
        if group.len() > max {
            log::warn!("{} éléments OSM réduits à {max}", group.len());
            group.sort_by_cached_key(|f| (gap(f) * 10.0) as u32);
            group.truncate(max);
        }
    }
    groups.into_iter().flatten().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_building_kinds_and_osm_colors() {
        assert_eq!(parse_osm_color("#c8b4a0"), Some([200, 180, 160]));
        assert_eq!(parse_osm_color("#fff"), Some([255, 255, 255]));
        assert_eq!(parse_osm_color("Terracotta"), Some([196, 118, 76]));
        assert_eq!(parse_osm_color("inconnue"), None);

        let tags: HashMap<String, String> = [
            ("building", "commercial"),
            ("building:colour", "#d0c8b0"),
            ("roof:colour", "slate"),
            ("roof:shape", "flat"),
        ]
        .into_iter()
        .map(|(k, v)| (k.into(), v.into()))
        .collect();
        let kind = classify(&tags).unwrap();
        assert!(matches!(
            kind,
            FeatureKind::Building {
                roof: RoofKind::Flat,
                kind: BuildingKind::Commercial,
                wall_color: Some([208, 200, 176]),
                roof_color: Some([88, 94, 102]),
                ..
            }
        ));
    }

    #[test]
    fn classifies_urban_features_and_fences() {
        let map = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
        };
        for (key, value, leaf) in [
            ("leaf_type", "broadleaved", LeafKind::Broadleaved),
            ("leaf_type", "needleleaved", LeafKind::Needleleaved),
            ("leaf_type", "mixed", LeafKind::Mixed),
            ("wood", "coniferous", LeafKind::Needleleaved),
        ] {
            let forest = Some(FeatureKind::Forest { leaf });
            assert_eq!(classify(&map(&[("landuse", "forest"), (key, value)])), forest);
        }
        assert_eq!(classify(&map(&[("amenity", "parking")])), Some(FeatureKind::Parking));
        assert_eq!(classify(&map(&[("landuse", "residential")])), Some(FeatureKind::Residential));
        assert_eq!(classify(&map(&[("railway", "rail")])), Some(FeatureKind::Railway));
        assert!(matches!(classify(&map(&[("barrier", "fence")])), Some(FeatureKind::Fence { .. })));
        assert!(matches!(
            classify(&map(&[("barrier", "fence"), ("fence_type", "wood")])),
            Some(FeatureKind::Wall { .. })
        ));
    }

    #[test]
    fn classifies_raceway_trails_and_building_parts() {
        let map = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
        };
        assert_eq!(
            classify(&map(&[("highway", "raceway")])),
            Some(FeatureKind::Road { width: 10.0, surface: SurfaceType::Asphalt })
        );
        assert_eq!(
            classify(&map(&[("highway", "raceway"), ("surface", "gravel")])),
            Some(FeatureKind::Road { width: 10.0, surface: SurfaceType::Gravel })
        );
        assert_eq!(
            classify(&map(&[("highway", "path")])),
            Some(FeatureKind::Road { width: 2.8, surface: SurfaceType::Dirt })
        );
        assert_eq!(
            classify(&map(&[("highway", "bridleway")])),
            Some(FeatureKind::Road { width: 3.0, surface: SurfaceType::Dirt })
        );
        assert_eq!(
            classify(&map(&[("highway", "footway")])),
            Some(FeatureKind::Road { width: 2.6, surface: SurfaceType::Dirt })
        );
        assert_eq!(classify(&map(&[("highway", "footway"), ("footway", "sidewalk")])), None);
        assert!(matches!(
            classify(&map(&[("building:part", "yes")])),
            Some(FeatureKind::Building { .. })
        ));
    }

    #[test]
    fn stitches_raceway_ways_into_closed_circuit_excluding_pit_lane() {
        let json = br#"{
          "elements": [
            {
              "type": "way", "id": 1,
              "tags": { "highway": "raceway", "name": "Circuit de Charade", "width": "9" },
              "geometry": [
                {"lat": 45.7470, "lon": 3.0380},
                {"lat": 45.7490, "lon": 3.0410},
                {"lat": 45.7480, "lon": 3.0440}
              ]
            },
            {
              "type": "way", "id": 2,
              "tags": { "highway": "raceway", "name": "Circuit de Charade", "width": "9" },
              "geometry": [
                {"lat": 45.7480, "lon": 3.0440},
                {"lat": 45.7450, "lon": 3.0420},
                {"lat": 45.7470, "lon": 3.0380}
              ]
            },
            {
              "type": "way", "id": 3,
              "tags": { "highway": "raceway", "service": "pit_lane", "name": "Circuit de Charade" },
              "geometry": [
                {"lat": 45.7471, "lon": 3.0382},
                {"lat": 45.7485, "lon": 3.0402}
              ]
            }
          ]
        }"#;
        let circuits = parse_circuits(json, LatLon::new(45.747, 3.040)).unwrap();
        assert_eq!(circuits.len(), 1);
        let c = &circuits[0];
        assert_eq!(c.name, "Circuit de Charade");
        assert!(c.closed);
        assert_eq!(c.width, 9.0);
        assert_eq!(c.surface, SurfaceType::Asphalt);
        assert!(c.length_m > 900.0);
        assert!(c.points.len() >= 4);
    }
}
