//! Préparation du monde commune aux deux formats.

use crate::{ExportError, ExportOptions};
use image::{ExtendedColorType, ImageEncoder, codecs::png, imageops};
use rayon::prelude::*;
use std::{fs, path::Path};
use world_gen::{
    AerialTerrain, Archetype, Backdrop, Instance, InstanceBatch, MaterialId, MeshData, World,
    textures,
};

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

/// Au-delà de cette distance à l'axe, seul le modèle le plus grossier est utilisé.
const DETAIL_RANGE: f32 = 60.0;
/// Portée de la recherche de l'axe : plus loin, l'ordre exact n'a plus d'importance.
const SEARCH_RANGE: f32 = 250.0;

pub struct Pick<'a> {
    pub batch: &'a InstanceBatch,
    /// À portée de vue du pilote : modèle détaillé.
    pub near: Vec<Instance>,
    pub far: Vec<Instance>,
}

pub struct Selection<'a> {
    pub picks: Vec<Pick<'a>>,
    /// Instances écartées par le plafond.
    pub dropped: usize,
}

/// Applique le plafond d'instances. Le budget est partagé entre archétypes : les
/// modèles rares (panneaux, haies) sont gardés ; des plus nombreux ne restent que
/// les exemplaires les plus proches de la route.
pub fn select_instances<'a>(world: &'a World, opts: &ExportOptions) -> Selection<'a> {
    let batches: Vec<(&InstanceBatch, Vec<f32>)> = world
        .batches
        .par_iter()
        .filter(|b| {
            world.archetypes.get(b.archetype).is_some_and(|a| {
                !a.lods.is_empty() && (opts.include_vegetation || !is_vegetation(a))
            })
        })
        .map(|b| {
            let gap = |i: &Instance| {
                world
                    .line
                    .nearest(i.pos[0], i.pos[2], SEARCH_RANGE)
                    .map_or(f32::INFINITY, |n| n.gap)
            };
            (b, b.instances.iter().map(gap).collect())
        })
        .collect();

    let mut gaps = vec![Vec::new(); world.archetypes.len()];
    for (b, g) in &batches {
        gaps[b.archetype].extend_from_slice(g);
    }
    let total: usize = gaps.iter().map(Vec::len).sum();
    let mut order: Vec<usize> = (0..gaps.len()).filter(|&i| !gaps[i].is_empty()).collect();
    order.sort_by_key(|&i| gaps[i].len());
    let mut left = opts.max_instances.unwrap_or(total);
    // Distance limite par archétype, et nombre d'ex æquo encore admis à cette distance.
    let mut limits = vec![(f32::INFINITY, 0usize); gaps.len()];
    for (k, &i) in order.iter().enumerate() {
        let g = &mut gaps[i];
        let quota = g.len().min(left / (order.len() - k));
        left -= quota;
        limits[i] = if quota == 0 {
            (f32::NEG_INFINITY, 0)
        } else {
            g.sort_by(f32::total_cmp);
            let limit = g[quota - 1];
            (limit, quota - g.partition_point(|&d| d < limit))
        };
    }

    let mut kept = 0;
    let mut picks = Vec::new();
    for (batch, g) in batches {
        let (limit, ties) = &mut limits[batch.archetype];
        let mut pick = Pick { batch, near: Vec::new(), far: Vec::new() };
        for (inst, d) in batch.instances.iter().zip(g) {
            if d > *limit || (d == *limit && *ties == 0) {
                continue;
            }
            if d == *limit {
                *ties -= 1;
            }
            kept += 1;
            if d <= DETAIL_RANGE { &mut pick.near } else { &mut pick.far }.push(*inst);
        }
        if !(pick.near.is_empty() && pick.far.is_empty()) {
            picks.push(pick);
        }
    }
    Selection { picks, dropped: total - kept }
}

impl Selection<'_> {
    pub fn warning(&self) -> Option<String> {
        (self.dropped > 0).then(|| {
            format!("{} instances éloignées de la route écartées par le plafond", self.dropped)
        })
    }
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
        invert_green(&mut normal);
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

