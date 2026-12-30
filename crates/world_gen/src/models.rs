//! Modèles répétés : arbres, haies, rochers et accessoires de bord de route.

use crate::foliage::{self, SHRUB};
use crate::geom::{V2, V3, Vertex, add, cross, dot, lerp, normalize, scale, smoothstep, sub};
use crate::noise::{Rng, fbm};
use crate::trees;
use crate::{Archetype, ArchetypeLod, MaterialId, MeshData};
use std::f32::consts::TAU;

/// Modèle et son encombrement physique à l'échelle 1.
pub struct Model {
    pub archetype: Archetype,
    /// Rayon et hauteur du tronc ou du corps ; `None` = pas de collision.
    pub body: Option<(f32, f32)>,
    pub softness: f32,
}

pub use crate::trees::Parts;

pub fn model(
    name: &str,
    lods: Vec<(f32, Parts)>,
    body: Option<(f32, f32)>,
    softness: f32,
) -> Model {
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
pub fn card(mesh: &mut MeshData, base: V3, right: V3, up: V3, n: V3, c: [V3; 2]) {
    let at = |s: f32, t: f32| add(base, add(scale(right, s), scale(up, t)));
    let v = |s: f32, t: f32| Vertex {
        p: at(s, t),
        n,
        uv: SHRUB.uv(s + 0.5, t),
        c: if t > 0.5 { c[1] } else { c[0] },
    };
    mesh.push_fan(&[v(-0.5, 0.0), v(0.5, 0.0), v(0.5, 1.0), v(-0.5, 1.0)]);
}

/// Haie vive : volume bosselé d'une tranche à l'autre, hérissé de rameaux. Les deux bouts
/// ont la même coupe, pour que les modules s'enchaînent.
fn hedge(seed: u64, cards: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    let slices: usize = if cards > 0 { 7 } else { 3 };
    // Demi-largeur, hauteur et éclairement de chaque tranche.
    let mut shapes: Vec<[f32; 3]> = (0..slices)
        .map(|_| [rng.range(0.32, 0.52), rng.range(1.05, 1.6), rng.range(0.42, 0.66)])
        .collect();
    shapes.push(shapes[0]);
    let ring = |[w, h, _]: [f32; 3]| -> [V2; 7] {
        [
            [w * 0.85, -0.25],
            [w * 1.12, h * 0.42],
            [w * 0.8, h * 0.85],
            [w * 0.1, h],
            [-w * 0.75, h * 0.88],
            [-w * 1.1, h * 0.46],
            [-w * 0.85, -0.25],
        ]
    };
    for k in 0..slices {
        let x = |k: usize| -1.05 + 2.1 * k as f32 / slices as f32;
        let (near, far) = (ring(shapes[k]), ring(shapes[k + 1]));
        // Un morceau de feuillage différent, dans un sens ou l'autre, à chaque tranche.
        let from = rng.range(0.30, 0.44);
        let (u0, u1) = if rng.unit() < 0.5 { (from, from + 0.26) } else { (from + 0.26, from) };
        for i in 0..6 {
            let n = |r: &[V2; 7]| {
                let (a, b) = (r[i], r[i + 1]);
                normalize([0.0, 0.3 + (b[0] - a[0]).abs(), (a[0] + b[0]) * 0.9])
            };
            let v = |end: usize, r: &[V2; 7], j: usize, u: f32| Vertex {
                p: [x(end), r[j][1], r[j][0]],
                n: n(r),
                uv: SHRUB.uv(u, 0.62 - 0.12 * r[j][1]),
                // Le pied reste dans l'ombre.
                c: {
                    let low = 0.6 + 0.4 * (r[j][1] / 0.8).clamp(0.0, 1.0);
                    [shapes[end % slices][2] * low; 3]
                },
            };
            leaf.push_fan(&[
                v(k, &near, i, u0),
                v(k + 1, &far, i, u1),
                v(k + 1, &far, i + 1, u1),
                v(k, &near, i + 1, u0),
            ]);
        }
    }
    for k in 0..cards {
        let x = lerp(-0.98, 0.98, (k as f32 + 0.5) / cards as f32) + rng.range(-0.12, 0.12);
        let [w, h, _] = shapes[((x + 1.05) / 2.1 * slices as f32) as usize % slices];
        // Flancs, dessus, puis quelques pousses qui dépassent de la silhouette.
        let place = k % 4;
        let size = if place == 3 { rng.range(0.45, 0.75) } else { rng.range(0.7, 1.15) };
        let spin = rng.range(-1.2, 1.2);
        let (p, n) = match place {
            0 => ([x, rng.range(0.3, h * 0.85), w], [0.0, 0.35, 1.0]),
            1 => ([x, rng.range(0.3, h * 0.85), -w], [0.0, 0.35, -1.0]),
            2 => ([x, h - 0.1, rng.range(-0.2, 0.2)], [0.0, 1.0, 0.0]),
            _ => ([x, h + rng.range(0.0, 0.22), rng.range(-0.25, 0.25)], [0.0, 0.8, 0.6]),
        };
        let n = normalize(n);
        let right = [spin.cos(), spin.sin(), 0.35 * spin];
        let up = if place >= 2 {
            [spin * 0.5, 0.9, rng.range(-0.6, 0.6)]
        } else {
            [-spin.sin(), spin.cos(), n[2] * rng.range(0.1, 0.45)]
        };
        let base = sub(p, scale(up, size * 0.5));
        let k = rng.range(0.75, 1.2);
        card(
            &mut leaf,
            base,
            scale(right, size),
            scale(up, size),
            n,
            [[0.55 * k; 3], [1.08 * k; 3]],
        );
    }
    vec![(MaterialId::Leaves, leaf)]
}

/// Bloc de basalte : icosaèdre subdivisé, déformé et facetté.
fn boulder(seed: u64, subdivisions: usize, squash: f32, blocky: bool) -> Parts {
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
    // Plans de cassure : des méplats et des arêtes, comme un bloc éclaté.
    let mut rng = Rng::new(seed ^ 0xB10C);
    let mut cuts: Vec<(V3, f32)> = (0..7)
        .map(|_| {
            let dir = [rng.range(-1.0, 1.0), rng.range(-0.5, 1.0), rng.range(-1.0, 1.0)];
            (normalize(dir), rng.range(0.34, 0.5))
        })
        .collect();
    if blocky {
        // Diaclases à peu près perpendiculaires : un pavé irrégulier, aux coins cassés.
        for k in 0..6 {
            let mut dir = [0.0f32; 3].map(|_| rng.range(-0.24, 0.24));
            dir[k / 2] = if k % 2 == 0 { 1.0 } else { -1.0 };
            cuts.push((normalize(dir), rng.range(0.33, 0.43)));
        }
        cuts.iter_mut().take(7).for_each(|(_, d)| *d += 0.1);
    }
    let radius = if blocky { 0.74 } else { 0.55 };
    let mut mesh = MeshData::default();
    let tile = MaterialId::Rock.tile_size() * 0.5;
    for t in tris {
        let ps = t.map(|p| {
            let k =
                radius + 0.17 * fbm(seed, p[0] * 1.6 + p[1] * 0.7, p[2] * 1.6 - p[1] * 1.3, 0, 3);
            let k = cuts.iter().fold(k, |k, (n, d)| {
                let towards = p[0] * n[0] + p[1] * n[1] + p[2] * n[2];
                if towards > 1e-3 { k.min(d / towards) } else { k }
            });
            [p[0] * k * 1.3, p[1] * k * squash + 0.18, p[2] * k * 0.9]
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

/// Tronc couché, cassé aux deux bouts, avec quelques moignons de branches.
fn log(seed: u64, sides: u32) -> Parts {
    let mut rng = Rng::new(seed);
    let mut wood = MeshData::default();
    let (half, r) = (rng.range(1.9, 2.8), rng.range(0.15, 0.21));
    let pts: Vec<V3> = (0..5)
        .map(|k| {
            let x = lerp(-half, half, k as f32 / 4.0);
            [x, r * 0.75 + rng.range(-0.03, 0.03), rng.range(-0.07, 0.07)]
        })
        .collect();
    let radii: Vec<f32> = (0..5).map(|k| r * lerp(1.0, 0.68, k as f32 / 4.0)).collect();
    let bark = [0.95, 0.92, 0.82];
    crate::trees::tube(&mut wood, &pts, &radii, sides, |_| bark);
    let cut = [1.9, 1.55, 1.1];
    disc(&mut wood, pts[0], [-1.0, 0.0, 0.0], radii[0], sides as usize, cut);
    disc(&mut wood, pts[4], [1.0, 0.0, 0.0], radii[4], sides as usize, cut);
    if sides > 5 {
        for _ in 0..6 {
            let at = [rng.range(-half * 0.6, half * 0.9), r * 0.8, 0.0];
            let a = rng.range(0.3, 2.8);
            let tip = [rng.range(0.1, 0.3), a.sin() * 0.5, a.cos() * 0.5];
            let end = add(at, scale(tip, rng.range(0.6, 1.4)));
            crate::trees::tube(&mut wood, &[at, end], &[0.035, 0.012], 4, |_| bark);
        }
    }
    vec![(MaterialId::Bark, wood)]
}

/// Souche évasée au pied.
fn stump(seed: u64, sides: u32) -> Parts {
    let mut rng = Rng::new(seed);
    let mut wood = MeshData::default();
    let (h, r) = (rng.range(0.3, 0.5), rng.range(0.2, 0.28));
    let pts = [[0.0, -0.12, 0.0], [0.0, 0.1, 0.0], [0.0, h, 0.0]];
    crate::trees::tube(&mut wood, &pts, &[r * 1.7, r * 1.15, r], sides, |_| [0.9, 0.88, 0.8]);
    disc(&mut wood, pts[2], [0.0, 1.0, 0.0], r, sides as usize, [2.0, 1.6, 1.1]);
    vec![(MaterialId::Bark, wood)]
}

/// Affleurement : gros blocs fracturés, serrés les uns contre les autres. L'axe X suit le
/// talus ; `detail` va de 0 (lointain) à 3.
fn outcrop(seed: u64, detail: usize) -> Parts {
    let mut rng = Rng::new(seed ^ 0xC4A6);
    let mut mesh = MeshData::default();
    // Centre, taille et part du détail de chaque bloc.
    let mut blocks = vec![([0.0, 0.0, 0.0], [1.05, 0.95, 0.85], 0)];
    if detail > 0 {
        for side in [-1.0f32, 1.0] {
            let at = [side * rng.range(0.55, 0.75), rng.range(-0.25, 0.05), rng.range(-0.1, 0.2)];
            let s = rng.range(0.55, 0.8);
            blocks.push((at, [s * 1.15, s * rng.range(0.8, 1.05), s], 1));
        }
        let at = [rng.range(-0.3, 0.3), rng.range(0.28, 0.42), -0.3];
        blocks.push((at, [0.75, 0.5, 0.6], 1));
    }
    for (k, (at, size, less)) in blocks.into_iter().enumerate() {
        let part = boulder(seed + 7 * k as u64, detail.saturating_sub(less), 1.0, true);
        let shade = rng.range(1.35, 1.8);
        let (sin, cos) = rng.range(-0.35f32, 0.35).sin_cos();
        for (_, block) in part {
            for t in block.indices.as_chunks::<3>().0 {
                let v = t.map(|i| i as usize);
                let ps = v.map(|i| {
                    let p = block.positions[i];
                    let p = [p[0] * size[0], (p[1] - 0.18) * size[1], p[2] * size[2]];
                    add([p[0] * cos - p[2] * sin, p[1], p[0] * sin + p[2] * cos], at)
                });
                // Le pied, pris dans la terre, est plus sombre.
                let low = ps.iter().map(|p| p[1]).sum::<f32>() / 3.0;
                let c = shade * (0.62 + 0.38 * ((low + 0.3) / 0.45).clamp(0.0, 1.0));
                mesh.push_facet(&ps, &v.map(|i| block.uvs[i]), [c, c * 0.985, c * 0.95]);
            }
        }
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

/// Charge un modèle embarqué (généré par Sculta).
pub fn embedded(bytes: &'static [u8]) -> Parts {
    crate::glb::load(bytes).expect("modèle embarqué invalide")
}

/// Module de barrière lestée (Sculta), décliné en rouge ou en blanc.
fn barrier(material: MaterialId) -> Parts {
    embedded(include_bytes!("../assets/models/barrier.glb"))
        .into_iter()
        .map(|(m, mesh)| (if m == MaterialId::RedPaint { material } else { m }, mesh))
        .collect()
}

/// Tous les modèles ; `span` = passage libre de l'arche de départ.
pub fn library(span: f32) -> Vec<Model> {
    let mut out = Vec::new();
    for tree in trees::library() {
        // Un baliveau plie sous la voiture.
        let young = tree.name.ends_with("_young");
        out.push(model(
            tree.name,
            tree.lods.clone(),
            Some(tree.body),
            if young { 0.7 } else { 0.0 },
        ));
    }
    for (name, seed, size, tint, scrub) in [
        ("bush_a", 300, [1.7, 1.5], [1.05, 0.98, 0.9], false),
        ("bush_b", 301, [1.7, 1.0], [1.4, 1.25, 0.9], true),
        ("bush_c", 302, [2.1, 2.2], [0.92, 0.95, 0.88], false),
    ] {
        let lods = vec![
            (35.0, trees::bush(seed, 26, size, tint, scrub)),
            (110.0, trees::bush(seed, 11, size, tint, scrub)),
            (260.0, trees::bush(seed, 4, size, tint, scrub)),
        ];
        out.push(model(name, lods, Some((0.45, 0.8)), 1.0));
    }
    // Teintes proches du sol de prairie : la touffe en sort sans s'y découper.
    let dry = [1.2, 1.08, 1.3];
    for (name, seed, cards, size, tile, tint) in [
        ("grass_a", 310, 4, [0.70, 0.21], foliage::MEADOW, [1.2, 1.08, 1.35]),
        ("grass_b", 311, 4, [0.70, 0.30], foliage::TALL, dry),
        ("grass_c", 312, 5, [0.78, 0.44], foliage::TALL, [1.12, 1.04, 1.25]),
        ("grass_d", 313, 4, [0.46, 0.32], foliage::WEEDS, [0.95, 0.95, 0.9]),
    ] {
        let tuft = |n| trees::tuft(seed, n, size, tile, tint);
        out.push(model(name, vec![(30.0, tuft(cards)), (75.0, tuft(2))], None, 1.0));
    }
    // Larges nappes d'herbe des prés, au-delà des bas-côtés : peu de triangles, vues de loin.
    for (name, seed, size, tile, tint) in [
        ("grass_e", 314, [1.5, 0.36], foliage::TALL, dry),
        ("grass_f", 315, [1.7, 0.24], foliage::MEADOW, [1.2, 1.08, 1.35]),
    ] {
        let clump = |n| trees::tuft(seed, n, size, tile, tint);
        out.push(model(name, vec![(40.0, clump(4)), (110.0, clump(2))], None, 1.0));
    }
    let lods = vec![(30.0, trees::fern(320, 7, 0.85)), (75.0, trees::fern(320, 4, 0.9))];
    out.push(model("fern", lods, None, 1.0));
    for (name, seed) in [("hedge_a", 320), ("hedge_b", 321), ("hedge_c", 322), ("hedge_d", 323)] {
        let lods = vec![(45.0, hedge(seed, 28)), (130.0, hedge(seed, 10)), (450.0, hedge(seed, 0))];
        out.push(model(name, lods, None, 0.75));
    }
    for (name, seed, squash) in [("rock_a", 330, 0.8), ("rock_b", 331, 1.05)] {
        let lods =
            vec![(60.0, boulder(seed, 2, squash, false)), (260.0, boulder(seed, 1, squash, false))];
        out.push(model(name, lods, Some((0.52, 0.65)), 0.0));
    }
    for (name, seed) in [("log_a", 380), ("log_b", 381)] {
        out.push(model(name, vec![(35.0, log(seed, 9)), (110.0, log(seed, 5))], None, 0.0));
    }
    out.push(model("stump", vec![(35.0, stump(384, 11)), (90.0, stump(384, 5))], None, 0.0));
    // Affleurements des talus, plantés à mi-corps dans la pente.
    for (name, seed) in [("crag_a", 350), ("crag_b", 361), ("crag_c", 372)] {
        let lods =
            vec![(35.0, outcrop(seed, 3)), (110.0, outcrop(seed, 2)), (380.0, outcrop(seed, 0))];
        out.push(model(name, lods, Some((0.5, 0.5)), 0.0));
    }
    // Cailloux des talus et du bord de route : sans collision.
    for (name, seed, squash) in [("stone_a", 340, 0.55), ("stone_b", 341, 0.8)] {
        let lods =
            vec![(30.0, boulder(seed, 1, squash, false)), (80.0, boulder(seed, 0, squash, false))];
        out.push(model(name, lods, None, 0.0));
    }
    // Pierres coiffées de mousse : petits murets et blocs des sous-bois.
    for (name, seed, squash) in [("mossy_a", 344, 0.55), ("mossy_b", 346, 0.68)] {
        let stone = |fine| {
            let mut parts = boulder(seed, fine, squash, false);
            for mesh in parts.iter_mut().map(|p| &mut p.1) {
                for ((c, n), p) in mesh.colors.iter_mut().zip(&mesh.normals).zip(&mesh.positions) {
                    // Elle tient sur le dessus et descend par langues.
                    let patch = 0.35 * fbm(seed ^ 0x3055, p[0] * 3.1, p[2] * 3.1 + p[1], 0, 2);
                    let grown = smoothstep(0.05, 0.6, n[1] + patch);
                    for (c, moss) in c.iter_mut().zip(crate::barriers::MOSS) {
                        *c *= lerp(1.0, moss, grown);
                    }
                }
            }
            parts
        };
        out.push(model(name, vec![(35.0, stone(2)), (120.0, stone(0))], None, 0.0));
    }
    // Pierres de couronnement des murets, vues de loin comme un faîte irrégulier.
    for (name, seed, squash) in [("coping_a", 344, 0.5), ("coping_b", 345, 0.62)] {
        let lods =
            vec![(35.0, boulder(seed, 1, squash, false)), (120.0, boulder(seed, 0, squash, false))];
        out.push(model(name, lods, None, 0.0));
    }
    out.push(model(
        "marker_post",
        vec![(160.0, embedded(include_bytes!("../assets/models/marker_post.glb")))],
        Some((0.08, 0.95)),
        0.95,
    ));
    out.push(model(
        "snow_pole",
        vec![(130.0, embedded(include_bytes!("../assets/models/snow_pole.glb")))],
        Some((0.03, 2.1)),
        0.97,
    ));
    let bales = vec![
        (50.0, embedded(include_bytes!("../assets/models/hay_bale.glb"))),
        (300.0, hay_bale(8)),
    ];
    out.push(model("hay_bale", bales, Some((0.62, 1.2)), 0.6));
    let tires = vec![
        (40.0, embedded(include_bytes!("../assets/models/tire_stack.glb"))),
        (250.0, tire_stack(6)),
    ];
    out.push(model("tire_stack", tires, Some((0.34, 1.05)), 0.4));
    out.push(model(
        "road_sign",
        vec![(260.0, embedded(include_bytes!("../assets/models/road_sign.glb")))],
        Some((0.05, 2.6)),
        0.9,
    ));
    for (name, bytes) in [
        ("chevron_left", include_bytes!("../assets/models/chevron_left.glb").as_slice()),
        ("chevron_right", include_bytes!("../assets/models/chevron_right.glb").as_slice()),
    ] {
        out.push(model(name, vec![(220.0, embedded(bytes))], Some((0.1, 1.45)), 0.9));
    }
    for (name, material) in
        [("barrier_red", MaterialId::RedPaint), ("barrier_white", MaterialId::WhitePaint)]
    {
        out.push(model(name, vec![(300.0, barrier(material))], Some((0.5, 0.82)), 0.5));
    }
    out.push(model(
        "cone",
        vec![(120.0, embedded(include_bytes!("../assets/models/cone.glb")))],
        Some((0.13, 0.5)),
        0.97,
    ));
    out.push(model(
        "marshal_tent",
        vec![(380.0, embedded(include_bytes!("../assets/models/marshal_tent.glb")))],
        Some((1.2, 2.4)),
        0.4,
    ));
    out.push(model(
        "time_board",
        vec![(240.0, embedded(include_bytes!("../assets/models/time_board.glb")))],
        Some((0.2, 1.5)),
        0.9,
    ));
    out.push(model(
        "crowd_barrier",
        vec![(260.0, embedded(include_bytes!("../assets/models/crowd_barrier.glb")))],
        Some((0.35, 1.05)),
        0.35,
    ));
    out.push(model(
        "street_lamp",
        vec![(320.0, crate::props::street_lamp())],
        Some((0.12, 5.0)),
        0.05,
    ));
    out.push(model("traffic_signal", vec![(220.0, traffic_signal())], Some((0.1, 3.2)), 0.1));
    out.push(model("stop_sign", vec![(200.0, stop_sign())], Some((0.06, 2.2)), 0.8));
    out.push(model("bus_stop", vec![(300.0, bus_stop())], Some((1.1, 2.5)), 0.15));
    out.push(model(
        "utility_pole",
        vec![(400.0, crate::props::utility_pole())],
        Some((0.14, 8.0)),
        0.05,
    ));
    out.push(model(
        "start_arch",
        vec![(700.0, crate::props::plain(crate::props::inflatable_arch(span)))],
        None,
        0.0,
    ));
    out.extend(crate::props::library());
    out
}

fn traffic_signal() -> Parts {
    let mut metal = MeshData::default();
    let mut red = MeshData::default();
    let mut white = MeshData::default();
    metal.push_cone([0.0, -0.25, 0.0], [0.0, 3.1, 0.0], 0.065, 0.055, 8, [0.35, 0.37, 0.4]);
    metal.push_box([-0.16, 2.45, -0.14], [0.16, 3.25, 0.12], 1.0, [0.22, 0.23, 0.25]);
    red.push_box([-0.09, 2.95, 0.11], [0.09, 3.15, 0.15], 1.0, [0.95, 0.12, 0.08]);
    white.push_box([-0.09, 2.71, 0.11], [0.09, 2.9, 0.15], 1.0, [0.95, 0.65, 0.1]);
    vec![(MaterialId::Metal, metal), (MaterialId::RedPaint, red), (MaterialId::WhitePaint, white)]
}

fn stop_sign() -> Parts {
    let mut metal = MeshData::default();
    let mut red = MeshData::default();
    let mut white = MeshData::default();
    metal.push_cone([0.0, -0.25, 0.0], [0.0, 2.05, 0.0], 0.035, 0.035, 8, [0.65, 0.67, 0.7]);
    red.push_box([-0.36, 1.9, 0.02], [0.36, 2.62, 0.06], 1.0, [0.85, 0.12, 0.1]);
    white.push_box([-0.39, 1.87, 0.0], [0.39, 2.65, 0.03], 1.0, [0.96, 0.96, 0.94]);
    vec![(MaterialId::Metal, metal), (MaterialId::RedPaint, red), (MaterialId::WhitePaint, white)]
}

fn bus_stop() -> Parts {
    let mut metal = MeshData::default();
    let mut glass = MeshData::default();
    let dark = [0.28, 0.31, 0.35];
    for x in [-1.45, 1.45] {
        for z in [-0.65, 0.65] {
            metal.push_box([x - 0.05, -0.2, z - 0.05], [x + 0.05, 2.35, z + 0.05], 1.0, dark);
        }
    }
    metal.push_box([-1.65, 2.32, -0.85], [1.65, 2.45, 0.95], 1.0, dark);
    metal.push_box([-1.15, 0.45, -0.5], [1.15, 0.52, -0.15], 1.0, [0.58, 0.42, 0.28]);
    glass.push_box([-1.4, 0.25, -0.66], [1.4, 2.25, -0.62], 1.0, [0.7, 0.8, 0.86]);
    vec![(MaterialId::Metal, metal), (MaterialId::Water, glass)]
}
