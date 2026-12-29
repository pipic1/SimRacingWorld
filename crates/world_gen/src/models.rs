//! Modèles répétés : arbres, haies, rochers et accessoires de bord de route.

use crate::geom::{V2, V3, Vertex, add, cross, dot, lerp, normalize, scale, sub};
use crate::noise::{Rng, fbm};
use crate::{Archetype, ArchetypeLod, MaterialId, MeshData};
use std::f32::consts::{PI, TAU};

/// Modèle et son encombrement physique à l'échelle 1.
pub struct Model {
    pub archetype: Archetype,
    /// Rayon et hauteur du tronc ou du corps ; `None` = pas de collision.
    pub body: Option<(f32, f32)>,
    pub softness: f32,
}

type Parts = Vec<(MaterialId, MeshData)>;

fn model(name: &str, lods: Vec<(f32, Parts)>, body: Option<(f32, f32)>, softness: f32) -> Model {
    let lods: Vec<ArchetypeLod> = lods
        .into_iter()
        .map(|(max_distance, mut parts)| {
            parts.retain(|p| !p.1.indices.is_empty());
            ArchetypeLod { max_distance, parts }
        })
        .collect();
    let radius = lods
        .iter()
        .flat_map(|l| l.parts.iter().flat_map(|p| &p.1.positions))
        .map(|p| dot(*p, *p).sqrt())
        .fold(0.0, f32::max);
    Model { archetype: Archetype { name: name.into(), lods, radius }, body, softness }
}

/// Carte texturée à normales imposées ; `up` va de la base (`v = 1`) à la pointe.
fn card(mesh: &mut MeshData, base: V3, right: V3, up: V3, n: V3, c: [V3; 2]) {
    let at = |s: f32, t: f32| add(base, add(scale(right, s), scale(up, t)));
    let v = |s: f32, t: f32| Vertex {
        p: at(s, t),
        n,
        uv: [s + 0.5, 1.0 - t],
        c: if t > 0.5 { c[1] } else { c[0] },
    };
    mesh.push_fan(&[v(-0.5, 0.0), v(0.5, 0.0), v(0.5, 1.0), v(-0.5, 1.0)]);
}

struct Conifer {
    height: f32,
    radius: f32,
    /// Hauteur relative des premières branches.
    bare: f32,
    whorls: usize,
    /// Chute des branches : positive vers le bas.
    droop: f32,
    /// Forme du houppier : 1 = cône, plus petit = arrondi.
    taper: f32,
    tint: V3,
}

