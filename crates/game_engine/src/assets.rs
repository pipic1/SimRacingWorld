//! Conversion des données de `world_gen` en ressources Bevy, hors du thread principal.

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use world_gen::textures::PbrTextures;
use world_gen::{AerialTerrain, Backdrop, Instance, MeshData};

/// Maillage prêt pour le GPU et sa boîte englobante, calculée ici car les sommets ne
/// restent pas en mémoire centrale.
pub fn mesh(data: &MeshData, tangents: bool) -> (Mesh, Aabb) {
    let aabb = Aabb::enclosing(data.positions.iter().map(|p| Vec3::from(*p))).unwrap_or_default();
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs.clone())
        .with_inserted_indices(Indices::U32(data.indices.clone()));
    if data.colors.len() == data.positions.len() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, data.colors.clone());
    }
    if tangents && let Err(e) = mesh.generate_tangents() {
        warn!("tangentes non générées : {e}");
    }
    (mesh, aabb)
}

/// Fusionne des instances en un seul maillage relatif à `origin`.
pub fn merge_instances(source: &MeshData, instances: &[Instance], origin: Vec3) -> MeshData {
    let mut out = MeshData::default();
    for i in instances {
        let base = out.positions.len() as u32;
        let rot = Quat::from_rotation_y(i.yaw);
        let at = Vec3::from(i.pos) - origin;
        out.positions.extend(
            source.positions.iter().map(|p| (at + rot * (Vec3::from(*p) * i.scale)).to_array()),
        );
        out.normals.extend(source.normals.iter().map(|n| (rot * Vec3::from(*n)).to_array()));
        out.uvs.extend_from_slice(&source.uvs);
        out.colors.extend_from_slice(&source.colors);
        out.indices.extend(source.indices.iter().map(|k| k + base));
    }
    out
}

pub struct TextureSet {
    pub albedo: Image,
    pub orm: Image,
    /// Absente en qualité basse.
    pub normal: Option<Image>,
}

pub fn textures(source: PbrTextures, cutout: bool, normal: bool, anisotropy: u16) -> TextureSet {
    let size = source.size;
    TextureSet {
        albedo: image(
            [size; 2],
            mip_chain(source.albedo, [size; 2], if cutout { Mip::Cutout } else { Mip::Color }),
            TextureFormat::Rgba8UnormSrgb,
            anisotropy,
        ),
        orm: image(
            [size; 2],
            mip_chain(source.orm, [size; 2], Mip::Linear),
            TextureFormat::Rgba8Unorm,
            anisotropy,
        ),
        normal: normal.then(|| {
            let mips = mip_chain(source.normal, [size; 2], Mip::Normal);
            image([size; 2], mips, TextureFormat::Rgba8Unorm, anisotropy)
        }),
    }
}

/// Tableau de textures carrées, chaque couche avec ses mipmaps.
pub fn layers(
    sources: impl Iterator<Item = (u32, Vec<u8>)>,
    color: bool,
    anisotropy: u16,
) -> Image {
    let (kind, format) = if color {
        (Mip::Color, TextureFormat::Rgba8UnormSrgb)
    } else {
        (Mip::Linear, TextureFormat::Rgba8Unorm)
    };
    let (mut side, mut count, mut data) = (1, 0, Vec::new());
    for (size, base) in sources {
        side = size;
        count += 1;
        data.extend(mip_chain(base, [size; 2], kind));
    }
    let mut out = image([side; 2], data, format, anisotropy);
    out.texture_descriptor.size.depth_or_array_layers = count;
    out.texture_view_descriptor =
        Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::D2Array), ..default() });
    out
}

/// Image de l'orthophoto aérienne drappée sur le terrain (sans répétition).
pub fn aerial(source: &AerialTerrain, anisotropy: u16) -> Image {
    let size = source.texture_size;
    let mut img = image(
        size,
        mip_chain(source.albedo.clone(), size, Mip::Color),
        TextureFormat::Rgba8UnormSrgb,
        anisotropy,
    );
    if let ImageSampler::Descriptor(d) = &mut img.sampler {
        d.address_mode_u = ImageAddressMode::ClampToEdge;
        d.address_mode_v = ImageAddressMode::ClampToEdge;
    }
    img
}

