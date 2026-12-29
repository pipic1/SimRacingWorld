use serde::{Deserialize, Serialize};

/// Relief lointain (sommets à l'horizon) en grille polaire : la résolution diminue
/// avec la distance, comme la perception depuis la route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Panorama {
    /// Centre `[x, z]` dans le repère local, en mètres.
    pub center: [f32; 2],
    /// Rayons strictement croissants, en mètres.
    pub radii: Vec<f32>,
    /// Nombre d'azimuts, répartis depuis le nord dans le sens horaire.
    pub azimuths: u32,
    /// Altitudes absolues en quarts de mètre : `heights[rayon * azimuths + azimut]`.
    pub heights: Vec<i16>,
}

impl Panorama {
    /// Interroge `height(x, z)` (altitude en mètres) sur toute la grille.
    pub fn from_fn(
        center: [f32; 2],
        radii: Vec<f32>,
        azimuths: u32,
        mut height: impl FnMut(f32, f32) -> f32,
    ) -> Self {
        let mut p = Self { center, radii, azimuths, heights: Vec::new() };
        p.heights.reserve(p.radii.len() * azimuths as usize);
        for ring in 0..p.radii.len() {
            for az in 0..azimuths {
                let [x, z] = p.position(ring, az);
                p.heights.push((height(x, z) * 4.0).round() as i16);
            }
        }
        p
    }

    pub fn is_consistent(&self) -> bool {
        self.radii.len() >= 2
            && self.azimuths >= 8
            && self.center.iter().all(|v| v.is_finite())
            && self.radii[0] > 0.0
            && self.radii.iter().all(|r| r.is_finite())
            && self.radii.windows(2).all(|w| w[0] < w[1])
            && self.heights.len() as u64 == self.radii.len() as u64 * self.azimuths as u64
    }

    /// Position `[x, z]` d'un nœud ; l'azimut boucle.
    pub fn position(&self, ring: usize, azimuth: u32) -> [f32; 2] {
        let a = azimuth as f32 / self.azimuths as f32 * std::f32::consts::TAU;
        let r = self.radii[ring];
        [self.center[0] + r * a.sin(), self.center[1] - r * a.cos()]
    }

    /// Altitude réelle d'un nœud, sans courbure terrestre.
    pub fn height(&self, ring: usize, azimuth: u32) -> f32 {
        let az = (azimuth % self.azimuths) as usize;
        self.heights[ring * self.azimuths as usize + az] as f32 * 0.25
    }

    /// Abaissement apparent à `distance` mètres : courbure terrestre et réfraction.
    pub fn curvature_drop(distance: f32) -> f32 {
        distance * distance * (1.0 - 0.13) / (2.0 * 6_371_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nodes_follow_compass_directions() {
        let p = Panorama::from_fn([10.0, 20.0], vec![100.0, 1000.0], 8, |x, z| x - z);
        assert!(p.is_consistent());
        let [x, z] = p.position(1, 2); // plein est
        assert!((x - 1010.0).abs() < 0.01 && (z - 20.0).abs() < 0.01);
        assert!((p.height(1, 2) - 990.0).abs() < 0.2);
        assert_eq!(p.height(1, 10), p.height(1, 2));
        assert!((Panorama::curvature_drop(40_000.0) - 109.2).abs() < 1.0);
    }
}
