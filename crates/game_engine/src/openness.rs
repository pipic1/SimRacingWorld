//! Part du ciel visible depuis le sol, en une carte vue de dessus : arbres, blocs, murs et
//! façades assombrissent la lumière d'ambiance autour d'eux, bien au-delà de ce que
//! l'occlusion d'écran atteint. Lue par le sol et l'asphalte.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use world_gen::{ColliderShape, World};

/// Côté maximal de la carte et finesse visée (m).
const SIDE: f32 = 2048.0;
const CELL: f32 = 0.5;
/// Marge autour de la spéciale (m).
const MARGIN: f32 = 90.0;

pub struct Openness {
    pub image: Image,
    /// Coin nord-ouest, puis inverse de l'étendue.
    pub place: Vec4,
    /// Grille CPU réduite (≤ 128×128) utilisée par l'acoustique temps réel (`audio.rs`).
    pub field: OpennessField,
}

/// Champ CPU compact de l'ouverture du ciel (1.0 = plaine ouverte, 0.22 = forêt/falaise).
#[derive(Resource, Clone)]
pub struct OpennessField {
    place: Vec4,
    size: UVec2,
    samples: Vec<u8>,
}

impl OpennessField {
    pub fn sample(&self, x: f32, z: f32) -> f32 {
        if self.samples.is_empty() || self.size.x == 0 || self.size.y == 0 {
            return 1.0;
        }
        let u = ((x - self.place.x) * self.place.z).clamp(0.0, 0.9999);
        let v = ((z - self.place.y) * self.place.w).clamp(0.0, 0.9999);
        let gx = (u * self.size.x as f32) as usize;
        let gy = (v * self.size.y as f32) as usize;
        self.samples[gy * self.size.x as usize + gx] as f32 / 255.0
    }
}

struct Map {
    min: Vec2,
    cell: f32,
    size: UVec2,
    open: Vec<f32>,
}

impl Map {
    /// Assombrit de `depth` au contact de l'objet, puis de moins en moins jusqu'à `reach`.
    fn cover(&mut self, low: Vec2, high: Vec2, reach: f32, depth: f32, gap: impl Fn(Vec2) -> f32) {
        // Un objet plus fin qu'une case garde la même quantité d'ombre, étalée.
        let wide = reach.max(1.5 * self.cell);
        let depth = depth * (reach / wide);
        let last = self.size.as_vec2() - 1.0;
        let from = ((low - wide - self.min) / self.cell).floor().clamp(Vec2::ZERO, last).as_uvec2();
        let to = ((high + wide - self.min) / self.cell).ceil().clamp(Vec2::ZERO, last).as_uvec2();
        for y in from.y..=to.y {
            for x in from.x..=to.x {
                let p = self.min + (vec2(x as f32, y as f32) + 0.5) * self.cell;
                let t = 1.0 - (gap(p).max(0.0) / wide).min(1.0);
                self.open[(y * self.size.x + x) as usize] *= 1.0 - depth * t * t;
            }
        }
    }
}

