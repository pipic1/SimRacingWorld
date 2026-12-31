//! Relief : tuiles Terrarium (Terrain Tiles), avec repli sur Open-Elevation.

use crate::{
    Config, GeoError, Rect, cache, http,
    tiles::{TILE_SIZE, tile_url, world_pixel},
};
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use track_core::{LatLon, Panorama, Projection, TerrainGrid};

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
pub const IGN_ALTI_ATTRIBUTION: &str =
    "Relief : IGN – RGE ALTI 1 m / LiDAR HD (Géoplateforme, Licence Ouverte Etalab 2.0)";
pub const OPEN_ELEVATION_ATTRIBUTION: &str =
    "Relief : Open-Elevation (SRTM data courtesy of the U.S. Geological Survey)";

/// Marge de relief autour du tracé, en mètres.
pub const MARGIN_M: f32 = 600.0;
pub const MAX_AREA_KM2: f32 = 900.0;
const TARGET_CELL_M: f32 = 9.0;
const TARGET_CELL_M_HR: f32 = 2.0;
const MAX_NODES: f32 = 1_000_000.0;
const MAX_TILES: usize = 64;

/// Portée du panorama : le Mont Blanc se voit encore à 100 km d'un col dégagé.
pub const PANORAMA_RADIUS_M: f32 = 100_000.0;
const PANORAMA_RINGS: usize = 150;
const PANORAMA_AZIMUTHS: u32 = 2048;
/// Rayon couvert par un niveau de zoom, en largeurs de tuile : fixe le nombre de
/// tuiles à environ 25 par niveau, plus 50 pour le dernier.
const TILES_PER_RADIUS: f64 = 2.3;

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