/// Branches en verticilles pliées en V ; `detail` = 0 (près) ou 1.
fn conifer(s: &Conifer, seed: u64, detail: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let (mut trunk, mut leaf) = (MeshData::default(), MeshData::default());
    let r0 = s.height * 0.014 + 0.04;
    let sides = if detail == 0 { 7 } else { 4 };
    let bark = [0.9, 0.86, 0.82];
    trunk.push_cone([0.0, -0.4, 0.0], [0.0, s.height * 0.45, 0.0], r0, r0 * 0.6, sides, bark);
    trunk.push_cone(
        [0.0, s.height * 0.45, 0.0],
        [0.0, s.height * 0.97, 0.0],
        r0 * 0.6,
        0.02,
        sides,
        bark,
    );
    let whorls = if detail == 0 { s.whorls } else { s.whorls * 5 / 10 };
    for w in 0..whorls {
        let t = w as f32 / whorls as f32;
        let y = s.height * lerp(s.bare, 0.965, t.powf(0.92));
        let reach = s.radius * (1.0 - t).powf(s.taper) * rng.range(0.9, 1.08) + 0.32;
        let count = if detail == 0 { 7 - (t * 3.0) as usize } else { 5 - (t * 2.0) as usize };
        let turn = rng.range(0.0, TAU);
        for k in 0..count {
            let a = turn + (k as f32 + rng.range(-0.2, 0.2)) / count as f32 * TAU;
            let d = [a.cos(), 0.0, a.sin()];
            let len = reach * rng.range(0.84, 1.12);
            let width = len * if detail == 0 { 0.85 } else { 1.25 };
            let side = [-d[2], 0.0, d[0]];
            let fall = s.droop + rng.range(-0.08, 0.08) - 0.45 * t;
            // Trois stations : la branche s'affaisse puis se relève un peu.
            let axis = [
                [0.0, y, 0.0],
                [d[0] * len * 0.55, y - fall * len * 0.5, d[2] * len * 0.55],
                [d[0] * len, y - fall * len * 0.72, d[2] * len],
            ];
            let shade = rng.range(0.85, 1.12) * lerp(0.82, 1.08, t);
            let tint = |out: f32| scale(s.tint, shade * lerp(0.42, 1.08, out));
            let stations: &[usize] = if detail == 0 { &[0, 1, 2] } else { &[0, 2] };
            for pair in stations.windows(2) {
                let (i, j) = (pair[0], pair[1]);
                let (ti, tj) = ([0.0, 0.52, 1.0][i], [0.0, 0.52, 1.0][j]);
                for half in [-1.0f32, 1.0] {
                    let vertex = |k: usize, t: f32, edge: f32| {
                        let o = half * edge * width * 0.5;
                        let p = add(axis[k], scale(side, o));
                        let lift = 0.75 - 0.25 * edge;
                        Vertex {
                            p: [p[0], p[1] - edge * width * 0.13, p[2]],
                            n: normalize([
                                d[0] * (0.45 + 0.5 * t) + side[0] * half * edge * 0.45,
                                lift,
                                d[2] * (0.45 + 0.5 * t) + side[2] * half * edge * 0.45,
                            ]),
                            uv: [0.5 + half * edge * 0.5, 1.0 - t],
                            c: tint(t.max(edge * 0.6)),
                        }
                    };
                    let mut quad = [
                        vertex(i, ti, 0.0),
                        vertex(i, ti, 1.0),
                        vertex(j, tj, 1.0),
                        vertex(j, tj, 0.0),
                    ];
                    if half < 0.0 {
                        quad.reverse();
                    }
                    leaf.push_fan(&quad);
                }
            }
        }
    }
    // Flèche.
    for k in 0..2 {
        let a = k as f32 * PI * 0.5;
        let r = [a.cos() * 0.9, 0.0, a.sin() * 0.9];
        card(
            &mut leaf,
            [0.0, s.height * 0.92, 0.0],
            r,
            [0.0, s.height * 0.08 + 0.4, 0.0],
            [0.0, 1.0, 0.0],
            [s.tint; 2],
        );
    }
    // Silhouette sombre au cœur : pas de jour entre les étages de branches.
    let low = s.height * s.bare + 0.3;
    for k in 0..3 {
        let a = k as f32 * PI / 3.0 + 0.4;
        let w = s.radius * 1.55;
        let n = normalize([-a.sin() * 0.3, 1.0, a.cos() * 0.3]);
        let up = [0.0, s.height * 0.95 - low, 0.0];
        let dark = [scale(s.tint, 0.3), scale(s.tint, 0.55)];
        card(&mut leaf, [0.0, low, 0.0], [a.cos() * w, 0.0, a.sin() * w], up, n, dark);
    }
    vec![(MaterialId::Bark, trunk), (MaterialId::Needles, leaf)]
}

fn conifer_far(s: &Conifer) -> Parts {
    let mut leaf = MeshData::default();
    let low = s.height * (s.bare - 0.03).max(0.0);
    for k in 0..3 {
        let a = k as f32 * PI / 3.0;
        let r = [a.cos() * s.radius * 2.3, 0.0, a.sin() * s.radius * 2.3];
        let n = normalize([-a.sin() * 0.3, 1.0, a.cos() * 0.3]);
        card(
            &mut leaf,
            [0.0, low, 0.0],
            r,
            [0.0, s.height * 1.02 - low, 0.0],
            n,
            [scale(s.tint, 0.62), s.tint],
        );
    }
    let mut parts = vec![(MaterialId::Needles, leaf)];
    if s.bare > 0.2 {
        let mut trunk = MeshData::default();
        trunk.push_cone([0.0, -0.3, 0.0], [0.0, s.height * 0.6, 0.0], 0.24, 0.1, 3, [0.9; 3]);
        parts.push((MaterialId::Bark, trunk));
    }
    parts
}

struct Broadleaf {
    height: f32,
    /// Demi-axes du houppier : horizontal, vertical.
    crown: [f32; 2],
    lobes: usize,
    cards: usize,
    size: f32,
    bark: V3,
    tint: V3,
}

