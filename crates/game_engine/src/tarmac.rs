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
    /// x = demi-largeur (m), y = humidité [0..1], z = largeur bande accotement gravier (fraction),
    /// w = intensité du bruit de bord.
    pub road: Vec4,
    /// Emprise de la carte du ciel visible : coin, puis inverse de l'étendue.
    pub open: Vec4,
    /// x = usure des lignes blanches [0..1], y = rugosité accotement gravier,
    /// z = netteté du height-blending (plus petit = découpe plus crénelée),
    /// w = débordement terre/gravier dans les cordes de virage.
    pub edge: Vec4,
    /// Vieil enrobé : x = demi-largeur des joints ouverts (m), y = part des tronçons de 13 m
    /// fendus en travers, z = part de la couleur brune d'origine gardée, w = éclaircissement.
    pub aged: Vec4,
}

/// `aged` pour une usure de 0 (chaussée refaite, noire et fermée) à 1.
fn aged(wear: f32) -> Vec4 {
    vec4(0.005 + 0.006 * wear, 0.08 + 0.34 * wear, 0.35, 1.15 + 0.50 * wear)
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
        let params = TarmacParams {
            road: vec4(3.0, 0.1, 0.22, 0.16),
            open: Vec4::ZERO,
            edge: vec4(0.55, 0.93, 0.12, 0.26),
            aged: aged(0.5),
        };
        Self { params, open_sky: None }
    }
}

impl MaterialExtension for Tarmac {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/tarmac.wesl".into()
    }
}

/// Réglages tirés du projet : largeur moyenne, temps qu'il fait et usure de la route.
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
    let wear = biome.road_wear.clamp(0.0, 1.0);
    let shoulder_band = 0.10 + 0.05 * wear;
    let edge_noise = 0.10 + 0.05 * wear;
    let line_wear = (0.35 + 0.60 * wear).clamp(0.20, 0.95);
    TarmacParams {
        road: vec4(half, wet, shoulder_band, edge_noise),
        open,
        edge: vec4(line_wear, 0.93, 0.11, 0.28),
        aged: aged(wear),
    }
}

pub struct TarmacPlugin;

impl Plugin for TarmacPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "tarmac.wesl");
        app.add_plugins(MaterialPlugin::<TarmacMaterial>::default());
    }
}
