//! Relief : tuiles Terrarium (Terrain Tiles), avec repli sur Open-Elevation.

use crate::{
    Config, GeoError, Rect, cache, http,
    tiles::{TILE_SIZE, tile_url, world_pixel},
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use track_core::{LatLon, Projection, TerrainGrid};

/// Mentions exigées par <https://github.com/tilezen/joerd/blob/master/docs/attribution.md>.
/// La liste est mondiale : la source dépend du lieu et du niveau de zoom.
pub const TERRAIN_TILES_ATTRIBUTION: &str = "Relief : Terrain Tiles (Mapzen / Tilezen, AWS Open Data). \
ArcticDEM terrain data DEM(s) were created from DigitalGlobe, Inc., imagery and funded under National Science Foundation awards 1043681, 1559691, and 1542736; \
Australia terrain data © Commonwealth of Australia (Geoscience Australia) 2017; \
Austria terrain data © offene Daten Österreichs – Digitales Geländemodell (DGM) Österreich; \
Canada terrain data contains information licensed under the Open Government Licence – Canada; \
Europe terrain data produced using Copernicus data and information funded by the European Union - EU-DEM layers; \
Global ETOPO1 terrain data U.S. National Oceanic and Atmospheric Administration; \
Mexico terrain data source: INEGI, Continental relief, 2016; \
New Zealand terrain data Copyright 2011 Crown copyright (c) Land Information New Zealand and the New Zealand Government (All rights reserved); \
Norway terrain data © Kartverket; \
United Kingdom terrain data © Environment Agency copyright and/or database right 2015. All rights reserved; \
United States 3DEP (formerly NED) and global GMTED2010 and SRTM terrain data courtesy of the U.S. Geological Survey.";
pub const OPEN_ELEVATION_ATTRIBUTION: &str =
    "Relief : Open-Elevation (SRTM data courtesy of the U.S. Geological Survey)";

/// Marge de relief autour du tracé, en mètres.
pub const MARGIN_M: f32 = 600.0;
pub const MAX_AREA_KM2: f32 = 900.0;
const TARGET_CELL_M: f32 = 9.0;
const MAX_NODES: f32 = 1_000_000.0;
const MAX_TILES: usize = 64;

#[derive(Debug, Clone)]
pub struct Terrain {
    pub grid: TerrainGrid,
    pub attribution: &'static str,
    /// Présent si la source principale a échoué.
    pub warning: Option<String>,
}

/// Pas de grille adapté à la surface : environ 9 m, plus grossier pour les grandes zones.
pub fn cell_for(area: &Rect) -> f32 {
    let [w, h] = area.size();
    (w * h / MAX_NODES).sqrt().max(TARGET_CELL_M)
}

/// Relief de la zone locale `area` autour de `origin`. `progress` reçoit 0 à 1.
pub fn fetch_terrain(
    cfg: &Config,
    origin: LatLon,
    area: &Rect,
    cell: f32,
    progress: &dyn Fn(f32),
) -> Result<Terrain, GeoError> {
    let [w, h] = area.size();
    let valid = cell.is_finite() && cell >= 1.0 && w.is_finite() && h.is_finite();
    if !valid || w < cell || h < cell || !origin.is_valid() {
        return Err(GeoError::Invalid("zone de relief vide"));
    }
    if area.area_km2() > MAX_AREA_KM2 || w * h / (cell * cell) > 4.0 * MAX_NODES {
        return Err(GeoError::AreaTooLarge(area.area_km2(), MAX_AREA_KM2));
    }
    let proj = Projection::new(origin);
    match terrarium(cfg, &proj, area, cell, progress) {
        Ok(grid) => Ok(Terrain { grid, attribution: TERRAIN_TILES_ATTRIBUTION, warning: None }),
        Err(first) => {
            log::warn!("Terrarium : {first} ; essai avec Open-Elevation");
            match open_elevation(cfg, &proj, area, cell) {
                Ok(grid) => Ok(Terrain {
                    grid,
                    attribution: OPEN_ELEVATION_ATTRIBUTION,
                    warning: Some(format!(
                        "Relief détaillé indisponible ({first}) : relief grossier utilisé"
                    )),
                }),
                Err(second) => {
                    log::warn!("Open-Elevation : {second}");
                    Err(first)
                }
            }
        }
    }
}

fn terrarium(
    cfg: &Config,
    proj: &Projection,
    area: &Rect,
    cell: f32,
    progress: &dyn Fn(f32),
) -> Result<TerrainGrid, GeoError> {
    let (north_west, south_east) = (proj.to_latlon(area.min), proj.to_latlon(area.max));
    let mut zoom = 15u8;
    let (first, cols, rows) = loop {
        // Deux pixels de marge pour l'interpolation bicubique.
        let (a, b) = (world_pixel(north_west, zoom), world_pixel(south_east, zoom));
        let tile = |v: f64| (v / TILE_SIZE as f64).floor().max(0.0) as u32;
        let first = [tile(a[0] - 2.0), tile(a[1] - 2.0)];
        let last = [tile(b[0] + 2.0), tile(b[1] + 2.0)];
        let (cols, rows) = ((last[0] - first[0] + 1) as usize, (last[1] - first[1] + 1) as usize);
        let resolution = area.size()[0] as f64 / (b[0] - a[0]).max(1e-9);
        // Inutile de charger plus fin que la grille demandée.
        let coarser_is_enough = resolution * 2.0 <= cell as f64 * 1.05;
        if zoom <= 5 || (cols * rows <= MAX_TILES && !coarser_is_enough) {
            break (first, cols, rows);
        }
        zoom -= 1;
    };
    let wrap = 1u32 << zoom;
    let tiles: Vec<[u32; 2]> = (0..rows as u32)
        .flat_map(|j| (0..cols as u32).map(move |i| [i, j]))
        .map(|[i, j]| [(first[0] + i) % wrap, (first[1] + j).min(wrap - 1)])
        .collect();
    let mosaic = Mosaic { first, cols, rows, tiles: download(cfg, zoom, &tiles, progress)? };
    Ok(resample(area, cell, |x, z| {
        let [px, py] = world_pixel(proj.to_latlon([x, z]), zoom);
        mosaic.sample(px, py)
    }))
}

/// Télécharge en parallèle ; `progress` reste appelé depuis le thread courant.
fn download(
    cfg: &Config,
    zoom: u8,
    tiles: &[[u32; 2]],
    progress: &dyn Fn(f32),
) -> Result<Vec<Vec<f32>>, GeoError> {
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        for _ in 0..tiles.len().min(4) {
            let (tx, next) = (tx.clone(), &next);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&[x, y]) = tiles.get(i) else { break };
                    if tx.send((i, terrarium_tile(cfg, zoom, x, y))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut out = vec![Vec::new(); tiles.len()];
        // Sortir à la première erreur ferme le canal, ce qui arrête les autres threads.
        for (done, (i, tile)) in rx.into_iter().enumerate() {
            out[i] = tile?;
            progress((done + 1) as f32 / tiles.len() as f32);
        }
        Ok(out)
    })
}