/// Images du panorama : l'azimut se raccorde, le rayon est borné.
pub fn backdrop(source: &Backdrop, normal: bool) -> (Image, Option<Image>) {
    let make = |data: &[u8], kind: Mip, format: TextureFormat| {
        let size = source.texture_size;
        let mut image = image(size, mip_chain(data.to_vec(), size, kind), format, 8);
        if let ImageSampler::Descriptor(d) = &mut image.sampler {
            d.address_mode_v = ImageAddressMode::ClampToEdge;
        }
        image
    };
    (
        make(&source.albedo, Mip::Color, TextureFormat::Rgba8UnormSrgb),
        normal.then(|| make(&source.normal, Mip::Normal, TextureFormat::Rgba8Unorm)),
    )
}

fn image([w, h]: [u32; 2], mips: Vec<u8>, format: TextureFormat, anisotropy: u16) -> Image {
    let extent = Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let mut image =
        Image::new_uninit(extent, TextureDimension::D2, format, RenderAssetUsages::RENDER_WORLD);
    image.texture_descriptor.mip_level_count = w.max(h).ilog2() + 1;
    image.data = Some(mips);
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        anisotropy_clamp: anisotropy,
        ..default()
    });
    image
}

#[derive(Clone, Copy, PartialEq)]
enum Mip {
    /// sRGB, moyenne en lumière linéaire.
    Color,
    /// Comme `Color`, en conservant la surface couverte par la découpe alpha : sans
    /// cela le feuillage s'évapore avec la distance.
    Cutout,
    Linear,
    Normal,
}

