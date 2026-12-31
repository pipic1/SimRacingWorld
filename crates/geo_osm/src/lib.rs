//! Données géographiques d'une spéciale : relief, éléments OpenStreetMap, fond de
//! carte et recalage sur les routes. API bloquante, à appeler hors du thread
//! d'interface ; chaque réponse réseau passe par un cache disque.

mod area;
mod cache;
mod config;
pub mod elevation;
mod geom;
pub mod hedges;
mod http;
pub mod imagery;
pub mod overpass;
pub mod snap;
pub mod tiles;

pub use area::{AreaData, Progress, Stage, download_area};
pub use config::{Config, Endpoints, in_france_metro};
pub use geom::Rect;
pub use overpass::{OsmCircuit, fetch_circuits};
pub use snap::{SnappedPoint, snap_route, snap_route_styled};
pub use tiles::TileSource;

pub const OSM_ATTRIBUTION: &str = "© OpenStreetMap contributors (ODbL)";

#[derive(Debug, thiserror::Error)]
pub enum GeoError {
    #[error("mode hors ligne : donnée absente du cache")]
    Offline,
    #[error("{host} injoignable : {reason}")]
    Network { host: String, reason: String },
    #[error("{host} a répondu {status}")]
    Status { host: String, status: u16, retry_after_s: Option<u64> },
    #[error("réponse inattendue ({what}) : {reason}")]
    Decode { what: &'static str, reason: String },
    #[error("zone trop grande : {0:.0} km² (maximum {1:.0} km²)")]
    AreaTooLarge(f32, f32),
    #[error("aucun itinéraire routier entre ces points")]
    NoRoute,
    #[error("demande invalide : {0}")]
    Invalid(&'static str),
}

impl GeoError {
    pub(crate) fn decode(what: &'static str, reason: impl ToString) -> Self {
        Self::Decode { what, reason: reason.to_string() }
    }

    /// Vaut la peine de réessayer, ici ou sur un autre serveur.
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Network { .. } => true,
            Self::Status { status, .. } => matches!(status, 429 | 500 | 502 | 503 | 504),
            _ => false,
        }
    }
}
