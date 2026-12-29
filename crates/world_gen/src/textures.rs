//! Synthèse de textures PBR raccordables, en mémoire.

use crate::MaterialId;
use crate::noise::fbm;
use rayon::prelude::*;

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
    let base: [f32; 3] = match material {
        MaterialId::Asphalt => [0.36, 0.36, 0.37],
        MaterialId::Gravel => [0.52, 0.48, 0.43],
        MaterialId::Dirt | MaterialId::Bark => [0.40, 0.32, 0.24],
        MaterialId::Grass | MaterialId::Leaves | MaterialId::GrassBlades => [0.33, 0.42, 0.2],
        MaterialId::Needles => [0.18, 0.28, 0.17],
        MaterialId::Field => [0.55, 0.47, 0.3],
        MaterialId::Rock | MaterialId::DryStone => [0.36, 0.35, 0.34],
        MaterialId::Plaster => [0.76, 0.7, 0.6],
        MaterialId::RoofTile => [0.6, 0.32, 0.22],
        MaterialId::RoofSlate => [0.27, 0.29, 0.32],
        MaterialId::Metal => [0.6, 0.61, 0.62],
        MaterialId::Water => [0.12, 0.2, 0.22],
        MaterialId::WhitePaint => [0.85, 0.85, 0.83],
        MaterialId::RedPaint => [0.66, 0.1, 0.08],
        MaterialId::Straw => [0.75, 0.62, 0.34],
        MaterialId::Rubber => [0.09, 0.09, 0.09],
    };
    let n = size.max(1) as usize;
    let height: Vec<f32> = (0..n * n)
        .into_par_iter()
        .map(|k| {
            let (u, v) = ((k % n) as f32 / n as f32, (k / n) as f32 / n as f32);
            fbm(seed ^ material as u64, u * 8.0, v * 8.0, 8, 5)
        })
        .collect();
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut out = PbrTextures { size, albedo: vec![], normal: vec![], orm: vec![] };
    for k in 0..n * n {
        let (i, j) = (k % n, k / n);
        let at = |i: usize, j: usize| height[(j % n) * n + i % n];
        let dx = (at(i + 1, j) - at(i + n - 1, j)) * 0.8;
        let dy = (at(i, j + 1) - at(i, j + n - 1)) * 0.8;
        let l = (1.0 + dx * dx + dy * dy).sqrt();
        let light = 1.0 + 0.35 * height[k];
        let alpha = if material.is_foliage() && height[k] < -0.1 { 0 } else { 255 };
        out.albedo.extend([
            byte(base[0] * light),
            byte(base[1] * light),
            byte(base[2] * light),
            alpha,
        ]);
        out.normal.extend([
            byte(0.5 - 0.5 * dx / l),
            byte(0.5 + 0.5 * dy / l),
            byte(0.5 + 0.5 / l),
            255,
        ]);
        let (rough, metal) = match material {
            MaterialId::Metal => (0.45, 0.9),
            MaterialId::Water => (0.08, 0.0),
            _ => (0.9, 0.0),
        };
        out.orm.extend([255, byte(rough), byte(metal), 255]);
    }
    out
}