/// Chaîne complète de mipmaps, du plus grand au plus petit.
fn mip_chain(base: Vec<u8>, size: [u32; 2], kind: Mip) -> Vec<u8> {
    let decode: Vec<f32> = (0..256)
        .map(|v| {
            let c = v as f32 / 255.0;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        })
        .collect();
    let encode = |l: f32| {
        let c = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
        (c * 255.0).round().clamp(0.0, 255.0) as u8
    };
    let coverage = |level: &[u8], scale: f32| {
        level.as_chunks::<4>().0.iter().filter(|p| p[3] as f32 * scale >= 127.5).count() as f32
            / (level.len() / 4) as f32
    };
    let target = if kind == Mip::Cutout { coverage(&base, 1.0) } else { 0.0 };

    let mut out = base.clone();
    let mut previous = base;
    let [mut w, mut h] = size.map(|s| s as usize);
    while w.max(h) > 1 {
        let (half_w, half_h) = ((w / 2).max(1), (h / 2).max(1));
        let mut next = Vec::with_capacity(half_w * half_h * 4);
        for y in 0..half_h {
            for x in 0..half_w {
                let texels = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
                    let i = ((2 * y + dy).min(h - 1) * w + (2 * x + dx).min(w - 1)) * 4;
                    [previous[i], previous[i + 1], previous[i + 2], previous[i + 3]]
                });
                let mean = |f: &dyn Fn(&[u8; 4]) -> f32| texels.iter().map(f).sum::<f32>() / 4.0;
                let alpha = mean(&|t| t[3] as f32);
                next.extend(match kind {
                    Mip::Color => {
                        let c = [0, 1, 2].map(|k| encode(mean(&|t| decode[t[k] as usize])));
                        [c[0], c[1], c[2], alpha.round() as u8]
                    }
                    Mip::Cutout => {
                        // Pondération par l'alpha : la couleur des vides ne déteint pas.
                        let total = 4.0 * alpha + 4.0;
                        let c = [0, 1, 2].map(|k| {
                            let sum: f32 = texels
                                .iter()
                                .map(|t| decode[t[k] as usize] * (t[3] as f32 + 1.0))
                                .sum();
                            encode(sum / total)
                        });
                        [c[0], c[1], c[2], alpha.round() as u8]
                    }
                    Mip::Linear => {
                        let c = [0, 1, 2].map(|k| mean(&|t| t[k] as f32).round() as u8);
                        [c[0], c[1], c[2], alpha.round() as u8]
                    }
                    Mip::Normal => {
                        let n = Vec3::from([0, 1, 2].map(|k| mean(&|t| t[k] as f32 / 127.5 - 1.0)));
                        let n = (n.normalize_or(Vec3::Z) * 127.5 + 127.5).round();
                        [n.x as u8, n.y as u8, n.z as u8, 255]
                    }
                });
            }
        }
        (w, h) = (half_w, half_h);
        out.extend_from_slice(&next);
        previous = next;
    }

    if kind == Mip::Cutout {
        // Chaque niveau est corrigé après coup : la réduction part d'alphas intacts.
        let mut at = (size[0] * size[1] * 4) as usize;
        let mut side = size[0] as usize / 2;
        while side >= 1 {
            let end = at + side * side * 4;
            let level = &mut out[at..end];
            let (mut low, mut high) = (0.25f32, 4.0f32);
            for _ in 0..10 {
                let mid = 0.5 * (low + high);
                if coverage(level, mid) < target { low = mid } else { high = mid }
            }
            let scale =
                if (coverage(level, low) - target).abs() < (coverage(level, high) - target).abs() {
                    low
                } else {
                    high
                };
            for p in level.as_chunks_mut::<4>().0 {
                p[3] = (p[3] as f32 * scale).round().min(255.0) as u8;
            }
            at = end;
            side /= 2;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chain_has_every_level_and_keeps_linear_brightness() {
        // Damier noir et blanc : la moyenne linéaire est 0,5, soit 188 en sRGB.
        let base: Vec<u8> = (0..64)
            .flat_map(|i| if (i + i / 8) % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] })
            .collect();
        let mips = mip_chain(base, [8; 2], Mip::Color);
        assert_eq!(mips.len(), (64 + 16 + 4 + 1) * 4);
        assert_eq!(mips[mips.len() - 4], 188);
    }

    #[test]
    fn rectangular_mip_chain_reaches_one_texel() {
        let mips = mip_chain(vec![200; 8 * 2 * 4], [8, 2], Mip::Linear);
        assert_eq!(mips.len(), (16 + 4 + 2 + 1) * 4);
        assert!(mips.iter().all(|v| *v == 200));
    }

    #[test]
    fn cutout_mips_preserve_coverage() {
        let size = 64u32;
        let cover = |l: &[u8]| {
            l.as_chunks::<4>().0.iter().filter(|p| p[3] >= 128).count() as f32
                / (l.len() / 4) as f32
        };
        let first = (size * size * 4) as usize;
        let second = first + first / 4;
        for id in [
            world_gen::MaterialId::Leaves,
            world_gen::MaterialId::Needles,
            world_gen::MaterialId::GrassBlades,
        ] {
            let base = world_gen::textures::synthesize(id, size, 3).albedo;
            let target = cover(&base);
            let mips = mip_chain(base, [size; 2], Mip::Cutout);
            let m1 = cover(&mips[first..second]);
            let m2 = cover(&mips[second..second + first / 16]);
            assert!((m1 - target).abs() < 0.06, "{id:?} mip1: {m1} vs {target}");
            assert!((m2 - target).abs() < 0.08, "{id:?} mip2: {m2} vs {target}");
        }
    }

    #[test]
    fn merged_instances_are_rotated_scaled_and_reindexed() {
        let source = MeshData {
            positions: vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
            normals: vec![[1.0, 0.0, 0.0]; 3],
            uvs: vec![[0.0; 2]; 3],
            colors: Vec::new(),
            indices: vec![0, 1, 2],
        };
        let i = Instance { pos: [10.0, 0.0, 5.0], yaw: std::f32::consts::FRAC_PI_2, scale: 2.0 };
        let merged = merge_instances(&source, &[i, i], Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(merged.indices, [0, 1, 2, 3, 4, 5]);
        assert!(Vec3::from(merged.positions[3]).distance(Vec3::new(0.0, 0.0, 3.0)) < 1e-5);
        assert!(Vec3::from(merged.normals[0]).distance(Vec3::NEG_Z) < 1e-5);
    }
}
