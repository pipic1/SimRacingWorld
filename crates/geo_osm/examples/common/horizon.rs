//! Tour d'horizon calculé depuis un point de la route, pour comparer le panorama
//! aux sommets réels.

use std::fmt;
use track_core::{LatLon, Panorama, Projection, TerrainGrid, TrackProject};

pub struct Summit {
    pub name: &'static str,
    pub pos: LatLon,
    pub altitude: f32,
}

/// Position de l'observateur, dans le repère local.
#[derive(Debug, Clone, Copy)]
pub struct Eye(pub [f32; 3]);

/// Relief proche et lointain d'un projet.
pub struct Horizon<'a> {
    terrain: &'a TerrainGrid,
    panorama: &'a Panorama,
    proj: Projection,
}

/// Comparaison d'un sommet calculé d'après ses coordonnées et lu dans le relief.
#[derive(Debug, Clone)]
pub struct Sight {
    pub name: &'static str,
    pub azimuth_deg: f32,
    pub distance: f32,
    /// Hauteurs apparentes en degrés : théorique, puis du relief au même endroit.
    pub expected_deg: f32,
    pub found_deg: f32,
    /// Altitude du relief au sommet, et altitude officielle.
    pub found_altitude: f32,
    pub altitude: f32,
    /// Aucun relief plus proche ne le cache.
    pub visible: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub distance: f32,
    pub height: f32,
    pub angle_deg: f32,
}

impl<'a> Horizon<'a> {
    pub fn new(p: &'a TrackProject) -> Option<Self> {
        Some(Self {
            terrain: p.terrain.as_ref()?,
            panorama: p.panorama.as_ref()?,
            proj: p.projection(),
        })
    }

    /// Œil à 1,5 m au-dessus de la chaussée.
    pub fn eye(&self, road: [f32; 3]) -> Eye {
        Eye([road[0], road[1] + 1.5, road[2]])
    }

    /// `None` au-delà du dernier anneau.
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        if self.terrain.contains(x, z) {
            return Some(self.terrain.height(x, z));
        }
        let p = self.panorama;
        let (dx, dz) = (x - p.center[0], z - p.center[1]);
        let r = dx.hypot(dz);
        let outer = p.radii.partition_point(|v| *v <= r).max(1);
        let ring = outer - 1;
        let t = ((r - p.radii[ring]) / (p.radii.get(outer)? - p.radii[ring])).max(0.0);
        let turns = dx.atan2(-dz) / std::f32::consts::TAU;
        let a = turns.rem_euclid(1.0) * p.azimuths as f32;
        let (az, u) = (a as u32, a.fract());
        let on = |ring| p.height(ring, az) * (1.0 - u) + p.height(ring, az + 1) * u;
        Some(on(ring) * (1.0 - t) + on(outer) * t)
    }

    /// Relief rencontré dans une direction, du plus proche au plus lointain.
    pub fn ray(&self, eye: &Eye, azimuth_deg: f32) -> impl Iterator<Item = Point> {
        let [ex, ey, ez] = eye.0;
        let (s, c) = azimuth_deg.to_radians().sin_cos();
        std::iter::successors(Some(15.0f32), |r| Some(r * 1.004 + 1.0)).map_while(move |r| {
            let height = self.height(ex + r * s, ez - r * c)?;
            let rise = height - Panorama::curvature_drop(r) - ey;
            Some(Point { distance: r, height, angle_deg: (rise / r).atan().to_degrees() })
        })
    }

    pub fn sight(&self, eye: &Eye, summit: &Summit) -> Sight {
        let [ex, ey, ez] = eye.0;
        let [x, z] = self.proj.to_local(summit.pos);
        let distance = (x - ex).hypot(z - ez);
        let azimuth_deg = (x - ex).atan2(ez - z).to_degrees().rem_euclid(360.0);
        let rise = summit.altitude - Panorama::curvature_drop(distance) - ey;
        // Voisinage du sommet : 400 m, la précision des coordonnées et du relief.
        let spread = (400.0 / distance).atan().to_degrees().max(0.3) / 4.0;
        let mut best = Point { distance, height: f32::NEG_INFINITY, angle_deg: -90.0 };
        let mut visible = false;
        for k in -4..=4 {
            let mut hidden_by = -90.0f32;
            for p in self.ray(eye, azimuth_deg + k as f32 * spread) {
                if p.distance > distance * 1.04 {
                    break;
                }
                if p.distance >= distance * 0.96 && p.angle_deg > best.angle_deg {
                    best = p;
                    visible = p.angle_deg >= hidden_by;
                }
                hidden_by = hidden_by.max(p.angle_deg);
            }
        }
        Sight {
            name: summit.name,
            azimuth_deg,
            distance,
            expected_deg: (rise / distance).atan().to_degrees(),
            found_deg: best.angle_deg,
            found_altitude: best.height,
            altitude: summit.altitude,
            visible,
        }
    }
}

impl fmt::Display for Sight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:<22} azimut {:5.1}°, {:5.1} km, hauteur {:5.2}° (théorie {:5.2}°), \
             altitude {:4.0} m (réelle {:4.0} m), {}",
            self.name,
            self.azimuth_deg,
            self.distance / 1000.0,
            self.found_deg,
            self.expected_deg,
            self.found_altitude,
            self.altitude,
            if self.visible { "visible" } else { "masqué" }
        )
    }
}
