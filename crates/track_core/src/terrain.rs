use serde::{Deserialize, Serialize};

/// Relief brut (avant terrassement de la route), embarqué dans le projet pour que
/// le moteur et les exports fonctionnent sans réseau. Coordonnées locales, mètres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainGrid {
    /// Coin nord-ouest `[x, z]`.
    pub min: [f32; 2],
    pub cell: f32,
    pub nx: u32,
    pub nz: u32,
    /// Altitudes absolues, ligne par ligne : `heights[iz * nx + ix]`.
    pub heights: Vec<f32>,
}

impl TerrainGrid {
    pub fn from_fn(
        min: [f32; 2],
        cell: f32,
        nx: u32,
        nz: u32,
        mut f: impl FnMut(f32, f32) -> f32,
    ) -> Self {
        let mut heights = Vec::with_capacity((nx * nz) as usize);
        for iz in 0..nz {
            for ix in 0..nx {
                heights.push(f(min[0] + ix as f32 * cell, min[1] + iz as f32 * cell));
            }
        }
        Self { min, cell, nx, nz, heights }
    }

    pub fn is_consistent(&self) -> bool {
        self.nx >= 2
            && self.nz >= 2
            && self.cell.is_finite()
            && self.cell > 0.0
            && self.min.iter().all(|v| v.is_finite())
            && self.heights.len() as u64 == self.nx as u64 * self.nz as u64
            && self.heights.iter().all(|h| h.is_finite())
    }

    pub fn max(&self) -> [f32; 2] {
        [
            self.min[0] + (self.nx - 1) as f32 * self.cell,
            self.min[1] + (self.nz - 1) as f32 * self.cell,
        ]
    }

    pub fn contains(&self, x: f32, z: f32) -> bool {
        let max = self.max();
        x >= self.min[0] && z >= self.min[1] && x <= max[0] && z <= max[1]
    }

    /// Altitude bilinéaire ; hors emprise, la valeur du bord est prolongée.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let fx = ((x - self.min[0]) / self.cell).clamp(0.0, (self.nx - 1) as f32);
        let fz = ((z - self.min[1]) / self.cell).clamp(0.0, (self.nz - 1) as f32);
        let (ix, iz) = ((fx as u32).min(self.nx - 2), (fz as u32).min(self.nz - 2));
        let (tx, tz) = (fx - ix as f32, fz - iz as f32);
        let at = |i: u32, j: u32| self.heights[(j * self.nx + i) as usize];
        let north = at(ix, iz) * (1.0 - tx) + at(ix + 1, iz) * tx;
        let south = at(ix, iz + 1) * (1.0 - tx) + at(ix + 1, iz + 1) * tx;
        north * (1.0 - tz) + south * tz
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bilinear_height_is_exact_on_a_plane_and_clamped_outside() {
        let t = TerrainGrid::from_fn([-10.0, -10.0], 5.0, 5, 5, |x, z| 100.0 + x + 2.0 * z);
        assert!(t.is_consistent());
        assert!((t.height(1.5, -3.25) - 95.0).abs() < 1e-4);
        assert!((t.height(1000.0, 1000.0) - 130.0).abs() < 1e-4);
    }
}
