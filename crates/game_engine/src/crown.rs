//! Houppiers des plantes modelées : ombre propre du feuillage et couleur des feuilles.
//!
//! Une feuille seule renvoie 10 à 15 % du vert qu'elle reçoit, un houppier trois fois moins : la
//! lumière s'y perd entre les rameaux. Les ombres portées ne le rendent que de près. Ici, chaque
//! sommet reçoit une fois pour toutes la part de ciel qui l'atteint à travers le feuillage ; le
//! reste, au loin, est dans `leaf_light.wesl`.

use crate::vegetation::{Category, Plant};
use bevy::prelude::*;
use world_gen::MeshData;

/// Cases par côté de la grille de densité du feuillage.
const GRID: usize = 16;
/// Épaisseur optique moyenne d'un houppier, de la cime à sa base.
const DEPTH: f32 = 2.2;
/// Clarté du cœur du houppier, la cime valant 1. De près, les ombres portées s'y ajoutent :
/// plus bas, les arbres du bord de route tournent au noir.
const CORE: f32 = 0.62;
/// Densité de feuillage, puis part de ciel visible, sur une grille qui épouse le houppier.
struct Crown {
    low: Vec3,
    step: Vec3,
    cells: Vec<f32>,
}

impl Crown {
    /// `None` : pas assez de feuillage pour former un volume.
    fn of<'a>(leaves: impl Iterator<Item = &'a MeshData> + Clone) -> Option<Self> {
        let points = || leaves.clone().flat_map(|m| &m.positions).map(|p| Vec3::from(*p));
        let low = points().fold(Vec3::MAX, Vec3::min);
        let high = points().fold(Vec3::MIN, Vec3::max);
        let size = high - low;
        if !size.is_finite() || size.min_element() < 0.05 {
            return None;
        }
        let step = size / GRID as f32;
        let mut crown = Self { low, step, cells: vec![0.0; GRID * GRID * GRID] };
        for m in leaves {
            for t in m.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| Vec3::from(m.positions[i as usize]));
                let at = ((a + b + c) / 3.0 - low) / step;
                let [x, y, z] = at.to_array().map(|v| (v as usize).min(GRID - 1));
                crown.cells[Self::index(x, y, z)] += 0.5 * (b - a).cross(c - a).length();
            }
        }
        // Ramenée à la même épaisseur pour tous : les fichiers ne remplissent pas tous leurs
        // planches de la même façon. Seules comptent les colonnes qui portent des feuilles.
        let column = |x, z| (0..GRID).map(|y| crown.cells[Self::index(x, y, z)]).sum::<f32>();
        let columns: Vec<f32> = (0..GRID * GRID)
            .map(|i| column(i % GRID, i / GRID))
            .filter(|c| *c > 0.0)
            .collect();
        let mean = columns.iter().sum::<f32>() / columns.len().max(1) as f32;
        if mean <= 0.0 {
            return None;
        }
        // Extinction par mètre.
        let k = DEPTH / (mean * step.y);
        crown.cells.iter_mut().for_each(|c| *c *= k);
        Some(crown.opened())
    }

    fn index(x: usize, y: usize, z: usize) -> usize {
        (y * GRID + z) * GRID + x
    }

    /// Lecture lissée, en cases. Hors de la grille : la case du bord si `hold`, sinon 0.
    fn read(&self, at: Vec3, hold: bool) -> f32 {
        let q = at - 0.5;
        let i = q.floor();
        let f = q - i;
        let mut sum = 0.0;
        for k in 0..8 {
            let d = vec3((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2) as f32);
            let w = (Vec3::ONE - d + (2.0 * d - 1.0) * f).element_product();
            let mut c = i + d;
            if hold {
                c = c.clamp(Vec3::ZERO, Vec3::splat(GRID as f32 - 1.0));
            } else if c.min_element() < 0.0 || c.max_element() > GRID as f32 - 1.0 {
                continue;
            }
            sum += w * self.cells[Self::index(c.x as usize, c.y as usize, c.z as usize)];
        }
        sum
    }

    /// Part du ciel que voit chaque case à travers les autres.
    fn opened(self) -> Self {
        // Zénith, puis deux couronnes ; le ciel haut compte davantage.
        let mut rays = vec![(Vec3::Y, 1.0)];
        for (height, weight) in [(0.82f32, 0.55), (0.34, 0.3)] {
            let flat = (1.0 - height * height).sqrt();
            for k in 0..6 {
                let (s, c) = (k as f32 * std::f32::consts::TAU / 6.0 + height).sin_cos();
                rays.push((vec3(flat * c, height, flat * s), weight));
            }
        }
        let total: f32 = rays.iter().map(|r| r.1).sum();
        // Un pas d'une demi-case, dans la plus petite dimension.
        let pace = 0.5 * self.step.min_element();
        let reach = (self.step * GRID as f32).length();
        let cells = (0..GRID * GRID * GRID)
            .map(|i| {
                let (x, y, z) = (i % GRID, i / (GRID * GRID), i / GRID % GRID);
                let at = vec3(x as f32, y as f32, z as f32) + 0.5;
                let seen = |way: Vec3| {
                    let (mut t, mut depth) = (0.5 * pace, 0.0);
                    while t < reach && depth < 6.0 {
                        let p = at + way * t / self.step;
                        if p.min_element() < 0.0 || p.max_element() > GRID as f32 {
                            break;
                        }
                        depth += pace * self.read(p, false);
                        t += pace;
                    }
                    (-depth).exp()
                };
                rays.iter().map(|(way, w)| w * seen(*way)).sum::<f32>() / total
            })
            .collect();
        Self { cells, ..self }
    }

    /// Clarté d'un point, de [`CORE`] au cœur à 1 en lisière.
    fn light(&self, p: Vec3) -> f32 {
        let open = self.read((p - self.low) / self.step, true);
        let t = ((open - 0.12) / 0.68).clamp(0.0, 1.0);
        CORE + (1.0 - CORE) * t * (2.0 - t)
    }
}

