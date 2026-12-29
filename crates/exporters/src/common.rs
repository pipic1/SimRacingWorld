//! Préparation du monde commune aux deux formats.

use crate::{ExportError, ExportOptions};
use image::{ExtendedColorType, ImageEncoder, codecs::png};
use std::{fs, path::Path};
use world_gen::{Archetype, Instance, InstanceBatch, MaterialId, MeshData, World, textures};

/// `Ok(false)` si le maillage est vide et doit être ignoré.
pub fn check(name: &str, m: &MeshData) -> Result<bool, ExportError> {
    let n = m.positions.len();
    let coherent = m.normals.len() == n
        && m.uvs.len() == n
        && (m.colors.is_empty() || m.colors.len() == n)
        && m.indices.len().is_multiple_of(3)
        && m.indices.iter().all(|&i| (i as usize) < n)
        && m.positions.iter().flatten().chain(m.uvs.iter().flatten()).all(|v| v.is_finite());
    if !coherent {
        return Err(ExportError::InvalidMesh(name.into()));
    }
    Ok(!m.indices.is_empty())
}

/// Normale unitaire ; verticale si l'entrée est dégénérée.
pub fn unit([x, y, z]: [f32; 3]) -> [f32; 3] {
    let len = (x * x + y * y + z * z).sqrt();
    if len.is_finite() && len > 1e-6 { [x / len, y / len, z / len] } else { [0.0, 1.0, 0.0] }
}

pub fn check_options(opts: &ExportOptions) -> Result<(), ExportError> {
    let s = opts.texture_size;
    if s.is_power_of_two() && (16..=2048).contains(&s) {
        Ok(())
    } else {
        Err(ExportError::TextureSize(s))
    }
}

pub fn is_vegetation(a: &Archetype) -> bool {
    a.lods.iter().flat_map(|l| &l.parts).any(|(m, _)| m.is_foliage() || *m == MaterialId::Bark)
}

pub struct Selection<'a> {
    pub batches: Vec<(&'a InstanceBatch, Vec<Instance>)>,
    /// Instances écartées par le plafond.
    pub dropped: usize,
}

/// Applique le plafond d'instances. Le budget est partagé entre archétypes : les
/// modèles rares (panneaux, bottes de paille) sont gardés, les plus nombreux éclaircis.
pub fn select_instances<'a>(world: &'a World, opts: &ExportOptions) -> Selection<'a> {
    let batches: Vec<_> = world
        .batches
        .iter()
        .filter(|b| {
            world.archetypes.get(b.archetype).is_some_and(|a| {
                !a.lods.is_empty() && (opts.include_vegetation || !is_vegetation(a))
            })
        })
        .collect();
    let mut counts = vec![0usize; world.archetypes.len()];
    for b in &batches {
        counts[b.archetype] += b.instances.len();
    }
    let mut quota = counts.clone();
    if let Some(cap) = opts.max_instances {
        let mut order: Vec<usize> = (0..counts.len()).filter(|&i| counts[i] > 0).collect();
        order.sort_by_key(|&i| counts[i]);
        let mut left = cap;
        for (k, &i) in order.iter().enumerate() {
            quota[i] = counts[i].min(left / (order.len() - k));
            left -= quota[i];
        }
    }
    let mut seen = vec![0usize; counts.len()];
    let batches = batches
        .into_iter()
        .map(|b| {
            let (n, q) = (counts[b.archetype], quota[b.archetype]);
            let kept = b.instances.iter().filter(|_| {
                let i = seen[b.archetype];
                seen[b.archetype] += 1;
                (i + 1) * q / n != i * q / n
            });
            (b, kept.copied().collect::<Vec<_>>())
        })
        .filter(|(_, kept)| !kept.is_empty())
        .collect();
    let dropped = counts.iter().sum::<usize>() - quota.iter().sum::<usize>();
    Selection { batches, dropped }
}

pub struct PngSet {
    pub albedo: Vec<u8>,
    pub normal: Vec<u8>,
    pub orm: Vec<u8>,
}

/// `flip_green` : normales DirectX (Y vers le bas) au lieu d'OpenGL.
pub fn encode_textures(
    material: MaterialId,
    size: u32,
    seed: u64,
    flip_green: bool,
) -> Result<PngSet, ExportError> {
    let t = textures::synthesize(material, size, seed);
    let mut normal = rgb(&t.normal);
    if flip_green {
        normal.iter_mut().skip(1).step_by(3).for_each(|g| *g = 255 - *g);
    }
    let albedo = if material.is_foliage() {
        encode_png(&t.albedo, [t.size; 2], ExtendedColorType::Rgba8)?
    } else {
        encode_png(&rgb(&t.albedo), [t.size; 2], ExtendedColorType::Rgb8)?
    };
    Ok(PngSet {
        albedo,
        normal: encode_png(&normal, [t.size; 2], ExtendedColorType::Rgb8)?,
        orm: encode_png(&rgb(&t.orm), [t.size; 2], ExtendedColorType::Rgb8)?,
    })
}

fn rgb(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, _]| [r, g, b]).collect()
}

pub fn encode_png(
    pixels: &[u8],
    [w, h]: [u32; 2],
    color: ExtendedColorType,
) -> Result<Vec<u8>, ExportError> {
    let mut out = Vec::new();
    png::PngEncoder::new_with_quality(
        &mut out,
        png::CompressionType::Default,
        png::FilterType::Adaptive,
    )
    .write_image(pixels, w, h, color)?;
    Ok(out)
}

pub fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ExportError + '_ {
    move |source| ExportError::Io { path: path.into(), source }
}

/// Écrit à côté puis renomme : jamais de fichier à moitié écrit.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), ExportError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io(parent))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = Path::new(&tmp);
    fs::write(tmp, bytes).and_then(|()| fs::rename(tmp, path)).map_err(|e| {
        let _ = fs::remove_file(tmp);
        io(path)(e)
    })
}