/// `bounced` : la lumière indirecte tient déjà compte des grands obstacles (`bounce.rs`), la
/// carte ne garde que l'ombre serrée à leur pied.
pub fn bake(world: &World, bounced: bool) -> Openness {
    let share = if bounced { 0.5 } else { 1.0 };
    let at = |p: [f32; 3]| vec2(p[0], p[2]);
    let samples = || world.line.samples.iter().map(|s| at(s.pos));
    let min = samples().fold(Vec2::MAX, Vec2::min) - MARGIN;
    let max = samples().fold(Vec2::MIN, Vec2::max) + MARGIN;
    let extent = max - min;
    let cell = (extent.max_element() / SIDE).max(CELL);
    let size = (extent / cell).ceil().as_uvec2().max(UVec2::ONE);
    let mut map = Map { min, cell, size, open: vec![1.0; (size.x * size.y) as usize] };

    // Emprise au sol et hauteur de chaque modèle.
    let shapes: Vec<(f32, f32)> = world
        .archetypes
        .iter()
        .map(|a| {
            let points = || {
                let parts = a.lods.first().into_iter().flat_map(|l| &l.parts);
                parts.flat_map(|(_, mesh)| &mesh.positions)
            };
            let height = points().map(|p| p[1]).fold(0.0, f32::max);
            let radius = points().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
            (radius, height)
        })
        .collect();
    for batch in &world.batches {
        let (radius, height) = shapes[batch.archetype];
        // Herbes et cailloux : l'occlusion d'écran suffit.
        if height < 0.5 {
            continue;
        }
        for i in &batch.instances {
            let (r, h, p) = (radius * i.scale, height * i.scale, at(i.pos));
            // Un arbre laisse passer du jour sous sa couronne ; un bloc bouche tout son côté.
            let (foot, reach, depth) = if h > 3.0 {
                (0.35 * r, 0.65 * r + 0.10 * h, 0.42)
            } else {
                (0.6 * r, 0.4 * r + 0.55 * h, 0.40 * h.min(1.0))
            };
            map.cover(p, p, reach + foot, share * depth, |q| q.distance(p) - foot);
        }
    }
    for c in &world.colliders {
        let ColliderShape::Capsule { a, b, radius } = c.shape else { continue };
        let height = c.y[1] - c.y[0];
        // Glissières et clôtures laissent voir le ciel.
        if height < 1.4 || c.softness > 0.0 {
            continue;
        }
        let (a, b) = (Vec2::from(a), Vec2::from(b));
        let along = b - a;
        let reach = (0.8 * height).min(5.0);
        map.cover(a.min(b), a.max(b), reach, share * 0.42, |q| {
            let t = ((q - a).dot(along) / along.length_squared().max(1e-6)).clamp(0.0, 1.0);
            q.distance(a + along * t) - radius
        });
    }

    // Avec les volumes d'irradiance actifs (`bounced`), l'ombre de voûte est déjà calculée :
    // on garde un plancher plus haut pour ne pas cumuler deux assombrissements sous les arbres.
    let floor = if bounced { 0.48 } else { 0.24 };
    let data: Vec<u8> = map.open.iter().map(|v| (v.max(floor) * 255.0).round() as u8).collect();
    // Sous-échantillonnage ≤ 128×128 pour les requêtes audio O(1) (≤ 16 KiB).
    let ds = UVec2::new(size.x.min(128), size.y.min(128));
    let mut samples = Vec::with_capacity((ds.x * ds.y) as usize);
    for dy in 0..ds.y {
        let sy = ((dy as usize * size.y as usize) / ds.y as usize).min(size.y as usize - 1);
        for dx in 0..ds.x {
            let sx = ((dx as usize * size.x as usize) / ds.x as usize).min(size.x as usize - 1);
            samples.push(data[sy * size.x as usize + sx]);
        }
    }
    let mut image = Image::new(
        Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    let span = size.as_vec2() * cell;
    let place = vec4(min.x, min.y, 1.0 / span.x, 1.0 / span.y);
    Openness { image, place, field: OpennessField { place, size: ds, samples } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trees_darken_the_ground_but_the_road_stays_open() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let map = bake(&world, false);
        let data = map.image.data.as_ref().unwrap();
        let size = map.image.size();
        let read = |x: f32, z: f32| {
            let uv = (vec2(x, z) - map.place.xy()) * map.place.zw() * size.as_vec2();
            let c = uv.as_uvec2().min(size - 1);
            data[(c.y * size.x + c.x) as usize] as f32 / 255.0
        };
        let samples = &world.line.samples;
        let road = samples.iter().map(|s| read(s.pos[0], s.pos[2])).sum::<f32>();
        assert!(road / samples.len() as f32 > 0.85, "chaussée trop sombre");
        assert!(data.iter().any(|v| *v < 150), "rien n'assombrit le sol");
    }
}