fn broadleaf(s: &Broadleaf, seed: u64, detail: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let (mut trunk, mut leaf) = (MeshData::default(), MeshData::default());
    let [rx, ry] = s.crown;
    let center = [0.0, s.height - ry, 0.0];
    let r0 = s.height * 0.02 + 0.05;
    let fork = [rng.range(-0.2, 0.2), (s.height - 1.7 * ry).max(1.2), rng.range(-0.2, 0.2)];
    let sides = if detail == 0 { 8 } else { 4 };
    trunk.push_cone([0.0, -0.4, 0.0], fork, r0, r0 * 0.72, sides, s.bark);
    // Lobes répartis en spirale sur l'ellipsoïde du houppier.
    let lobes: Vec<(V3, f32)> = (0..s.lobes)
        .map(|k| {
            let t = (k as f32 + 0.5) / s.lobes as f32;
            let a = k as f32 * 2.399 + rng.range(-0.3, 0.3);
            let h = lerp(-0.62, 0.62, t);
            let r = (1.0 - h * h).sqrt() * 0.56;
            let c = [a.cos() * r * rx, center[1] + h * ry, a.sin() * r * rx];
            (c, rx * rng.range(0.42, 0.56))
        })
        .collect();
    for (c, _) in lobes.iter().take(if detail == 0 { s.lobes } else { 3 }) {
        trunk.push_cone(fork, *c, r0 * 0.5, 0.03, if detail == 0 { 5 } else { 3 }, s.bark);
    }
    let (count, size) =
        if detail == 0 { (s.cards, s.size) } else { (s.cards * 36 / 100, s.size * 1.45) };
    for k in 0..count {
        let (c, r) = lobes[k % lobes.len()];
        // Direction uniforme sur la sphère.
        let (h, a) = (rng.range(-1.0, 1.0), rng.range(0.0, TAU));
        let q = (1.0 - h * h).sqrt();
        let d = [a.cos() * q, h, a.sin() * q];
        let p = add(c, scale(d, r * rng.range(0.55, 1.0)));
        let out = sub(p, center);
        let e = ((out[0] / rx).powi(2) + (out[1] / ry).powi(2) + (out[2] / rx).powi(2)).sqrt();
        let n = normalize(add(normalize([out[0], out[1] + 0.35 * ry, out[2]]), scale(d, 0.45)));
        // Carte plaquée sur le houppier, inclinée au hasard.
        let tilt = [rng.range(-0.6, 0.6), rng.range(-0.6, 0.6), rng.range(-0.6, 0.6)];
        let face = normalize(add(n, tilt));
        let spin = rng.range(0.0, TAU);
        let u = normalize(cross(
            face,
            if face[1].abs() > 0.8 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] },
        ));
        let v = cross(face, u);
        let right = add(scale(u, spin.cos()), scale(v, spin.sin()));
        let up = cross(face, right);
        let size = size * rng.range(0.8, 1.2);
        let light = lerp(0.42, 1.08, (e * 0.95).clamp(0.0, 1.0).powi(2))
            * lerp(0.74, 1.08, (out[1] / ry * 0.5 + 0.5).clamp(0.0, 1.0))
            * rng.range(0.9, 1.1);
        let base = sub(p, scale(up, size * 0.5));
        card(&mut leaf, base, scale(right, size), scale(up, size), n, [scale(s.tint, light); 2]);
    }
    vec![(MaterialId::Bark, trunk), (MaterialId::Leaves, leaf)]
}

fn broadleaf_far(s: &Broadleaf) -> Parts {
    let (mut trunk, mut leaf) = (MeshData::default(), MeshData::default());
    let [rx, ry] = s.crown;
    trunk.push_cone([0.0, -0.3, 0.0], [0.0, s.height - ry, 0.0], s.height * 0.022, 0.08, 3, s.bark);
    for k in 0..3 {
        let a = k as f32 * PI / 3.0 + 0.3;
        let r = [a.cos() * rx * 2.25, 0.0, a.sin() * rx * 2.25];
        let n = normalize([-a.sin() * 0.4, 1.0, a.cos() * 0.4]);
        let base = [0.0, s.height - 2.12 * ry, 0.0];
        card(
            &mut leaf,
            base,
            r,
            [0.0, 2.24 * ry, 0.0],
            n,
            [scale(s.tint, 0.6), scale(s.tint, 1.02)],
        );
    }
    // Carte horizontale : le houppier reste plein vu de haut.
    let w = rx * 2.1;
    let y = s.height - ry * 0.9;
    let tint = [scale(s.tint, 0.95); 2];
    card(&mut leaf, [0.0, y, w * 0.5], [w, 0.0, 0.0], [0.0, 0.0, -w], [0.0, 1.0, 0.0], tint);
    vec![(MaterialId::Bark, trunk), (MaterialId::Leaves, leaf)]
}

