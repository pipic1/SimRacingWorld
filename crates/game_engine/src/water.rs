//! Eau vivante : ondulations animées en espace monde, reflets Fresnel du ciel et filets d'écume.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

pub type WaterMaterial = ExtendedMaterial<StandardMaterial, WaterCoat>;

#[derive(Debug, Clone, Copy, ShaderType)]
pub struct WaterParams {
    /// Couleur profonde (rgb) et rugosité de base (a).
    pub deep: Vec4,
    /// Couleur de surface / ciel reflété (rgb) et vitesse du courant (a).
    pub sky: Vec4,
}

impl Default for WaterParams {
    fn default() -> Self {
        Self {
            deep: Vec4::new(0.035, 0.085, 0.095, 0.14),
            sky: Vec4::new(0.42, 0.58, 0.78, 0.65),
        }
    }
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct WaterCoat {
    #[uniform(100)]
    pub params: WaterParams,
}

impl MaterialExtension for WaterCoat {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/water.wesl".into()
    }
}

pub struct WaterPlugin;

impl Plugin for WaterPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "water.wesl");
        app.add_plugins(MaterialPlugin::<WaterMaterial>::default());
    }
}
