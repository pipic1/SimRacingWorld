//! Asphalte : bandes de gomme, poussière des bords, humidité et grain proche, ajoutés au
//! pixel à la matière (voir `tarmac.wesl`).

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use track_core::{SunPreset, TrackProject};

pub type TarmacMaterial = ExtendedMaterial<StandardMaterial, Tarmac>;

#[derive(Debug, Clone, Copy, ShaderType, Reflect)]
pub struct TarmacParams {
    /// Demi-largeur de la spéciale (m), humidité de 0 à 1 ; le reste est libre.
    pub road: Vec4,
    /// Emprise de la carte du ciel visible : coin, puis inverse de l'étendue.
    pub open: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct Tarmac {
    #[uniform(100)]
    pub params: TarmacParams,
    /// Part du ciel visible (voir `openness.rs`).
    #[texture(101)]
    #[sampler(102)]
    pub open_sky: Option<Handle<Image>>,
}

impl Default for Tarmac {
    fn default() -> Self {
        let params = TarmacParams { road: vec4(3.0, 0.1, 0.0, 0.0), open: Vec4::ZERO };
        Self { params, open_sky: None }
    }
}

impl MaterialExtension for Tarmac {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/tarmac.wesl".into()
    }
}

/// Réglages tirés du projet : largeur moyenne et temps qu'il fait.
pub fn params(
    project: &TrackProject,
    widths: impl ExactSizeIterator<Item = f32>,
    open: Vec4,
) -> TarmacParams {
    let count = widths.len().max(1) as f32;
    let half = 0.5 * widths.sum::<f32>() / count;
    let biome = &project.biome;
    let damp = if biome.sun == SunPreset::Overcast { 0.28 } else { 0.0 };
    let wet = (damp + (biome.fog - 0.35).max(0.0) * 0.85).clamp(0.0, 1.0);
    TarmacParams { road: vec4(half, wet, 0.0, 0.0), open }
}

pub struct TarmacPlugin;

impl Plugin for TarmacPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "tarmac.wesl");
        app.add_plugins(MaterialPlugin::<TarmacMaterial>::default());
    }
}
