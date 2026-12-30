#![allow(dead_code)] // Conservé pour une future intégration PBR/multi-essences.

//! Matériau Bevy et utilitaires pour les imposteurs octaédriques billboardés (`TreeFar`).

use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::image::ImageSampler;
use bevy::pbr::{Material, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;
use world_gen::MeshData;

#[derive(Debug, Clone, Copy, ShaderType)]
pub struct ImpostorParams {
    /// `x` = taille de la grille octaédrique, `y` = seuil alpha, `z` = contre-jour solaire.
    pub grid_and_cutoff: Vec4,
}

impl Default for ImpostorParams {
    fn default() -> Self {
        Self { grid_and_cutoff: vec4(world_gen::trees::OCTA_GRID as f32, 0.5, 0.28, 0.0) }
    }
}

/// Matériau d'un imposteur d'arbre distant échantillonnant deux atlas octaédriques.
#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct ImpostorMaterial {
    #[uniform(0)]
    pub params: ImpostorParams,
    #[texture(1)]
    #[sampler(2)]
    pub atlas: Handle<Image>,
    #[texture(3)]
    #[sampler(4)]
    pub normals: Handle<Image>,
}

impl Material for ImpostorMaterial {
    fn vertex_shader() -> ShaderRef {
        "embedded://game_engine/impostor.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/impostor.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(self.params.grid_and_cutoff.y)
    }
}

pub struct ImpostorPlugin;

impl Plugin for ImpostorPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "impostor.wesl");
        app.add_plugins(MaterialPlugin::<ImpostorMaterial>::default());
    }
}

/// Ajoute un seul quad (2 triangles) encodé pour le billboard octaédrique GPU.
/// Tous les sommets portent le pied de l'arbre ; `color.rg` porte `(demi-largeur, hauteur)`.
pub fn push_billboard(out: &mut MeshData, rel_base: [f32; 3], half_w: f32, height: f32) {
    let base = out.positions.len() as u32;
    let c = [half_w, height, 1.0, 1.0];
    for uv in [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
        out.positions.push(rel_base);
        out.normals.push([0.0, 1.0, 0.0]);
        out.uvs.push(uv);
        out.colors.push(c);
    }
    out.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Cuit la paire d'images GPU `(albedo, normal)` de l'atlas octaédrique hémisphérique.
pub fn bake_images(seed: u64, size: u32) -> (Image, Image) {
    let baked = world_gen::trees::bake_octahedral_with_normals(0, size, seed);
    let extent = Extent3d { width: baked.size, height: baked.size, depth_or_array_layers: 1 };
    let mut albedo = Image::new(
        extent,
        TextureDimension::D2,
        baked.albedo.albedo,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    albedo.sampler = ImageSampler::linear();
    let mut normal = Image::new(
        extent,
        TextureDimension::D2,
        baked.normal,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    normal.sampler = ImageSampler::linear();
    (albedo, normal)
}