fn terrarium_tile(cfg: &Config, z: u8, x: u32, y: u32) -> Result<Vec<f32>, GeoError> {
    let url = tile_url(&cfg.endpoints.terrarium, z, x, y);
    let entry = cache::Entry {
        category: "terrarium",
        key: &url,
        ttl: cache::DAY * 365,
        check: |b| decode_terrarium(b).map(|_| ()),
    };
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, std::slice::from_ref(&url), 2, |u| http::get(cfg, u, 30))
    })?;
    decode_terrarium(&bytes)
}

/// Altitudes d'une tuile : `R·256 + G + B/256 − 32768`.
fn decode_terrarium(bytes: &[u8]) -> Result<Vec<f32>, GeoError> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| GeoError::decode("tuile Terrarium", e))?
        .to_rgb8();
    if img.dimensions() != (TILE_SIZE, TILE_SIZE) {
        return Err(GeoError::decode("tuile Terrarium", "dimensions inattendues"));
    }
    let heights: Vec<f32> = img
        .pixels()
        .map(|p| p[0] as f32 * 256.0 + p[1] as f32 + p[2] as f32 / 256.0 - 32768.0)
        .collect();
    if heights.iter().any(|h| !(-12_000.0..=9_000.0).contains(h)) {
        return Err(GeoError::decode("tuile Terrarium", "altitudes manquantes"));
    }
    Ok(heights)
}

