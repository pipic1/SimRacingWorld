//! Petits outils vectoriels, polygones et accumulation de maillages par case.

use crate::{CHUNK_SIZE, MaterialId, MeshData, PhysicsClass, WorldMesh};
use std::collections::BTreeMap;

pub type V2 = [f32; 2];
pub type V3 = [f32; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn scale(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn normalize(a: V3) -> V3 {
    let l = dot(a, a).sqrt();
    if l > 1e-9 { scale(a, 1.0 / l) } else { [0.0, 1.0, 0.0] }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub fn dist2(a: V2, b: V2) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// `(distance, paramètre 0..1)` d'un point à un segment.
pub fn seg_dist(p: V2, a: V2, b: V2) -> (f32, f32) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-12);
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0);
    ((p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t), t)
}

/// Case `[x, z]` contenant un point.
pub fn chunk_of(x: f32, z: f32) -> (i32, i32) {
    ((x / CHUNK_SIZE).floor() as i32, (z / CHUNK_SIZE).floor() as i32)
}

/// Polygone simple avec sa boîte englobante.
#[derive(Debug, Clone)]
pub struct Polygon {
    pub ring: Vec<V2>,
    pub min: V2,
    pub max: V2,
}

impl Polygon {
    /// Écarte les sommets confondus ; `None` si dégénéré.
    pub fn new(points: impl IntoIterator<Item = V2>) -> Option<Self> {
        let mut ring: Vec<V2> = Vec::new();
        for p in points {
            if !p[0].is_finite() || !p[1].is_finite() {
                return None;
            }
            if ring.last().is_none_or(|q| dist2(*q, p) > 0.05) {
                ring.push(p);
            }
        }
        while ring.len() > 1 && dist2(ring[0], ring[ring.len() - 1]) <= 0.05 {
            ring.pop();
        }
        let mut poly = Self { ring, min: [f32::MAX; 2], max: [f32::MIN; 2] };
        if poly.ring.len() < 3 || poly.signed_area().abs() < 0.5 {
            return None;
        }
        for p in &poly.ring {
            for k in 0..2 {
                poly.min[k] = poly.min[k].min(p[k]);
                poly.max[k] = poly.max[k].max(p[k]);
            }
        }
        Some(poly)
    }

    /// Aire dans le plan `(x, z)`.
    pub fn signed_area(&self) -> f32 {
        let o = self.ring[0];
        let mut s = 0.0;
        for (i, a) in self.ring.iter().enumerate() {
            let b = self.ring[(i + 1) % self.ring.len()];
            s += (a[0] - o[0]) * (b[1] - o[1]) - (b[0] - o[0]) * (a[1] - o[1]);
        }
        s * 0.5
    }

