//! Caméra de la carte en Web Mercator normalisé (monde = [0, 1]²).

use track_core::LatLon;

pub const TILE: f64 = 256.0;
pub const MIN_ZOOM: f64 = 3.0;
pub const MAX_ZOOM: f64 = 20.0;

pub fn mercator(p: LatLon) -> [f64; 2] {
    let s = p.lat.clamp(-85.05, 85.05).to_radians().sin();
    [
        p.lon / 360.0 + 0.5,
        0.5 - ((1.0 + s) / (1.0 - s)).ln() / (4.0 * std::f64::consts::PI),
    ]
}

pub fn from_mercator([x, y]: [f64; 2]) -> LatLon {
    let n = std::f64::consts::PI * (1.0 - 2.0 * y);
    LatLon::new(n.sinh().atan().to_degrees(), (x - 0.5) * 360.0)
}

/// Les positions d'écran sont en points, relatives au coin haut gauche de la carte.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    /// Centre en Mercator normalisé.
    pub center: [f64; 2],
    pub zoom: f64,
    pub size: [f32; 2],
}

impl MapView {
    pub fn new(center: LatLon, zoom: f64) -> Self {
        Self { center: mercator(center), zoom, size: [800.0, 600.0] }
    }

    /// Points d'écran pour toute la largeur du monde.
    pub fn scale(&self) -> f64 {
        TILE * self.zoom.exp2()
    }

    pub fn world_to_screen(&self, w: [f64; 2]) -> [f32; 2] {
        let k = self.scale();
        std::array::from_fn(|i| ((w[i] - self.center[i]) * k) as f32 + self.size[i] * 0.5)
    }

    pub fn screen_to_world(&self, s: [f32; 2]) -> [f64; 2] {
        let k = self.scale();
        std::array::from_fn(|i| self.center[i] + (s[i] - self.size[i] * 0.5) as f64 / k)
    }

    pub fn to_screen(&self, p: LatLon) -> [f32; 2] {
        self.world_to_screen(mercator(p))
    }

    pub fn to_latlon(&self, s: [f32; 2]) -> LatLon {
        from_mercator(self.screen_to_world(s))
    }

    pub fn pan(&mut self, delta: [f32; 2]) {
        let k = self.scale();
        for i in 0..2 {
            self.center[i] = (self.center[i] - delta[i] as f64 / k).clamp(0.0, 1.0);
        }
    }

    /// Zoome en gardant fixe le lieu situé sous `anchor`.
    pub fn zoom_at(&mut self, anchor: [f32; 2], levels: f64) {
        let fixed = self.screen_to_world(anchor);
        self.zoom = (self.zoom + levels).clamp(MIN_ZOOM, MAX_ZOOM);
        let k = self.scale();
        for i in 0..2 {
            let off = (anchor[i] - self.size[i] * 0.5) as f64 / k;
            self.center[i] = (fixed[i] - off).clamp(0.0, 1.0);
        }
    }

    pub fn meters_per_point(&self) -> f64 {
        let lat = from_mercator(self.center).lat.to_radians();
        40_075_016.7 * lat.cos() / self.scale()
    }

    /// Cadre un nuage de points avec une marge.
    pub fn fit(&mut self, points: impl IntoIterator<Item = [f64; 2]>, margin: f32) {
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in points {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
        if lo[0] > hi[0] {
            return;
        }
        let room = |i: usize| (self.size[i] - 2.0 * margin).max(40.0) as f64;
        let k = (room(0) / (hi[0] - lo[0]).max(1e-9)).min(room(1) / (hi[1] - lo[1]).max(1e-9));
        self.zoom = (k / TILE).log2().clamp(MIN_ZOOM, 17.0);
        self.center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mercator_matches_the_osm_tile_numbering() {
        // Clermont-Ferrand, z = 12 : tuile 2083/1467 (formule du wiki OSM).
        let [x, y] = mercator(LatLon::new(45.7772, 3.0870));
        assert_eq!(((x * 4096.0) as u32, (y * 4096.0) as u32), (2083, 1467));
    }

    #[test]
    fn screen_and_ground_round_trip() {
        let mut v = MapView::new(LatLon::new(45.87, 3.035), 15.3);
        v.size = [1000.0, 700.0];
        let p = LatLon::new(45.8761, 3.0422);
        let q = v.to_latlon(v.to_screen(p));
        // Un centième de point d'écran, soit quelques centimètres.
        assert!((p.lat - q.lat).abs() < 1e-6 && (p.lon - q.lon).abs() < 1e-6);
        assert!((v.meters_per_point() - 2.70).abs() < 0.05, "{}", v.meters_per_point());
    }

    #[test]
    fn zoom_keeps_the_anchor_and_fit_shows_everything() {
        let mut v = MapView::new(LatLon::new(45.87, 3.035), 14.0);
        let anchor = [123.0, 456.0];
        let before = v.to_latlon(anchor);
        v.zoom_at(anchor, 2.4);
        let after = v.to_latlon(anchor);
        assert!((before.lat - after.lat).abs() < 1e-8 && (before.lon - after.lon).abs() < 1e-8);

        let pts = [LatLon::new(45.80, 3.00), LatLon::new(45.90, 3.10)].map(mercator);
        v.fit(pts, 40.0);
        for s in pts.map(|p| v.world_to_screen(p)) {
            assert!((39.0..=761.0).contains(&s[0]) && (39.0..=561.0).contains(&s[1]), "{s:?}");
        }
    }
}
