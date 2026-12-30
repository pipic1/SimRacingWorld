//! Matériau de rubalise de rallye rouge et blanche, animée au vent en vertex shader.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

pub type TapeMaterial = ExtendedMaterial<StandardMaterial, TapeWind>;

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct TapeWind {}

impl MaterialExtension for TapeWind {
    fn vertex_shader() -> ShaderRef {
        "embedded://game_engine/tape.wesl".into()
    }
}

pub struct TapePlugin;

impl Plugin for TapePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "tape.wesl");
        app.add_plugins(MaterialPlugin::<TapeMaterial>::default());
    }
}

pub fn material() -> TapeMaterial {
    TapeMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.55,
            metallic: 0.0,
            reflectance: 0.35,
            cull_mode: None,
            double_sided: true,
            ..default()
        },
        extension: TapeWind {},
    }
}
