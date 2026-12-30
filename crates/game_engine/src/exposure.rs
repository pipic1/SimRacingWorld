//! Adaptation de l'exposition : sous une voûte d'arbres ou dans leur ombre, l'image s'éclaircit
//! comme le ferait l'œil ou une caméra, puis revient à la normale en plein champ.

use crate::camera::GameCamera;
use crate::settings::Settings;
use crate::stage::{Frozen, Stage, Tick};
use bevy::prelude::*;
use bevy::render::view::ColorGrading;
use std::sync::Arc;
use track_core::SunPreset;
use world_gen::World;

/// Exposition en plein jour (diaphragmes), et ce que gagne une forêt fermée.
pub const OPEN: f32 = 0.38;
pub const OPEN_AGX: f32 = 0.30;
const DEEP: f32 = 1.25;
/// Maille de la carte et rayon regardé autour de la voiture (m).
const CELL: f32 = 12.0;
const REACH: f32 = 26.0;
/// Temps d'adaptation (s).
const PACE: f32 = 1.4;

/// Ombre des arbres sur la voiture, adoucie dans le temps : 0 en plein ciel, 1 en forêt fermée.
#[derive(Resource, Default)]
pub struct Shade(pub f32);

/// Part du ciel fermée par les houppiers, par maille.
#[derive(Default)]
struct Canopy {
    world: usize,
    min: Vec2,
    size: UVec2,
    cover: Vec<f32>,
}

impl Canopy {
    fn new(world: &World) -> Self {
        let line = || world.line.samples.iter().map(|s| vec2(s.pos[0], s.pos[2]));
        let min = line().fold(Vec2::MAX, Vec2::min) - 2.0 * REACH;
        let max = line().fold(Vec2::MIN, Vec2::max) + 2.0 * REACH;
        let size = ((max - min) / CELL).ceil().max(Vec2::ONE).as_uvec2() + 1;
        let mut cover = vec![0.0f32; (size.x * size.y) as usize];
        let reach = (REACH / CELL).ceil() as i32;
        for batch in &world.batches {
            let model = &world.archetypes[batch.archetype];
            let points = || {
                let parts = model.lods.last().into_iter().flat_map(|l| &l.parts);
                parts.flat_map(|(_, mesh)| &mesh.positions)
            };
            let height = points().map(|p| p[1]).fold(0.0, f32::max);
            let wide = points().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
            // Les rameaux dépassent ; la masse du houppier tient dans les deux tiers.
            let crown = 0.66 * wide;
            if height < 6.0 || !model.lods.iter().flat_map(|l| &l.parts).any(|p| p.0.is_foliage()) {
                continue;
            }
            for i in &batch.instances {
                let p = (vec2(i.pos[0], i.pos[2]) - min) / CELL;
                let share = (crown * i.scale / REACH).powi(2) * (height * i.scale / 16.0).min(1.5);
                let at = p.round().as_ivec2();
                for y in -reach..=reach {
                    for x in -reach..=reach {
                        let c = at + ivec2(x, y);
                        let inside = c.cmpge(IVec2::ZERO).all() && c.cmplt(size.as_ivec2()).all();
                        if inside && c.as_vec2().distance(p) * CELL < REACH {
                            cover[(c.y as u32 * size.x + c.x as u32) as usize] += share;
                        }
                    }
                }
            }
        }
        Self { world: 0, min, size, cover }
    }

    /// 0 en plein ciel, 1 sous une voûte fermée.
    fn at(&self, p: Vec2) -> f32 {
        let q = ((p - self.min) / CELL).clamp(Vec2::ZERO, self.size.as_vec2() - 1.0);
        let (i, f) = (q.floor(), q.fract());
        let read = |d: Vec2| {
            let c = (i + d).min(self.size.as_vec2() - 1.0).as_uvec2();
            self.cover[(c.y * self.size.x + c.x) as usize]
        };
        let top = read(Vec2::ZERO).lerp(read(Vec2::X), f.x);
        let sum = top.lerp(read(Vec2::Y).lerp(read(Vec2::ONE), f.x), f.y);
        ((sum - 0.25) / 0.75).clamp(0.0, 1.0)
    }
}

/// Ombre portée : couvert rencontré en remontant vers le soleil, à hauteur de houppier.
fn sheltered(canopy: &Canopy, p: Vec2, sun: SunPreset) -> f32 {
    if sun == SunPreset::Overcast {
        return 0.0;
    }
    let (azimuth, height) = sun.sun_angles_deg();
    let azimuth = azimuth.to_radians();
    let way = vec2(azimuth.sin(), -azimuth.cos()) / height.to_radians().tan().max(0.2);
    let along = [4.0, 8.0, 13.0].map(|h| canopy.at(p + way * h));
    (1.6 * along.iter().sum::<f32>() / 3.0).min(1.0)
}

fn adapt(
    time: Res<Time>,
    frozen: Res<Frozen>,
    settings: Res<Settings>,
    stage: Option<Res<Stage>>,
    mut canopy: Local<Canopy>,
    mut shade: ResMut<Shade>,
    mut grading: Single<&mut ColorGrading, With<GameCamera>>,
) {
    let Some(stage) = stage else { return };
    let world = Arc::as_ptr(&stage.world) as usize;
    let fresh = canopy.world != world;
    if fresh {
        *canopy = Canopy { world, ..Canopy::new(&stage.world) };
    }
    let p = stage.car.visual_pos();
    let base = if settings.aces { OPEN } else { OPEN_AGX };
    let step = if fresh || frozen.0 { 1.0 } else { 1.0 - (-time.delta_secs() / PACE).exp() };
    let at = vec2(p.x, p.z);
    let cover = canopy.at(at).max(0.8 * sheltered(&canopy, at, stage.sun));
    shade.0 += (cover - shade.0) * step;
    let next = base + settings.brightness + DEEP * shade.0;
    if (next - grading.global.exposure).abs() > 1e-4 {
        grading.global.exposure = next;
    }
}

pub struct ExposurePlugin;

impl Plugin for ExposurePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Shade>().add_systems(Update, adapt.after(Tick::Show));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forest_is_darker_than_open_country() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let canopy = Canopy::new(&world);
        let along = world.line.samples.iter().map(|s| canopy.at(vec2(s.pos[0], s.pos[2])));
        let (low, high) = along.fold((1.0f32, 0.0f32), |(a, b), v| (a.min(v), b.max(v)));
        assert!(low < 0.1 && high > 0.4, "voûte de {low} à {high}");
    }
}
