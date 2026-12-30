//! Recherche de la surface visible : l'enveloppe supérieure des triangles de sol.

use crate::geom::{V2, V3, lerp, normalize};
use crate::terrain::LAND;
use crate::{CHUNK_SIZE, GroundHit};
use std::collections::HashMap;
use std::sync::Arc;
use track_core::SurfaceType;

/// Côté d'une tuile de recherche ; la plus petite feuille de terrain la remplit.
pub const TILE: f32 = 8.0;
const TILES: usize = (CHUNK_SIZE / TILE) as usize;
const BIN: f32 = 4.0;

#[derive(Debug, Clone, Copy)]
pub struct GridVertex {
    pub h: f32,
    pub n: V3,
    /// Sols autres que l'herbe, dans l'ordre de `terrain::LAND` : positif là où le sol
    /// est présent, le premier positif l'emporte.
    pub land: [f32; 4],
    /// Assombrissement de sous-bois, de 0 à 1.
    pub forest: f32,
    /// Forêt vue de loin, là où aucun arbre n'est posé.
    pub canopy: f32,
    /// Pelouse clairsemée tirant vers l'éboulis.
    pub bare: f32,
    /// Proximité de la route : la roche y est un talus de terre, pas une falaise.
    pub cut: f32,
}

/// Carré de terrain de `n × n` mailles.
#[derive(Debug, Clone)]
pub struct Leaf {
    pub min: V2,
    pub cell: f32,
    pub n: usize,
    pub verts: Vec<GridVertex>,
}

impl Leaf {
    pub fn size(&self) -> f32 {
        self.cell * self.n as f32
    }

    pub fn id(&self, i: usize, j: usize) -> usize {
        j * (self.n + 1) + i
    }

    /// Triangles d'une maille, coupée selon sa diagonale la plus plate.
    pub fn triangles(&self, i: usize, j: usize) -> [[usize; 3]; 2] {
        let (a, b) = (self.id(i, j), self.id(i + 1, j));
        let (d, c) = (self.id(i, j + 1), self.id(i + 1, j + 1));
        let h = |k: usize| self.verts[k].h;
        if (h(a) - h(c)).abs() <= (h(b) - h(d)).abs() {
            [[a, d, c], [a, c, b]]
        } else {
            [[a, d, b], [b, d, c]]
        }
    }

    pub fn pos(&self, k: usize) -> V3 {
        let (i, j) = (k % (self.n + 1), k / (self.n + 1));
        [self.min[0] + i as f32 * self.cell, self.verts[k].h, self.min[1] + j as f32 * self.cell]
    }

    fn hit(&self, x: f32, z: f32) -> GroundHit {
        let fx = ((x - self.min[0]) / self.cell).clamp(0.0, self.n as f32);
        let fz = ((z - self.min[1]) / self.cell).clamp(0.0, self.n as f32);
        let (i, j) = ((fx as usize).min(self.n - 1), (fz as usize).min(self.n - 1));
        let (u, v) = (fx - i as f32, fz - j as f32);
        let tris = self.triangles(i, j);
        // Poids barycentriques selon la diagonale choisie.
        let (tri, w) = if tris[0][2] == self.id(i + 1, j + 1) {
            if v >= u { (tris[0], [1.0 - v, v - u, u]) } else { (tris[1], [1.0 - u, v, u - v]) }
        } else if u + v <= 1.0 {
            (tris[0], [1.0 - u - v, v, u])
        } else {
            (tris[1], [1.0 - v, 1.0 - u, u + v - 1.0])
        };
        let get = |f: fn(&GridVertex) -> f32| -> f32 {
            (0..3).map(|k| f(&self.verts[tri[k]]) * w[k]).sum()
        };
        let land = |l: usize| (0..3).map(|k| self.verts[tri[k]].land[l] * w[k]).sum::<f32>();
        let surface = (0..4).find(|l| land(*l) > 0.0).map_or(SurfaceType::Grass, |l| LAND[l].1);
        GroundHit {
            height: get(|v| v.h),
            normal: normalize([get(|v| v.n[0]), get(|v| v.n[1]), get(|v| v.n[2])]),
            surface,
        }
    }
}

/// Triangle roulable posé sur le terrain.
#[derive(Debug, Clone, Copy)]
pub struct GroundTriangle {
    pub p: [V3; 3],
    pub n: [V3; 3],
    pub surface: SurfaceType,
}

#[derive(Debug, Default)]
struct Data {
    leaves: Vec<Leaf>,
    chunks: HashMap<(i32, i32), Vec<u32>>,
    triangles: Vec<GroundTriangle>,
    bins: HashMap<(i32, i32), Vec<u32>>,
}

/// Index des surfaces roulables, partagé entre copies du monde.
#[derive(Debug, Clone, Default)]
pub struct GroundIndex(Arc<Data>);

