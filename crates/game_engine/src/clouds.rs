//! Ombre des nuages : un masque répété, projeté par le soleil, qui dérive avec le vent.

use crate::menu::Paused;
use crate::scene::Sun;
use crate::stage::Frozen;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::light::DirectionalLightTexture;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use track_core::SunPreset;

/// Côté du motif, perpendiculairement aux rayons (m).
const TILE: f32 = 1500.0;
const SIDE: u32 = 512;
/// Part du soleil qui traverse le cœur d'un nuage.
const THROUGH: f32 = 0.24;
/// Vent en altitude (m/s).
const WIND: Vec3 = Vec3::new(8.0, 0.0, 4.5);

/// Le même masque côté processeur : dit si la voiture est sous un nuage.
#[derive(Resource)]
pub struct CloudMask(Vec<f32>);

impl CloudMask {
    /// Part du soleil qui atteint `p`, selon la projection que fait Bevy du motif.
    pub fn at(&self, sun: &Transform, p: Vec3) -> f32 {
        let local = (sun.rotation.inverse() * (p - sun.translation) / sun.scale).xy();
        let uv = local * vec2(-0.5, 0.5) + 0.5;
        let c = ((uv - uv.floor()) * SIDE as f32).as_uvec2().min(UVec2::splat(SIDE - 1));
        self.0[(c.y * SIDE + c.x) as usize]
    }
}

pub struct CloudsPlugin;

impl Plugin for CloudsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, drift);
    }
}

fn drift(
    time: Res<Time>,
    frozen: Res<Frozen>,
    paused: Res<Paused>,
    mut suns: Query<&mut Transform, (With<Sun>, With<DirectionalLightTexture>)>,
) {
    if frozen.0 || paused.0 {
        return;
    }
    for mut sun in &mut suns {
        sun.translation += WIND * time.delta_secs();
    }
}

/// Part du soleil transmise, de `THROUGH` à 1, sur un carré qui se répète sans couture.
fn mask(seed: u64) -> Vec<f32> {
    let hash = |x: i32, y: i32, octave: u32| {
        let mut h = (x as u64) << 32 ^ (y as u64) << 8 ^ octave as u64 ^ seed;
        h = (h ^ h >> 31).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h = (h ^ h >> 29).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        (h >> 40) as f32 / (1u32 << 24) as f32
    };
    let noise = |p: Vec2, octave: u32| {
        let period = 4 << octave;
        let p = p * period as f32;
        let cell = p.floor().as_ivec2();
        let f = p - p.floor();
        let f = f * f * (3.0 - 2.0 * f);
        let at = |i: i32, j: i32| {
            let c = (cell + ivec2(i, j)).rem_euclid(IVec2::splat(period));
            hash(c.x, c.y, octave)
        };
        at(0, 0).lerp(at(1, 0), f.x).lerp(at(0, 1).lerp(at(1, 1), f.x), f.y)
    };
    (0..SIDE * SIDE)
        .map(|i| {
            let p = (uvec2(i % SIDE, i / SIDE).as_vec2() + 0.5) / SIDE as f32;
            let sum: f32 = (0..6).map(|o| noise(p, o) * 0.5f32.powi(o as i32 + 1)).sum();
            // Bord flou : à cette distance, le soleil n'est plus un point.
            let t = ((sum / 0.984 - 0.50) / 0.13).clamp(0.0, 1.0);
            1.0 - (1.0 - THROUGH) * t * t * (3.0 - 2.0 * t)
        })
        .collect()
}

/// Masque et position du soleil qui laisse le départ `start` en pleine lumière. Rien par
/// temps couvert : tout le ciel fait déjà écran.
pub fn cast(
    preset: SunPreset,
    seed: u64,
    start: Vec3,
    sun: &mut Transform,
    images: &mut Assets<Image>,
) -> Option<(DirectionalLightTexture, CloudMask)> {
    if preset == SunPreset::Overcast {
        return None;
    }
    let light = mask(seed);
    // Milieu de la plus claire des zones, sur une grille grossière.
    let block = SIDE / 16;
    let mean = |b: u32| -> f32 {
        let (x, y) = (b % 16 * block, b / 16 * block);
        (0..block * block).map(|k| light[((y + k / block) * SIDE + x + k % block) as usize]).sum()
    };
    let best = (0..256).max_by(|a, b| mean(*a).total_cmp(&mean(*b))).unwrap_or(0);
    let uv = (uvec2(best % 16, best / 16).as_vec2() + 0.5) / 16.0;
    // Inverse de la projection de Bevy : uv = local × (−½, ½) + ½.
    let local = (uv - 0.5) * vec2(-2.0, 2.0);
    sun.scale = Vec3::splat(0.5 * TILE);
    sun.translation = start - sun.rotation * (local.extend(0.0) * 0.5 * TILE);

    let mut image = Image::new(
        Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        light.iter().map(|v| (v * 255.0).round() as u8).collect(),
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    let texture = DirectionalLightTexture { image: images.add(image), tiled: true };
    Some((texture, CloudMask(light)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clouds_leave_sun_and_shade_without_seams() {
        let light = mask(7);
        let shaded = light.iter().filter(|v| **v < 0.5).count() as f32 / light.len() as f32;
        assert!((0.12..0.55).contains(&shaded), "part à l'ombre : {shaded}");
        let n = SIDE as usize;
        for k in 0..n {
            assert!((light[k * n] - light[k * n + n - 1]).abs() < 0.15, "couture verticale");
            assert!((light[k] - light[(n - 1) * n + k]).abs() < 0.15, "couture horizontale");
        }
    }
}
