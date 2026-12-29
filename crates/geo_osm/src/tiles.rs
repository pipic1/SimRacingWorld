//! Fond de carte raster. Respecte la politique d'usage d'OSM : agent identifiable,
//! cache d'au moins 7 jours, deux téléchargements simultanés, aucun préchargement.

use crate::{Config, GeoError, cache, http};
use std::sync::{Condvar, Mutex, PoisonError};
use track_core::LatLon;

pub const TILE_SIZE: u32 = 256;
pub const MAX_ZOOM: u8 = 19;
const MAX_PARALLEL: u32 = 2;

/// Partageable entre threads (`&TileSource`).
pub struct TileSource {
    cfg: Config,
    active: Mutex<u32>,
    freed: Condvar,
}

impl TileSource {
    pub fn new(cfg: &Config) -> Self {
        Self { cfg: cfg.clone(), active: Mutex::new(0), freed: Condvar::new() }
    }

    /// Mention à afficher en permanence sur la carte.
    pub fn attribution(&self) -> &'static str {
        crate::OSM_ATTRIBUTION
    }

    /// Image encodée (PNG ou JPEG) de la tuile.
    pub fn fetch(&self, z: u8, x: u32, y: u32) -> Result<Vec<u8>, GeoError> {
        if z > MAX_ZOOM || x >= 1 << z || y >= 1 << z {
            return Err(GeoError::Invalid("tuile hors limites"));
        }
        let url = tile_url(&self.cfg.endpoints.raster, z, x, y);
        let entry =
            cache::Entry { category: "tiles", key: &url, ttl: cache::DAY * 14, check: check_image };
        cache::get_or_fetch(&self.cfg, entry, || {
            let mut active = self
                .freed
                .wait_while(self.active.lock().unwrap_or_else(PoisonError::into_inner), |n| {
                    *n >= MAX_PARALLEL
                })
                .unwrap_or_else(PoisonError::into_inner);
            *active += 1;
            drop(active);
            let result = http::get(&self.cfg, &url, 20);
            *self.active.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
            self.freed.notify_one();
            result
        })
    }
}

pub(crate) fn tile_url(template: &str, z: u8, x: u32, y: u32) -> String {
    template
        .replace("{z}", &z.to_string())
        .replace("{x}", &x.to_string())
        .replace("{y}", &y.to_string())
}

pub(crate) fn check_image(bytes: &[u8]) -> Result<(), GeoError> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xff\xd8\xff") {
        Ok(())
    } else {
        Err(GeoError::decode("tuile", "ni PNG ni JPEG"))
    }
}

/// Position en pixels du monde Web Mercator (`x` vers l'est, `y` vers le sud) au zoom `z`.
pub fn world_pixel(p: LatLon, z: u8) -> [f64; 2] {
    let size = TILE_SIZE as f64 * (1u64 << z) as f64;
    let s = p.lat.to_radians().sin();
    [
        (p.lon + 180.0) / 360.0 * size,
        (0.5 - ((1.0 + s) / (1.0 - s)).ln() / (4.0 * std::f64::consts::PI)) * size,
    ]
}