pub fn leaf_table(leaves: &[Leaf]) -> HashMap<(i32, i32), Vec<u32>> {
    let mut chunks: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (k, leaf) in leaves.iter().enumerate() {
        let key = crate::geom::chunk_of(leaf.min[0], leaf.min[1]);
        let table = chunks.entry(key).or_insert_with(|| vec![u32::MAX; TILES * TILES]);
        let i0 = ((leaf.min[0] - key.0 as f32 * CHUNK_SIZE) / TILE) as usize;
        let j0 = ((leaf.min[1] - key.1 as f32 * CHUNK_SIZE) / TILE) as usize;
        let span = (leaf.size() / TILE) as usize;
        for j in j0..j0 + span {
            table[j * TILES + i0..j * TILES + i0 + span].fill(k as u32);
        }
    }
    chunks
}

pub fn leaf_at(chunks: &HashMap<(i32, i32), Vec<u32>>, x: f32, z: f32) -> Option<usize> {
    let key = crate::geom::chunk_of(x, z);
    let table = chunks.get(&key)?;
    let i = (((x - key.0 as f32 * CHUNK_SIZE) / TILE) as usize).min(TILES - 1);
    let j = (((z - key.1 as f32 * CHUNK_SIZE) / TILE) as usize).min(TILES - 1);
    Some(table[j * TILES + i] as usize)
}

impl GroundIndex {
    pub fn new(leaves: Vec<Leaf>, triangles: Vec<GroundTriangle>) -> Self {
        let mut bins: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (k, t) in triangles.iter().enumerate() {
            let range = |a: usize| {
                let lo = t.p.iter().map(|p| p[a]).fold(f32::MAX, f32::min);
                let hi = t.p.iter().map(|p| p[a]).fold(f32::MIN, f32::max);
                (lo / BIN).floor() as i32..=(hi / BIN).floor() as i32
            };
            for z in range(2) {
                for x in range(0) {
                    bins.entry((x, z)).or_default().push(k as u32);
                }
            }
        }
        let chunks = leaf_table(&leaves);
        Self(Arc::new(Data { leaves, chunks, triangles, bins }))
    }

    /// Terrain seul, sans les routes ; `None` hors du monde généré.
    pub fn terrain(&self, x: f32, z: f32) -> Option<GroundHit> {
        leaf_at(&self.0.chunks, x, z).map(|k| self.0.leaves[k].hit(x, z))
    }

    /// Surface la plus haute ; `None` hors du monde généré.
    pub fn hit(&self, x: f32, z: f32) -> Option<GroundHit> {
        let mut best = self.terrain(x, z);
        let key = ((x / BIN).floor() as i32, (z / BIN).floor() as i32);
        for k in self.0.bins.get(&key).into_iter().flatten() {
            let t = &self.0.triangles[*k as usize];
            let Some(w) = barycentric(&t.p, x, z) else { continue };
            let mixed = |f: &dyn Fn(usize) -> f32| w[0] * f(0) + w[1] * f(1) + w[2] * f(2);
            let height = mixed(&|i| t.p[i][1]);
            if best.is_none_or(|b| height > b.height) {
                let normal = normalize(std::array::from_fn(|a| mixed(&|i| t.n[i][a])));
                best = Some(GroundHit { height, normal, surface: t.surface });
            }
        }
        best
    }
}

/// Coordonnées barycentriques en projection verticale, tolérantes sur les arêtes.
pub fn barycentric(p: &[V3; 3], x: f32, z: f32) -> Option<[f32; 3]> {
    let [a, b, c] = p;
    let (ux, uz, vx, vz) = (b[0] - a[0], b[2] - a[2], c[0] - a[0], c[2] - a[2]);
    let det = ux * vz - uz * vx;
    if det.abs() < 1e-7 {
        return None;
    }
    let (px, pz) = (x - a[0], z - a[2]);
    let w1 = (px * vz - pz * vx) / det;
    let w2 = (ux * pz - uz * px) / det;
    let w0 = 1.0 - w1 - w2;
    let tolerance = -2e-4;
    (w0 >= tolerance && w1 >= tolerance && w2 >= tolerance).then_some([w0, w1, w2])
}

/// Interpolation des sommets d'une maille au point donné (raccord entre niveaux).
pub fn edge_vertex(leaf: &Leaf, x: f32, z: f32) -> GridVertex {
    let fx = ((x - leaf.min[0]) / leaf.cell).clamp(0.0, leaf.n as f32);
    let fz = ((z - leaf.min[1]) / leaf.cell).clamp(0.0, leaf.n as f32);
    let (i, j) = ((fx as usize).min(leaf.n - 1), (fz as usize).min(leaf.n - 1));
    let (u, v) = (fx - i as f32, fz - j as f32);
    let get = |f: &dyn Fn(&GridVertex) -> f32| {
        let at = |i: usize, j: usize| f(&leaf.verts[leaf.id(i, j)]);
        lerp(lerp(at(i, j), at(i + 1, j), u), lerp(at(i, j + 1), at(i + 1, j + 1), u), v)
    };
    GridVertex {
        h: get(&|v| v.h),
        n: normalize(std::array::from_fn(|k| get(&|v| v.n[k]))),
        land: std::array::from_fn(|k| get(&|v| v.land[k])),
        forest: get(&|v| v.forest),
        canopy: get(&|v| v.canopy),
        bare: get(&|v| v.bare),
        cut: get(&|v| v.cut),
    }
}
