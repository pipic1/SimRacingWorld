//! Catalogue modulaire de rochers kitbashés (`Slab`, `Block`, `Spire`).
//!
//! Trois petites briques géométriques basse densité (quelques dizaines de triangles) conçues
//! pour être empilées, tournées et étirées de ×0.3 à ×10 le long des talus avec le shader
//! triplanaire `game_engine/src/rock.wesl` (zéro étirement de texture, mousse/neige auto).

#![allow(dead_code)] // Catalogue prêt pour l'instancing sur les talus raides.

use crate::noise::Rng;
use crate::{MaterialId, MeshData};
use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RockKind {
    /// Dalle plate stratiée (replats, corniches, marches de talus).
    Slab,
    /// Bloc anguleux polyvalent (granit / calcaire de bord de route).
    Block,
    /// Pointe escarpée (éboulis, éperons alpins).
    Spire,
}

/// Génère une brique rocheuse unitaire (rayon ≈ 1 m) avec facettes et AO sombre à la base.
pub fn brick(kind: RockKind, seed: u64) -> (MaterialId, MeshData) {
    let mut rng = Rng::new(seed);
    let (rings, segs, stretch) = match kind {
        RockKind::Slab => (4usize, 7usize, [1.45, 0.42, 1.15]),
        RockKind::Block => (5usize, 8usize, [1.05, 0.85, 0.95]),
        RockKind::Spire => (5usize, 7usize, [0.78, 1.55, 0.72]),
    };

    let mut raw_pos: Vec<[f32; 3]> = Vec::new();
    // Pôle bas
    raw_pos.push([0.0, -0.55 * stretch[1], 0.0]);
    for r in 1..rings {
        let v = r as f32 / rings as f32;
        let phi = (v - 0.5) * PI;
        let cy = phi.sin();
        let ring_r = phi.cos().max(0.15);
        for s in 0..segs {
            let theta = (s as f32 / segs as f32) * 2.0 * PI + rng.range(-0.18, 0.18);
            let crag = rng.range(0.72, 1.24);
            let x = theta.cos() * ring_r * stretch[0] * crag;
            let z = theta.sin() * ring_r * stretch[2] * crag;
            let y = cy * stretch[1] * rng.range(0.84, 1.12);
            // Légère assise plate en bas pour mieux s'encastrer dans le talus.
            let y = if r == 1 { y.min(-0.18 * stretch[1]) } else { y };
            raw_pos.push([x, y, z]);
        }
    }
    // Pôle haut
    raw_pos.push([
        rng.range(-0.12, 0.12) * stretch[0],
        (0.72 + rng.range(-0.08, 0.12)) * stretch[1],
        rng.range(-0.12, 0.12) * stretch[2],
    ]);

    let top = (raw_pos.len() - 1) as u32;
    let mut tris: Vec<[u32; 3]> = Vec::new();
    // Calotte basse
    for s in 0..segs as u32 {
        let next = (s + 1) % segs as u32;
        tris.push([0, 1 + next, 1 + s]);
    }
    // Anneaux intermédiaires
    for r in 0..(rings - 2) as u32 {
        let a = 1 + r * segs as u32;
        let b = a + segs as u32;
        for s in 0..segs as u32 {
            let next = (s + 1) % segs as u32;
            tris.push([a + s, a + next, b + next]);
            tris.push([a + s, b + next, b + s]);
        }
    }
    // Calotte haute
    let last = 1 + (rings - 2) as u32 * segs as u32;
    for s in 0..segs as u32 {
        let next = (s + 1) % segs as u32;
        tris.push([last + s, last + next, top]);
    }

    // Sommets non partagés pour des arêtes minérales nettes (normals par face).
    let mut mesh = MeshData::default();
    let y_min = raw_pos.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    let y_max = raw_pos.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    let span = (y_max - y_min).max(1e-3);
    for tri in tris {
        let p = [raw_pos[tri[0] as usize], raw_pos[tri[1] as usize], raw_pos[tri[2] as usize]];
        let u = [p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]];
        let v = [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
        let n = [n[0] / len, n[1] / len, n[2] / len];
        let base = mesh.positions.len() as u32;
        for pt in p {
            // Vertex painting : assombrissement progressif vers la base (AO de contact).
            let h = ((pt[1] - y_min) / span).clamp(0.0, 1.0);
            let ao = 0.58 + 0.42 * h;
            mesh.positions.push(pt);
            mesh.normals.push(n);
            mesh.uvs.push([pt[0] * 0.5 + 0.5, pt[2] * 0.5 + 0.5]);
            mesh.colors.push([ao, ao, ao, 1.0]);
        }
        mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    (MaterialId::Rock, mesh)
}

/// Retourne les 3 briques modulaires prêtes à être instanciées.
pub fn catalog(seed: u64) -> [(RockKind, MaterialId, MeshData); 3] {
    let (m0, d0) = brick(RockKind::Slab, seed ^ 0xA1);
    let (m1, d1) = brick(RockKind::Block, seed ^ 0xB2);
    let (m2, d2) = brick(RockKind::Spire, seed ^ 0xC3);
    [(RockKind::Slab, m0, d0), (RockKind::Block, m1, d1), (RockKind::Spire, m2, d2)]
}
