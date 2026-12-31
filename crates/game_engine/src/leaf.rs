//! Matière des feuillages modelés : PBR de Bevy, teinte propre à chaque plante, lumière
//! transmise à contre-jour et vent léger.

use bevy::asset::embedded_asset;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

pub type LeafMaterial = ExtendedMaterial<StandardMaterial, LeafCoat>;

#[derive(Debug, Clone, Copy, Default, ShaderType)]
pub struct LeafParams {
    /// Hauteur où le vent agit pleinement (m), force du vent, teinte par plante (0 si elle est
    /// déjà dans les sommets), côté de la texture (texels).
    pub wind: Vec4,
    /// Teinte et force de la lumière transmise.
    pub glow: Vec4,
    /// Teinte saisonnière issue de la photo satellite (rgb) et poids (w).
    pub season: Vec4,
}

#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
pub struct LeafCoat {
    #[uniform(100)]
    pub params: LeafParams,
}

impl MaterialExtension for LeafCoat {
    fn vertex_shader() -> ShaderRef {
        "embedded://game_engine/leaf.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/leaf_light.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "embedded://game_engine/leaf_prepass.wesl".into()
    }
}

pub struct LeafPlugin;

impl Plugin for LeafPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "leaf.wesl");
        embedded_asset!(app, "leaf_light.wesl");
        embedded_asset!(app, "leaf_prepass.wesl");
        app.add_plugins(MaterialPlugin::<LeafMaterial>::default());
    }
}

/// Teinte d'une plante d'après sa position : ±10 % de clarté, et du vert vers le jaune. Même
/// calcul que `plant_tint` de `leaf_light.wesl` : rien ne change quand une plante passe de
/// l'instance au maillage fusionné.
pub fn plant_tint(x: f32, z: f32) -> [f32; 3] {
    let mut h = x.to_bits().wrapping_mul(0x9E37_79B1) ^ z.to_bits().wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    let u = ((h >> 8) & 0xFFFF) as f32 / 65535.0;
    h = (h ^ (h >> 13)).wrapping_mul(0x297A_2D39);
    let v = ((h >> 8) & 0xFFFF) as f32 / 65535.0;
    let light = 0.9 + 0.2 * u;
    let warm = 0.2 * (v - 0.5);
    [light * (1.0 + warm), light, light * (1.0 - warm)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_stays_within_ten_percent_and_varies() {
        let all: Vec<_> =
            (0..500).map(|i| plant_tint(3.7 * i as f32 - 400.0, 1.3 * i as f32)).collect();
        assert!(all.iter().all(|t| (0.9..=1.1).contains(&t[1])));
        let mean = all.iter().map(|t| t[1]).sum::<f32>() / 500.0;
        assert!((mean - 1.0).abs() < 0.02, "{mean}");
        assert!(all.iter().any(|t| t[1] < 0.93) && all.iter().any(|t| t[1] > 1.07));
    }
}
