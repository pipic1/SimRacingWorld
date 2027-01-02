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
        .with_inserted_indices(indices(data));
    if data.colors.len() == data.positions.len() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, data.colors.clone());
    }
    if tangents && let Err(e) = mesh.generate_tangents() {
        warn!("tangentes non générées : {e}");
    }
    (mesh, aabb)
}

/// Sur 16 bits quand ils y tiennent : moitié moins de mémoire.
fn indices(data: &MeshData) -> Indices {
    if data.positions.len() <= usize::from(u16::MAX) {
        Indices::U16(data.indices.iter().map(|i| *i as u16).collect())
    } else {
        Indices::U32(data.indices.clone())
    }
}

/// Place d'une instance, avec l'inclinaison et l'étirement qui la distinguent des autres.
pub fn pose(i: &Instance) -> Transform {
    let lean = Quat::from_euler(EulerRot::XZY, i.lean[0], i.lean[1], 0.0);
    Transform {
        translation: i.pos.into(),
        rotation: lean * Quat::from_rotation_y(i.yaw),
        scale: i.scale * Vec3::from(i.stretch),
    }
}

/// Ajoute une instance à un maillage fusionné relatif à `origin`.
pub fn merge_instance(out: &mut MeshData, source: &MeshData, i: &Instance, origin: Vec3) {
    merge_instance_with(out, source, i, origin, None);
}

/// Variante avec légère variation de teinte par instance (arbres, haies, buissons) :
/// casse l'effet bloc sans coût GPU supplémentaire.
pub fn merge_instance_tinted(out: &mut MeshData, source: &MeshData, i: &Instance, origin: Vec3) {
    merge_instance_with(out, source, i, origin, Some(instance_tint(i)));
}

/// Variante des plantes modelées : la teinte que leur donne de près `leaf_light.wesl`.
pub fn merge_plant(out: &mut MeshData, source: &MeshData, i: &Instance, origin: Vec3) {
    let tint = crate::leaf::plant_tint(i.pos[0], i.pos[2]);
    merge_instance_with(out, source, i, origin, Some(tint));
}

fn instance_tint(i: &Instance) -> [f32; 3] {
    let mut h = (i.pos[0].to_bits().wrapping_mul(0x9E37_79B1))
        ^ (i.pos[2].to_bits().wrapping_mul(0x85EB_CA77))
        ^ (i.yaw.to_bits().wrapping_mul(0xC2B2_AE3D));
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    let u = ((h >> 8) & 0xFFFF) as f32 / 65535.0;
    h = (h ^ (h >> 13)).wrapping_mul(0x297A_2D39);
    let v = ((h >> 8) & 0xFFFF) as f32 / 65535.0;
    let val = 0.84 + 0.32 * u;
    let shift = (v - 0.5) * 0.18;
    [val * (1.0 + shift), val * (1.0 + 0.3 * shift), val * (1.0 - 0.85 * shift)]
}

fn merge_instance_with(
    out: &mut MeshData,
    source: &MeshData,
    i: &Instance,
    origin: Vec3,
    tint: Option<[f32; 3]>,
) {
    let base = out.positions.len() as u32;
    let pose = pose(i);
    let at = pose.translation - origin;
    out.positions.extend(
        source
            .positions
            .iter()
            .map(|p| (at + pose.rotation * (Vec3::from(*p) * pose.scale)).to_array()),
    );
    out.normals.extend(
        source.normals.iter().map(|n| {
            (pose.rotation * (Vec3::from(*n) / pose.scale)).normalize_or(Vec3::Y).to_array()
        }),
    );
    out.uvs.extend_from_slice(&source.uvs);
    if let Some(t) = tint {
        if source.colors.len() == source.positions.len() {
            out.colors.extend(
                source.colors.iter().map(|c| [c[0] * t[0], c[1] * t[1], c[2] * t[2], c[3]]),
            );
        } else {
            out.colors.extend(std::iter::repeat_n([t[0], t[1], t[2], 1.0], source.positions.len()));
        }
    } else {
        out.colors.extend_from_slice(&source.colors);
    }
    out.indices.extend(source.indices.iter().map(|k| k + base));
}

pub struct TextureSet {
    pub albedo: Image,
    pub orm: Image,
    /// Absente en qualité basse.
    pub normal: Option<Image>,
}

