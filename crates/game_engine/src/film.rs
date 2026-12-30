//! Vignette et grain de pellicule, très discrets, sur l'image finale (l'interface reste nette).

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
}

impl Film {
    pub fn subtle() -> Self {
        Self { look: vec4(0.2, 0.035, 0.0, 0.0) }
    }
}

impl FullscreenMaterial for Film {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/film.wesl".into()
    }

    fn schedule_configs(system: ScheduleConfigs<BoxedSystem>) -> ScheduleConfigs<BoxedSystem> {
        system.in_set(Core3dSystems::PostProcess).after(tonemapping)
    }
}

/// Le grain change à chaque image.
fn roll(time: Res<Time>, mut films: Query<&mut Film>) {
    for mut film in &mut films {
        film.look.z = time.elapsed_secs().fract() * 61.0;
    }
}

pub struct FilmPlugin;

impl Plugin for FilmPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "film.wesl");
        app.add_plugins(FullscreenMaterialPlugin::<Film>::default()).add_systems(Update, roll);
    }
}
