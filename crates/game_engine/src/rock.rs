//! Matériau Bevy pour rochers modulaires kitbashés (`rock.wesl`).
//!
//! Projection triplanaire en espace monde + mousse/neige automatique selon la normale +
//! AO de contact sur les dessous pour fondre chaque bloc dans le talus.

#![allow(dead_code)] // Prêt à être branché sur les blocs modulaires de `world_gen::rocks`.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

pub type RockMaterial = ExtendedMaterial<StandardMaterial, TriplanarRock>;

#[derive(Debug, Clone, Copy, ShaderType)]
pub struct TriplanarRockParams {
    /// `x` = `1.0 / tile_m`, `y` = mousse [0..1], `z` = neige [0..1], `w` = AO de base [0..1].
    pub scale_and_weather: Vec4,
    pub moss_color: Vec4,
    pub snow_color: Vec4,
}

impl Default for TriplanarRockParams {
    fn default() -> Self {
        Self {
            scale_and_weather: vec4(0.25, 0.55, 0.0, 0.42),
            moss_color: vec4(0.11, 0.16, 0.06, 0.92),
            snow_color: vec4(0.84, 0.87, 0.92, 0.72),
        }
    }
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct TriplanarRock {
    #[uniform(100)]
    pub params: TriplanarRockParams,
    #[texture(101)]
    #[sampler(102)]
    pub albedo: Handle<Image>,
}

impl MaterialExtension for TriplanarRock {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/rock.wesl".into()
    }
}

pub struct RockPlugin;

impl Plugin for RockPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "rock.wesl");
        app.add_plugins(MaterialPlugin::<RockMaterial>::default());
    }
}

/// Construit un matériau roche adapté au biome (neige alpine en altitude, mousse en forêt).
pub fn material(
    albedo: Handle<Image>,
    tile_meters: f32,
    moss: f32,
    snow: f32,
) -> RockMaterial {
    ExtendedMaterial {
        base: StandardMaterial {
            perceptual_roughness: 0.92,
            metallic: 0.0,
            reflectance: 0.08,
            ..default()
        },
        extension: TriplanarRock {
            params: TriplanarRockParams {
                scale_and_weather: vec4(1.0 / tile_meters.max(0.5), moss, snow, 0.42),
                ..default()
            },
            albedo,
        },
    }
}
