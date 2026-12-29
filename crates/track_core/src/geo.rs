use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

impl LatLon {
    pub const fn new(lat: f64, lon: f64) -> Self {
        Self { lat, lon }
    }

    pub fn is_valid(&self) -> bool {
        self.lat.is_finite()
            && self.lon.is_finite()
            && self.lat.abs() <= 85.0
            && self.lon.abs() <= 180.0
    }
}

/// Projection équirectangulaire locale : erreur négligeable à l'échelle d'une spéciale.
#[derive(Debug, Clone, Copy)]
pub struct Projection {
    origin: LatLon,
    m_per_deg_lat: f64,
    m_per_deg_lon: f64,
}

impl Projection {
    pub fn new(origin: LatLon) -> Self {
        let phi = origin.lat.to_radians();
        Self {
            origin,
            m_per_deg_lat: 111_132.92 - 559.82 * (2.0 * phi).cos() + 1.175 * (4.0 * phi).cos(),
            m_per_deg_lon: 111_412.84 * phi.cos() - 93.5 * (3.0 * phi).cos(),
        }
    }

    pub fn origin(&self) -> LatLon {
        self.origin
    }

    /// Renvoie `[x, z]` en mètres (est, sud).
    pub fn to_local(&self, p: LatLon) -> [f32; 2] {
        [
            ((p.lon - self.origin.lon) * self.m_per_deg_lon) as f32,
            (-(p.lat - self.origin.lat) * self.m_per_deg_lat) as f32,
        ]
    }

    pub fn to_latlon(&self, [x, z]: [f32; 2]) -> LatLon {
        LatLon {
            lat: self.origin.lat - z as f64 / self.m_per_deg_lat,
            lon: self.origin.lon + x as f64 / self.m_per_deg_lon,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_round_trips_and_follows_axis_convention() {
        let proj = Projection::new(LatLon::new(45.87, 3.035));
        let north_east = LatLon::new(45.88, 3.045);
        let [x, z] = proj.to_local(north_east);
        assert!(x > 700.0 && x < 800.0, "x={x}");
        assert!(z < -1100.0 && z > -1120.0, "z={z}");
        let back = proj.to_latlon([x, z]);
        assert!((back.lat - north_east.lat).abs() < 1e-7);
        assert!((back.lon - north_east.lon).abs() < 1e-7);
    }
}