struct Mosaic {
    first: [u32; 2],
    cols: usize,
    rows: usize,
    tiles: Vec<Vec<f32>>,
}

impl Mosaic {
    /// Interpolation bicubique à une position en pixels du monde.
    fn sample(&self, px: f64, py: f64) -> f32 {
        const N: usize = TILE_SIZE as usize;
        // Les valeurs sont au centre des pixels.
        let x = px - 0.5 - self.first[0] as f64 * N as f64;
        let y = py - 0.5 - self.first[1] as f64 * N as f64;
        bicubic(x, y, |i, j| {
            let i = i.clamp(0, (self.cols * N - 1) as i64) as usize;
            let j = j.clamp(0, (self.rows * N - 1) as i64) as usize;
            self.tiles[(j / N) * self.cols + i / N][(j % N) * N + i % N]
        })
    }
}

fn bicubic(x: f64, y: f64, at: impl Fn(i64, i64) -> f32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let weights = |t: f32| {
        [
            ((-0.5 * t + 1.0) * t - 0.5) * t,
            (1.5 * t - 2.5) * t * t + 1.0,
            ((-1.5 * t + 2.0) * t + 0.5) * t,
            (0.5 * t - 0.5) * t * t,
        ]
    };
    let (wx, wy) = (weights((x - ix) as f32), weights((y - iy) as f32));
    let mut h = 0.0;
    for (j, wy) in wy.iter().enumerate() {
        for (i, wx) in wx.iter().enumerate() {
            h += wx * wy * at(ix as i64 + i as i64 - 1, iy as i64 + j as i64 - 1);
        }
    }
    h
}

/// Remplit la grille couvrant `area`, puis atténue le bruit du modèle source.
fn resample(area: &Rect, cell: f32, f: impl FnMut(f32, f32) -> f32) -> TerrainGrid {
    let [w, h] = area.size();
    let nodes = |len: f32| (len / cell).ceil() as u32 + 1;
    let mut grid = TerrainGrid::from_fn(area.min, cell, nodes(w), nodes(h), f);
    let (nx, nz) = (grid.nx as usize, grid.nz as usize);
    let blur = |src: &[f32], n: usize, stride: usize, line: usize, i: usize| {
        let at = |k: usize| src[line + k * stride];
        // Les bords restent tels quels pour ne pas aplatir la pente.
        if i == 0 || i + 1 == n { at(i) } else { (at(i - 1) + 2.0 * at(i) + at(i + 1)) * 0.25 }
    };
    let src = std::mem::take(&mut grid.heights);
    let rows: Vec<f32> = (0..nx * nz).map(|k| blur(&src, nx, 1, k - k % nx, k % nx)).collect();
    grid.heights = (0..nx * nz).map(|k| blur(&rows, nz, nx, k % nx, k / nx)).collect();
    grid
}

