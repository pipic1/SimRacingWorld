//! Matières scannées (Poly Haven, CC0), à la place des textures calculées pour le sol
//! minéral. Voir `assets/textures/SOURCES.md`.
//!
//! La couleur moyenne reste celle de la matière calculée : les teintes par sommet, le
//! fond lointain et le mélange du sol s'y raccordent sans autre réglage.

use crate::MaterialId;
use crate::textures::{PbrTextures, synthesize};
use image::imageops::{FilterType, resize};

#[cfg(not(target_os = "android"))]
macro_rules! scan {
    ($name:literal) => {
        [
            include_bytes!(concat!("../assets/textures/", $name, "_diff.jpg")).as_slice(),
            include_bytes!(concat!("../assets/textures/", $name, "_nor_gl.jpg")).as_slice(),
            include_bytes!(concat!("../assets/textures/", $name, "_arm.jpg")).as_slice(),
        ]
    };
}

/// Fichiers et part de la couleur d'origine conservée autour de sa clarté.
fn source(material: MaterialId) -> Option<([&'static [u8]; 3], f32)> {
    // Absentes de l'APK, qui garde les matières calculées.
    #[cfg(target_os = "android")]
    {
        let _ = material;
        None
    }
    #[cfg(not(target_os = "android"))]
    match material {
        MaterialId::Rock => Some((scan!("rock"), 0.45)),
        MaterialId::Gravel => Some((scan!("gravel"), 0.7)),
        MaterialId::Dirt => Some((scan!("dirt"), 0.85)),
        MaterialId::Asphalt => Some((scan!("asphalt"), 0.6)),
        MaterialId::DryStone => Some((scan!("dry_stone"), 0.8)),
        MaterialId::RoofTile => Some((scan!("roof_tile"), 0.9)),
        MaterialId::RoofSlate => Some((scan!("roof_slate"), 0.6)),
        MaterialId::Plaster => Some((scan!("plaster"), 0.4)),
        MaterialId::Bark => Some((scan!("bark"), 0.35)),
        _ => None,
    }
}

/// Matière scannée en `size × size`, ou `None` s'il n'y en a pas pour `material`.
pub fn scanned(material: MaterialId, size: u32, seed: u64) -> Option<PbrTextures> {
    let (files, saturation) = source(material)?;
    let mut out = read(files, size)?;
    recolor(&mut out.albedo, mean(&synthesize(material, 64, seed).albedo), saturation);
    if material != MaterialId::Asphalt {
        dull(&mut out.orm);
    }
    Some(out)
}

/// Terre à nu des talus, mêlée de pierres. Sans équivalent parmi les matières du monde.
pub fn bank_soil(size: u32) -> Option<PbrTextures> {
    #[cfg(target_os = "android")]
    {
        let _ = size;
        None
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut out = read(scan!("earth"), size)?;
        recolor(&mut out.albedo, [0.150, 0.108, 0.070], 0.9);
        dull(&mut out.orm);
        Some(out)
    }
}

/// Roche fracturée des blocs et des falaises, plus franche que la patine du terrain.
pub fn rock_face(size: u32) -> Option<PbrTextures> {
    #[cfg(target_os = "android")]
    {
        let _ = size;
        None
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut out = read(scan!("cliff"), size)?;
        recolor(&mut out.albedo, [0.178, 0.156, 0.126], 0.55);
        dull(&mut out.orm);
        Some(out)
    }
}

/// Pierre, terre et gravier secs : mats, sans aucun reflet.
fn dull(orm: &mut [u8]) {
    for p in orm.as_chunks_mut::<4>().0 {
        p[1] = 218 + (p[1] as u32 * 37 / 255) as u8;
        p[2] = 0;
    }
}

fn read([color, normal, arm]: [&[u8]; 3], size: u32) -> Option<PbrTextures> {
    let read = |bytes: &[u8]| {
        let full = image::load_from_memory(bytes).ok()?.into_rgba8();
        Some(if full.width() == size && full.height() == size {
            full.into_raw()
        } else {
            resize(&full, size, size, FilterType::Triangle).into_raw()
        })
    };
    Some(PbrTextures { size, albedo: read(color)?, normal: read(normal)?, orm: read(arm)? })
}

fn linear(v: u8) -> f32 {
    (v as f32 / 255.0).powf(2.2)
}

/// Couleur linéaire moyenne d'une image RGBA.
fn mean(rgba: &[u8]) -> [f32; 3] {
    let n = (rgba.len() / 4) as f32;
    [0, 1, 2].map(|k| rgba.iter().skip(k).step_by(4).map(|v| linear(*v)).sum::<f32>() / n)
}

fn recolor(rgba: &mut [u8], target: [f32; 3], saturation: f32) {
    let now = mean(rgba);
    let grey = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let light = grey(target) / grey(now).max(1e-4);
    // Moyenne visée : la teinte du scan, rapprochée de celle de la matière calculée.
    let gain: [f32; 3] = std::array::from_fn(|k| target[k] / grey(target).max(1e-4));
    for p in rgba.as_chunks_mut::<4>().0 {
        let c = [0, 1, 2].map(|k| linear(p[k]));
        let l = grey(c);
        for k in 0..3 {
            // Variation de teinte propre au scan, atténuée.
            let own = (c[k] / l.max(1e-4)) / (now[k] / grey(now).max(1e-4)).max(1e-4);
            let v = l * light * gain[k] * (1.0 + (own - 1.0) * saturation);
            p[k] = (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_keep_the_palette() {
        for m in [
            MaterialId::Rock,
            MaterialId::Gravel,
            MaterialId::Dirt,
            MaterialId::Asphalt,
            MaterialId::DryStone,
            MaterialId::RoofTile,
            MaterialId::RoofSlate,
            MaterialId::Plaster,
            MaterialId::Bark,
        ] {
            let t = scanned(m, 256, 1).expect("matière scannée absente");
            assert_eq!(t.albedo.len(), 256 * 256 * 4);
            assert_eq!(t.normal.len(), t.orm.len());
            let (a, b) = (mean(&t.albedo), mean(&synthesize(m, 64, 1).albedo));
            assert!(a.iter().zip(b).all(|(a, b)| (0.85..1.18).contains(&(a / b))), "{m:?} {a:?}");
        }
    }
}