/// Assombrit l'intérieur de chaque houppier, dans les couleurs des sommets. Tous les niveaux de
/// détail lisent la même grille : rien ne saute de l'un à l'autre.
pub fn shade(plant: &mut Plant, leafy: &[bool]) {
    if plant.category == Category::Ferns {
        return;
    }
    let Some(finest) = plant.lods.first() else { return };
    let Some(crown) = Crown::of(finest.iter().filter(|p| leafy[p.0]).map(|p| &p.1)) else {
        return;
    };
    for (_, mesh) in plant.lods.iter_mut().flatten().filter(|p| leafy[p.0]) {
        for (color, p) in mesh.colors.iter_mut().zip(&mesh.positions) {
            let k = crown.light(Vec3::from(*p));
            color[..3].iter_mut().for_each(|c| *c *= k);
        }
    }
}

/// Correction de teinte d'une planche de feuilles, d'après la couleur moyenne de ses texels
/// opaques (linéaire) : ramène chaque fichier vers le vert d'une vraie feuille sans effacer
/// toute différence entre espèces. Le nuancier Macbeth donne (0,095 ; 0,150 ; 0,056).
pub fn grade(mean: Vec3, category: Category, file: &str) -> Vec3 {
    const KEPT: f32 = 0.2;
    let leaf = match category {
        Category::Trees if file.starts_with("conifer") => vec3(0.070, 0.112, 0.046),
        Category::Trees => vec3(0.102, 0.162, 0.052),
        Category::Bushes => vec3(0.100, 0.148, 0.052),
        Category::Ferns => vec3(0.092, 0.150, 0.042),
    };
    if mean.min_element() < 1e-3 {
        return Vec3::ONE;
    }
    (leaf / mean).powf(1.0 - KEPT).clamp(Vec3::splat(0.2), Vec3::splat(1.6))
}

