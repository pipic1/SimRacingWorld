//! Étagement de la montagne : forêts, alpages, éboulis, roche et neige. Partagé par le
//! terrain détaillé, la végétation et le fond lointain pour qu'ils se raccordent.

use crate::geom::{V2, V3, lerp, smoothstep};
use crate::noise::{value, worley};
use track_core::TrackProject;

/// Part de chaque sol en un point ; la neige recouvre le reste.
#[derive(Debug, Clone, Copy, Default)]
pub struct Cover {
    pub forest: f32,
    pub scree: f32,
    pub rock: f32,
    pub snow: f32,
}

/// Couleurs linéaires moyennes des textures, pour teinter les sommets en conséquence.
pub const GRASS: V3 = [0.058, 0.08, 0.021];
pub const ROCK: V3 = [0.085, 0.08, 0.069];
pub const SNOW: V3 = [0.8, 0.84, 0.9];
pub const GRAVEL: V3 = [0.176, 0.163, 0.15];

/// Couleurs linéaires des sols vus de loin.
pub struct Tones {
    pub trees: V3,
    pub scree: V3,
    pub rock: V3,
    pub snow: V3,
}

#[derive(Debug, Clone, Copy)]
pub struct Climate {
    pub seed: u64,
    pub snow_line: f32,
    pub forest_density: f32,
    pub dryness: f32,
}

/// Bruit fractal de longueur d'onde `scale` mètres, sans octaves plus fines que `grain`.
pub fn noise(seed: u64, p: V2, scale: f32, octaves: u32, grain: f32) -> f32 {
    let (mut sum, mut amp, mut total, mut len) = (0.0, 1.0, 0.0, scale);
    for o in 0..octaves {
        if len < grain && o > 0 {
            break;
        }
        sum += amp * value(seed.wrapping_add(o as u64 * 7919), p[0] / len, p[1] / len, 0);
        total += amp;
        amp *= 0.5;
        len *= 0.5;
    }
    sum / total
}

/// Éclaircissement de la roche : basalte sombre en bas, parois claires en altitude.
pub fn rock_tone(h: f32) -> f32 {
    lerp(1.0, 2.1, smoothstep(1300.0, 2000.0, h))
}

impl Climate {
    pub fn new(project: &TrackProject) -> Self {
        let b = &project.biome;
        Self {
            seed: project.seed,
            snow_line: b.snow_line,
            forest_density: b.forest_density,
            dryness: b.dryness,
        }
    }

    /// Vrai si roche d'altitude, éboulis ou neige peuvent apparaître.
    pub fn is_high(&self, h: f32) -> bool {
        h > (self.snow_line - 900.0).min(1500.0)
    }

    /// Exposition : 1 plein sud, -1 plein nord, atténuée sur le plat.
    fn south(gradient: V2) -> f32 {
        let s = gradient[0].hypot(gradient[1]);
        -gradient[1] / s.max(1e-4) * smoothstep(0.05, 0.4, s)
    }

    /// Limite moyenne des arbres.
    pub fn timber_line(&self) -> f32 {
        2150.0f32.min(self.snow_line - 300.0)
    }

    /// Limite supérieure des arbres, selon le versant.
    pub fn tree_line(&self, p: V2, gradient: V2, grain: f32) -> f32 {
        self.timber_line()
            + 90.0 * Self::south(gradient)
            + 190.0 * noise(self.seed ^ 0x71, p, 1500.0, 5, grain)
    }

    /// Densité de la forêt spontanée, de 0 à 1.
    pub fn forest(&self, p: V2, h: f32, gradient: V2, grain: f32) -> f32 {
        let line = self.tree_line(p, gradient, grain);
        if self.forest_density <= 0.0 || h > line + 110.0 {
            return 0.0;
        }
        let slope = gradient[0].hypot(gradient[1]);
        // En moyenne et haute montagne (ex. Chaîne des Puys dès ~650 m), les versants
        // pentus sont boisés tandis que les replats restent défrichés.
        let hillside = smoothstep(0.24, 0.55, slope)
            * smoothstep(580.0, 1050.0, h)
            * (2.5 * self.forest_density).min(1.0);
        let broad = noise(self.seed ^ 0x63, p, 1100.0, 4, grain);
        let grove = noise(self.seed ^ 0x61, p, 95.0, 4, grain);
        let start = 0.5 - 0.62 * self.forest_density - (0.5 + 0.35 * broad) * hillside;
        smoothstep(start, start + 0.14, grove)
            * smoothstep(line + 50.0, line - 110.0, h + 60.0 * grove)
            * smoothstep(1.5, 1.0, slope)
    }

