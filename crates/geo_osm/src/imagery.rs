//! Imagerie aérienne (orthophoto) : IGN BD ORTHO 20 cm en France, repli Esri World Imagery.

use crate::{
    Config, GeoError, Rect, cache, http, in_france_metro,
    tiles::{TILE_SIZE, check_image, tile_url, world_pixel},
};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use track_core::{AerialImagery, TrackProject};

pub const IGN_ORTHO_ATTRIBUTION: &str =
    "Imagerie : IGN – BD ORTHO® (Géoplateforme, Licence Ouverte Etalab 2.0)";
pub const WORLD_ORTHO_ATTRIBUTION: &str =
    "Imagerie : © Esri, Maxar, Earthstar Geographics, and the GIS User Community";

/// Marge autour du tracé, en mètres.
pub const MARGIN_M: f32 = 350.0;
// Une haie fait quatre à huit mètres : la photo doit rester sous deux mètres par pixel pour que
// le jeu la lise, sur une spéciale de plusieurs kilomètres.
const MAX_TILES: usize = 144;
const MAX_DIM: u32 = 3072;
const JPEG_QUALITY: u8 = 82;
const MIN_ZOOM: u8 = 13;
const MAX_ZOOM: u8 = 18;

#[derive(Debug, Clone)]
pub struct Imagery {
    pub image: AerialImagery,
    pub attribution: &'static str,
}

/// Télécharge, assemble, reprojette en repère local et encode l'orthophoto autour du tracé.
pub fn fetch_imagery(
    cfg: &Config,
    project: &TrackProject,
    progress: &dyn Fn(f32),
) -> Result<Imagery, GeoError> {
    let area =
        Rect::around_track(project, MARGIN_M).ok_or(GeoError::Invalid("tracé sans point"))?;
    let use_ign = in_france_metro(project.origin) && !cfg.endpoints.ign_ortho.is_empty();
    let use_world = !cfg.endpoints.world_ortho.is_empty();
    if !use_ign && !use_world {
        return Err(GeoError::Invalid("aucune source d'imagerie configurée"));
    }

    let proj = project.projection();
    let (north_west, south_east) = (proj.to_latlon(area.min), proj.to_latlon(area.max));
    let [w_m, h_m] = area.size();
    let mut zoom = MAX_ZOOM;
    let (first, cols, rows) = loop {
        let (a, b) = (world_pixel(north_west, zoom), world_pixel(south_east, zoom));
        let tile = |v: f64| (v / TILE_SIZE as f64).floor().max(0.0) as u32;
        let first = [tile(a[0] - 1.0), tile(a[1] - 1.0)];
        let last = [tile(b[0] + 1.0), tile(b[1] + 1.0)];
        let (cols, rows) = ((last[0] - first[0] + 1) as usize, (last[1] - first[1] + 1) as usize);
        let px_m = w_m as f64 / (b[0] - a[0]).max(1e-9);
        // Environ 0,35 à 1,2 m/px suffit largement pour la texture.
        let too_fine = px_m < 0.35;
        if zoom <= MIN_ZOOM || (cols * rows <= MAX_TILES && !too_fine) {
            break (first, cols, rows);
        }
        zoom -= 1;
    };

    let wrap = 1u32 << zoom;
    let tile_ids: Vec<(u8, u32, u32)> = (0..rows as u32)
        .flat_map(|j| (0..cols as u32).map(move |i| [i, j]))
        .map(|[i, j]| (zoom, (first[0] + i) % wrap, (first[1] + j).min(wrap - 1)))
        .collect();

    let primary = if use_ign { &cfg.endpoints.ign_ortho } else { &cfg.endpoints.world_ortho };
    let fallback = (use_ign && use_world).then_some(cfg.endpoints.world_ortho.as_str());
    let (tiles, used_fallback) = download_ortho(cfg, &tile_ids, primary, fallback, progress)?;

    let attribution =
        if use_ign && !used_fallback { IGN_ORTHO_ATTRIBUTION } else { WORLD_ORTHO_ATTRIBUTION };

    let aspect = (w_m / h_m.max(1.0)).clamp(0.1, 10.0);
    let (mut out_w, mut out_h) = if aspect >= 1.0 {
        (MAX_DIM, (MAX_DIM as f32 / aspect).round() as u32)
    } else {
        ((MAX_DIM as f32 * aspect).round() as u32, MAX_DIM)
    };
    out_w = (out_w.clamp(64, MAX_DIM) / 8) * 8;
    out_h = (out_h.clamp(64, MAX_DIM) / 8) * 8;

    let mosaic = OrthoMosaic { first, cols, rows, tiles };
    let mut rgb = vec![0u8; (out_w * out_h * 3) as usize];
    for py in 0..out_h {
        let v = (py as f32 + 0.5) / out_h as f32;
        let z_m = area.min[1] + v * h_m;
        for px in 0..out_w {
            let u = (px as f32 + 0.5) / out_w as f32;
            let x_m = area.min[0] + u * w_m;
            let [wx, wy] = world_pixel(proj.to_latlon([x_m, z_m]), zoom);
            let c = mosaic.sample(wx, wy);
            let idx = ((py * out_w + px) * 3) as usize;
            rgb[idx..idx + 3].copy_from_slice(&c);
        }
    }

    let mut jpeg = Vec::with_capacity((out_w * out_h / 6) as usize);
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY);
    encoder
        .encode(&rgb, out_w, out_h, image::ExtendedColorType::Rgb8)
        .map_err(|e| GeoError::decode("encodage JPEG", e))?;

    Ok(Imagery {
        image: AerialImagery { min: area.min, size: [w_m, h_m], dimensions: [out_w, out_h], jpeg },
        attribution,
    })
}