/// Couleur linéaire moyenne des texels opaques d'une image sRGB.
pub fn leaf_color(image: &Image) -> Option<Vec3> {
    let data = image.data.as_ref().filter(|d| d.len() >= 4)?;
    // Un texel sur sept : pas premier avec la largeur, toutes les colonnes y passent.
    let (sum, count) = data
        .as_chunks::<4>()
        .0
        .iter()
        .take((image.width() * image.height()) as usize)
        .step_by(7)
        .filter(|p| p[3] >= 128)
        .fold((Vec3::ZERO, 0u32), |(sum, n), p| {
            let c = Color::srgb_u8(p[0], p[1], p[2]).to_linear();
            (sum + vec3(c.red, c.green, c.blue), n + 1)
        });
    (count > 0).then(|| sum / count as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Boule de petites feuilles, de rayon 2 m, centrée à 5 m.
    fn ball() -> MeshData {
        let mut m = MeshData::default();
        for i in 0..4000u32 {
            let u = |k: u32| (i.wrapping_mul(k) >> 12 & 0xFFFF) as f32 / 65535.0 * 2.0 - 1.0;
            let p = vec3(u(0x9E37_79B1), u(0x85EB_CA77), u(0xC2B2_AE3D));
            if p.length() > 1.0 {
                continue;
            }
            let p = 2.0 * p + 5.0 * Vec3::Y;
            let n = m.positions.len() as u32;
            for d in [Vec3::ZERO, vec3(0.1, 0.0, 0.05), vec3(0.0, 0.1, 0.05)] {
                m.positions.push((p + d).to_array());
                m.colors.push([1.0; 4]);
            }
            m.indices.extend([n, n + 1, n + 2]);
        }
        m
    }

    #[test]
    fn the_heart_of_a_crown_is_darker_than_its_top() {
        let mut plant = Plant {
            category: Category::Trees,
            file: "chene".into(),
            height: 7.0,
            radius: 2.0,
            lods: vec![vec![(0, ball())], vec![(0, ball())]],
        };
        shade(&mut plant, &[true]);
        let mesh = &plant.lods[0][0].1;
        let mean = |keep: &dyn Fn(Vec3) -> bool| {
            let all = mesh.positions.iter().zip(&mesh.colors);
            let kept: Vec<f32> =
                all.filter(|(p, _)| keep(Vec3::from(**p))).map(|(_, c)| c[1]).collect();
            kept.iter().sum::<f32>() / kept.len() as f32
        };
        let top = mean(&|p| p.y > 6.3);
        let heart = mean(&|p| p.distance(5.0 * Vec3::Y) < 0.7);
        let bottom = mean(&|p| p.y < 3.7);
        assert!(top > 0.85 && heart < 0.84 && bottom < 0.9 && heart > CORE, "{top} {heart} {bottom}");
        assert!(mesh.colors.iter().all(|c| c[3] == 1.0 && (CORE..=1.0).contains(&c[0])));
        // Niveaux de détail d'accord entre eux.
        assert_eq!(mesh.colors, plant.lods[1][0].1.colors);
    }

    #[test]
    fn leaves_are_graded_towards_green() {
        // Moyennes relevées dans les fichiers : toutes finissent vertes et sombres.
        for (mean, category, file) in [
            (vec3(0.161, 0.236, 0.039), Category::Trees, "broadleaf_ash"),
            (vec3(0.125, 0.178, 0.049), Category::Trees, "conifer_fir"),
            (vec3(0.232, 0.254, 0.093), Category::Bushes, "bush_round"),
            (vec3(0.245, 0.166, 0.084), Category::Bushes, "bush_low"),
        ] {
            let c = mean * grade(mean, category, file);
            assert!(c.y > c.x * 1.1 && c.y > c.z * 1.5 && c.y < 0.18, "{file} {c}");
        }
    }
}
