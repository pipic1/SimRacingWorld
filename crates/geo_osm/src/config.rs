use std::{env, path::PathBuf, time::Duration};
use track_core::LatLon;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub cache_dir: PathBuf,
    pub endpoints: Endpoints,
    pub user_agent: String,
    /// Ne lit que le cache, même périmé.
    pub offline: bool,
    /// Attente de base entre deux séries d'essais (doublée à chaque série).
    pub retry_delay: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Endpoints {
    /// Serveurs Overpass équivalents, par ordre de préférence.
    pub overpass: Vec<String>,
    /// Racine d'un serveur OSRM.
    pub osrm: String,
    /// Gabarits d'URL contenant `{z}`, `{x}` et `{y}`.
    pub raster: String,
    pub terrarium: String,
    pub open_elevation: String,
    /// Service WMS-R IGN Géoplateforme pour RGE ALTI 1 m (France). Vide = désactivé.
    pub ign_elevation: String,
    /// Tuiles orthophoto IGN BD ORTHO (France). Vide = désactivé.
    pub ign_ortho: String,
    /// Service WFS de l'IGN (haies de la BD TOPO). Vide = désactivé.
    pub ign_features: String,
    /// Tuiles satellite mondiales (repli hors France). Vide = désactivé.
    pub world_ortho: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            overpass: vec![
                "https://overpass-api.de/api/interpreter".into(),
                "https://overpass.private.coffee/api/interpreter".into(),
            ],
            osrm: "https://router.project-osrm.org".into(),
            raster: "https://tile.openstreetmap.org/{z}/{x}/{y}.png".into(),
            terrarium: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png"
                .into(),
            open_elevation: "https://api.open-elevation.com/api/v1/lookup".into(),
            ign_elevation: "https://data.geopf.fr/wms-r".into(),
            ign_ortho: "https://data.geopf.fr/wmts?SERVICE=WMTS&REQUEST=GetTile&VERSION=1.0.0&LAYER=ORTHOIMAGERY.ORTHOPHOTOS&STYLE=normal&FORMAT=image/jpeg&TILEMATRIXSET=PM&TILEMATRIX={z}&TILEROW={y}&TILECOL={x}".into(),
            ign_features: "https://data.geopf.fr/wfs/ows".into(),
            world_ortho: "https://server.arcgisonline.com/ArcGIS/rest/services/World_Imagery/MapServer/tile/{z}/{y}/{x}".into(),
        }
    }
}

/// Vrai si le point est dans l'emprise approximative de la France métropolitaine (Corse incluse).
pub fn in_france_metro(p: LatLon) -> bool {
    (41.2..=51.2).contains(&p.lat) && (-5.3..=9.7).contains(&p.lon)
}

impl Config {
    /// Sur Android, passer le dossier de cache de l'application.
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            endpoints: Endpoints::default(),
            user_agent: concat!(
                "SimRacingWorld/",
                env!("CARGO_PKG_VERSION"),
                " (+",
                env!("CARGO_PKG_REPOSITORY"),
                ")",
            )
            .into(),
            offline: false,
            retry_delay: Duration::from_secs(3),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let var = |name| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let base = if cfg!(windows) {
            var("LOCALAPPDATA")
        } else {
            var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))
        };
        Self::new(base.unwrap_or_else(env::temp_dir).join("SimRacingWorld"))
    }
}
