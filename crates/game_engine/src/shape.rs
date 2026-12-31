//! Petits outils de modélisation pour la voiture procédurale.

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::f32::consts::TAU;
use std::ops::Range;

#[derive(Default)]
pub struct Shape {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    uvs: Vec<Vec2>,
    indices: Vec<u32>,
}

impl Shape {
    pub fn build(self) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
            .with_inserted_indices(Indices::U32(self.indices))
    }

    /// Surface paramétrée par une grille de points, triangles gardés selon `keep`
    /// (indices de maille). Normales lisses, orientées selon `v × u`.
    pub fn grid(
        &mut self,
        points: &[Vec<Vec3>],
        uv: impl Fn(Vec3) -> Vec2,
        keep: impl Fn(usize, usize) -> bool,
    ) {
        self.sheet(points, |i, j| uv(points[i][j]), keep);
    }

    /// Comme [`Self::grid`], la texture étant donnée par les indices du point.
    pub fn sheet(
        &mut self,
        points: &[Vec<Vec3>],
        uv: impl Fn(usize, usize) -> Vec2,
        keep: impl Fn(usize, usize) -> bool,
    ) {
        let (nu, nv) = (points.len(), points[0].len());
        let mut normals = vec![vec![Vec3::ZERO; nv]; nu];
        for i in 0..nu - 1 {
            for j in 0..nv - 1 {
                let (a, b) = (points[i][j], points[i + 1][j]);
                let (c, d) = (points[i + 1][j + 1], points[i][j + 1]);
                let n = (d - b).cross(c - a);
                for (x, y) in [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)] {
                    normals[x][y] += n;
                }
            }
        }
        let base = self.positions.len() as u32;
        for i in 0..nu {
            for j in 0..nv {
                self.positions.push(points[i][j]);
                self.normals.push(normals[i][j].normalize_or(Vec3::Y));
                self.uvs.push(uv(i, j));
            }
        }
        let at = |i: usize, j: usize| base + (i * nv + j) as u32;
        for i in 0..nu - 1 {
            for j in 0..nv - 1 {
                if keep(i, j) {
                    let (a, b) = (at(i, j), at(i + 1, j));
                    let (c, d) = (at(i + 1, j + 1), at(i, j + 1));
                    self.indices.extend([a, c, b, a, d, c]);
                }
            }
        }
    }

    /// Copie symétrique par rapport au plan x = 0.
    pub fn mirror(&mut self) {
        // Sur l'axe, les deux moitiés se rejoignent sans pli.
        for (p, n) in self.positions.iter().zip(&mut self.normals) {
            if p.x.abs() < 1e-4 {
                *n = Vec3::new(0.0, n.y, n.z).normalize_or(Vec3::Y);
            }
        }
        let n = self.positions.len() as u32;
        let flip = |v: &Vec3| Vec3::new(-v.x, v.y, v.z);
        self.positions.extend(self.positions.iter().map(flip).collect::<Vec<_>>());
        self.normals.extend(self.normals.iter().map(flip).collect::<Vec<_>>());
        self.uvs.extend_from_within(..);
        let flipped: Vec<u32> = self
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|t| [t[0] + n, t[2] + n, t[1] + n])
            .collect();
        self.indices.extend(flipped);
    }

    fn quad(&mut self, corners: [Vec3; 4]) {
        let n = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or(Vec3::Y);
        let base = self.positions.len() as u32;
        self.positions.extend(corners);
        self.normals.extend([n; 4]);
        self.uvs.extend([Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y]);
        self.indices.extend([0, 1, 2, 0, 2, 3].map(|k| base + k));
    }

    /// Pavé orienté.
    pub fn block(&mut self, at: Transform, half: Vec3) {
        for axis in 0..3 {
            for sign in [-1.0f32, 1.0] {
                let mut n = Vec3::ZERO;
                n[axis] = sign;
                let u = Vec3::new(n.z, n.x, n.y);
                let v = n.cross(u);
                let p = |a: f32, b: f32| at.transform_point((n + u * a + v * b) * half);
                self.quad([p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0), p(-1.0, 1.0)]);
            }
        }
    }

    /// Révolution autour de l'axe X local d'un profil `(x, rayon)`. Un tronçon parcouru
    /// vers +X regarde l'extérieur, vers −X l'intérieur.
    pub fn lathe(&mut self, at: Transform, profile: &[(f32, f32)], segments: usize) {
        self.arc(at, profile, segments, 0.0..TAU);
    }

    /// Comme [`Self::lathe`], sur une partie du tour ; l'angle 0 pointe vers +Y.
    pub fn arc(
        &mut self,
        at: Transform,
        profile: &[(f32, f32)],
        segments: usize,
        turn: Range<f32>,
    ) {
        let points: Vec<Vec<Vec3>> = (0..=segments)
            .map(|i| {
                let a = turn.start + (turn.end - turn.start) * i as f32 / segments as f32;
                let (s, c) = a.sin_cos();
                profile
                    .iter()
                    .map(|&(x, r)| at.transform_point(Vec3::new(x, r * c, -r * s)))
                    .collect()
            })
            .collect();
        // Arêtes vives : chaque tronçon du profil a ses propres normales.
        for k in 0..profile.len() - 1 {
            let strip: Vec<Vec<Vec3>> =
                points.iter().map(|ring| vec![ring[k], ring[k + 1]]).collect();
            self.grid(&strip, |_| Vec2::ZERO, |_, _| true);
        }
    }

    /// Cylindre entre deux points.
    pub fn rod(&mut self, a: Vec3, b: Vec3, radius: f32) {
        let d = b - a;
        let rotation = Quat::from_rotation_arc(Vec3::X, d.normalize_or(Vec3::X));
        let at = Transform { translation: a, rotation, scale: Vec3::ONE };
        let l = d.length();
        self.lathe(at, &[(0.0, 0.0), (0.0, radius), (l, radius), (l, 0.0)], 12);
    }
}

/// Interpolation lisse (Catmull-Rom monotone par morceaux) d'une table `(t, valeur)`.
pub fn sample(table: &[(f32, f32)], t: f32) -> f32 {
    let i = table.partition_point(|p| p.0 <= t).clamp(1, table.len() - 1);
    let (a, b) = (table[i - 1], table[i]);
    let span = b.0 - a.0;
    let u = ((t - a.0) / span).clamp(0.0, 1.0);
    let secant = |k: usize| (table[k + 1].1 - table[k].1) / (table[k + 1].0 - table[k].0);
    let here = secant(i - 1);
    // Tangente nulle aux extremums : pas de dépassement entre deux points.
    let join = |x: f32, y: f32| if x * y <= 0.0 { 0.0 } else { 2.0 * x * y / (x + y) };
    let m0 = if i >= 2 { join(secant(i - 2), here) } else { here };
    let m1 = if i + 1 < table.len() { join(here, secant(i)) } else { here };
    let (u2, u3) = (u * u, u * u * u);
    a.1 * (2.0 * u3 - 3.0 * u2 + 1.0)
        + b.1 * (3.0 * u2 - 2.0 * u3)
        + span * (m0 * (u3 - 2.0 * u2 + u) + m1 * (u3 - u2))
}