/// Panorama à exporter, ou `None` s'il est absent, vide ou désactivé.
pub fn backdrop<'a>(
    world: &'a World,
    opts: &ExportOptions,
) -> Result<Option<&'a Backdrop>, ExportError> {
    let Some(b) = world.backdrop.as_ref().filter(|_| opts.include_backdrop) else {
        return Ok(None);
    };
    let [w, h] = b.texture_size;
    let bytes = 4 * w as usize * h as usize;
    if bytes == 0 || b.albedo.len() != bytes || b.normal.len() != bytes {
        return Err(ExportError::InvalidMesh("backdrop".into()));
    }
    let mut visible = false;
    for s in &b.sectors {
        visible |= check("backdrop", &s.mesh)?;
    }
    Ok(visible.then_some(b))
}

pub struct BackdropPngs {
    pub albedo: Vec<u8>,
    pub normal: Vec<u8>,
}

/// Une seule image couvre tout l'horizon : son grand côté peut atteindre quatre fois
/// `texture_size`, au-delà elle est réduite.
pub fn backdrop_size(b: &Backdrop, texture_size: u32) -> [u32; 2] {
    let [w, h] = b.texture_size;
    let ratio = (4.0 * texture_size as f64 / w.max(h) as f64).min(1.0);
    [w, h].map(|v| ((v as f64 * ratio).round() as u32).max(1))
}

pub fn encode_backdrop(
    b: &Backdrop,
    texture_size: u32,
    flip_green: bool,
) -> Result<BackdropPngs, ExportError> {
    let [w, h] = b.texture_size;
    let size = backdrop_size(b, texture_size);
    let prepare = |rgba: &[u8]| {
        let rgb = rgb(rgba);
        if size == [w, h] {
            return rgb;
        }
        let img = image::RgbImage::from_raw(w, h, rgb).expect("dimensions vérifiées");
        imageops::resize(&img, size[0], size[1], imageops::FilterType::Triangle).into_raw()
    };
    let mut normal = prepare(&b.normal);
    if flip_green {
        invert_green(&mut normal);
    }
    Ok(BackdropPngs {
        albedo: encode_png(&prepare(&b.albedo), size, ExtendedColorType::Rgb8)?,
        normal: encode_png(&normal, size, ExtendedColorType::Rgb8)?,
    })
}

fn invert_green(rgb: &mut [u8]) {
    rgb.iter_mut().skip(1).step_by(3).for_each(|g| *g = 255 - *g);
}

/// Terrain orthophoto à exporter, ou `None` s'il est absent ou vide.
pub fn aerial(world: &World) -> Result<Option<&AerialTerrain>, ExportError> {
    let Some(a) = world.aerial.as_ref() else { return Ok(None) };
    let [w, h] = a.texture_size;
    let bytes = 4 * w as usize * h as usize;
    if bytes == 0 || a.albedo.len() != bytes {
        return Err(ExportError::InvalidMesh("aerial".into()));
    }
    let mut visible = false;
    for m in &a.meshes {
        visible |= check("aerial", &m.mesh)?;
    }
    Ok(visible.then_some(a))
}

pub fn encode_aerial(a: &AerialTerrain, texture_size: u32) -> Result<Vec<u8>, ExportError> {
    let [w, h] = a.texture_size;
    let max_side = (texture_size * 4).max(1024);
    let ratio = (max_side as f64 / w.max(h) as f64).min(1.0);
    let size = [w, h].map(|v| ((v as f64 * ratio).round() as u32).max(1));
    let rgb = rgb(&a.albedo);
    let data = if size == [w, h] {
        rgb
    } else {
        let img = image::RgbImage::from_raw(w, h, rgb).expect("dimensions vérifiées");
        imageops::resize(&img, size[0], size[1], imageops::FilterType::Triangle).into_raw()
    };
    encode_png(&data, size, ExtendedColorType::Rgb8)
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
