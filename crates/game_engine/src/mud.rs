//! Boue sur la carrosserie : quatre zones qui s'encrassent séparément (voir `mud.wesl`).

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

pub type MudMaterial = ExtendedMaterial<StandardMaterial, MudCoat>;

#[derive(Debug, Clone, Copy, Default, ShaderType, Reflect)]
pub struct MudParams {
    /// Encrassement de 0 à 1 : avant, arrière, flancs, hayon.
    pub levels: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct MudCoat {
    #[uniform(100)]
    pub params: MudParams,
}

impl MaterialExtension for MudCoat {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/mud.wesl".into()
    }
}

pub struct MudPlugin;

impl Plugin for MudPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "mud.wesl");
        app.add_plugins(MaterialPlugin::<MudMaterial>::default());
    }
}