    pub fn edges(&self) -> impl Iterator<Item = (V2, V2)> + '_ {
        self.ring.iter().enumerate().map(|(i, a)| (*a, self.ring[(i + 1) % self.ring.len()]))
    }

    pub fn near(&self, p: V2, margin: f32) -> bool {
        (0..2).all(|k| p[k] >= self.min[k] - margin && p[k] <= self.max[k] + margin)
    }

    pub fn overlaps(&self, min: V2, max: V2) -> bool {
        (0..2).all(|k| self.max[k] >= min[k] && self.min[k] <= max[k])
    }

    /// Distance signée au contour, négative à l'intérieur.
    pub fn sdf(&self, p: V2) -> f32 {
        let (mut best, mut inside) = (f32::MAX, false);
        for (a, b) in self.edges() {
            best = best.min(seg_dist(p, a, b).0);
            if (a[1] > p[1]) != (b[1] > p[1])
                && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
            {
                inside = !inside;
            }
        }
        if inside { -best } else { best }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Vertex {
    pub p: V3,
    pub n: V3,
    pub uv: V2,
    pub c: V3,
}

impl Vertex {
    pub fn mix(a: &Self, b: &Self, t: f32) -> Self {
        let m = |u: V3, v: V3| std::array::from_fn(|k| lerp(u[k], v[k], t));
        Self {
            p: m(a.p, b.p),
            n: normalize(m(a.n, b.n)),
            uv: std::array::from_fn(|k| lerp(a.uv[k], b.uv[k], t)),
            c: m(a.c, b.c),
        }
    }
}

impl MeshData {
    pub fn push_vertex(&mut self, v: &Vertex) -> u32 {
        self.positions.push(v.p);
        self.normals.push(v.n);
        self.uvs.push(v.uv);
        self.colors.push([v.c[0], v.c[1], v.c[2], 1.0]);
        self.positions.len() as u32 - 1
    }

    /// Polygone convexe en éventail.
    pub fn push_fan(&mut self, vs: &[Vertex]) {
        let base = self.positions.len() as u32;
        for v in vs {
            self.push_vertex(v);
        }
        for i in 1..vs.len().saturating_sub(1) as u32 {
            self.indices.extend([base, base + i, base + i + 1]);
        }
    }

    /// Polygone convexe avec canal alpha par sommet (ex. masque de corde de virage).
    pub fn push_fan_rgba(&mut self, vs: &[Vertex], alphas: &[f32]) {
        let base = self.positions.len() as u32;
        for (v, &a) in vs.iter().zip(alphas) {
            self.positions.push(v.p);
            self.normals.push(v.n);
            self.uvs.push(v.uv);
            self.colors.push([v.c[0], v.c[1], v.c[2], a]);
        }
        for i in 1..vs.len().saturating_sub(1) as u32 {
            self.indices.extend([base, base + i, base + i + 1]);
        }
    }

    /// Facette plane : la normale est déduite du sens de parcours.
    pub fn push_facet(&mut self, ps: &[V3], uvs: &[V2], c: V3) {
        let mut n = [0.0; 3];
        for i in 1..ps.len() - 1 {
            n = add(n, cross(sub(ps[i], ps[0]), sub(ps[i + 1], ps[0])));
        }
        let n = normalize(n);
        let vs: Vec<Vertex> =
            ps.iter().zip(uvs).map(|(p, uv)| Vertex { p: *p, n, uv: *uv, c }).collect();
        self.push_fan(&vs);
    }

    /// Pavé droit, UV en répétitions de texture.
    pub fn push_box(&mut self, min: V3, max: V3, tile: f32, c: V3) {
        let p = |i: usize, j: usize, k: usize| {
            [[min[0], max[0]][i], [min[1], max[1]][j], [min[2], max[2]][k]]
        };
        let faces = [
            ([p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)], 0),
            ([p(1, 0, 0), p(0, 0, 0), p(0, 1, 0), p(1, 1, 0)], 0),
            ([p(1, 0, 1), p(1, 0, 0), p(1, 1, 0), p(1, 1, 1)], 2),
            ([p(0, 0, 0), p(0, 0, 1), p(0, 1, 1), p(0, 1, 0)], 2),
            ([p(0, 1, 1), p(1, 1, 1), p(1, 1, 0), p(0, 1, 0)], 3),
            ([p(0, 0, 0), p(1, 0, 0), p(1, 0, 1), p(0, 0, 1)], 3),
        ];
        for (ps, axis) in faces {
            let uvs = ps.map(|q| match axis {
                3 => [q[0] / tile, q[2] / tile],
                a => [q[a] / tile, -q[1] / tile],
            });
            self.push_facet(&ps, &uvs, c);
        }
    }

    /// Tronc de cône sans fond entre deux points, texture répétée tous les mètres.
    pub fn push_cone(&mut self, a: V3, b: V3, ra: f32, rb: f32, sides: u32, c: V3) {
        let axis = normalize(sub(b, a));
        let side = normalize(cross(
            axis,
            if axis[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] },
        ));
        let up = cross(side, axis);
        let base = self.positions.len() as u32;
        let len = dot(sub(b, a), sub(b, a)).sqrt();
        let around = (std::f32::consts::TAU * ra).round().max(1.0);
        for k in 0..=sides {
            let t = k as f32 / sides as f32;
            let (s, co) = (t * std::f32::consts::TAU).sin_cos();
            let n = add(scale(side, co), scale(up, s));
            for (p, r, v) in [(a, ra, 0.0), (b, rb, len)] {
                self.push_vertex(&Vertex { p: add(p, scale(n, r)), n, uv: [t * around, -v], c });
            }
        }
        for k in 0..sides {
            let i = base + 2 * k;
            self.indices.extend([i, i + 1, i + 3, i, i + 3, i + 2]);
        }
    }
}

