//! Terrain en arbre quaternaire : mailles de 1 m au bord de la route, plus larges
//! ensuite, raccordées sans fissure.

use crate::geom::{
    MeshBank, Polygon, V2, V3, Vertex, chunk_of, dist2, lerp, normalize, smoothstep,
};
use crate::ground::{GridVertex, Leaf, TILE, edge_vertex, leaf_at, leaf_table};
use crate::landscape::{Climate, GRASS, GRAVEL, ROCK, SNOW};
use crate::noise::{fbm, hash2};
use crate::path::Path;
use crate::relief::{Buffers, Relief};
use crate::survey::{Seen, Survey};
use crate::{CHUNK_SIZE, GroundPatch, MaterialId, PhysicsClass};
use rayon::prelude::*;
use std::collections::BTreeMap;
use track_core::{SurfaceType, TrackProject};

/// Occupation du sol issue de la carte.
#[derive(Default)]
pub struct LandCover {
    pub fields: Vec<Polygon>,
    pub meadows: Vec<Polygon>,
    pub forests: Vec<Polygon>,
    pub residential: Vec<Polygon>,
    pub parkings: Vec<Polygon>,
    /// Lecture de la photo aérienne, qui prime sur les bois supposés.
    pub survey: Option<Survey>,
    /// Ni carte ni photo ne montre les limites des prés : un parcellaire est supposé.
    pub plots: bool,
}

/// Ce qui pousse dans un champ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Crop {
    /// Moissonné : chaume doré et bottes de paille.
    Stubble,
    Green,
    Ploughed,
}

impl Crop {
    /// Facteur appliqué à la texture de terre labourée.
    fn tint(self) -> V3 {
        match self {
            Crop::Stubble => [2.1, 2.5, 2.3],
            Crop::Green => [0.66, 2.05, 0.42],
            Crop::Ploughed => [1.0; 3],
        }
    }
}

impl LandCover {
    pub fn seen(&self, p: V2) -> Option<Seen> {
        self.survey.as_ref().and_then(|s| s.at(p))
    }

    /// Part boisée hors des bois de la carte : lue sur la photo, sinon supposée par le climat.
    pub fn woods(&self, climate: &Climate, p: V2, h: f32, gradient: V2, grain: f32) -> f32 {
        match self.seen(p) {
            Some(seen) => smoothstep(0.32, 0.62, seen.wood),
            None => climate.forest(p, h, gradient, grain),
        }
    }

    /// Chaume visible sur la photo. L'herbe rase d'altitude et les pentes nues, blondes elles
    /// aussi, n'en sont pas.
    fn harvested(&self, p: V2, h: f32, gradient: V2) -> f32 {
        if h > 1350.0 || gradient[0].hypot(gradient[1]) > 0.3 {
            return 0.0;
        }
        self.seen(p).map_or(0.0, |s| s.straw)
    }

    pub fn crop(&self, p: V2, h: f32, gradient: V2) -> Option<Crop> {
        if self.harvested(p, h, gradient) > 0.5 {
            return Some(Crop::Stubble);
        }
        let k = self.fields.iter().position(|f| f.near(p, 0.0) && f.sdf(p) < 0.0)?;
        if self.seen(p).is_some() {
            return Some(Crop::Green);
        }
        Some(match hash2(0xC809, k as i32, self.fields[k].ring[0][0] as i32) {
            v if v < 0.45 => Crop::Stubble,
            v if v < 0.8 => Crop::Green,
            _ => Crop::Ploughed,
        })
    }
}

pub fn nearby(polys: &[Polygon], min: V2, margin: f32) -> Vec<&Polygon> {
    let lo = [min[0] - margin, min[1] - margin];
    let hi = [min[0] + CHUNK_SIZE + margin, min[1] + CHUNK_SIZE + margin];
    polys.iter().filter(|p| p.overlaps(lo, hi)).collect()
}

