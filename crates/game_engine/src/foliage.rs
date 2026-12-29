//! Matériaux de feuillage : découpe adoucie, lumière transmise et balancement au vent.

use crate::Quality;
use crate::tarmac::TarmacMaterial;
use bevy::asset::embedded_asset;
use bevy::ecs::system::EntityCommands;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use world_gen::MaterialId;

pub type FoliageMaterial = ExtendedMaterial<StandardMaterial, Wind>;

/// Déforme les sommets selon l'heure ; sans réglage, tout est dans le shader.
#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct Wind {}

impl MaterialExtension for Wind {
    fn vertex_shader() -> ShaderRef {
        "embedded://game_engine/foliage.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://game_engine/foliage_prepass.wesl".into()
    }
}

pub struct FoliagePlugin;

impl Plugin for FoliagePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "foliage.wesl");
        embedded_asset!(app, "foliage_prepass.wesl");
        app.add_plugins(MaterialPlugin::<FoliageMaterial>::default());
    }
}

/// Matériau d'un maillage du monde, avec ou sans vent.
#[derive(Clone)]
pub enum Skin {
    Plain(Handle<StandardMaterial>),
    Windy(Handle<FoliageMaterial>),
    Tarmac(Handle<TarmacMaterial>),
}

impl Skin {
    pub fn dress(&self, entity: &mut EntityCommands) {
        match self {
            Self::Plain(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Windy(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Tarmac(m) => entity.insert(MeshMaterial3d(m.clone())),
        };
    }
}

pub fn skin(
    id: MaterialId,
    mut m: StandardMaterial,
    quality: Quality,
    standard: &mut Assets<StandardMaterial>,
    windy: &mut Assets<FoliageMaterial>,
) -> Skin {
    if !id.is_foliage() {
        return Skin::Plain(standard.add(m));
    }
    let low = quality == Quality::Low;
    // Découpe franche : l'anticrénelage temporel adoucit les bords.
    m.alpha_mode = AlphaMode::Mask(0.5);
    m.cull_mode = None;
    // Les normales arrondies valent pour les deux faces d'une carte : les retourner au
    // dos plongerait la moitié du houppier dans le noir.
    m.double_sided = false;
    m.metallic = 0.0;
    m.reflectance = 0.2;
    if !low {
        // Lumière qui traverse les feuilles à contre-jour.
        m.diffuse_transmission = if id == MaterialId::TreeFar { 0.12 } else { 0.18 };
    }
    let k = if id == MaterialId::TreeFar { 1.12 } else { 1.22 };
    m.base_color = Color::linear_rgb(k, k, k);
    if low || id == MaterialId::TreeFar {
        Skin::Plain(standard.add(m))
    } else {
        Skin::Windy(windy.add(FoliageMaterial { base: m, extension: Wind {} }))
    }
}
