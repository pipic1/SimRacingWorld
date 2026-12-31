//! Roche des blocs et des falaises (`rock.wesl`).
//!
//! Tout le décor rocheux est un seul modèle étiré et tourné (`world_gen::rocks`). Sa matière est
//! projetée selon les trois axes du monde : le grain garde sa taille quelle que soit celle du
//! bloc, et passe d'un bloc à son voisin sans couture. Mousse et neige se posent sur le dessus.

use crate::assets::TextureSet;
use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use track_core::BiomeSettings;

pub type RockMaterial = ExtendedMaterial<StandardMaterial, RockCoat>;

/// Côté d'une répétition de la roche (m).
const TILE: f32 = 5.0;

#[derive(Debug, Clone, Copy, Default, ShaderType)]
pub struct RockParams {
    /// x = répétitions par mètre, y = part de mousse, z = altitude des neiges (m), w = force du
    /// relief.
    pub coat: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone)]
pub struct RockCoat {
    #[uniform(100)]
    pub params: RockParams,
    #[texture(101)]
    #[sampler(102)]
    pub albedo: Handle<Image>,
    /// Occlusion et rugosité.
    #[texture(103)]
    pub matter: Handle<Image>,
    #[texture(104)]
    pub normal: Option<Handle<Image>>,
}

impl MaterialExtension for RockCoat {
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

pub fn material(set: TextureSet, images: &mut Assets<Image>) -> RockMaterial {
    RockMaterial {
        base: StandardMaterial { perceptual_roughness: 1.0, reflectance: 0.08, ..default() },
        extension: RockCoat {
            params: RockParams::default(),
            albedo: images.add(set.albedo),
            matter: images.add(set.orm),
            normal: set.normal.map(|n| images.add(n)),
        },
    }
}

/// Réglages tirés du projet : la mousse suit la végétation et l'humidité du pays.
pub fn params(biome: &BiomeSettings) -> RockParams {
    let lush = biome.undergrowth_density.clamp(0.0, 1.0).sqrt();
    let moss = lush * (1.0 - 0.75 * biome.dryness.clamp(0.0, 1.0));
    RockParams { coat: vec4(1.0 / TILE, moss, biome.snow_line, 1.1) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moss_follows_the_land() {
        let land = |undergrowth_density, dryness| {
            params(&BiomeSettings { undergrowth_density, dryness, ..default() }).coat.y
        };
        assert_eq!(land(0.0, 0.0), 0.0);
        assert!(land(0.8, 0.1) > land(0.8, 0.9));
        assert!((0.0..=1.0).contains(&land(1.0, 0.0)));
    }
}