type Key = (&'static str, MaterialId, u8, (i32, i32));

/// Regroupe la géométrie statique par famille, matériau et case.
#[derive(Default)]
pub struct MeshBank {
    map: BTreeMap<Key, (PhysicsClass, MeshData)>,
}

fn physics_rank(p: PhysicsClass) -> u8 {
    match p {
        PhysicsClass::Ground(s) => s as u8,
        PhysicsClass::Wall => 10,
        PhysicsClass::Visual => 11,
    }
}

impl MeshBank {
    /// Maillage (en coordonnées monde) à compléter pour cette case.
    pub fn mesh(
        &mut self,
        family: &'static str,
        material: MaterialId,
        physics: PhysicsClass,
        chunk: (i32, i32),
    ) -> &mut MeshData {
        let key = (family, material, physics_rank(physics), chunk);
        &mut self.map.entry(key).or_insert_with(|| (physics, MeshData::default())).1
    }

    /// Reprend les maillages d'une autre banque (clés disjointes).
    pub fn absorb(&mut self, other: Self) {
        self.map.extend(other.map);
    }

    pub fn into_meshes(self) -> Vec<WorldMesh> {
        let mut out = Vec::with_capacity(self.map.len());
        for ((family, material, rank, (cx, cz)), (physics, mut mesh)) in self.map {
            if mesh.indices.is_empty() {
                continue;
            }
            let low = mesh.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor();
            let origin = [(cx as f32 + 0.5) * CHUNK_SIZE, low, (cz as f32 + 0.5) * CHUNK_SIZE];
            for p in &mut mesh.positions {
                *p = sub(*p, origin);
            }
            out.push(WorldMesh {
                name: format!("{family}_{}{rank}_{cx}_{cz}", material.slug()),
                material,
                physics,
                origin,
                mesh,
            });
        }
        out
    }
}

/// Triangulation par oreilles ; triplets d'indices dans l'ordre de l'anneau.
pub fn triangulate(ring: &[V2]) -> Vec<[usize; 3]> {
    let turn = |a: V2, b: V2, c: V2| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let area: f32 = (1..ring.len() - 1).map(|i| turn(ring[0], ring[i], ring[i + 1])).sum();
    let sign = area.signum();
    let mut left: Vec<usize> = (0..ring.len()).collect();
    let mut out = Vec::with_capacity(ring.len() - 2);
    while left.len() > 3 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let t = [left[(i + n - 1) % n], left[i], left[(i + 1) % n]];
            let [a, b, c] = t.map(|k| ring[k]);
            turn(a, b, c) * sign > 1e-6
                && left.iter().filter(|k| !t.contains(k)).all(|k| {
                    let p = ring[*k];
                    turn(a, b, p) * sign < 0.0
                        || turn(b, c, p) * sign < 0.0
                        || turn(c, a, p) * sign < 0.0
                })
        });
        // Anneau dégénéré : l'oreille la moins mauvaise évite une boucle infinie.
        let i = ear.unwrap_or(0);
        out.push([left[(i + n - 1) % n], left[i], left[(i + 1) % n]]);
        left.remove(i);
    }
    out.push([left[0], left[1], left[2]]);
    out
}
