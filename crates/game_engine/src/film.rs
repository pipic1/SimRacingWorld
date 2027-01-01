//! Vignette, grain de pellicule et éblouissement du soleil, sur l'image finale (l'interface reste
//! nette). Le `Bloom` de Bevy ne peut pas éblouir : il écrase exprès les très petites sources.

use crate::camera::GameCamera;
use crate::exposure::Daylight;
use bevy::anti_alias::contrast_adaptive_sharpening::cas;
use bevy::asset::embedded_asset;
use bevy::core_pipeline::Core3dSystems;
use bevy::core_pipeline::fullscreen_material::{FullscreenMaterial, FullscreenMaterialPlugin};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::ecs::schedule::ScheduleConfigs;
use bevy::ecs::system::BoxedSystem;
use bevy::prelude::*;
use bevy::render::RenderApp;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::render_resource::ShaderType;
use bevy::shader::ShaderRef;

#[derive(Component, ExtractComponent, Clone, Copy, ShaderType, Default)]
#[extract_app(RenderApp)]
pub struct Film {
    /// Vignette, grain, graine du grain ; le quatrième est libre.
    pub look: Vec4,
    /// Place du soleil à l'image (0 à 1), rayon de son disque en hauteurs d'image, force.
    pub sun: Vec4,
    /// Teinte de l'éblouissement.
    pub glare: Vec4,
}

impl Film {
    pub fn subtle() -> Self {
        Self { look: vec4(0.2, 0.035, 0.0, 0.0), ..default() }
    }
}

impl FullscreenMaterial for Film {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/film.wesl".into()
    }

    /// Après le renforcement du piqué, qui accentuerait le grain.
    fn schedule_configs(system: ScheduleConfigs<BoxedSystem>) -> ScheduleConfigs<BoxedSystem> {
        system.in_set(Core3dSystems::PostProcess).after(tonemapping).after(cas)
    }
}

/// Le grain change à chaque image.
fn roll(time: Res<Time>, mut films: Query<&mut Film>) {
    for mut film in &mut films {
        film.look.z = time.elapsed_secs().fract() * 61.0;
    }
}

/// Suit le soleil à l'image. Après la caméra, pour ne pas traîner d'une image.
fn aim(
    daylight: Option<Res<Daylight>>,
    camera: Single<(&Transform, &Projection, &mut Film), With<GameCamera>>,
) {
    let (view, projection, mut film) = camera.into_inner();
    let (Some(day), Projection::Perspective(lens)) = (daylight, projection) else { return };
    let way = view.rotation.inverse() * day.way;
    let half = (0.5 * lens.fov).tan();
    let place = vec2(way.x / lens.aspect_ratio, -way.y) / (-way.z).max(1e-3) / half;
    // Hors du cadre ou sur son bord, l'éblouissement s'éteint en douceur.
    let inside = ((1.0 - place.abs().max_element()) / 0.08).clamp(0.0, 1.0);
    let force = if way.z < 0.0 { inside * day.glare } else { 0.0 };
    film.sun = (0.5 + 0.5 * place).extend(DISK / half).extend(force);
    film.glare = day.tint.extend(0.0);
}

/// Demi-tangente du rayon du disque dessiné par `sky.rs` (0,35°).
const DISK: f32 = 0.0031;

pub struct FilmPlugin;

impl Plugin for FilmPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "film.wesl");
        app.add_plugins(FullscreenMaterialPlugin::<Film>::default())
            .add_systems(Update, roll)
            .add_systems(PostUpdate, aim);
    }
}
