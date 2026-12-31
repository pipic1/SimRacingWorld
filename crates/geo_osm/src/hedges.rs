//! Haies de la BD TOPO (IGN), bien plus complètes en France que celles d'OpenStreetMap.

use crate::{Config, GeoError, Rect, cache, geom, http, in_france_metro};
use serde::Deserialize;
use track_core::{FeatureKind, LatLon, MapFeature, TrackProject};

pub const ATTRIBUTION: &str = "Haies : IGN – BD TOPO® (Géoplateforme, Licence Ouverte Etalab 2.0)";

/// Marge autour du tracé (m) : au-delà, une haie n'est plus qu'un trait dans le paysage.
const MARGIN_M: f32 = 350.0;
/// Écart (m) sous lequel une haie d'OpenStreetMap décrit déjà la même.
const SAME: f32 = 9.0;
/// Limite d'une réponse du service.
const MAX: usize = 5_000;

#[derive(Deserialize)]
struct Reply {
    features: Vec<Feature>,
}

#[derive(Deserialize)]
struct Feature {
    geometry: Option<Geometry>,
}

/// Coordonnées GeoJSON : longitude, latitude, puis parfois l'altitude.
#[derive(Deserialize)]
struct Geometry {
    #[serde(rename = "type")]
    kind: String,
    coordinates: serde_json::Value,
}

impl Geometry {
    /// Lignes de la géométrie ; rien pour une forme inattendue.
    fn lines(self) -> Vec<Vec<Vec<f64>>> {
        match self.kind.as_str() {
            "LineString" => serde_json::from_value(self.coordinates).map(|l| vec![l]),
            "MultiLineString" => serde_json::from_value(self.coordinates),
            _ => Ok(Vec::new()),
        }
        .unwrap_or_default()
    }
}

fn read(bytes: &[u8]) -> Result<Reply, GeoError> {
    serde_json::from_slice(bytes).map_err(|e| GeoError::decode("haies IGN", e))
}

/// Vide hors de France ou sans service configuré.
pub fn fetch(cfg: &Config, project: &TrackProject) -> Result<Vec<MapFeature>, GeoError> {
    if cfg.endpoints.ign_features.is_empty() || !in_france_metro(project.origin) {
        return Ok(Vec::new());
    }
    let area =
        Rect::around_track(project, MARGIN_M).ok_or(GeoError::Invalid("tracé sans point"))?;
    let proj = project.projection();
    let (a, b) = (proj.to_latlon(area.min), proj.to_latlon(area.max));
    let url = format!(
        "{}?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&TYPENAMES=BDTOPO_V3:haie\
         &OUTPUTFORMAT=application/json&SRSNAME=EPSG:4326&COUNT={MAX}\
         &BBOX={:.5},{:.5},{:.5},{:.5},CRS:84",
        cfg.endpoints.ign_features,
        a.lon.min(b.lon),
        a.lat.min(b.lat),
        a.lon.max(b.lon),
        a.lat.max(b.lat),
    );
    let check = |bytes: &[u8]| read(bytes).map(|_| ());
    let entry = cache::Entry { category: "haies", key: &url, ttl: cache::DAY * 90, check };
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, std::slice::from_ref(&url), 2, |u| http::get(cfg, u, 40))
    })?;
    let mut out = Vec::new();
    for feature in read(&bytes)?.features {
        let Some(geometry) = feature.geometry else { continue };
        for line in geometry.lines() {
            let geometry: Vec<LatLon> = line
                .iter()
                .filter(|c| c.len() >= 2)
                .map(|c| LatLon::new(c[1], c[0]))
                .filter(LatLon::is_valid)
                .collect();
            if geometry.len() >= 2 {
                // Négatif : ce n'est pas un identifiant d'OpenStreetMap.
                let osm_id = -1 - out.len() as i64;
                out.push(MapFeature { osm_id, kind: FeatureKind::Hedge, geometry, name: None });
            }
        }
    }
    Ok(out)
}

/// Ajoute les haies qui ne doublent pas une haie déjà connue.
pub fn merge(project: &TrackProject, known: &mut Vec<MapFeature>, found: Vec<MapFeature>) -> usize {
    let proj = project.projection();
    let segments: Vec<[[f32; 2]; 2]> = known
        .iter()
        .filter(|f| f.kind == FeatureKind::Hedge)
        .flat_map(|f| f.geometry.windows(2).map(|w| [proj.to_local(w[0]), proj.to_local(w[1])]))
        .collect();
    let before = known.len();
    known.extend(found.into_iter().filter(|f| {
        let middle = proj.to_local(f.geometry[f.geometry.len() / 2]);
        !segments.iter().any(|[a, b]| geom::project_on_segment(middle, *a, *b).1 < SAME)
    }));
    known.len() - before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicates_of_known_hedges_are_dropped() {
        let project = TrackProject::new("haies", LatLon::new(45.8, 2.9));
        let proj = project.projection();
        let hedge = |z: f32| MapFeature {
            osm_id: 1,
            kind: FeatureKind::Hedge,
            geometry: [0.0, 20.0, 40.0].map(|x| proj.to_latlon([x, z])).to_vec(),
            name: None,
        };
        let mut known = vec![hedge(0.0)];
        assert_eq!(merge(&project, &mut known, vec![hedge(3.0), hedge(30.0)]), 1);
        assert_eq!(known.len(), 2);
    }

    #[test]
    fn reads_lines_and_ignores_the_rest() {
        let text = br#"{"features":[
            {"geometry":{"type":"LineString","coordinates":[[2.9,45.8,870.0],[2.91,45.8]]}},
            {"geometry":{"type":"Point","coordinates":[2.9,45.8]}},{"geometry":null}]}"#;
        let lines = read(text).unwrap().features.into_iter().filter_map(|f| f.geometry);
        assert_eq!(lines.flat_map(Geometry::lines).count(), 1);
        assert!(read(b"<ExceptionReport/>").is_err());
    }
}
