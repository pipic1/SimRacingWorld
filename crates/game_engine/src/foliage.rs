//! Matériaux de feuillage : découpe adoucie, lumière transmise et balancement au vent.

use crate::Quality;
use crate::impostor::ImpostorMaterial;
use crate::leaf::LeafMaterial;
use crate::rock::RockMaterial;
use crate::tarmac::TarmacMaterial;
use bevy::asset::embedded_asset;
use bevy::ecs::system::EntityCommands;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use world_gen::MaterialId;

pub type FoliageMaterial = ExtendedMaterial<StandardMaterial, Wind>;

#[derive(Debug, Clone, Copy, Default, ShaderType)]
pub struct LeafParams {
    /// Feuilles par planche (largeur, hauteur), inclinaison, contre-jour.
    pub leaf: Vec4,
}

/// Balance les sommets au vent et éclaire chaque feuille à part.
#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct Wind {
    #[uniform(100)]
    pub params: LeafParams,
}

impl MaterialExtension for Wind {
    fn vertex_shader() -> ShaderRef {
        "embedded://game_engine/foliage.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/foliage_light.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://game_engine/foliage_prepass.wesl".into()
    }
}

pub struct FoliagePlugin;

impl Plugin for FoliagePlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "foliage.wesl");
        embedded_asset!(app, "foliage_light.wesl");
        embedded_asset!(app, "foliage_prepass.wesl");
        app.add_plugins(MaterialPlugin::<FoliageMaterial>::default());
    }
}

/// Matériau d'un maillage du monde, avec ou sans vent.
#[derive(Clone)]
pub enum Skin {
    Plain(Handle<StandardMaterial>),
    Windy(Handle<FoliageMaterial>),
    Leaf(Handle<LeafMaterial>),
    Tarmac(Handle<TarmacMaterial>),
    Rock(Handle<RockMaterial>),
    #[allow(dead_code)]
    Impostor(Handle<ImpostorMaterial>),
}

impl Skin {
    pub fn dress(&self, entity: &mut EntityCommands) {
        match self {
            Self::Plain(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Windy(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Leaf(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Tarmac(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Rock(m) => entity.insert(MeshMaterial3d(m.clone())),
            Self::Impostor(m) => entity.insert(MeshMaterial3d(m.clone())),
        };
    }
}

pub fn skin(
    id: MaterialId,
    mut m: StandardMaterial,
    quality: Quality,
    standard: &mut Assets<StandardMaterial>,
    windy: &mut Assets<FoliageMaterial>,
) -> (Skin, Skin) {
    if !id.is_foliage() {
        let plain = Skin::Plain(standard.add(m));
        return (plain.clone(), plain);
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
    let plain = Skin::Plain(standard.add(m.clone()));
    if !low {
        // Lumière qui traverse les feuilles à contre-jour.
        m.diffuse_transmission = if id == MaterialId::TreeFar { 0.12 } else { 0.18 };
    }
    let k = if id == MaterialId::TreeFar { 1.12 } else { 1.22 };
    m.base_color = Color::linear_rgb(k, k, k);
    let leaf = match id {
        MaterialId::Leaves => vec4(44.0, 44.0, 0.95, 2.2),
        MaterialId::Needles => vec4(60.0, 30.0, 0.55, 1.4),
        // Brins : une case par tige, sans coupure dans la hauteur.
        _ => vec4(70.0, 2.0, 0.35, 1.8),
    };
    if low || id == MaterialId::TreeFar {
        let p = Skin::Plain(standard.add(m));
        (p.clone(), p)
    } else {
        let near = Skin::Windy(
            windy.add(FoliageMaterial { base: m, extension: Wind { params: LeafParams { leaf } } }),
        );
        // LOD ≥ 1 : pas de balancement au vent ni de bruit par feuille (coût ALU/ombres réduit).
        (near, plain)
    }
}
