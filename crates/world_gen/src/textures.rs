//! Synthèse de textures PBR raccordables, en mémoire.

use crate::MaterialId;

/// Trois images RGBA8 carrées de côté `size`, raccordables sur les deux axes.
#[derive(Debug, Clone)]
pub struct PbrTextures {
    pub size: u32,
    /// sRGB ; alpha = découpe pour les feuillages, 255 sinon.
    pub albedo: Vec<u8>,
    /// Espace tangent, linéaire, convention glTF/OpenGL (Y vers le haut).
    pub normal: Vec<u8>,
    /// Linéaire, convention glTF : R = occlusion, G = rugosité, B = métallicité.
    pub orm: Vec<u8>,
}

/// Déterministe. `size` doit être une puissance de deux (16 à 2048).
pub fn synthesize(material: MaterialId, size: u32, seed: u64) -> PbrTextures {
    let _ = (material, size, seed);
    todo!("implémenté par le lot world_gen")
}