fn bush(seed: u64, count: usize, size: V2, tint: V3) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    for k in 0..count {
        let a = k as f32 * 2.399 + rng.range(-0.3, 0.3);
        let r = size[0] * 0.42 * rng.unit().sqrt();
        let w = size[0] * rng.range(0.75, 1.05);
        let h = size[1] * rng.range(0.75, 1.1);
        let lean = rng.range(0.1, 0.45);
        let up = [a.cos() * lean * h, h, a.sin() * lean * h];
        let n = normalize([a.cos() * 0.7, 0.8, a.sin() * 0.7]);
        let k = rng.range(0.85, 1.1);
        let base = [a.cos() * r, -0.12 * h, a.sin() * r];
        let right = [-a.sin() * w, 0.0, a.cos() * w];
        card(&mut leaf, base, right, up, n, [scale(tint, 0.5 * k), scale(tint, 1.05 * k)]);
    }
    vec![(MaterialId::Leaves, leaf)]
}

fn tuft(seed: u64, count: usize, size: V2) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    for k in 0..count {
        let a = (k as f32 + rng.range(-0.25, 0.25)) / count as f32 * PI;
        let (w, h) = (size[0] * rng.range(0.85, 1.15), size[1] * rng.range(0.8, 1.15));
        let lean = rng.range(-0.2, 0.2) * h;
        let base = [-a.sin() * rng.range(-0.12, 0.12), -0.03, a.cos() * rng.range(-0.12, 0.12)];
        let up = [-a.sin() * lean, h, a.cos() * lean];
        // Normale verticale : la touffe s'éclaire comme le pré.
        card(
            &mut leaf,
            base,
            [a.cos() * w, 0.0, a.sin() * w],
            up,
            [0.0, 1.0, 0.0],
            [[0.6; 3], [0.98; 3]],
        );
    }
    vec![(MaterialId::GrassBlades, leaf)]
}

/// Module de haie de 2 m : cœur opaque et rameaux débordants.
fn hedge(seed: u64, cards: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    let (w, h) = (0.42, 1.35);
    let dark = [0.4, 0.42, 0.4];
    // Coupe trapézoïdale : flancs et dessus, pris au cœur dense de la texture.
    let ring: [V2; 4] = [[w, -0.25], [w * 0.8, h], [-w * 0.8, h], [-w, -0.25]];
    for i in 0..3 {
        let (a, b) = (ring[i], ring[i + 1]);
        let n = normalize([0.0, 0.35 + (b[0] - a[0]).abs(), (a[0] + b[0]) * 0.9]);
        let v = |x: f32, p: V2, uv: V2| Vertex { p: [x, p[1], p[0]], n, uv, c: dark };
        let height = (b[0] - a[0]).hypot(b[1] - a[1]) * 0.2;
        for k in 0..3 {
            // Motif en miroir d'un panneau à l'autre.
            let (x0, x1) = (-1.05 + k as f32 * 0.7, -0.35 + k as f32 * 0.7);
            let (u0, u1) = if k % 2 == 0 { (0.38, 0.62) } else { (0.62, 0.38) };
            let (v0, v1) = (0.5 + height * 0.5, 0.5 - height * 0.5);
            leaf.push_fan(&[
                v(x0, a, [u0, v0]),
                v(x1, a, [u1, v0]),
                v(x1, b, [u1, v1]),
                v(x0, b, [u0, v1]),
            ]);
        }
    }
    for k in 0..cards {
        let x = lerp(-0.95, 0.95, (k as f32 + 0.5) / cards as f32) + rng.range(-0.1, 0.1);
        let place = k % 3;
        let size = rng.range(0.85, 1.25);
        let spin = rng.range(-0.5, 0.5);
        let (p, n) = match place {
            0 => ([x, rng.range(0.35, 0.95), w], [0.0, 0.35, 1.0]),
            1 => ([x, rng.range(0.35, 0.95), -w], [0.0, 0.35, -1.0]),
            _ => ([x, h - 0.05, rng.range(-0.15, 0.15)], [0.0, 1.0, 0.0]),
        };
        let n = normalize(n);
        let right = [spin.cos(), spin.sin(), 0.25 * spin];
        let up = if place == 2 {
            [spin * 0.3, 0.9, rng.range(-0.5, 0.5)]
        } else {
            [-spin.sin(), spin.cos(), -n[2] * 0.22]
        };
        let base = sub(p, scale(up, size * 0.5));
        let k = rng.range(0.85, 1.12);
        card(
            &mut leaf,
            base,
            scale(right, size),
            scale(up, size),
            n,
            [[0.62 * k; 3], [1.02 * k; 3]],
        );
    }
    vec![(MaterialId::Leaves, leaf)]
}