    /// `hollow` : creux du relief (positif dans les couloirs), `grain` : détail utile en mètres.
    pub fn cover(&self, p: V2, h: f32, gradient: V2, hollow: f32, grain: f32) -> Cover {
        let slope = gradient[0].hypot(gradient[1]);
        let south = Self::south(gradient);
        let line = self.tree_line(p, gradient, grain);
        let rough = noise(self.seed ^ 23, p, 420.0, 7, grain);

        let forest = self.forest(p, h, gradient, grain);
        if !self.is_high(h) {
            return Cover { forest, ..Cover::default() };
        }
        let high = smoothstep(line - 150.0, line + 350.0, h);
        let rock = smoothstep(0.55, 1.0, slope + 0.3 * rough + 0.16 * high - 0.35 * hollow);
        // Pelouses de plus en plus rares au-dessus de la limite des arbres.
        let barren = smoothstep(line + 260.0, line + 800.0, h + 260.0 * rough - 120.0 * south);
        let slide = smoothstep(0.42, 0.62, slope + 0.35 * rough + 0.2 * hollow) * high;
        let scree = barren.max(slide) * (1.0 - rock);

        let patchy = noise(self.seed ^ 0x72, p, 700.0, 6, grain);
        let margin = h - self.snow_line + 230.0 * patchy - 170.0 * south + 420.0 * hollow;
        let hold = smoothstep(1.35, 0.8, slope + 0.25 * rough - 0.4 * hollow);
        // Névés persistants dans les couloirs sous la limite.
        let neve = smoothstep(0.35, 0.6, hollow + 0.25 * patchy - 0.25 * south)
            * smoothstep(-650.0, -250.0, h - self.snow_line);
        let snow = (smoothstep(-90.0, 170.0, margin) * hold).max(0.85 * neve * hold);
        Cover { forest, scree, rock, snow }
    }

    /// Teinte linéaire appliquée à la texture d'herbe.
    pub fn grass_tint(&self, p: V2, h: f32, grain: f32) -> V3 {
        let broad = noise(self.seed ^ 5, p, 70.0, 4, grain);
        let fine = noise(self.seed ^ 6, p, 6.0, 2, grain);
        let alpine = 0.3 * smoothstep(1400.0, 2300.0, h);
        let dry = (self.dryness + alpine + 0.35 * broad + 0.1 * fine).clamp(0.0, 1.0);
        let light = 0.95 + 0.12 * fine + 0.12 * broad;
        // Vert vif des prés de plaine, olive des alpages.
        let lush = smoothstep(1700.0, 1000.0, h);
        let green = [lerp(0.76, 1.12, lush), lerp(1.06, 1.38, lush), lerp(0.66, 1.0, lush)];
        let blond = [lerp(1.40, 1.80, lush), lerp(1.24, 1.62, lush), lerp(0.82, 0.90, lush)];
        std::array::from_fn(|k| lerp(green[k], blond[k], dry) * light)
    }

    pub fn tones(&self, p: V2, h: f32, grain: f32) -> Tones {
        let speckle = noise(self.seed ^ 0x81, p, 160.0, 6, grain);
        let tone = noise(self.seed ^ 0x82, p, 2300.0, 4, grain);
        let conifer = smoothstep(700.0, 1500.0, h + 300.0 * tone);
        let light = 1.0 + 0.45 * speckle;
        let stone = 0.082 * rock_tone(h);
        let (loose, solid) =
            (1.0 + 0.3 * speckle + 0.15 * tone, 0.95 + 0.45 * speckle + 0.3 * tone);
        Tones {
            trees: std::array::from_fn(|k| {
                lerp([0.05, 0.078, 0.022][k], [0.021, 0.036, 0.018][k], conifer) * light
            }),
            scree: [1.2, 1.13, 1.02].map(|v| v * stone * loose),
            rock: [1.0, 0.955, 0.89].map(|v| v * stone * solid),
            snow: SNOW.map(|v| v * (0.86 + 0.09 * speckle + 0.06 * tone)),
        }
    }