/// Profondeur à l'intérieur du polygone le plus englobant (négative dehors).
fn depth(polys: &[&Polygon], p: V2) -> f32 {
    polys.iter().filter(|q| q.near(p, 24.0)).map(|q| -q.sdf(p)).fold(-24.0, f32::max)
}

pub fn rect_dist(min: V2, size: f32, p: V2) -> f32 {
    let d = |k: usize| (min[k] - p[k]).max(p[k] - min[k] - size).max(0.0);
    d(0).hypot(d(1))
}

/// Cases à générer et distance de chacune à la spéciale.
pub fn chunks(project: &TrackProject, main: &Path) -> BTreeMap<(i32, i32), f32> {
    let line = main.outline(48.0);
    let long = line.len() > 250;
    let bounds = project.terrain.as_ref().map(|t| (t.min, t.max()));
    let far: f32 = if bounds.is_none() {
        600.0
    } else if long {
        900.0
    } else {
        1500.0
    };
    let r = (far / CHUNK_SIZE).ceil() as i32;
    let mut out = BTreeMap::new();
    for p in line {
        let (cx, cz) = chunk_of(p[0], p[1]);
        for z in cz - r..=cz + r {
            for x in cx - r..=cx + r {
                let min = [x as f32 * CHUNK_SIZE, z as f32 * CHUNK_SIZE];
                let d = (rect_dist(min, CHUNK_SIZE, p) - 24.0).max(0.0);
                let covered = bounds.is_none_or(|(lo, hi)| {
                    (0..2).all(|k| min[k] < hi[k] && min[k] + CHUNK_SIZE > lo[k])
                });
                if d <= far && (covered || d < 200.0) {
                    let e = out.entry((x, z)).or_insert(d);
                    *e = e.min(d);
                }
            }
        }
    }
    out
}

struct Detail {
    main: Vec<V2>,
    side: Vec<V2>,
    edge: f32,
}

impl Detail {
    /// Maille souhaitée pour un carré donné.
    fn cell(&self, min: V2, size: f32) -> f32 {
        let d = |pts: &[V2]| {
            pts.iter().map(|p| rect_dist(min, size, *p)).fold(f32::MAX, f32::min) - 3.0
        };
        let main = d(&self.main) - self.edge;
        let by_road = match main {
            d if d < 10.0 => 1.0,
            d if d < 22.0 => 2.0,
            d if d < 90.0 => 4.0,
            d if d < 280.0 => 8.0,
            _ => 16.0,
        };
        if by_road > 2.0 && d(&self.side) < 5.0 { 2.0 } else { by_road }
    }

    fn split(&self, min: V2, size: f32, out: &mut Vec<(V2, f32)>) {
        if size > TILE && self.cell(min, size) < size / 8.0 {
            let h = size * 0.5;
            for (i, j) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                self.split([min[0] + i * h, min[1] + j * h], h, out);
            }
        } else {
            out.push((min, size));
        }
    }
}

