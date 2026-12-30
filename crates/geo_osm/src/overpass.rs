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
const TREE_ROW_SPACING_M: f32 = 8.0;

/// Requête pour l'emprise `area` (repère local de `origin`).
pub fn build_query(origin: LatLon, area: &Rect) -> String {
    let proj = Projection::new(origin);
    let (nw, se) = (proj.to_latlon(area.min), proj.to_latlon(area.max));
    format!(
        "[out:json][timeout:90][maxsize:134217728][bbox:{:.5},{:.5},{:.5},{:.5}];(\
way[\"highway\"~\"^((motorway|trunk|primary|secondary|tertiary)(_link)?|unclassified|residential|living_street|service|track|road)$\"][\"area\"!=\"yes\"];\
way[\"building\"];\
relation[\"type\"=\"multipolygon\"][\"building\"];\
way[\"barrier\"~\"^(hedge|wall|dry_stone_wall|retaining_wall|fence)$\"];\
way[\"landuse\"~\"^(forest|farmland|orchard|vineyard|meadow|grass|reservoir|residential|commercial|industrial|retail)$\"];\
relation[\"type\"=\"multipolygon\"][\"landuse\"~\"^(forest|farmland|orchard|vineyard|meadow|grass|reservoir|residential|commercial|industrial|retail)$\"];\
way[\"amenity\"=\"parking\"];\
relation[\"type\"=\"multipolygon\"][\"amenity\"=\"parking\"];\
way[\"natural\"~\"^(wood|water|grassland|tree_row)$\"];\
relation[\"type\"=\"multipolygon\"][\"natural\"~\"^(wood|water|grassland)$\"];\
way[\"railway\"~\"^(rail|light_rail|tram)$\"];\
node[\"natural\"=\"tree\"];\
node[\"highway\"~\"^(street_lamp|traffic_signals|stop|give_way|bus_stop|crossing)$\"];\
node[\"power\"=\"pole\"];\
way[\"waterway\"~\"^(river|stream|canal|ditch|drain|riverbank)$\"];\
);out geom qt;",
        se.lat, nw.lon, nw.lat, se.lon
    )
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
                let kind = if e.tags.get("natural").is_some_and(|t| t == "tree") {
                    Some(FeatureKind::Tree)
                } else if e.tags.get("power").is_some_and(|t| t == "pole") {
                    Some(FeatureKind::UtilityPole)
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
                    out.point(e.id, kind, v);
                }
            }
            continue;
        }
        if e.kind == "way" && e.tags.get("natural").is_some_and(|v| v == "tree_row") {
            let line = verts(&e.geometry);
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
        if pts.len() >= kind.min_points() {
            let geometry = pts.iter().map(|v| v.geo).collect();
            self.features.push(MapFeature { osm_id, kind, geometry });
        }
    }

    fn point(&mut self, id: i64, kind: FeatureKind, v: Vertex) {
        if v.geo.is_valid() && self.area.contains(v.xz) {
            self.push(id, kind, &[v]);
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
            // Un bâtiment ne se coupe pas : gardé entier ou pas du tout.
            let ring = geom::simplify_ring(&ring, 0.2);
            if ring.iter().all(|v| self.area.contains(v.xz))
                && geom::signed_area(&ring).abs() >= 6.0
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
        return Some(FeatureKind::Road {
            width: road_width(class, tags),
            surface: road_surface(class, tags),
        });
    }
    if tag("building").is_some_and(|v| v != "no") {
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
        "trunk" => 9.0,
        "primary" => 7.0,
        "secondary" => 6.2,
        "tertiary" => 5.6,
        "residential" | "living_street" => 5.0,
        "service" => 3.5,
        "track" => 2.8,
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
        _ => Asphalt,
    }
}

fn building(tags: &HashMap<String, String>) -> FeatureKind {
    let class = tags.get("building").map_or("yes", String::as_str);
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
        FeatureKind::Road { .. } => (0, 4_000),
        FeatureKind::Building { .. } => (1, 6_000),
        FeatureKind::Tree => (2, 15_000),
        FeatureKind::Hedge | FeatureKind::Wall { .. } | FeatureKind::Fence { .. } => (3, 4_000),
        FeatureKind::Parking | FeatureKind::Residential => (4, 2_000),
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
}
