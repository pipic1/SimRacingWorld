use serde::{Deserialize, Serialize};

/// Imagerie aérienne (orthophoto) projetée sur le repère local de la spéciale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AerialImagery {
    /// Coin nord-ouest en coordonnées locales (mètres).
    pub min: [f32; 2],
    /// Largeur (est) et hauteur (sud) couvertes, en mètres.
    pub size: [f32; 2],
    /// Dimensions de l'image `[largeur, hauteur]` en pixels.
    pub dimensions: [u32; 2],
    /// Image encodée en JPEG (ou PNG).
    pub jpeg: Vec<u8>,
}

impl AerialImagery {
    pub fn max(&self) -> [f32; 2] {
        [self.min[0] + self.size[0], self.min[1] + self.size[1]]
    }

    pub fn is_consistent(&self) -> bool {
        let [w, h] = self.dimensions;
        let ok_dims = (16..=8192).contains(&w) && (16..=8192).contains(&h);
        let ok_geo = self.min.iter().all(|v| v.is_finite())
            && self.size.iter().all(|v| v.is_finite() && *v > 1.0);
        let ok_magic =
            self.jpeg.starts_with(b"\xff\xd8\xff") || self.jpeg.starts_with(b"\x89PNG\r\n\x1a\n");
        ok_dims && ok_geo && ok_magic
    }

    pub fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.min[0]
            && p[1] >= self.min[1]
            && p[0] <= self.min[0] + self.size[0]
            && p[1] <= self.min[1] + self.size[1]
    }

    /// Coordonnées de texture normalisées `[0, 1]` pour un point local `[x, z]`.
    pub fn uv(&self, p: [f32; 2]) -> [f32; 2] {
        [
            ((p[0] - self.min[0]) / self.size[0]).clamp(0.0, 1.0),
            ((p[1] - self.min[1]) / self.size[1]).clamp(0.0, 1.0),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_header_bounds_and_uv_mapping() {
        let img = AerialImagery {
            min: [-100.0, -50.0],
            size: [200.0, 100.0],
            dimensions: [512, 256],
            jpeg: vec![0xff, 0xd8, 0xff, 0xe0],
        };
        assert!(img.is_consistent());
        assert!(img.contains([0.0, 0.0]));
        assert!(!img.contains([150.0, 0.0]));
        assert_eq!(img.uv([-100.0, -50.0]), [0.0, 0.0]);
        assert_eq!(img.uv([0.0, 0.0]), [0.5, 0.5]);
        assert_eq!(img.uv([100.0, 50.0]), [1.0, 1.0]);

        let bad = AerialImagery { jpeg: vec![1, 2, 3, 4], ..img.clone() };
        assert!(!bad.is_consistent());
        let bad_dim = AerialImagery { dimensions: [4, 256], ..img };
        assert!(!bad_dim.is_consistent());
    }
}