/// Relief grossier (données SRTM), interpolé vers le pas demandé.
fn open_elevation(
    cfg: &Config,
    proj: &Projection,
    area: &Rect,
    cell: f32,
) -> Result<TerrainGrid, GeoError> {
    #[derive(serde::Deserialize)]
    struct Reply {
        results: Vec<Point>,
    }
    #[derive(serde::Deserialize)]
    struct Point {
        elevation: f32,
    }
    const MAX_POINTS: f32 = 1600.0;
    const BATCH: usize = 400;

    let [w, h] = area.size();
    let coarse = (w * h / MAX_POINTS).sqrt().max(60.0);
    let (nx, nz) = ((w / coarse).ceil() as usize + 1, (h / coarse).ceil() as usize + 1);
    let points: Vec<LatLon> = (0..nx * nz)
        .map(|k| {
            let (i, j) = ((k % nx) as f32, (k / nx) as f32);
            proj.to_latlon([area.min[0] + i * coarse, area.min[1] + j * coarse])
        })
        .collect();
    let mut heights: Vec<f32> = Vec::with_capacity(points.len());
    for batch in points.chunks(BATCH) {
        let locations: Vec<_> = batch
            .iter()
            .map(|p| serde_json::json!({ "latitude": p.lat, "longitude": p.lon }))
            .collect();
        let body = serde_json::json!({ "locations": locations }).to_string();
        let url = &cfg.endpoints.open_elevation;
        let key = format!("{url} {body}");
        let entry = cache::Entry {
            category: "elevation",
            key: &key,
            ttl: cache::DAY * 365,
            check: |b| {
                serde_json::from_slice::<Reply>(b)
                    .map(|_| ())
                    .map_err(|e| GeoError::decode("Open-Elevation", e))
            },
        };
        let bytes = cache::get_or_fetch(cfg, entry, || {
            http::with_retries(cfg, std::slice::from_ref(url), 2, |u| {
                http::post(cfg, u, "application/json", &body, 60)
            })
        })?;
        let reply: Reply =
            serde_json::from_slice(&bytes).map_err(|e| GeoError::decode("Open-Elevation", e))?;
        if reply.results.len() != batch.len() {
            return Err(GeoError::decode("Open-Elevation", "nombre de points incorrect"));
        }
        heights.extend(reply.results.iter().map(|p| p.elevation));
    }
    Ok(resample(area, cell, |x, z| {
        let (fx, fz) = ((x - area.min[0]) / coarse, (z - area.min[1]) / coarse);
        bicubic(fx as f64, fz as f64, |i, j| {
            let (i, j) = (i.clamp(0, nx as i64 - 1), j.clamp(0, nz as i64 - 1));
            heights[j as usize * nx + i as usize]
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(f: impl Fn(u32, u32) -> f32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(TILE_SIZE, TILE_SIZE, |x, y| {
            let v = ((f(x, y) + 32768.0) * 256.0) as u32;
            image::Rgb([(v >> 16) as u8, (v >> 8) as u8, v as u8])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn terrarium_decoding_follows_the_documented_formula() {
        let h = decode_terrarium(&png(|x, y| 850.25 + x as f32 - y as f32 * 0.5)).unwrap();
        assert!((h[0] - 850.25).abs() < 0.01);
        assert!((h[256 * 10 + 4] - 849.25).abs() < 0.01);
        assert!(decode_terrarium(&png(|_, _| -32768.0)).is_err());
        assert!(decode_terrarium(b"<html>").is_err());
    }

    #[test]
    fn mosaic_is_continuous_across_tiles() {
        let slope =
            |ox: u32| (0..256 * 256).map(|k| (ox + k % 256) as f32 * 2.0).collect::<Vec<f32>>();
        let m = Mosaic { first: [10, 20], cols: 2, rows: 1, tiles: vec![slope(0), slope(256)] };
        for dx in 0..20 {
            let x = 250.0 + dx as f64 * 0.7;
            let h = m.sample(2560.0 + x + 0.5, 20.0 * 256.0 + 100.0);
            assert!((h - 2.0 * x as f32).abs() < 1e-2, "{x} {h}");
        }
    }
}
