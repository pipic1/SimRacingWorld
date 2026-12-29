//! Terrain en arbre quaternaire : mailles de 1 m au bord de la route, plus larges
//! ensuite, raccordées sans fissure.

use crate::geom::{
    MeshBank, Polygon, V2, V3, Vertex, chunk_of, dist2, lerp, normalize, smoothstep,
};
use crate::ground::{GridVertex, Leaf, TILE, edge_vertex, leaf_at, leaf_table};
use crate::noise::fbm;
use crate::path::Path;
use crate::relief::{Buffers, Relief};
use crate::{CHUNK_SIZE, MaterialId, PhysicsClass};
use rayon::prelude::*;
use std::collections::BTreeMap;
use track_core::{SurfaceType, TrackProject};

/// Occupation du sol issue de la carte.
#[derive(Default)]
pub struct LandCover {
    pub fields: Vec<Polygon>,
    pub meadows: Vec<Polygon>,
    pub forests: Vec<Polygon>,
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
            d if d < 4.0 => 1.0,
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
            let fields = nearby(&cover.fields, min, 30.0);
            let mut buf = Buffers::default();
            squares
                .into_iter()
                .map(|(min, size)| {
                    let n = if dist > 1000.0 { 4 } else { 8 };
                    leaf(relief, &fields, min, size / n as f32, n, &mut buf)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    stitch(&mut leaves);
    leaves
}

fn leaf(
    relief: &Relief,
    fields: &[&Polygon],
    min: V2,
    cell: f32,
    n: usize,
    buf: &mut Buffers,
) -> Leaf {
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
            let slope = normal[0].hypot(normal[2]) / normal[1].max(0.05);
            let rough = fbm(relief.project.seed ^ 23, p[0] / 9.0, p[1] / 9.0, 0, 3);
            verts.push(GridVertex {
                h: s.height,
                n: normal,
                field: if fields.is_empty() { -24.0 } else { depth(fields, p).min(clear) },
                rock: (slope - 0.78 + 0.3 * rough).min(clear * 0.5),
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

pub const LAND: [(MaterialId, SurfaceType); 3] = [
    (MaterialId::Grass, SurfaceType::Grass),
    (MaterialId::Field, SurfaceType::Dirt),
    (MaterialId::Rock, SurfaceType::Dirt),
];

/// Teinte de l'herbe : variations larges, sécheresse, sous-bois.
pub struct Tint<'a> {
    pub seed: u64,
    pub dryness: f32,
    forests: Vec<&'a Polygon>,
    meadows: Vec<&'a Polygon>,
}

impl<'a> Tint<'a> {
    pub fn new(relief: &Relief, cover: &'a LandCover, min: V2) -> Self {
        Self {
            seed: relief.project.seed,
            dryness: relief.project.biome.dryness,
            forests: nearby(&cover.forests, min, 10.0),
            meadows: nearby(&cover.meadows, min, 10.0),
        }
    }

    /// Sans restriction à une case.
    pub fn everywhere(relief: &Relief, cover: &'a LandCover) -> Self {
        Self {
            seed: relief.project.seed,
            dryness: relief.project.biome.dryness,
            forests: cover.forests.iter().collect(),
            meadows: cover.meadows.iter().collect(),
        }
    }

    pub fn grass(&self, p: V2) -> V3 {
        let broad = fbm(self.seed ^ 5, p[0] / 70.0, p[1] / 70.0, 0, 4);
        let fine = fbm(self.seed ^ 6, p[0] / 6.0, p[1] / 6.0, 0, 2);
        let dry = (self.dryness + 0.35 * broad + 0.1 * fine).clamp(0.0, 1.0);
        let light = 0.95 + 0.12 * fine + 0.12 * broad;
        let mut c = [lerp(0.84, 1.9, dry), lerp(1.0, 1.28, dry), lerp(0.9, 1.15, dry)];
        if depth(&self.meadows, p) > 0.0 {
            c = [c[0] * 1.08, c[1] * 1.1, c[2] * 0.95];
        }
        let shade = smoothstep(-6.0, 4.0, depth(&self.forests, p));
        let forest = [0.72, 0.56, 0.5];
        std::array::from_fn(|k| c[k] * light * lerp(1.0, forest[k], shade))
    }
}

pub fn mesh(relief: &Relief, cover: &LandCover, leaves: &[Leaf], bank: &mut MeshBank) {
    let mut by_chunk: BTreeMap<(i32, i32), Vec<&Leaf>> = BTreeMap::new();
    for l in leaves {
        by_chunk.entry(chunk_of(l.min[0], l.min[1])).or_default().push(l);
    }
    let parts: Vec<MeshBank> = by_chunk
        .into_par_iter()
        .map(|(chunk, leaves)| {
            let mut bank = MeshBank::default();
            let min = [chunk.0 as f32 * CHUNK_SIZE, chunk.1 as f32 * CHUNK_SIZE];
            let tint = Tint::new(relief, cover, min);
            for leaf in leaves {
                mesh_leaf(leaf, chunk, &tint, &mut bank);
            }
            bank
        })
        .collect();
    for p in parts {
        bank.absorb(p);
    }
}

fn mesh_leaf(leaf: &Leaf, chunk: (i32, i32), tint: &Tint, bank: &mut MeshBank) {
    let grass: Vec<V3> = (0..leaf.verts.len())
        .map(|k| {
            let p = leaf.pos(k);
            tint.grass([p[0], p[2]])
        })
        .collect();
    let vertex = |k: usize, land: usize| {
        let p = leaf.pos(k);
        let tile = LAND[land].0.tile_size();
        let c = if land == 0 { grass[k] } else { [1.0; 3] };
        Vertex { p, n: leaf.verts[k].n, uv: [p[0] / tile, p[2] / tile], c }
    };
    let mut shared = vec![[u32::MAX; 3]; leaf.verts.len()];
    for j in 0..leaf.n {
        for i in 0..leaf.n {
            for tri in leaf.triangles(i, j) {
                let field = tri.map(|k| leaf.verts[k].field);
                let rock = tri.map(|k| leaf.verts[k].rock);
                let whole = |v: [f32; 3]| {
                    if v.iter().all(|x| *x > 0.0) {
                        Some(true)
                    } else if v.iter().all(|x| *x <= 0.0) {
                        Some(false)
                    } else {
                        None
                    }
                };
                let land = match (whole(field), whole(rock)) {
                    (Some(true), _) => Some(1),
                    (Some(false), Some(true)) => Some(2),
                    (Some(false), Some(false)) => Some(0),
                    _ => None,
                };
                if let Some(land) = land {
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
                let corners: Vec<[f32; 3]> =
                    vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                let rest = clip(&corners, field.map(|v| -v));
                let pieces = [
                    (1, clip(&corners, field)),
                    (2, clip(&rest, rock)),
                    (0, clip(&rest, rock.map(|v| -v))),
                ];
                for (land, poly) in pieces {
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