    /// Couleur linéaire vue de loin.
    pub fn color(&self, c: &Cover, p: V2, h: f32, gradient: V2, grain: f32, far: f32) -> V3 {
        let mix = |a: V3, b: V3, t: f32| -> V3 { std::array::from_fn(|k| lerp(a[k], b[k], t)) };
        let slope = gradient[0].hypot(gradient[1]);
        let tone = noise(self.seed ^ 0x82, p, 2300.0, 4, grain);
        let tint = self.grass_tint(p, h, grain);
        let mut out = std::array::from_fn(|k| GRASS[k] * tint[k]);
        // Parcelles cultivées des plaines, seulement au loin : de près, seules celles de
        // la carte existent.
        let farmed = smoothstep(0.13, 0.05, slope) * smoothstep(1300.0, 800.0, h) * far;
        if farmed > 0.0 {
            let q = [p[0] / 270.0 + 0.4 * tone, p[1] / 190.0 - 0.3 * tone];
            let cell = worley(self.seed ^ 0x83, q[0] / 4096.0, q[1] / 4096.0, 4096, 4096, 0.9);
            let crop = match cell.random(1) {
                r if r < 0.4 => [0.115, 0.15, 0.045],
                r if r < 0.62 => [0.27, 0.215, 0.1],
                r if r < 0.76 => [0.15, 0.1, 0.062],
                r if r < 0.9 => [0.075, 0.115, 0.032],
                _ => [0.03, 0.05, 0.02],
            };
            let hedge = smoothstep(0.0, 0.07, cell.edge());
            out = mix(out, crop.map(|v| v * lerp(0.55, 1.0, hedge)), farmed * 0.85);
        }
        let tones = self.tones(p, h, grain);
        out = mix(out, tones.trees, c.forest);
        out = mix(out, tones.scree, c.scree);
        out = mix(out, tones.rock, c.rock);
        mix(out, tones.snow, c.snow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MaterialId, textures};

    #[test]
    fn palette_matches_the_textures() {
        for (material, expected) in [
            (MaterialId::Grass, GRASS),
            (MaterialId::Rock, ROCK),
            (MaterialId::Gravel, GRAVEL),
            (MaterialId::Snow, SNOW),
        ] {
            for size in [64, 512] {
                let t = textures::synthesize(material, size, 1);
                let n = (t.albedo.len() / 4) as f32;
                let mean = [0, 1, 2].map(|k| {
                    let c = t.albedo.iter().skip(k).step_by(4);
                    c.map(|v| (*v as f32 / 255.0).powf(2.2)).sum::<f32>() / n
                });
                let close = mean.iter().zip(expected).all(|(a, b)| (0.85..1.18).contains(&(a / b)));
                assert!(close, "{material:?} {size} : {mean:?}");
            }
        }
    }

    #[test]
    fn altitude_orders_the_vegetation() {
        let c = Climate { seed: 3, snow_line: 2800.0, forest_density: 0.8, dryness: 0.3 };
        let mean = |h: f32, f: fn(&Cover) -> f32| {
            let at = |k: i32| [(k % 20) as f32 * 137.0, (k / 20) as f32 * 211.0];
            (0..400).map(|k| f(&c.cover(at(k), h, [0.0, 0.4], 0.0, 10.0))).sum::<f32>() / 400.0
        };
        assert!(mean(1600.0, |c| c.forest) > 0.5);
        assert!(mean(2600.0, |c| c.forest) < 0.01);
        assert!(mean(1600.0, |c| c.snow) < 0.01);
        assert!(mean(3600.0, |c| c.snow) > 0.6);
        assert!(c.cover([0.0; 2], 3600.0, [2.5, 0.0], 0.0, 10.0).snow < 0.2, "paroi enneigée");
    }
}