/// Bloc de basalte : icosaèdre subdivisé, déformé et facetté.
fn boulder(seed: u64, subdivisions: usize, squash: f32) -> Parts {
    let g = (1.0 + 5.0f32.sqrt()) * 0.5;
    let ico: Vec<V3> = [
        [-1.0, g, 0.0],
        [1.0, g, 0.0],
        [-1.0, -g, 0.0],
        [1.0, -g, 0.0],
        [0.0, -1.0, g],
        [0.0, 1.0, g],
        [0.0, -1.0, -g],
        [0.0, 1.0, -g],
        [g, 0.0, -1.0],
        [g, 0.0, 1.0],
        [-g, 0.0, -1.0],
        [-g, 0.0, 1.0],
    ]
    .into_iter()
    .map(normalize)
    .collect();
    const FACES: [[usize; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let mut tris: Vec<[V3; 3]> = FACES.iter().map(|f| f.map(|k| ico[k])).collect();
    for _ in 0..subdivisions {
        tris = tris
            .iter()
            .flat_map(|[a, b, c]| {
                let m = |p: &V3, q: &V3| normalize(add(*p, *q));
                let (ab, bc, ca) = (m(a, b), m(b, c), m(c, a));
                [[*a, ab, ca], [ab, *b, bc], [ca, bc, *c], [ab, bc, ca]]
            })
            .collect();
    }
    let mut mesh = MeshData::default();
    let tile = MaterialId::Rock.tile_size() * 0.5;
    for t in tris {
        let ps = t.map(|p| {
            let k = 0.55 + 0.17 * fbm(seed, p[0] * 1.6 + p[1] * 0.7, p[2] * 1.6 - p[1] * 1.3, 0, 3);
            [p[0] * k, p[1] * k * squash + 0.18, p[2] * k]
        });
        let n = cross(sub(ps[1], ps[0]), sub(ps[2], ps[0])).map(f32::abs);
        let uvs = ps.map(|p| {
            if n[1] >= n[0] && n[1] >= n[2] {
                [p[0] / tile, p[2] / tile]
            } else if n[0] >= n[2] {
                [p[2] / tile, -p[1] / tile]
            } else {
                [p[0] / tile, -p[1] / tile]
            }
        });
        mesh.push_facet(&ps, &uvs, [1.0; 3]);
    }
    vec![(MaterialId::Rock, mesh)]
}

/// Disque horizontal ou face ronde, centré, orienté selon l'axe donné.
fn disc(mesh: &mut MeshData, c: V3, axis: V3, r: f32, sides: usize, tint: V3) {
    let u =
        normalize(cross(axis, if axis[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
    let v = cross(axis, u);
    let pts: Vec<(V3, V2)> = (0..sides)
        .map(|k| {
            let (s, co) = (k as f32 / sides as f32 * TAU).sin_cos();
            (add(c, add(scale(u, co * r), scale(v, s * r))), [0.5 + co * r, 0.5 + s * r])
        })
        .collect();
    let (ps, uvs): (Vec<V3>, Vec<V2>) = pts.into_iter().unzip();
    mesh.push_facet(&ps, &uvs, tint);
}

/// Botte ronde couchée le long de X.
fn hay_bale(sides: u32) -> Parts {
    let mut m = MeshData::default();
    let (a, b) = ([-0.6, 0.58, 0.0], [0.6, 0.58, 0.0]);
    m.push_cone(a, b, 0.6, 0.6, sides, [1.0; 3]);
    disc(&mut m, a, [-1.0, 0.0, 0.0], 0.6, sides as usize, [0.85; 3]);
    disc(&mut m, b, [1.0, 0.0, 0.0], 0.6, sides as usize, [0.85; 3]);
    vec![(MaterialId::Straw, m)]
}

fn tire_stack(sides: u32) -> Parts {
    let mut m = MeshData::default();
    let band = [0.95, 0.95, 0.95];
    for k in 0..5 {
        let y = k as f32 * 0.21;
        let shift = [0.03 * (k as f32 * 2.1).sin(), 0.0, 0.03 * (k as f32 * 1.3).cos()];
        let at = |h: f32| add(shift, [0.0, y + h, 0.0]);
        m.push_cone(at(0.0), at(0.04), 0.28, 0.33, sides, band);
        m.push_cone(at(0.04), at(0.165), 0.33, 0.33, sides, band);
        m.push_cone(at(0.165), at(0.205), 0.33, 0.28, sides, band);
    }
    disc(&mut m, [0.0, 1.045, 0.0], [0.0, 1.0, 0.0], 0.28, sides as usize, [0.4; 3]);
    vec![(MaterialId::Rubber, m)]
}

/// Panneau triangulaire de danger, face vers `-Z`.
fn road_sign() -> Parts {
    let (mut metal, mut white, mut red) =
        (MeshData::default(), MeshData::default(), MeshData::default());
    metal.push_cone([0.0, -0.4, 0.0], [0.0, 2.55, 0.0], 0.03, 0.03, 6, [0.8; 3]);
    let tri = |r: f32, z: f32| -> [V3; 3] {
        std::array::from_fn(|k| {
            let a = PI * 0.5 + k as f32 * TAU / 3.0;
            [-a.cos() * r, 2.15 + a.sin() * r, z]
        })
    };
    let uv = |ps: [V3; 3]| ps.map(|p| [p[0], -p[1]]);
    red.push_facet(&tri(0.52, -0.045), &uv(tri(0.52, 0.0)), [1.0; 3]);
    white.push_facet(&tri(0.36, -0.055), &uv(tri(0.36, 0.0)), [1.0; 3]);
    // Point d'exclamation.
    red.push_box([-0.035, 2.08, -0.065], [0.035, 2.33, -0.058], 1.0, [0.1; 3]);
    red.push_box([-0.035, 1.98, -0.065], [0.035, 2.04, -0.058], 1.0, [0.1; 3]);
    let mut back = tri(0.52, -0.035);
    back.reverse();
    metal.push_facet(&back, &uv(back), [0.8; 3]);
    vec![(MaterialId::Metal, metal), (MaterialId::WhitePaint, white), (MaterialId::RedPaint, red)]
}

/// Arche gonflable enjambant la route selon X ; `span` = passage libre.
fn start_arch(span: f32) -> Parts {
    let (mut white, mut red) = (MeshData::default(), MeshData::default());
    let (x, w, h) = (span * 0.5, 0.75, 4.7);
    for s in [-1.0f32, 1.0] {
        let (a, b) = (s * x, s * (x + w));
        for k in 0..6 {
            let y = k as f32 / 6.0 * h;
            let mesh = if k % 2 == 0 { &mut red } else { &mut white };
            let low = if k == 0 { -0.5 } else { y };
            mesh.push_box(
                [a.min(b), low, -w * 0.5],
                [a.max(b), y + h / 6.0, w * 0.5],
                1.0,
                [1.0; 3],
            );
        }
    }
    let n = 8;
    for k in 0..n {
        let at = |k: usize| lerp(-x - w, x + w, k as f32 / n as f32);
        let mesh = if k % 2 == 0 { &mut red } else { &mut white };
        mesh.push_box([at(k), h, -w * 0.5], [at(k + 1), h + 1.0, w * 0.5], 1.0, [1.0; 3]);
    }
    vec![(MaterialId::RedPaint, red), (MaterialId::WhitePaint, white)]
}

/// Balise de virage : fût blanc et bague rouge.
fn marker_post() -> Parts {
    let (mut white, mut red) = (MeshData::default(), MeshData::default());
    white.push_cone([0.0, -0.2, 0.0], [0.0, 0.68, 0.0], 0.075, 0.07, 7, [0.95; 3]);
    red.push_cone([0.0, 0.68, 0.0], [0.0, 0.8, 0.0], 0.072, 0.072, 7, [1.0; 3]);
    white.push_cone([0.0, 0.8, 0.0], [0.0, 0.95, 0.0], 0.07, 0.066, 7, [0.95; 3]);
    disc(&mut white, [0.0, 0.95, 0.0], [0.0, 1.0, 0.0], 0.066, 7, [0.95; 3]);
    vec![(MaterialId::WhitePaint, white), (MaterialId::RedPaint, red)]
}

/// Jalon à neige des routes d'altitude.
fn snow_pole() -> Parts {
    let (mut white, mut red) = (MeshData::default(), MeshData::default());
    for k in 0..6 {
        let y = k as f32 * 0.35;
        let mesh = if k % 2 == 0 { &mut white } else { &mut red };
        let low = if k == 0 { -0.3 } else { y };
        mesh.push_cone([0.0, low, 0.0], [0.0, y + 0.35, 0.0], 0.028, 0.028, 5, [0.95; 3]);
    }
    disc(&mut red, [0.0, 2.1, 0.0], [0.0, 1.0, 0.0], 0.028, 5, [1.0; 3]);
    vec![(MaterialId::WhitePaint, white), (MaterialId::RedPaint, red)]
}

/// Panneau de virage à trois chevrons, face vers `-Z` ; `dir` = +1 vers la droite du
/// pilote qui le regarde.
fn chevron(dir: f32) -> Parts {
    let (mut metal, mut white, mut red) =
        (MeshData::default(), MeshData::default(), MeshData::default());
    let tile = |ps: &[V3]| ps.iter().map(|p| [p[0], -p[1]]).collect::<Vec<V2>>();
    for x in [-0.55, 0.55] {
        metal.push_box([x - 0.03, -0.4, 0.0], [x + 0.03, 1.4, 0.05], 1.0, [0.8; 3]);
    }
    white.push_box([-0.8, 0.85, -0.03], [0.8, 1.45, 0.0], 1.0, [1.0; 3]);
    // Vu de face, la droite est vers -X.
    let at = |x: f32, y: f32| [-dir * x, y, -0.036];
    for k in 0..3 {
        let x = -0.66 + k as f32 * 0.46;
        for (tail, tip) in [(0.89, 1.15), (1.41, 1.15)] {
            let mut ps = [at(x, tail), at(x + 0.2, tail), at(x + 0.42, tip), at(x + 0.22, tip)];
            if (tail < tip) != (dir > 0.0) {
                ps.reverse();
            }
            red.push_facet(&ps, &tile(&ps), [1.0; 3]);
        }
    }
    vec![(MaterialId::Metal, metal), (MaterialId::WhitePaint, white), (MaterialId::RedPaint, red)]
}

/// Module de barrière en plastique lesté, allongé selon X.
fn barrier(material: MaterialId) -> Parts {
    // Demi-profil `(z, y)` : pied large, flanc incliné, tête étroite.
    const PROFILE: [V2; 5] =
        [[0.24, -0.15], [0.24, 0.16], [0.13, 0.34], [0.09, 0.78], [0.05, 0.82]];
    let mut m = MeshData::default();
    let x = crate::roadside::BARRIER * 0.5 - 0.015;
    let mut ring: Vec<V2> = PROFILE.to_vec();
    ring.extend(PROFILE.iter().rev().map(|p| [-p[0], p[1]]));
    let mut run = 0.0;
    for w in ring.windows(2) {
        let (a, b) = (w[0], w[1]);
        let next = run + (b[0] - a[0]).hypot(b[1] - a[1]);
        m.push_facet(
            &[[-x, a[1], a[0]], [x, a[1], a[0]], [x, b[1], b[0]], [-x, b[1], b[0]]],
            &[[-x, -run], [x, -run], [x, -next], [-x, -next]],
            [1.0; 3],
        );
        run = next;
    }
    // Bouts : une bande par étage du profil, le contour n'étant pas convexe.
    for w in PROFILE.windows(2) {
        let (a, b) = (w[0], w[1]);
        for s in [-1.0, 1.0] {
            let ps = [
                [s * x, a[1], s * a[0]],
                [s * x, a[1], -s * a[0]],
                [s * x, b[1], -s * b[0]],
                [s * x, b[1], s * b[0]],
            ];
            m.push_facet(&ps, &ps.map(|p| [p[2], -p[1]]), [0.85; 3]);
        }
    }
    vec![(material, m)]
}

/// Cône de signalisation à bande blanche.
fn cone() -> Parts {
    let (mut white, mut red) = (MeshData::default(), MeshData::default());
    red.push_box([-0.18, -0.05, -0.18], [0.18, 0.03, 0.18], 1.0, [0.9; 3]);
    red.push_cone([0.0, 0.03, 0.0], [0.0, 0.2, 0.0], 0.13, 0.095, 12, [1.0; 3]);
    white.push_cone([0.0, 0.2, 0.0], [0.0, 0.33, 0.0], 0.095, 0.068, 12, [1.0; 3]);
    red.push_cone([0.0, 0.33, 0.0], [0.0, 0.5, 0.0], 0.068, 0.03, 12, [1.0; 3]);
    disc(&mut red, [0.0, 0.5, 0.0], [0.0, 1.0, 0.0], 0.03, 12, [0.4; 3]);
    vec![(MaterialId::RedPaint, red), (MaterialId::WhitePaint, white)]
}

/// Tous les modèles ; `span` = passage libre de l'arche de départ.
pub fn library(span: f32) -> Vec<Model> {
    let mut out = Vec::new();
    let c = |height, radius, bare, whorls, droop, taper, tint| Conifer {
        height,
        radius,
        bare,
        whorls,
        droop,
        taper,
        tint,
    };
    let conifers = [
        ("spruce_a", c(17.0, 2.9, 0.06, 24, 0.55, 0.92, [0.92, 0.95, 0.9])),
        ("spruce_b", c(12.5, 2.4, 0.02, 20, 0.5, 0.85, [1.05, 1.08, 0.95])),
        ("fir", c(20.0, 3.3, 0.12, 25, 0.3, 0.8, [0.85, 0.92, 0.95])),
        ("pine", c(15.0, 3.4, 0.5, 12, 0.08, 0.45, [1.2, 1.2, 0.95])),
    ];
    for (k, (name, s)) in conifers.iter().enumerate() {
        let seed = 100 + k as u64;
        let lods = vec![
            (45.0, conifer(s, seed, 0)),
            (150.0, conifer(s, seed, 1)),
            (900.0, conifer_far(s)),
        ];
        out.push(model(name, lods, Some((s.height * 0.014 + 0.08, 6.0)), 0.0));
    }
    let b = |height, crown, lobes, cards, size, bark, tint| Broadleaf {
        height,
        crown,
        lobes,
        cards,
        size,
        bark,
        tint,
    };
    let trees = [
        ("oak", b(12.0, [4.9, 4.2], 9, 270, 2.1, [0.85, 0.8, 0.74], [0.95, 0.95, 0.9])),
        ("beech", b(16.0, [4.4, 5.9], 10, 300, 2.2, [1.25, 1.25, 1.2], [1.05, 1.12, 0.95])),
        ("ash", b(13.5, [3.5, 4.8], 8, 230, 1.9, [1.1, 1.08, 1.0], [1.15, 1.18, 1.05])),
        ("birch", b(10.5, [2.4, 3.9], 7, 170, 1.55, [2.3, 2.3, 2.2], [1.35, 1.3, 0.95])),
    ];
    for (k, (name, s)) in trees.iter().enumerate() {
        let seed = 200 + k as u64;
        let lods = vec![
            (45.0, broadleaf(s, seed, 0)),
            (150.0, broadleaf(s, seed, 1)),
            (900.0, broadleaf_far(s)),
        ];
        out.push(model(name, lods, Some((s.height * 0.02 + 0.05, 5.0)), 0.0));
    }
    for (name, seed, size, tint) in [
        ("bush_a", 300, [1.5, 1.25], [1.0, 1.0, 0.95]),
        ("bush_b", 301, [1.15, 0.8], [1.25, 1.15, 0.8]),
    ] {
        let lods = vec![
            (35.0, bush(seed, 13, size, tint)),
            (110.0, bush(seed, 5, size, tint)),
            (260.0, bush(seed, 2, size, tint)),
        ];
        out.push(model(name, lods, Some((0.45, 0.8)), 1.0));
    }
    for (name, seed, size) in [("grass_a", 310, [0.62, 0.42]), ("grass_b", 311, [0.8, 0.62])] {
        let lods = vec![(30.0, tuft(seed, 4, size)), (75.0, tuft(seed, 2, size))];
        out.push(model(name, lods, None, 1.0));
    }
    for (name, seed) in [("hedge_a", 320), ("hedge_b", 321)] {
        let lods = vec![(45.0, hedge(seed, 14)), (130.0, hedge(seed, 6)), (450.0, hedge(seed, 0))];
        out.push(model(name, lods, None, 0.75));
    }
    for (name, seed, squash) in [("rock_a", 330, 0.8), ("rock_b", 331, 1.05)] {
        let lods = vec![(60.0, boulder(seed, 2, squash)), (260.0, boulder(seed, 1, squash))];
        out.push(model(name, lods, Some((0.52, 0.65)), 0.0));
    }
    out.push(model("marker_post", vec![(160.0, marker_post())], Some((0.08, 0.95)), 0.95));
    out.push(model("snow_pole", vec![(130.0, snow_pole())], Some((0.03, 2.1)), 0.97));
    let bales = vec![(50.0, hay_bale(18)), (300.0, hay_bale(8))];
    out.push(model("hay_bale", bales, Some((0.62, 1.2)), 0.6));
    let tires = vec![(40.0, tire_stack(14)), (250.0, tire_stack(6))];
    out.push(model("tire_stack", tires, Some((0.34, 1.05)), 0.4));
    out.push(model("road_sign", vec![(260.0, road_sign())], Some((0.05, 2.6)), 0.9));
    for (name, dir) in [("chevron_left", -1.0), ("chevron_right", 1.0)] {
        out.push(model(name, vec![(220.0, chevron(dir))], Some((0.1, 1.45)), 0.9));
    }
    for (name, material) in
        [("barrier_red", MaterialId::RedPaint), ("barrier_white", MaterialId::WhitePaint)]
    {
        out.push(model(name, vec![(300.0, barrier(material))], Some((0.5, 0.82)), 0.5));
    }
    out.push(model("cone", vec![(120.0, cone())], Some((0.13, 0.5)), 0.97));
    out.push(model("start_arch", vec![(700.0, start_arch(span))], None, 0.0));
    out
}
