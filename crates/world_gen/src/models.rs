//! Modèles répétés : arbres, haies, rochers et accessoires de bord de route.

use crate::foliage::{self, SHRUB};
use crate::geom::{V2, V3, Vertex, add, cross, dot, lerp, normalize, scale, sub};
use crate::noise::{Rng, fbm};
use crate::trees::{self, Parts};
use crate::{Archetype, ArchetypeLod, MaterialId, MeshData};
use std::f32::consts::TAU;

/// Modèle et son encombrement physique à l'échelle 1.
pub struct Model {
    pub archetype: Archetype,
    /// Rayon et hauteur du tronc ou du corps ; `None` = pas de collision.
    pub body: Option<(f32, f32)>,
    pub softness: f32,
}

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

/// Carte de feuillage à normales imposées ; `up` va de la base (`v = 1`) à la pointe.
fn card(mesh: &mut MeshData, base: V3, right: V3, up: V3, n: V3, c: [V3; 2]) {
    let at = |s: f32, t: f32| add(base, add(scale(right, s), scale(up, t)));
    let v = |s: f32, t: f32| Vertex {
        p: at(s, t),
        n,
        uv: SHRUB.uv(s + 0.5, t),
        c: if t > 0.5 { c[1] } else { c[0] },
    };
    mesh.push_fan(&[v(-0.5, 0.0), v(0.5, 0.0), v(0.5, 1.0), v(-0.5, 1.0)]);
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
        let v = |x: f32, p: V2, uv: V2| Vertex {
            p: [x, p[1], p[0]],
            n,
            uv: SHRUB.uv(uv[0], uv[1]),
            c: dark,
        };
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

/// Charge un modèle embarqué (généré par Sculta).
fn embedded(bytes: &'static [u8]) -> Parts {
    crate::glb::load(bytes).expect("modèle embarqué invalide")
}

/// Module de barrière lestée (Sculta), décliné en rouge ou en blanc.
fn barrier(material: MaterialId) -> Parts {
    embedded(include_bytes!("../assets/models/barrier.glb"))
        .into_iter()
        .map(|(m, mesh)| (if m == MaterialId::RedPaint { material } else { m }, mesh))
        .collect()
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
        ("grass_a", 310, 4, [1.15, 0.38], foliage::MEADOW, [1.2, 1.08, 1.35]),
        ("grass_b", 311, 4, [1.2, 0.55], foliage::TALL, dry),
        ("grass_c", 312, 5, [1.4, 0.85], foliage::TALL, [1.12, 1.04, 1.25]),
        ("grass_d", 313, 4, [0.75, 0.58], foliage::WEEDS, [0.95, 0.95, 0.9]),
    ] {
        let tuft = |n| trees::tuft(seed, n, size, tile, tint);
        out.push(model(name, vec![(30.0, tuft(cards)), (75.0, tuft(2))], None, 1.0));
    }
    let lods = vec![(30.0, trees::fern(320, 7, 0.85)), (75.0, trees::fern(320, 4, 0.9))];
    out.push(model("fern", lods, None, 1.0));
    for (name, seed) in [("hedge_a", 320), ("hedge_b", 321)] {
        let lods = vec![(45.0, hedge(seed, 14)), (130.0, hedge(seed, 6)), (450.0, hedge(seed, 0))];
        out.push(model(name, lods, None, 0.75));
    }
    for (name, seed, squash) in [("rock_a", 330, 0.8), ("rock_b", 331, 1.05)] {
        let lods = vec![(60.0, boulder(seed, 2, squash)), (260.0, boulder(seed, 1, squash))];
        out.push(model(name, lods, Some((0.52, 0.65)), 0.0));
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
    out.push(model("street_lamp", vec![(320.0, street_lamp())], Some((0.12, 6.2)), 0.05));
    out.push(model("traffic_signal", vec![(220.0, traffic_signal())], Some((0.1, 3.2)), 0.1));
    out.push(model("stop_sign", vec![(200.0, stop_sign())], Some((0.06, 2.2)), 0.8));
    out.push(model("bus_stop", vec![(300.0, bus_stop())], Some((1.1, 2.5)), 0.15));
    out.push(model("utility_pole", vec![(400.0, utility_pole())], Some((0.14, 8.0)), 0.05));
    out.push(model("start_arch", vec![(700.0, start_arch(span))], None, 0.0));
    out
}

fn street_lamp() -> Parts {
    let mut metal = MeshData::default();
    let mut light = MeshData::default();
    metal.push_cone([0.0, -0.3, 0.0], [0.0, 6.0, 0.0], 0.11, 0.065, 8, [0.42, 0.45, 0.48]);
    metal.push_box([-0.04, 5.88, -0.05], [0.04, 6.02, 1.35], 1.0, [0.42, 0.45, 0.48]);
    light.push_box([-0.14, 5.78, 1.05], [0.14, 5.9, 1.55], 1.0, [1.0, 0.96, 0.86]);
    vec![(MaterialId::Metal, metal), (MaterialId::WhitePaint, light)]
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

fn utility_pole() -> Parts {
    let mut bark = MeshData::default();
    let mut metal = MeshData::default();
    bark.push_cone([0.0, -0.4, 0.0], [0.0, 8.2, 0.0], 0.14, 0.09, 8, [0.58, 0.50, 0.40]);
    metal.push_box([-0.9, 7.6, -0.06], [0.9, 7.72, 0.06], 1.0, [0.48, 0.5, 0.52]);
    vec![(MaterialId::Bark, bark), (MaterialId::Metal, metal)]
}