/// Construit les feuilles raccordées entre elles.
pub fn build(relief: &Relief, cover: &LandCover) -> Vec<Leaf> {
    let main = relief.main.outline(5.0);
    let mut side: Vec<V2> = relief.roads.iter().flat_map(|r| r.outline(5.0)).collect();
    side.extend(relief.streams.iter().flat_map(|s| s.outline(5.0)));
    let edge =
        relief.main.nodes.iter().map(|n| n.half).fold(0.0, f32::max) + relief.main.section.extra();
    let chunks: Vec<_> = relief.chunks.iter().map(|(k, d)| (*k, *d)).collect();
    let line = relief.main.outline(24.0);
    let reach = crate::flora::reach(line.len());
    let mut leaves: Vec<Leaf> = chunks
        .par_iter()
        .flat_map_iter(|&((cx, cz), dist)| {
            let min = [cx as f32 * CHUNK_SIZE, cz as f32 * CHUNK_SIZE];
            let mut squares = Vec::new();
            if dist < 330.0 {
                let keep = |pts: &[V2], reach: f32| -> Vec<V2> {
                    pts.iter()
                        .filter(|p| rect_dist(min, CHUNK_SIZE, **p) < reach)
                        .copied()
                        .collect()
                };
                Detail { main: keep(&main, 330.0), side: keep(&side, 40.0), edge }.split(
                    min,
                    CHUNK_SIZE,
                    &mut squares,
                );
            } else {
                squares.push((min, CHUNK_SIZE));
            }
            let soil = Soil {
                climate: Climate::new(relief.project),
                cover,
                fields: nearby(&cover.fields, min, 30.0),
                forests: nearby(&cover.forests, min, 30.0),
                line: line
                    .iter()
                    .copied()
                    .filter(|p| rect_dist(min, CHUNK_SIZE, *p) < reach + 60.0)
                    .collect(),
                reach,
            };
            let mut buf = Buffers::default();
            squares
                .into_iter()
                .map(|(min, size)| {
                    let n = if dist > 1000.0 { 4 } else { 8 };
                    leaf(relief, &soil, min, size / n as f32, n, &mut buf)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    stitch(&mut leaves);
    leaves
}

/// Ce qui décide du sol d'une case.
struct Soil<'a> {
    climate: Climate,
    cover: &'a LandCover,
    fields: Vec<&'a Polygon>,
    forests: Vec<&'a Polygon>,
    /// Points de la spéciale proches et portée des arbres posés.
    line: Vec<V2>,
    reach: f32,
}

fn leaf(relief: &Relief, soil: &Soil, min: V2, cell: f32, n: usize, buf: &mut Buffers) -> Leaf {
    let m = n + 3;
    let grid: Vec<_> = (0..m * m)
        .map(|k| {
            let (i, j) = ((k % m) as f32 - 1.0, (k / m) as f32 - 1.0);
            relief.sample(min[0] + i * cell, min[1] + j * cell, buf)
        })
        .collect();
    let mut verts = Vec::with_capacity((n + 1) * (n + 1));
    for j in 1..=n + 1 {
        for i in 1..=n + 1 {
            let k = j * m + i;
            let normal = normalize([
                grid[k - 1].smooth - grid[k + 1].smooth,
                2.0 * cell,
                grid[k - m].smooth - grid[k + m].smooth,
            ]);
            let p = [min[0] + (i - 1) as f32 * cell, min[1] + (j - 1) as f32 * cell];
            let s = &grid[k];
            let clear = s.outside.min(s.outside_road) - 1.8;
            let g = [-normal[0] / normal[1].max(0.05), -normal[2] / normal[1].max(0.05)];
            let rough = fbm(relief.project.seed ^ 23, p[0] / 9.0, p[1] / 9.0, 0, 3);
            let h = s.smooth;
            let hollow = if soil.climate.is_high(h) {
                let around = [[-60.0, 0.0], [60.0, 0.0], [0.0, -60.0], [0.0, 60.0]]
                    .map(|d| relief.natural(p[0] + d[0], p[1] + d[1]));
                ((around.iter().sum::<f32>() * 0.25 - relief.natural(p[0], p[1])) / 21.0)
                    .clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let mut c = soil.climate.cover(p, h, g, hollow, cell);
            if soil.cover.survey.is_some() {
                c.forest = soil.cover.woods(&soil.climate, p, h, g, cell);
            }
            let straw = 8.0 * (soil.cover.harvested(p, h, g) - 0.5);
            // Au bord de la route, une pente raide est un pan de cailloux puis de roche ;
            // plus loin, les versants gardent leur herbe et leurs bois.
            let near = 1.0 - smoothstep(15.0, 50.0, s.outside);
            let slope = g[0].hypot(g[1]) + 0.3 * rough;
            let bank = slope - lerp(0.95, 0.60, near);
            let loose = slope - lerp(0.80, 0.52, near);
            let edge = clear * 0.3;
            // La terre d'un talus commence dès son pied, l'éboulis naturel plus loin.
            let foot = ((clear + 1.0) * 0.5).max(edge);
            let mapped = smoothstep(-6.0, 4.0, depth(&soil.forests, p));
            let away = soil.line.iter().map(|q| dist2(p, *q)).fold(f32::MAX, f32::min);
            let far = smoothstep((soil.reach - 170.0).min(240.0), soil.reach - 20.0, away);
            let land = [
                depth(&soil.fields, p).max(straw).min(clear),
                (c.snow - 0.5).min(edge),
                bank.min(foot).max((c.rock - 0.5).min(edge)),
                (c.scree - 0.55 + 0.12 * rough).max(loose).min(edge),
            ];
            let open = smoothstep(0.0, 6.0, clear);
            verts.push(GridVertex {
                h: s.height,
                n: normal,
                land,
                forest: 0.7 * c.forest * (1.0 - far) * open,
                canopy: c.forest.max(mapped) * far,
                bare: 0.8 * c.scree.max(0.8 * c.rock) * open,
                cut: near,
            });
        }
    }
    Leaf { min, cell, n, verts }
}

/// Aligne les bords des feuilles fines sur ceux des feuilles plus grossières, de
/// la plus grossière à la plus fine.
fn stitch(leaves: &mut [Leaf]) {
    let table = leaf_table(leaves);
    let mut cells: Vec<f32> = leaves.iter().map(|l| l.cell).collect();
    cells.sort_by(|a, b| b.total_cmp(a));
    cells.dedup();
    for cell in cells {
        let fixes: Vec<(usize, usize, GridVertex)> = leaves
            .par_iter()
            .enumerate()
            .filter(|(_, l)| l.cell == cell)
            .flat_map_iter(|(k, leaf)| {
                let mut out = Vec::new();
                for v in 0..leaf.verts.len() {
                    let (i, j) = (v % (leaf.n + 1), v / (leaf.n + 1));
                    if i % leaf.n != 0 && j % leaf.n != 0 {
                        continue;
                    }
                    let p = leaf.pos(v);
                    let coarse = [(-0.1, -0.1), (0.1, -0.1), (-0.1, 0.1), (0.1, 0.1)]
                        .into_iter()
                        .filter_map(|(dx, dz)| leaf_at(&table, p[0] + dx, p[2] + dz))
                        .map(|q| &leaves[q])
                        .reduce(|a, b| if b.cell > a.cell { b } else { a });
                    if let Some(c) = coarse.filter(|c| c.cell > leaf.cell) {
                        out.push((k, v, edge_vertex(c, p[0], p[2])));
                    }
                }
                out
            })
            .collect();
        for (k, v, vertex) in fixes {
            leaves[k].verts[v] = vertex;
        }
    }
}

/// Sols, du plus prioritaire au plus général.
pub const LAND: [(MaterialId, SurfaceType); 5] = [
    (MaterialId::Field, SurfaceType::Dirt),
    (MaterialId::Snow, SurfaceType::Grass),
    (MaterialId::Rock, SurfaceType::Dirt),
    (MaterialId::Gravel, SurfaceType::Gravel),
    (MaterialId::Grass, SurfaceType::Grass),
];

/// Teinte de l'herbe : variations larges, sécheresse, sous-bois.
pub struct Tint<'a> {
    relief: &'a Relief<'a>,
    climate: Climate,
    forests: Vec<&'a Polygon>,
    cover: &'a LandCover,
}

impl<'a> Tint<'a> {
    pub fn new(relief: &'a Relief, cover: &'a LandCover, min: V2) -> Self {
        Self {
            relief,
            climate: Climate::new(relief.project),
            forests: nearby(&cover.forests, min, 10.0),
            cover,
        }
    }

    /// Sans restriction à une case.
    pub fn everywhere(relief: &'a Relief, cover: &'a LandCover) -> Self {
        Self {
            relief,
            climate: Climate::new(relief.project),
            forests: cover.forests.iter().collect(),
            cover,
        }
    }

    pub fn grass(&self, p: V2) -> V3 {
        let mut c = self.climate.grass_tint(p, self.relief.natural(p[0], p[1]), 1.0);
        // Chaque pré a sa couleur ; en altitude, l'alpage est d'un seul tenant.
        let high = smoothstep(1100.0, 1600.0, self.relief.natural(p[0], p[1]));
        if high < 1.0 {
            let own = crate::parcels::meadow_tint(self.cover, self.climate.seed, p);
            c = std::array::from_fn(|k| c[k] * lerp(own[k], 1.0, high));
        }
        shaded(c, smoothstep(-6.0, 4.0, depth(&self.forests, p)))
    }

    /// Teinte d'un sommet pour chaque sol, à la manière du fond lointain.
    fn land(&self, p: V3, v: &GridVertex, cell: f32) -> [V3; LAND.len()] {
        let q = [p[0], p[2]];
        let over = |c: V3, avg: V3| -> V3 { std::array::from_fn(|k| c[k] / avg[k]) };
        let mix = |a: V3, b: V3, t: f32| -> V3 { std::array::from_fn(|k| lerp(a[k], b[k], t)) };
        let tone = self.climate.tones(q, p[1], cell);
        let grass = shaded(self.grass(q), v.forest);
        let grass = mix(grass, over(tone.scree, GRASS), v.bare);
        let grass = mix(grass, over(tone.trees, GRASS), v.canopy);
        [[1.0; 3], over(tone.snow, SNOW), over(tone.rock, ROCK), over(tone.scree, GRAVEL), grass]
    }

    /// Teinte et parts de sols d'un sommet, au format de [`GroundPatch`].
    pub fn dress(
        &self,
        cover: &LandCover,
        p: V3,
        v: &GridVertex,
        cell: f32,
    ) -> ([f32; 4], [f32; 4]) {
        let [_, _, rock, _, grass] = self.land(p, v, cell);
        let [field, others @ ..] = v.land;
        let sown = (0.5 + 0.25 * field).clamp(0.0, 1.0);
        let up = v.n[1].max(0.05);
        let slope = [-v.n[0] / up, -v.n[2] / up];
        let crop = if sown > 0.0 { cover.crop([p[0], p[2]], p[1], slope) } else { None };
        let c = crop.map_or(grass, Crop::tint);
        let [snow, bank, scree] = others.map(|w| (0.5 + w).clamp(0.0, 1.0));
        // Lisière des cultures nette à un ou deux mètres près.
        ([c[0], c[1], c[2], lerp(rock[1], 1.0, v.cut)], [sown, snow, bank, scree])
    }
}

fn shaded(c: V3, forest: f32) -> V3 {
    let shade = [0.72, 0.56, 0.5];
    std::array::from_fn(|k| c[k] * lerp(1.0, shade[k], forest))
}

pub fn mesh(
    relief: &Relief,
    cover: &LandCover,
    leaves: &[Leaf],
    aerial: Option<([f32; 2], [f32; 2])>,
    bank: &mut MeshBank,
    aerial_bank: &mut MeshBank,
) {
    let mut by_chunk: BTreeMap<(i32, i32), Vec<&Leaf>> = BTreeMap::new();
    for l in leaves {
        by_chunk.entry(chunk_of(l.min[0], l.min[1])).or_default().push(l);
    }
    let parts: Vec<(MeshBank, MeshBank)> = by_chunk
        .into_par_iter()
        .map(|(chunk, leaves)| {
            let mut bank = MeshBank::default();
            let mut abank = MeshBank::default();
            let min = [chunk.0 as f32 * CHUNK_SIZE, chunk.1 as f32 * CHUNK_SIZE];
            let tint = Tint::new(relief, cover, min);
            for leaf in leaves {
                mesh_leaf(leaf, chunk, &tint, aerial, &mut bank, &mut abank);
            }
            (bank, abank)
        })
        .collect();
    for (p, ap) in parts {
        bank.absorb(p);
        aerial_bank.absorb(ap);
    }
}

/// Sol naturel d'un seul tenant par case, sans découpe entre sols.
pub fn patches(relief: &Relief, cover: &LandCover, leaves: &[Leaf]) -> Vec<GroundPatch> {
    let mut by_chunk: BTreeMap<(i32, i32), Vec<&Leaf>> = BTreeMap::new();
    for l in leaves {
        by_chunk.entry(chunk_of(l.min[0], l.min[1])).or_default().push(l);
    }
    by_chunk
        .into_par_iter()
        .map(|((cx, cz), leaves)| {
            let min = [cx as f32 * CHUNK_SIZE, cz as f32 * CHUNK_SIZE];
            let tint = Tint::new(relief, cover, min);
            let low = leaves.iter().flat_map(|l| &l.verts).map(|v| v.h).fold(f32::MAX, f32::min);
            let origin = [min[0] + 0.5 * CHUNK_SIZE, low.floor(), min[1] + 0.5 * CHUNK_SIZE];
            let mut out = GroundPatch { origin, ..Default::default() };
            for leaf in leaves {
                let base = out.positions.len() as u32;
                for (k, v) in leaf.verts.iter().enumerate() {
                    let p = leaf.pos(k);
                    out.positions.push(std::array::from_fn(|a| p[a] - origin[a]));
                    out.normals.push(v.n);
                    let (color, weights) = tint.dress(cover, p, v, leaf.cell);
                    out.tints.push(color);
                    out.weights.push(weights);
                }
                for j in 0..leaf.n {
                    for i in 0..leaf.n {
                        let tris = leaf.triangles(i, j);
                        out.indices.extend(tris.as_flattened().iter().map(|k| base + *k as u32));
                    }
                }
            }
            out
        })
        .collect()
}

fn mesh_leaf(
    leaf: &Leaf,
    chunk: (i32, i32),
    tint: &Tint,
    aerial: Option<([f32; 2], [f32; 2])>,
    bank: &mut MeshBank,
    aerial_bank: &mut MeshBank,
) {
    let tints: Vec<_> =
        (0..leaf.verts.len()).map(|k| tint.land(leaf.pos(k), &leaf.verts[k], leaf.cell)).collect();
    let vertex = |k: usize, land: usize| {
        let p = leaf.pos(k);
        let tile = LAND[land].0.tile_size();
        Vertex { p, n: leaf.verts[k].n, uv: [p[0] / tile, p[2] / tile], c: tints[k][land] }
    };
    let mut shared = vec![[u32::MAX; LAND.len()]; leaf.verts.len()];
    for j in 0..leaf.n {
        for i in 0..leaf.n {
            for tri in leaf.triangles(i, j) {
                let field = |l: usize| tri.map(|k| leaf.verts[k].land[l]);
                // Sols présents sur ce triangle, du plus prioritaire au plus général.
                let mut pieces: Vec<usize> = Vec::with_capacity(LAND.len());
                for l in 0..LAND.len() {
                    if l + 1 == LAND.len() || field(l).iter().any(|v| *v > 0.0) {
                        pieces.push(l);
                        if l + 1 == LAND.len() || field(l).iter().all(|v| *v > 0.0) {
                            break;
                        }
                    }
                }
                if let Some((amin, asize)) = aerial {
                    let ps = tri.map(|k| leaf.pos(k));
                    let cx = (ps[0][0] + ps[1][0] + ps[2][0]) / 3.0;
                    let cz = (ps[0][2] + ps[1][2] + ps[2][2]) / 3.0;
                    let inside = cx >= amin[0]
                        && cz >= amin[1]
                        && cx <= amin[0] + asize[0]
                        && cz <= amin[1] + asize[1];
                    if inside {
                        let surface = LAND[pieces[0]].1;
                        let verts = tri.map(|k| {
                            let p = leaf.pos(k);
                            Vertex {
                                p,
                                n: leaf.verts[k].n,
                                uv: [
                                    ((p[0] - amin[0]) / asize[0]).clamp(0.001, 0.999),
                                    ((p[2] - amin[1]) / asize[1]).clamp(0.001, 0.999),
                                ],
                                c: [1.0, 1.0, 1.0],
                            }
                        });
                        aerial_bank
                            .mesh("aerial", MaterialId::Grass, PhysicsClass::Ground(surface), chunk)
                            .push_fan(&verts);
                        continue;
                    }
                }
                if let [land] = pieces[..] {
                    let (mat, surface) = LAND[land];
                    let mesh = bank.mesh("terrain", mat, PhysicsClass::Ground(surface), chunk);
                    for k in tri {
                        if shared[k][land] == u32::MAX {
                            shared[k][land] = mesh.push_vertex(&vertex(k, land));
                        }
                        mesh.indices.push(shared[k][land]);
                    }
                    continue;
                }
                // Frontière entre sols : triangle recoupé, plan inchangé.
                let mut rest = vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                for land in pieces {
                    let poly = if land + 1 == LAND.len() {
                        std::mem::take(&mut rest)
                    } else {
                        let part = clip(&rest, field(land));
                        rest = clip(&rest, field(land).map(|v| -v));
                        part
                    };
                    if poly.len() < 3 {
                        continue;
                    }
                    let v = tri.map(|k| vertex(k, land));
                    let fan: Vec<Vertex> = poly.iter().map(|w| blend(&v, w)).collect();
                    let (mat, surface) = LAND[land];
                    bank.mesh("terrain", mat, PhysicsClass::Ground(surface), chunk).push_fan(&fan);
                }
            }
        }
    }
}

fn blend(v: &[Vertex; 3], w: &[f32; 3]) -> Vertex {
    let m = |f: &dyn Fn(&Vertex) -> f32| f(&v[0]) * w[0] + f(&v[1]) * w[1] + f(&v[2]) * w[2];
    Vertex {
        p: std::array::from_fn(|k| m(&|v| v.p[k])),
        n: normalize(std::array::from_fn(|k| m(&|v| v.n[k]))),
        uv: std::array::from_fn(|k| m(&|v| v.uv[k])),
        c: std::array::from_fn(|k| m(&|v| v.c[k])),
    }
}

/// Partie du polygone (coordonnées barycentriques) où le champ linéaire est positif.
pub fn clip(poly: &[[f32; 3]], field: [f32; 3]) -> Vec<[f32; 3]> {
    let value = |w: &[f32; 3]| w[0] * field[0] + w[1] * field[1] + w[2] * field[2];
    let mut out = Vec::with_capacity(poly.len() + 1);
    for (i, a) in poly.iter().enumerate() {
        let b = &poly[(i + 1) % poly.len()];
        let (va, vb) = (value(a), value(b));
        if va >= 0.0 {
            out.push(*a);
        }
        if (va >= 0.0) != (vb >= 0.0) {
            let t = va / (va - vb);
            out.push(std::array::from_fn(|k| lerp(a[k], b[k], t)));
        }
    }
    out.dedup_by(|a, b| dist2([a[0], a[1]], [b[0], b[1]]) < 1e-5);
    out
}

/// Altitudes échantillonnées sur une grille régulière d'aperçu.
pub fn overview(leaves: &[Leaf]) -> track_core::TerrainGrid {
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for l in leaves {
        for k in 0..2 {
            lo[k] = lo[k].min(l.min[k]);
            hi[k] = hi[k].max(l.min[k] + l.size());
        }
    }
    let area = (hi[0] - lo[0]) * (hi[1] - lo[1]);
    let cell = (area / 1.5e6).sqrt().max(4.0).ceil();
    let table = leaf_table(leaves);
    let mut last = 0.0;
    let count = |k: usize| ((hi[k] - lo[k]) / cell) as u32 + 1;
    track_core::TerrainGrid::from_fn(lo, cell, count(0), count(1), |x, z| {
        if let Some(k) = leaf_at(&table, x, z) {
            last = edge_vertex(&leaves[k], x, z).h;
        }
        last
    })
}