fn download_ortho(
    cfg: &Config,
    ids: &[(u8, u32, u32)],
    primary: &str,
    fallback: Option<&str>,
    progress: &dyn Fn(f32),
) -> Result<(Vec<RgbImage>, bool), GeoError> {
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        for _ in 0..ids.len().min(4) {
            let (tx, next) = (tx.clone(), &next);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(z, x, y)) = ids.get(i) else { break };
                    let res = fetch_one_tile(cfg, z, x, y, primary, fallback);
                    if tx.send((i, res)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut out: Vec<Option<RgbImage>> = vec![None; ids.len()];
        let mut used_fallback = false;
        for (done, (i, item)) in rx.into_iter().enumerate() {
            let (img, fb) = item?;
            used_fallback |= fb;
            out[i] = Some(img);
            progress((done + 1) as f32 / ids.len() as f32);
        }
        Ok((out.into_iter().map(|o| o.expect("tuile présente")).collect(), used_fallback))
    })
}

fn fetch_one_tile(
    cfg: &Config,
    z: u8,
    x: u32,
    y: u32,
    primary: &str,
    fallback: Option<&str>,
) -> Result<(RgbImage, bool), GeoError> {
    let load = |tmpl: &str| -> Result<RgbImage, GeoError> {
        let url = tile_url(tmpl, z, x, y);
        let entry =
            cache::Entry { category: "ortho", key: &url, ttl: cache::DAY * 90, check: check_image };
        let bytes = cache::get_or_fetch(cfg, entry, || {
            http::with_retries(cfg, std::slice::from_ref(&url), 2, |u| http::get(cfg, u, 30))
        })?;
        if bytes.len() < 800 {
            return Err(GeoError::decode("tuile ortho", "tuile vide"));
        }
        let img = image::load_from_memory(&bytes)
            .map_err(|e| GeoError::decode("tuile ortho", e))?
            .to_rgb8();
        if img.dimensions() != (TILE_SIZE, TILE_SIZE) {
            return Err(GeoError::decode("tuile ortho", "dimensions inattendues"));
        }
        Ok(img)
    };
    match load(primary) {
        Ok(img) => Ok((img, false)),
        Err(first) => match fallback {
            Some(fb) => load(fb).map(|img| (img, true)).map_err(|_| first),
            None => Err(first),
        },
    }
}

struct OrthoMosaic {
    first: [u32; 2],
    cols: usize,
    rows: usize,
    tiles: Vec<RgbImage>,
}

impl OrthoMosaic {
    fn at(&self, i: i64, j: i64) -> [f32; 3] {
        const N: i64 = TILE_SIZE as i64;
        let i = i.clamp(0, self.cols as i64 * N - 1) as usize;
        let j = j.clamp(0, self.rows as i64 * N - 1) as usize;
        let tile = &self.tiles[(j / TILE_SIZE as usize) * self.cols + i / TILE_SIZE as usize];
        let p = tile.get_pixel((i % TILE_SIZE as usize) as u32, (j % TILE_SIZE as usize) as u32).0;
        [p[0] as f32, p[1] as f32, p[2] as f32]
    }

    fn sample(&self, px: f64, py: f64) -> [u8; 3] {
        const N: f64 = TILE_SIZE as f64;
        let x = px - 0.5 - self.first[0] as f64 * N;
        let y = py - 0.5 - self.first[1] as f64 * N;
        let (ix, iy) = (x.floor() as i64, y.floor() as i64);
        let (tx, ty) = ((x - ix as f64) as f32, (y - iy as f64) as f32);
        let (a, b) = (self.at(ix, iy), self.at(ix + 1, iy));
        let (c, d) = (self.at(ix, iy + 1), self.at(ix + 1, iy + 1));
        std::array::from_fn(|k| {
            let top = a[k] * (1.0 - tx) + b[k] * tx;
            let bot = c[k] * (1.0 - tx) + d[k] * tx;
            (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8
        })
    }
}