/// `tiles` = cases par côté d'une planche de feuillage, 0 pour une matière opaque. Le
/// relief d'une planche est dans sa couleur : ni normales, ni carte de matière.
pub fn textures(source: PbrTextures, tiles: u32, normal: bool, anisotropy: u16) -> TextureSet {
    let size = source.size;
    let (kind, normal) = if tiles > 0 { (Mip::Cutout(tiles), false) } else { (Mip::Color, normal) };
    let (orm, orm_size) =
        if tiles > 0 { (source.orm[..4].to_vec(), 1) } else { (source.orm, size) };
    TextureSet {
        albedo: image(
            [size; 2],
            mip_chain(source.albedo, [size; 2], kind),
            TextureFormat::Rgba8UnormSrgb,
            anisotropy,
        ),
        orm: image(
            [orm_size; 2],
            mip_chain(orm, [orm_size; 2], Mip::Linear),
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

/// Nature d'une texture chargée sans mipmaps.
#[derive(Clone, Copy)]
pub enum Mips {
    Color,
    Leaves,
    Normal,
}

/// Ajoute ses mipmaps à une texture RGBA8 carrée ; toute autre est rendue telle quelle. `half`
/// abandonne le niveau le plus fin.
pub fn with_mips(source: Image, kind: Mips, half: bool) -> Image {
    let (w, h) = (source.width(), source.height());
    let format = source.texture_descriptor.format;
    let rgba = matches!(format, TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm);
    let (Some(data), true) = (&source.data, rgba && w == h && w.is_power_of_two() && w >= 16)
    else {
        return source;
    };
    if source.texture_descriptor.mip_level_count > 1 {
        return source;
    }
    let kind = match kind {
        Mips::Color => Mip::Color,
        // Couverture corrigée rameau par rameau.
        Mips::Leaves => Mip::Twigs(8),
        Mips::Normal => Mip::Normal,
    };
    let mut chain = mip_chain(data.clone(), [w, h], kind);
    let mut side = w;
    if half {
        chain.drain(..(w * h * 4) as usize);
        side /= 2;
    }
    let mut out = image([side; 2], chain, format, 8);
    out.sampler = match out.sampler {
        ImageSampler::Descriptor(d) if matches!(kind, Mip::Twigs(_)) => {
            ImageSampler::Descriptor(ImageSamplerDescriptor { anisotropy_clamp: 4, ..d })
        }
        s => s,
    };
    out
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
    /// cela le feuillage s'évapore avec la distance. Chaque case de la planche est
    /// corrigée à part, d'où leur nombre par côté.
    Cutout(u32),
    /// Comme `Cutout`, en gardant le contraste du feuillage de loin.
    Twigs(u32),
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
                    Mip::Cutout(_) | Mip::Twigs(_) => {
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

    if let Mip::Twigs(_) = kind {
        crispen(&mut out, size[0] as usize);
    }
    if let Mip::Cutout(tiles) | Mip::Twigs(tiles) = kind {
        preserve_coverage(&mut out, size[0] as usize, tiles as usize);
    }
    out
}

/// Rend à chaque niveau le contraste que la réduction efface : écarts au niveau suivant
/// amplifiés, couleur comme alpha. Le feuillage lointain garde ses ombres et ses trous au lieu
/// de fondre en aplats.
fn crispen(chain: &mut [u8], size: usize) {
    const COLOR: f32 = 1.9;
    const ALPHA: f32 = 1.6;
    let (_, mut rest) = chain.split_at_mut(size * size * 4);
    let mut side = size / 2;
    while side >= 8 {
        let (level, next) = rest.split_at_mut(side * side * 4);
        let half = side / 2;
        for y in 0..side {
            for x in 0..side {
                // Bilinéaire : le niveau suivant ne laisse pas de damier.
                let split = |v: usize| {
                    let t = (v as f32 + 0.5) * 0.5 - 0.5;
                    let low = t.floor().max(0.0) as usize;
                    (low, (low + 1).min(half - 1), (t - low as f32).clamp(0.0, 1.0))
                };
                let ((x0, x1, tx), (y0, y1, ty)) = (split(x), split(y));
                for k in 0..4 {
                    let at = |x: usize, y: usize| next[(y * half + x) * 4 + k] as f32;
                    let top = at(x0, y0) + (at(x1, y0) - at(x0, y0)) * tx;
                    let low = at(x0, y1) + (at(x1, y1) - at(x0, y1)) * tx;
                    let soft = top + (low - top) * ty;
                    let v = &mut level[(y * side + x) * 4 + k];
                    let gain = if k == 3 { ALPHA } else { COLOR };
                    *v = (soft + (*v as f32 - soft) * gain).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        rest = next;
        side = half;
    }
}

/// Corrige l'alpha de chaque niveau, une fois tous réduits depuis des alphas intacts,
/// pour que chaque case couvre autant de surface qu'au premier.
fn preserve_coverage(chain: &mut [u8], size: usize, tiles: usize) {
    let (base, mut rest) = chain.split_at_mut(size * size * 4);
    // Alphas d'une case, ligne par ligne.
    let rows = |side: usize, tile: usize, span: usize| {
        let at = (tile / tiles * side + tile % tiles) * span;
        (0..span).map(move |j| (at + j * side) * 4..(at + j * side + span) * 4)
    };
    let mut side = size / 2;
    while side >= tiles.max(1) {
        let (level, next) = rest.split_at_mut(side * side * 4);
        for tile in 0..tiles * tiles {
            let covered = |img: &[u8], side: usize, scale: f32| {
                let span = side / tiles;
                let count: usize = rows(side, tile, span)
                    .map(|r| {
                        let px = img[r].as_chunks::<4>().0;
                        px.iter().filter(|p| p[3] as f32 * scale >= 127.5).count()
                    })
                    .sum();
                count as f32 / (span * span) as f32
            };
            let target = covered(base, size, 1.0);
            let (mut low, mut high) = (0.25f32, 4.0f32);
            for _ in 0..10 {
                let mid = 0.5 * (low + high);
                if covered(level, side, mid) < target { low = mid } else { high = mid }
            }
            let off = |k: f32| (covered(level, side, k) - target).abs();
            let scale = if off(low) < off(high) { low } else { high };
            for r in rows(side, tile, side / tiles) {
                for p in level[r].as_chunks_mut::<4>().0 {
                    p[3] = (p[3] as f32 * scale).round().min(255.0) as u8;
                }
            }
        }
        rest = next;
        side /= 2;
    }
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
            let mips = mip_chain(base, [size; 2], Mip::Cutout(2));
            let m1 = cover(&mips[first..second]);
            let m2 = cover(&mips[second..second + first / 16]);
            assert!((m1 - target).abs() < 0.06, "{id:?} mip1: {m1} vs {target}");
            assert!((m2 - target).abs() < 0.08, "{id:?} mip2: {m2} vs {target}");
        }
    }

    #[test]
    fn twig_mips_keep_more_contrast_at_the_same_brightness() {
        // Clairs et ombres au hasard, comme un feuillage.
        let texel = |i: u32| (i.wrapping_mul(0x9E37_79B1) >> 24) as u8;
        let base: Vec<u8> = (0..64 * 64).flat_map(|i| [texel(i), 90, 40, 255]).collect();
        let stats = |kind: Mip| {
            let mips = mip_chain(base.clone(), [64; 2], kind);
            let second = (64 * 64 + 32 * 32) * 4;
            let px = &mips[second..second + 16 * 16 * 4];
            let red: Vec<f32> = px.iter().step_by(4).map(|v| *v as f32).collect();
            let mean = red.iter().sum::<f32>() / 256.0;
            (mean, red.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / 256.0)
        };
        let ((soft, low), (crisp, high)) = (stats(Mip::Cutout(1)), stats(Mip::Twigs(1)));
        assert!((soft - crisp).abs() < 3.0, "{soft} / {crisp}");
        assert!(high > 1.8 * low, "{high} / {low}");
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
        let i = Instance {
            pos: [10.0, 0.0, 5.0],
            yaw: std::f32::consts::FRAC_PI_2,
            scale: 2.0,
            lean: [0.0; 2],
            stretch: [1.0; 3],
        };
        let mut merged = MeshData::default();
        for _ in 0..2 {
            merge_instance(&mut merged, &source, &i, Vec3::new(10.0, 0.0, 0.0));
        }
        assert_eq!(merged.indices, [0, 1, 2, 3, 4, 5]);
        assert!(Vec3::from(merged.positions[3]).distance(Vec3::new(0.0, 0.0, 3.0)) < 1e-5);
        assert!(Vec3::from(merged.normals[0]).distance(Vec3::NEG_Z) < 1e-5);
    }
}