/// Pas de grille tenant compte des sources haute résolution disponibles (2 m en France).
pub fn cell_for_origin(origin: LatLon, area: &Rect) -> f32 {
    let [w, h] = area.size();
    let min_cell = if crate::in_france_metro(origin) { TARGET_CELL_M_HR } else { TARGET_CELL_M };
    (w * h / MAX_NODES).sqrt().max(min_cell)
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
    if crate::in_france_metro(origin) && !cfg.endpoints.ign_elevation.is_empty() {
        match ign_rge_alti(cfg, &proj, area, cell, progress) {
            Ok(grid) => {
                return Ok(Terrain { grid, attribution: IGN_ALTI_ATTRIBUTION, warning: None });
            }
            Err(e) => log::warn!("IGN RGE ALTI : {e} ; essai avec Terrarium"),
        }
    }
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

/// Relief IGN RGE ALTI 1 m (France métropolitaine) via WMS-R `image/x-bil;bits=32`.
fn ign_rge_alti(
    cfg: &Config,
    proj: &Projection,
    area: &Rect,
    cell: f32,
    progress: &dyn Fn(f32),
) -> Result<TerrainGrid, GeoError> {
    const CHUNK: usize = 512;
    let [w, h] = area.size();
    let nx = (w / cell).ceil() as usize + 1;
    let nz = (h / cell).ceil() as usize + 1;
    let cols = nx.div_ceil(CHUNK);
    let rows = nz.div_ceil(CHUNK);
    type ChunkBounds = (usize, usize, usize, usize);
    let jobs: Vec<ChunkBounds> = (0..rows)
        .flat_map(|rz| (0..cols).map(move |rx| (rx * CHUNK, rz * CHUNK)))
        .map(|(x0, z0)| (x0, z0, (x0 + CHUNK).min(nx), (z0 + CHUNK).min(nz)))
        .collect();

    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    let base = cfg.endpoints.ign_elevation.as_str();
    let parts: Vec<(ChunkBounds, Vec<f32>)> = std::thread::scope(|s| {
        for _ in 0..jobs.len().min(4) {
            let (tx, next, jobs) = (tx.clone(), &next, &jobs);
            s.spawn(move || {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(&(x0, z0, x1, z1)) = jobs.get(i) else { break };
                    let (bw, bh) = (x1 - x0, z1 - z0);
                    let nw = proj.to_latlon([
                        area.min[0] + (x0 as f32 - 0.5) * cell,
                        area.min[1] + (z0 as f32 - 0.5) * cell,
                    ]);
                    let se = proj.to_latlon([
                        area.min[0] + (x1 as f32 - 0.5) * cell,
                        area.min[1] + (z1 as f32 - 0.5) * cell,
                    ]);
                    let url = format!(
                        "{base}?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetMap\
&LAYERS=ELEVATION.ELEVATIONGRIDCOVERAGE.HIGHRES&STYLES=&CRS=EPSG:4326\
&BBOX={:.8},{:.8},{:.8},{:.8}&WIDTH={bw}&HEIGHT={bh}&FORMAT=image/x-bil;bits=32",
                        se.lat, nw.lon, nw.lat, se.lon
                    );
                    let res = ign_bil_chunk(cfg, &url, bw, bh);
                    if tx.send(((x0, z0, x1, z1), res)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut out = Vec::with_capacity(jobs.len());
        for (done, (bounds, res)) in rx.into_iter().enumerate() {
            out.push((bounds, res?));
            progress((done + 1) as f32 / jobs.len() as f32);
        }
        Ok::<_, GeoError>(out)
    })?;

    let mut heights = vec![f32::NAN; nx * nz];
    for ((x0, z0, x1, z1), data) in parts {
        let bw = x1 - x0;
        for j in 0..(z1 - z0) {
            let dst = (z0 + j) * nx + x0;
            let src = j * bw;
            heights[dst..dst + bw].copy_from_slice(&data[src..src + bw]);
        }
    }

    let is_nodata = |v: f32| !v.is_finite() || !(-1000.0..=9000.0).contains(&v);
    let missing = heights.iter().filter(|&&v| is_nodata(v)).count();
    if missing * 5 > heights.len() * 2 {
        return Err(GeoError::decode("IGN RGE ALTI", "hors couverture"));
    }
    if missing > 0 {
        let fallback = terrarium(cfg, proj, area, cell, &|_| {}).ok();
        for (k, val) in heights.iter_mut().enumerate() {
            if is_nodata(*val) {
                *val = fallback.as_ref().map(|g| g.heights[k]).unwrap_or(0.0);
            }
        }
    }
    // Le WMS-R IGN en `image/x-bil;bits=32` rééchantillonne au plus proche voisin, ce qui
    // crée des marches d'escalier et des stries horizontales/verticales sur les pentes.
    clean_ign_grid(&mut heights, nx, nz);
    Ok(TerrainGrid { min: area.min, cell, nx: nx as u32, nz: nz as u32, heights })
}

/// Supprime les marches d'escalier (plus proche voisin du WMS-R IGN) et les stries de
/// rééchantillonnage tout en préservant les plans d'eau plats et le relief réel.
fn clean_ign_grid(heights: &mut [f32], nx: usize, nz: usize) {
    if nx < 3 || nz < 3 {
        return;
    }
    // 1) Reconstruit des pentes continues à travers les paliers dupliqués (2 à 6 pixels identiques).
    let mut line = vec![0.0f32; nx.max(nz)];
    let mut anchors: Vec<(f32, f32)> = Vec::with_capacity(nx.max(nz));
    for z in 0..nz {
        let row = &mut heights[z * nx..(z + 1) * nx];
        destaircase_line(row, &mut anchors);
    }
    for x in 0..nx {
        for z in 0..nz {
            line[z] = heights[z * nx + x];
        }
        destaircase_line(&mut line[..nz], &mut anchors);
        for z in 0..nz {
            heights[z * nx + x] = line[z];
        }
    }
    // 2) Passe-bas gaussien séparable (4 passes [1,2,1]/4, σ ≈ 1,41 maille) pour effacer les
    // sauts résiduels de phase (+2/+3 pixels) et les raccords de tuiles 512×512.
    smooth_binomial(heights, nx, nz, 4);
}

fn destaircase_line(vals: &mut [f32], anchors: &mut Vec<(f32, f32)>) {
    const FLAT_EPS: f32 = 1e-4;
    const MAX_STAIR_RUN: usize = 6;
    let n = vals.len();
    if n < 3 {
        return;
    }
    anchors.clear();
    let mut i = 0;
    while i < n {
        let v = vals[i];
        let mut j = i + 1;
        while j < n && (vals[j] - v).abs() <= FLAT_EPS {
            j += 1;
        }
        let len = j - i;
        if len <= MAX_STAIR_RUN {
            anchors.push((0.5 * (i + j - 1) as f32, v));
        } else {
            // Long plateau réel (lac, plaine) : reste plat à l'intérieur.
            anchors.push((i as f32 + 1.0, v));
            anchors.push(((j - 1) as f32 - 1.0, v));
        }
        i = j;
    }
    if anchors.len() < 2 {
        return;
    }
    let mut seg = 0usize;
    for (k, out) in vals.iter_mut().enumerate() {
        let x = k as f32;
        if x <= anchors[0].0 {
            *out = anchors[0].1;
            continue;
        }
        while seg + 1 < anchors.len() && x > anchors[seg + 1].0 {
            seg += 1;
        }
        if seg + 1 >= anchors.len() {
            *out = anchors[anchors.len() - 1].1;
        } else {
            let (x0, y0) = anchors[seg];
            let (x1, y1) = anchors[seg + 1];
            let t = ((x - x0) / (x1 - x0).max(1e-6)).clamp(0.0, 1.0);
            *out = y0 + (y1 - y0) * t;
        }
    }
}

fn smooth_binomial(heights: &mut [f32], nx: usize, nz: usize, passes: usize) {
    let mut tmp = vec![0.0f32; nx * nz];
    for _ in 0..passes {
        for z in 0..nz {
            let row = z * nx;
            tmp[row] = heights[row];
            tmp[row + nx - 1] = heights[row + nx - 1];
            for x in 1..nx - 1 {
                tmp[row + x] =
                    (heights[row + x - 1] + 2.0 * heights[row + x] + heights[row + x + 1]) * 0.25;
            }
        }
        for x in 0..nx {
            heights[x] = tmp[x];
            heights[(nz - 1) * nx + x] = tmp[(nz - 1) * nx + x];
        }
        for z in 1..nz - 1 {
            let row = z * nx;
            for x in 0..nx {
                heights[row + x] =
                    (tmp[row - nx + x] + 2.0 * tmp[row + x] + tmp[row + nx + x]) * 0.25;
            }
        }
    }
}

fn ign_bil_chunk(cfg: &Config, url: &str, bw: usize, bh: usize) -> Result<Vec<f32>, GeoError> {
    fn check_bil(b: &[u8]) -> Result<(), GeoError> {
        if !b.is_empty() && b.len().is_multiple_of(4) && !b.starts_with(b"<") {
            Ok(())
        } else {
            Err(GeoError::decode("IGN RGE ALTI", "réponse BIL invalide"))
        }
    }
    let entry =
        cache::Entry { category: "ign_alti", key: url, ttl: cache::DAY * 365, check: check_bil };
    let bytes = cache::get_or_fetch(cfg, entry, || {
        http::with_retries(cfg, std::slice::from_ref(&url.to_owned()), 2, |u| http::get(cfg, u, 30))
    })?;
    decode_bil_f32(&bytes, bw, bh)
}

fn decode_bil_f32(bytes: &[u8], bw: usize, bh: usize) -> Result<Vec<f32>, GeoError> {
    if bytes.len() != bw * bh * 4 {
        return Err(GeoError::decode("IGN RGE ALTI", "taille BIL inattendue"));
    }
    Ok(bytes.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect())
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
        if zoom <= MIN_ZOOM || (cols * rows <= MAX_TILES && !coarser_is_enough) {
            break (first, cols, rows);
        }
        zoom -= 1;
    };
    let wrap = 1u32 << zoom;
    let tiles: Vec<TileId> = (0..rows as u32)
        .flat_map(|j| (0..cols as u32).map(move |i| [i, j]))
        .map(|[i, j]| (zoom, (first[0] + i) % wrap, (first[1] + j).min(wrap - 1)))
        .collect();
    let mosaic = Mosaic { first, cols, rows, tiles: download(cfg, &tiles, progress)? };
    Ok(resample(area, cell, |x, z| {
        let [px, py] = world_pixel(proj.to_latlon([x, z]), zoom);
        mosaic.sample(px, py)
    }))
}

/// `(zoom, x, y)`.
type TileId = (u8, u32, u32);

/// Télécharge en parallèle ; `progress` reste appelé depuis le thread courant.
fn download(
    cfg: &Config,
    tiles: &[TileId],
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
                    let Some(&(zoom, x, y)) = tiles.get(i) else { break };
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
    let mut heights = decode_terrarium(&bytes)?;
    // Le jeu de données a des tuiles vides à certains zooms (raccord du 45e parallèle au
    // Lautaret, par exemple) : le zoom inférieur les comble.
    if has_holes(&heights) {
        if z <= MIN_ZOOM {
            return Err(GeoError::decode("tuile Terrarium", "altitudes manquantes"));
        }
        fill_holes(&mut heights, &terrarium_tile(cfg, z - 1, x / 2, y / 2)?, [x % 2, y % 2]);
    }
    Ok(heights)
}

/// Écart impossible entre deux pixels voisins : donnée absente ou mélangée à de l'absence.
const MAX_JUMP_M: f32 = 1000.0;
const MIN_ZOOM: u8 = 5;

fn has_holes(heights: &[f32]) -> bool {
    const N: usize = TILE_SIZE as usize;
    let jump = |k: usize, next: usize| (heights[k] - heights[next]).abs() > MAX_JUMP_M;
    heights.iter().any(|h| *h < -12_000.0)
        || (0..N * N)
            .any(|k| (k % N + 1 < N && jump(k, k + 1)) || (k + N < N * N && jump(k, k + N)))
}

/// Remplace les pixels aberrants par ceux de la tuile parente, dont `heights` est le
/// quart `[colonne, ligne]`.
fn fill_holes(heights: &mut [f32], parent: &[f32], quarter: [u32; 2]) {
    const N: i64 = TILE_SIZE as i64;
    let coarse: Vec<f32> = (0..N * N)
        .map(|k| {
            let at = |v: i64, q: u32| ((q as i64 * N + v) as f64 + 0.5) * 0.5 - 0.5;
            bicubic(at(k % N, quarter[0]), at(k / N, quarter[1]), |i, j| {
                parent[(j.clamp(0, N - 1) * N + i.clamp(0, N - 1)) as usize]
            })
        })
        .collect();
    let bad: Vec<bool> = heights.iter().zip(&coarse).map(|(a, b)| (a - b).abs() > 400.0).collect();
    for k in 0..N * N {
        // Voisinage compris : l'interpolation du jeu de données y a mélangé du vide.
        let near = (-2..=2).any(|dj| {
            (-2..=2).any(|di| {
                let (i, j) = (k % N + di, k / N + dj);
                (0..N).contains(&i) && (0..N).contains(&j) && bad[(j * N + i) as usize]
            })
        });
        if near {
            heights[k as usize] = coarse[k as usize];
        }
    }
}

/// Altitudes d'une tuile : `R·256 + G + B/256 − 32768`.
fn decode_terrarium(bytes: &[u8]) -> Result<Vec<f32>, GeoError> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| GeoError::decode("tuile Terrarium", e))?
        .to_rgb8();
    if img.dimensions() != (TILE_SIZE, TILE_SIZE) {
        return Err(GeoError::decode("tuile Terrarium", "dimensions inattendues"));
    }
    Ok(img
        .pixels()
        .map(|p| p[0] as f32 * 256.0 + p[1] as f32 + p[2] as f32 / 256.0 - 32768.0)
        .collect())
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

/// Relief lointain autour de `terrain`, l'emprise du relief détaillé. Le premier anneau
/// est à l'intérieur de cette emprise. `progress` reçoit 0 à 1.
pub fn fetch_panorama(
    cfg: &Config,
    origin: LatLon,
    terrain: &Rect,
    progress: &dyn Fn(f32),
) -> Result<Panorama, GeoError> {
    let [w, h] = terrain.size();
    let inner = w.min(h) * 0.5 * 0.9;
    if !origin.is_valid() || !inner.is_finite() || !(50.0..30_000.0).contains(&inner) {
        return Err(GeoError::Invalid("emprise du relief inutilisable"));
    }
    let proj = Projection::new(origin);
    let center = [(terrain.min[0] + terrain.max[0]) * 0.5, (terrain.min[1] + terrain.max[1]) * 0.5];
    // Largeur d'une tuile de zoom 0 à cette latitude.
    let world = 40_075_017.0 * proj.to_latlon(center).lat.to_radians().cos();
    let zoom_at = |r: f32| {
        let fit = (world * TILES_PER_RADIUS / r as f64).log2().floor() as u8;
        let last = (world * TILES_PER_RADIUS * 1.6 / PANORAMA_RADIUS_M as f64).log2().floor() as u8;
        fit.max(last).min(13)
    };
    // Azimuts de lecture deux fois plus serrés que ceux de la grille.
    let rays = PANORAMA_AZIMUTHS * 2;
    let point = |ray: u32, r: f32| {
        let a = ray as f32 / rays as f32 * std::f32::consts::TAU;
        proj.to_latlon([center[0] + r * a.sin(), center[1] - r * a.cos()])
    };

    let ratio = (PANORAMA_RADIUS_M / inner).powf(1.0 / (PANORAMA_RINGS - 1) as f32);
    let radii: Vec<f32> = (0..PANORAMA_RINGS).map(|k| inner * ratio.powi(k as i32)).collect();
    // Lectures le long d'un rayon : `(anneau, distance, zoom)`, une par pixel du modèle.
    let mut reads: Vec<(usize, f32, u8)> = Vec::new();
    for (ring, &r) in radii.iter().enumerate() {
        let zoom = zoom_at(r);
        let pixel = (world / (TILE_SIZE as f64 * (1u64 << zoom) as f64)) as f32;
        let (from, to) = (r / ratio.sqrt(), r * ratio.sqrt());
        let n = ((to - from) / pixel).ceil().max(1.0) as u32;
        reads.extend((0..=n).map(|i| (ring, from + (to - from) * i as f32 / n as f32, zoom)));
    }

    let mut tiles: Vec<TileId> = Vec::new();
    let mut seen = HashSet::new();
    for &(_, r, zoom) in &reads {
        for ray in (0..rays).step_by(8) {
            let id = tile_of(world_pixel(point(ray, r), zoom), zoom);
            if seen.insert(id) {
                tiles.push(id);
            }
        }
    }
    let loaded = download(cfg, &tiles, progress)?;
    let dem: HashMap<TileId, Vec<f32>> = tiles.into_iter().zip(loaded).collect();

    let read = |ray: u32, r: f32, zoom: u8| bilinear(&dem, world_pixel(point(ray, r), zoom), zoom);
    // Les tuiles donnent aussi les fonds marins ; un pays sous le niveau de la mer reste tel quel.
    let sea = (0..rays).map(|ray| read(ray, inner, zoom_at(inner))).fold(0.0, f32::min);
    // Plus haut point de chaque maille, rayon par rayon.
    let mut tops = vec![f32::NEG_INFINITY; PANORAMA_RINGS * rays as usize];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let share = (rays as usize).div_ceil(threads);
    std::thread::scope(|s| {
        for (part, tops) in tops.chunks_mut(share * PANORAMA_RINGS).enumerate() {
            let (read, reads) = (&read, &reads);
            s.spawn(move || {
                for (i, tops) in tops.chunks_mut(PANORAMA_RINGS).enumerate() {
                    for &(ring, r, zoom) in reads {
                        tops[ring] = tops[ring].max(read((part * share + i) as u32, r, zoom));
                    }
                }
            });
        }
    });
    let mut heights = Vec::with_capacity(PANORAMA_RINGS * PANORAMA_AZIMUTHS as usize);
    for (ring, &r) in radii.iter().enumerate() {
        // Au loin, le plus haut point de la maille : les crêtes gardent leur altitude même
        // entre deux nœuds. De près, l'altitude exacte, pour se raccorder à `terrain`.
        let ridge = ((r / inner - 1.5) / 4.0).clamp(0.0, 1.0);
        for az in 0..PANORAMA_AZIMUTHS {
            let ray = az * 2;
            let top = [ray + rays - 1, ray, ray + 1]
                .map(|k| tops[(k % rays) as usize * PANORAMA_RINGS + ring])
                .into_iter()
                .fold(f32::NEG_INFINITY, f32::max);
            let exact = read(ray, r, zoom_at(r));
            let h = (exact + (top - exact) * ridge).max(sea);
            heights.push((h * 4.0).round() as i16);
        }
    }
    Ok(Panorama { center, radii, azimuths: PANORAMA_AZIMUTHS, heights })
}

fn tile_of([px, py]: [f64; 2], zoom: u8) -> TileId {
    let n = 1i64 << zoom;
    let tile = |v: f64| (v / TILE_SIZE as f64).floor() as i64;
    (zoom, tile(px).rem_euclid(n) as u32, tile(py).clamp(0, n - 1) as u32)
}

/// Altitude à une position en pixels du monde ; au bord d'une tuile dont la voisine
/// manque, le dernier pixel est prolongé.
fn bilinear(dem: &HashMap<TileId, Vec<f32>>, [px, py]: [f64; 2], zoom: u8) -> f32 {
    const N: f64 = TILE_SIZE as f64;
    const LAST: f64 = N - 1.0;
    let Some(home) = dem.get(&tile_of([px, py], zoom)) else { return 0.0 };
    let (left, top) = ((px / N).floor() * N, (py / N).floor() * N);
    let at = |x: f64, y: f64| {
        let (i, j) = (x - left, y - top);
        let inside = (0.0..N).contains(&i) && (0.0..N).contains(&j);
        let next = if inside { None } else { dem.get(&tile_of([x, y], zoom)) };
        let (tile, i, j) = match next {
            Some(next) => (next, i.rem_euclid(N), j.rem_euclid(N)),
            None => (home, i.clamp(0.0, LAST), j.clamp(0.0, LAST)),
        };
        tile[j as usize * TILE_SIZE as usize + i as usize]
    };
    let (x, y) = ((px - 0.5).floor(), (py - 0.5).floor());
    let (tx, ty) = ((px - 0.5 - x) as f32, (py - 0.5 - y) as f32);
    (at(x, y) * (1.0 - tx) + at(x + 1.0, y) * tx) * (1.0 - ty)
        + (at(x, y + 1.0) * (1.0 - tx) + at(x + 1.0, y + 1.0) * tx) * ty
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
        assert!(decode_terrarium(b"<html>").is_err());
    }

    #[test]
    fn missing_data_is_filled_from_the_parent_tile() {
        // Même plan incliné vu à deux zooms ; bande vide et bord mélangé dans l'enfant.
        let plane = |x: f32, y: f32| 2000.0 + x * 1.5 - y * 0.5;
        let grid = |f: &dyn Fn(f32, f32) -> f32| -> Vec<f32> {
            (0..256 * 256).map(|k| f((k % 256) as f32, (k / 256) as f32)).collect()
        };
        let parent = grid(&|x, y| plane((x + 0.5) * 2.0 - 256.5, (y + 0.5) * 2.0 - 0.5));
        let mut child = grid(&|x, y| match y as u32 {
            0..=99 => plane(x, y),
            100 => -4949.0,
            _ => -32768.0,
        });
        assert!(has_holes(&child) && !has_holes(&parent));
        fill_holes(&mut child, &parent, [1, 0]);
        assert!(!has_holes(&child));
        for k in (0..256 * 200).filter(|k| (4..250).contains(&(k % 256))) {
            let expected = plane((k % 256) as f32, (k / 256) as f32);
            assert!((child[k] - expected).abs() < 0.1, "{k} : {} / {expected}", child[k]);
        }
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

    #[test]
    fn decodes_ign_bil_f32_little_endian_and_rejects_bad_size() {
        let samples = [2033.5f32, 2034.25, -99999.0, 2038.75];
        let bytes: Vec<u8> = samples.iter().flat_map(|v| v.to_le_bytes()).collect();
        let decoded = decode_bil_f32(&bytes, 2, 2).unwrap();
        assert_eq!(decoded, samples);
        assert!(decode_bil_f32(&bytes[..12], 2, 2).is_err());
    }

    #[test]
    fn ign_cleaning_removes_nearest_neighbor_staircase_and_keeps_lakes_flat() {
        // Pente constante échantillonnée sur une grille 5 m puis relue au plus proche voisin à 2,1 m.
        let (nx, nz) = (48, 48);
        let cell = 2.1f32;
        let mut heights = vec![0.0f32; nx * nz];
        for z in 0..nz {
            for x in 0..nx {
                let sx = ((x as f32 * cell) / 5.0).round() * 5.0;
                let sz = ((z as f32 * cell) / 5.0).round() * 5.0;
                heights[z * nx + x] = 300.0 + 0.25 * sx + 0.35 * sz;
            }
        }
        clean_ign_grid(&mut heights, nx, nz);
        let expected_dx = 0.25 * cell;
        let expected_dz = 0.35 * cell;
        for z in 6..nz - 6 {
            for x in 6..nx - 6 {
                let dx = (heights[z * nx + x + 1] - heights[z * nx + x - 1]) * 0.5;
                let dz = (heights[(z + 1) * nx + x] - heights[(z - 1) * nx + x]) * 0.5;
                assert!((dx - expected_dx).abs() < 0.06, "strie X à ({x},{z}) : {dx} vs {expected_dx}");
                assert!((dz - expected_dz).abs() < 0.06, "strie Z à ({x},{z}) : {dz} vs {expected_dz}");
            }
        }
        // Un lac plat de 20×20 cellules reste parfaitement plat en son centre.
        let mut lake = vec![250.0f32; 24 * 24];
        clean_ign_grid(&mut lake, 24, 24);
        for z in 4..20 {
            for x in 4..20 {
                assert!((lake[z * 24 + x] - 250.0).abs() < 1e-4);
            }
        }
    }
}
