//! Arbres : squelette de branches, rameaux posés dessus et imposteurs pour les lointains.
//!
//! Chaque essence a plusieurs sujets, tous différents. Le niveau lointain est une paire
//! de cartes croisées dont l'image est dessinée depuis le modèle détaillé : silhouette et
//! teinte se conservent d'un niveau à l'autre.

use crate::foliage::{self, Tile};
use crate::geom::{V2, V3, Vertex, add, cross, dot, lerp, normalize, scale, smoothstep, sub};
use crate::noise::Rng;
use crate::textures::PbrTextures;
use crate::{MaterialId, MeshData};
use rayon::prelude::*;
use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

pub type Parts = Vec<(MaterialId, MeshData)>;

/// Distances de fin des niveaux détaillé, intermédiaire et lointain.
pub const RANGES: [f32; 3] = [38.0, 95.0, 900.0];
/// Cases par côté dans la planche des imposteurs.
const GRID: usize = 8;

/// Conifère à flèche : branches en verticilles autour d'un tronc unique.
#[derive(Clone, Copy)]
struct Spire {
    height: f32,
    radius: f32,
    /// Hauteurs relatives des premières branches mortes et vivantes.
    dead: f32,
    bare: f32,
    branches: usize,
    /// Pente des branches en bas et en haut du houppier, en radians.
    pitch: [f32; 2],
    /// Affaissement puis redressement de la pointe.
    sag: f32,
    /// Exposant du profil : grand = houppier pointu.
    taper: f32,
    /// Largeur du rameau par rapport à sa longueur.
    fan: f32,
    /// Longueur des ramilles pendantes.
    curtain: f32,
    tile: Tile,
    tint: V3,
    bark: V3,
}

/// Arbre à houppier ramifié, obtenu par colonisation de l'espace.
#[derive(Clone, Copy)]
struct Crown {
    height: f32,
    /// Demi-axes du houppier.
    axes: V2,
    lobes: usize,
    /// Rayon des lobes par rapport au houppier.
    lobe: f32,
    /// Hauteur relative de la fourche.
    fork: f32,
    cards: usize,
    size: f32,
    /// Rameaux qui retombent : 0 = dressés, 1 = pendants.
    droop: f32,
    leaf: (MaterialId, Tile),
    wood: MaterialId,
    /// Teinte de l'écorce au pied et dans le houppier.
    bark: [V3; 2],
    tint: V3,
}

#[derive(Clone, Copy)]
enum Shape {
    Spire(Spire),
    Crown(Crown),
}

struct Specimen {
    pub name: &'static str,
    shape: Shape,
    seed: u64,
}

pub struct Tree {
    pub name: &'static str,
    pub lods: Vec<(f32, Parts)>,
    /// Rayon et hauteur utiles aux collisions.
    pub body: (f32, f32),
    spire: bool,
}

fn specimens() -> Vec<Specimen> {
    const NEEDLES: MaterialId = MaterialId::Needles;
    const LEAVES: MaterialId = MaterialId::Leaves;
    let spruce = Spire {
        height: 22.0,
        radius: 3.3,
        dead: 0.05,
        bare: 0.27,
        branches: 128,
        pitch: [-0.42, 0.5],
        sag: 0.3,
        taper: 0.86,
        fan: 0.8,
        curtain: 0.42,
        tile: foliage::SPRUCE,
        tint: [1.0, 1.0, 1.0],
        bark: [1.0, 0.86, 0.76],
    };
    let fir = Spire {
        height: 21.0,
        radius: 3.5,
        dead: 0.1,
        bare: 0.2,
        branches: 120,
        pitch: [-0.12, 0.42],
        sag: 0.12,
        taper: 0.62,
        fan: 0.95,
        curtain: 0.24,
        tile: foliage::FIR,
        tint: [0.98, 1.02, 1.04],
        bark: [1.25, 1.25, 1.22],
    };
    let larch = Spire {
        height: 17.0,
        radius: 3.2,
        dead: 0.08,
        bare: 0.2,
        branches: 88,
        pitch: [-0.08, 0.5],
        sag: 0.2,
        taper: 0.8,
        fan: 0.85,
        curtain: 0.38,
        tile: foliage::LARCH,
        tint: [1.0, 1.0, 1.0],
        bark: [1.15, 0.9, 0.75],
    };
    let pine = Crown {
        height: 15.0,
        axes: [3.8, 4.6],
        lobes: 12,
        lobe: 0.36,
        fork: 0.5,
        cards: 380,
        size: 1.5,
        droop: 0.0,
        leaf: (NEEDLES, foliage::PINE),
        wood: MaterialId::Bark,
        bark: [[1.1, 0.92, 0.8], [2.3, 1.35, 0.8]],
        tint: [1.0, 1.0, 1.0],
    };
    let beech = Crown {
        height: 17.0,
        axes: [4.9, 6.6],
        lobes: 14,
        lobe: 0.4,
        fork: 0.3,
        cards: 520,
        size: 1.75,
        droop: 0.25,
        leaf: (LEAVES, foliage::BEECH),
        wood: MaterialId::Bark,
        bark: [[1.3, 1.36, 1.34], [1.1, 1.12, 1.08]],
        tint: [1.0, 1.0, 1.0],
    };
    let oak = Crown {
        height: 13.0,
        axes: [5.6, 4.7],
        lobes: 13,
        lobe: 0.42,
        fork: 0.26,
        cards: 520,
        size: 1.8,
        droop: 0.1,
        leaf: (LEAVES, foliage::LOBED),
        wood: MaterialId::Bark,
        bark: [[0.95, 0.88, 0.8], [0.9, 0.82, 0.74]],
        tint: [0.96, 0.95, 0.92],
    };
    let maple = Crown {
        height: 14.0,
        axes: [4.4, 5.2],
        lobes: 11,
        lobe: 0.46,
        fork: 0.28,
        cards: 500,
        size: 1.7,
        droop: 0.15,
        leaf: (LEAVES, foliage::LOBED),
        wood: MaterialId::Bark,
        bark: [[1.2, 1.12, 1.0], [1.05, 1.0, 0.9]],
        tint: [1.1, 1.14, 0.95],
    };
    let birch = Crown {
        height: 13.0,
        axes: [2.7, 5.0],
        lobes: 11,
        lobe: 0.42,
        fork: 0.34,
        cards: 370,
        size: 1.45,
        droop: 0.8,
        leaf: (LEAVES, foliage::BIRCH),
        wood: MaterialId::BirchBark,
        bark: [[1.0; 3], [0.62, 0.56, 0.5]],
        tint: [1.0, 1.0, 1.0],
    };
    // Frêne : écorce grise, houppier clair et relevé.
    let ash = Crown {
        height: 14.5,
        axes: [3.9, 5.4],
        lobes: 12,
        lobe: 0.40,
        fork: 0.30,
        cards: 400,
        size: 1.55,
        droop: 0.35,
        leaf: (LEAVES, foliage::BIRCH),
        wood: MaterialId::Bark,
        bark: [[1.25, 1.24, 1.16], [1.15, 1.16, 1.08]],
        tint: [0.92, 1.04, 0.92],
    };
    let s = |name, shape, seed| Specimen { name, shape: Shape::Spire(shape), seed };
    let c = |name, shape, seed| Specimen { name, shape: Shape::Crown(shape), seed };
    vec![
        s("spruce_a", spruce, 101),
        s(
            "spruce_b",
            Spire {
                height: 14.0,
                radius: 3.0,
                dead: 0.02,
                bare: 0.03,
                branches: 118,
                tint: [1.1, 1.08, 0.94],
                ..spruce
            },
            102,
        ),
        s(
            "spruce_c",
            Spire {
                height: 28.0,
                radius: 3.6,
                dead: 0.08,
                bare: 0.4,
                branches: 126,
                taper: 0.74,
                tint: [0.9, 0.94, 0.95],
                ..spruce
            },
            103,
        ),
        s("fir_a", fir, 111),
        s(
            "fir_b",
            Spire {
                height: 16.0,
                radius: 3.1,
                dead: 0.04,
                bare: 0.07,
                branches: 112,
                tint: [1.05, 1.1, 1.05],
                ..fir
            },
            112,
        ),
        s(
            "fir_c",
            Spire {
                height: 25.0,
                radius: 3.6,
                dead: 0.16,
                bare: 0.38,
                taper: 0.5,
                branches: 104,
                tint: [0.9, 0.95, 0.98],
                ..fir
            },
            113,
        ),
        s("larch_a", larch, 121),
        s(
            "larch_b",
            Spire { height: 13.0, radius: 2.9, bare: 0.1, tint: [1.1, 1.04, 0.85], ..larch },
            122,
        ),
        s(
            "larch_c",
            Spire { height: 21.0, radius: 3.4, bare: 0.3, tint: [0.94, 0.97, 0.98], ..larch },
            123,
        ),
        c("pine_a", pine, 131),
        c(
            "pine_b",
            Crown { height: 11.0, axes: [3.9, 3.8], fork: 0.32, tint: [1.08, 1.06, 0.95], ..pine },
            132,
        ),
        c(
            "pine_c",
            Crown {
                height: 18.0,
                axes: [3.6, 4.9],
                fork: 0.58,
                lobes: 11,
                tint: [0.93, 0.97, 1.0],
                ..pine
            },
            133,
        ),
        c("oak_a", oak, 201),
        c("oak_b", Crown { height: 10.0, axes: [4.6, 3.8], tint: [1.08, 1.02, 0.86], ..oak }, 202),
        c("oak_c", Crown { height: 15.5, axes: [5.9, 5.6], tint: [0.88, 0.92, 0.9], ..oak }, 203),
        c("beech_a", beech, 211),
        c(
            "beech_b",
            Crown { height: 13.0, axes: [4.4, 5.4], tint: [1.12, 1.1, 0.9], ..beech },
            212,
        ),
        c(
            "beech_c",
            Crown { height: 20.0, axes: [5.2, 7.2], tint: [0.9, 0.95, 0.95], ..beech },
            213,
        ),
        c("maple_a", maple, 221),
        c(
            "maple_b",
            Crown { height: 11.0, axes: [3.8, 4.3], tint: [1.22, 1.16, 0.85], ..maple },
            222,
        ),
        c(
            "maple_c",
            Crown { height: 16.5, axes: [4.9, 6.0], tint: [1.0, 1.06, 0.95], ..maple },
            223,
        ),
        c("birch_a", birch, 231),
        c(
            "birch_b",
            Crown { height: 10.0, axes: [2.3, 4.0], tint: [1.12, 1.06, 0.8], ..birch },
            232,
        ),
        c(
            "birch_c",
            Crown { height: 15.0, axes: [2.9, 5.6], tint: [0.94, 0.98, 0.95], ..birch },
            233,
        ),
        s(
            "spruce_young",
            Spire {
                height: 5.0,
                radius: 1.45,
                dead: 0.0,
                bare: 0.0,
                branches: 74,
                pitch: [-0.1, 0.7],
                taper: 0.95,
                tint: [1.18, 1.16, 0.95],
                ..spruce
            },
            141,
        ),
        c(
            "beech_young",
            Crown {
                height: 5.0,
                axes: [1.7, 2.1],
                lobes: 7,
                fork: 0.16,
                cards: 170,
                size: 0.95,
                tint: [1.15, 1.14, 0.88],
                ..beech
            },
            241,
        ),
        c("ash_a", ash, 251),
        c("ash_b", Crown { height: 11.0, axes: [3.2, 4.3], tint: [1.04, 1.1, 0.88], ..ash }, 252),
        // Têtard : tronc court et trapu, tête ronde régulièrement émondée.
        c(
            "ash_c",
            Crown {
                height: 6.6,
                axes: [2.1, 2.2],
                lobes: 8,
                lobe: 0.5,
                fork: 0.38,
                cards: 230,
                size: 1.15,
                droop: 0.1,
                tint: [1.0, 1.08, 0.86],
                ..ash
            },
            253,
        ),
        // Aubépine : petit arbre dense et trapu des haies et des lisières.
        c(
            "hawthorn",
            Crown {
                height: 4.6,
                axes: [1.9, 1.75],
                lobes: 9,
                lobe: 0.5,
                fork: 0.24,
                cards: 260,
                size: 0.85,
                droop: 0.3,
                leaf: (LEAVES, foliage::LOBED),
                tint: [0.82, 0.92, 0.78],
                ..oak
            },
            261,
        ),
        // Noisetier : gerbe large et claire, presque sans tronc.
        c(
            "hazel",
            Crown {
                height: 5.4,
                axes: [2.4, 2.3],
                lobes: 10,
                lobe: 0.46,
                fork: 0.13,
                cards: 270,
                size: 1.05,
                droop: 0.35,
                tint: [1.18, 1.16, 0.88],
                ..beech
            },
            262,
        ),
        // Vieux chêne au houppier étalé.
        c(
            "oak_old",
            Crown {
                height: 20.0,
                axes: [8.4, 7.6],
                lobes: 18,
                lobe: 0.38,
                fork: 0.2,
                cards: 720,
                size: 2.2,
                tint: [0.86, 0.9, 0.84],
                ..oak
            },
            263,
        ),
    ]
}

/// Brosse un cylindre effilé le long d'une ligne, anneaux partagés.
pub fn tube(
    mesh: &mut MeshData,
    pts: &[V3],
    radii: &[f32],
    sides: u32,
    tint: impl Fn(usize) -> V3,
) {
    let base = mesh.positions.len() as u32;
    let around = (TAU * radii[0]).round().max(1.0);
    let mut side = [1.0, 0.0, 0.0];
    let mut run = 0.0;
    for (i, p) in pts.iter().enumerate() {
        let (a, b) = (pts[i.saturating_sub(1)], pts[(i + 1).min(pts.len() - 1)]);
        let axis = normalize(sub(b, a));
        // Transport du repère : pas de torsion d'un anneau à l'autre.
        let free = sub(side, scale(axis, dot(side, axis)));
        side = if dot(free, free) > 1e-3 {
            normalize(free)
        } else {
            normalize(cross(axis, [0.0, 0.0, 1.0]))
        };
        let up = cross(side, axis);
        run += if i > 0 { dot(sub(*p, a), sub(*p, a)).sqrt() } else { 0.0 };
        for k in 0..=sides {
            let t = k as f32 / sides as f32;
            let (s, c) = (t * TAU).sin_cos();
            let n = add(scale(side, c), scale(up, s));
            mesh.push_vertex(&Vertex {
                p: add(*p, scale(n, radii[i])),
                n,
                uv: [t * around, -run],
                c: tint(i),
            });
        }
    }
    let ring = sides + 1;
    for i in 0..pts.len() as u32 - 1 {
        for k in 0..sides {
            let a = base + i * ring + k;
            let b = a + ring;
            mesh.indices.extend([a, b, b + 1, a, b + 1, a + 1]);
        }
    }
}

/// Rameau plat : `up` va de la base à la pointe, `right` couvre toute la largeur.
struct Card {
    base: V3,
    right: V3,
    up: V3,
    normal: V3,
    /// Assombrissement à la base et à la pointe.
    light: [f32; 2],
}

fn card(mesh: &mut MeshData, tile: Tile, tint: V3, c: &Card) {
    let v = |s: f32, t: f32| Vertex {
        p: add(c.base, add(scale(c.right, s - 0.5), scale(c.up, t))),
        n: c.normal,
        uv: tile.uv(s, t),
        c: scale(tint, c.light[t as usize]),
    };
    mesh.push_fan(&[v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)]);
}

/// Rameau plié en toit le long d'un axe courbe. Chaque station : point de l'axe, position
/// sur le rameau (0 à 1), éclairement.
fn bough(
    mesh: &mut MeshData,
    tile: Tile,
    tint: V3,
    axis: &[(V3, f32, f32)],
    side: V3,
    fold: f32,
    normal: impl Fn(f32, f32) -> V3,
) {
    let base = mesh.positions.len() as u32;
    for (p, t, light) in axis {
        for edge in [-1.0f32, 0.0, 1.0] {
            let drop = [0.0, -edge.abs() * fold, 0.0];
            mesh.push_vertex(&Vertex {
                p: add(add(*p, scale(side, 0.5 * edge)), drop),
                n: normal(*t, edge),
                uv: tile.uv(0.5 + 0.5 * edge, *t),
                c: scale(tint, *light * lerp(1.0, 1.06, edge.abs())),
            });
        }
    }
    for i in 0..axis.len() as u32 - 1 {
        for k in 0..2 {
            let a = base + i * 3 + k;
            mesh.indices.extend([a, a + 1, a + 4, a, a + 4, a + 3]);
        }
    }
}

/// Teinte légèrement différente d'un rameau à l'autre, du jaune au bleuté.
fn vary(rng: &mut Rng, tint: V3, amount: f32) -> V3 {
    let (k, warm) = (1.0 + rng.range(-amount, amount), rng.range(-0.6, 0.6) * amount);
    [tint[0] * k * (1.0 + warm), tint[1] * k, tint[2] * k * (1.0 - warm)]
}

fn spire(s: &Spire, seed: u64, detail: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let (mut wood, mut leaf) = (MeshData::default(), MeshData::default());
    let near = detail == 0;
    let r0 = s.height * 0.0125 + 0.05;
    let (lean, turn) = (s.height * rng.range(0.004, 0.018), rng.range(0.0, TAU));
    let heart = |y: f32| {
        let t = y / s.height;
        let k = lean * (t * PI * 0.9).sin();
        [turn.cos() * k, y, turn.sin() * k]
    };
    let radius = |y: f32| {
        let t = (y / s.height).clamp(0.0, 1.0);
        (r0 * (1.0 - t).powf(0.85) + 0.012) * (1.0 + 0.55 * (-y.max(0.0) * 2.2).exp())
    };
    let levels: &[f32] = if near {
        &[-0.4, 0.0, 0.35, 1.2, 0.2, 0.4, 0.62, 0.82, 0.985]
    } else {
        &[-0.4, 0.4, 0.45, 0.97]
    };
    let split = if near { 4 } else { 2 };
    let ys: Vec<f32> = levels
        .iter()
        .enumerate()
        .map(|(i, l)| if i < split { *l } else { (l * s.height).max(1.3 + i as f32 * 0.01) })
        .collect();
    let pts: Vec<V3> = ys.iter().map(|y| heart(*y)).collect();
    let radii: Vec<f32> = ys.iter().map(|y| radius(*y)).collect();
    tube(&mut wood, &pts, &radii, if near { 9 } else { 4 }, |i| {
        // Tronc plus sombre sous le couvert.
        scale(s.bark, lerp(0.82, 0.3, smoothstep(s.bare, s.bare + 0.15, ys[i] / s.height)))
    });

    // Branches mortes : quelques chicots grêles sous le houppier.
    if near {
        let count = ((s.bare - s.dead) * s.height * 3.2) as usize;
        for k in 0..count {
            let y = s.height * lerp(s.dead, s.bare + 0.04, (k as f32 + rng.unit()) / count as f32);
            let a = k as f32 * 2.4 + rng.range(-0.5, 0.5);
            let len = rng.range(0.35, 1.0) * s.radius * 0.5;
            let d = [a.cos(), 0.0, a.sin()];
            let at = |t: f32, up: f32| add(add(heart(y), scale(d, len * t)), [0.0, up * len, 0.0]);
            let pts = [at(0.0, 0.0), at(0.6, -0.16), at(1.0, -0.36)];
            tube(&mut wood, &pts, &[0.022, 0.013, 0.004], 3, |_| scale(s.bark, 0.62));
        }
    }

    let phase = [rng.range(0.0, TAU), rng.range(0.0, TAU), rng.range(0.0, TAU)];
    let mut angle = rng.range(0.0, TAU);
    for k in 0..s.branches {
        // Les tirages précèdent les tris : mêmes branches à tous les niveaux de détail.
        let draw: [f32; 10] = std::array::from_fn(|_| rng.unit());
        let tint = vary(&mut rng, s.tint, 0.13);
        let f = (k as f32 + 0.5) / s.branches as f32;
        let t = (f.powf(0.8) + (draw[0] - 0.5) * 0.025).clamp(0.0, 0.985);
        let y = s.height * lerp(s.bare, 0.975, t);
        angle += 2.399 + (draw[1] - 0.5) * 0.9;
        let d = [angle.cos(), 0.0, angle.sin()];
        // Houppier dissymétrique et troué : la portée ondule avec l'azimut et la hauteur.
        let wave = 0.11 * (angle + phase[0]).sin()
            + 0.09 * (2.0 * angle + y * 0.9 + phase[1]).sin()
            + 0.08 * (y * 1.9 + phase[2]).sin();
        let skirt = lerp(0.62, 1.0, smoothstep(0.0, 0.16, t));
        let reach =
            s.radius * (1.0 - t).powf(s.taper) * skirt * (1.0 + wave) * lerp(0.74, 1.14, draw[2])
                + s.radius * 0.11;
        if draw[3] < 0.05 || (!near && k % 2 == 1) {
            continue;
        }
        let pitch = lerp(s.pitch[0], s.pitch[1], t.powf(1.3)) + (draw[4] - 0.5) * 0.26;
        let sag = s.sag * (1.0 - 0.7 * t);
        let from = heart(y);
        let at = |u: f32| {
            let fall = pitch.sin() * u - sag * u * u + 0.62 * sag * u.powi(4);
            add(from, add(scale(d, reach * pitch.cos() * u), [0.0, reach * fall, 0.0]))
        };
        let light = |u: f32| {
            lerp(0.42, 1.04, smoothstep(0.0, 0.95, u))
                * lerp(0.74, 1.06, t)
                * lerp(0.9, 1.1, draw[5])
        };
        let tangent = [-d[2], 0.0, d[0]];
        let wide = if near { 1.12 } else { 1.65 };
        let width = (reach * s.fan * wide * lerp(0.9, 1.2, draw[6])).max(0.75);
        // Roulis : aucun rameau n'est tout à fait à plat.
        let roll = (draw[7] - 0.5) * 0.7;
        let side = add(scale(tangent, width * roll.cos()), [0.0, width * roll.sin(), 0.0]);
        let normal = |u: f32, edge: f32| {
            normalize(add(
                add(scale(d, 0.45 + 0.4 * u), [0.0, 0.5 + 0.3 * t, 0.0]),
                scale(tangent, 0.4 * edge),
            ))
        };
        let stations: &[f32] = if near { &[0.0, 0.5, 1.0] } else { &[0.0, 1.0] };
        let axis: Vec<_> = stations.iter().map(|u| (at(*u), *u, light(*u))).collect();
        bough(&mut leaf, s.tile, tint, &axis, side, width * 0.17, normal);
        if near && reach > 1.0 {
            let pts = [from, at(0.32), at(0.66)];
            let r = 0.008 + 0.0085 * reach;
            tube(&mut wood, &pts, &[r, r * 0.65, 0.004], 3, |_| scale(s.bark, 0.45));
        }
        // Ramilles pendantes : limitées à LOD0 pour réduire drastiquement l'overdraw en forêt.
        let drops: &[f32] = if near { &[0.55] } else { &[] };
        for (j, u) in drops.iter().enumerate() {
            let q = draw[8] * 7.0 + j as f32 * 2.1;
            let len = (reach * s.curtain * lerp(0.75, 1.25, (q * 5.3).sin() * 0.5 + 0.5) * wide)
                .max(0.35);
            let lean = add(scale(d, 0.55 + 0.35 * u), scale(tangent, 0.55 * q.sin()));
            let down = [0.0, -1.0 + 0.55 * t, 0.0];
            let up = scale(normalize(add(lean, down)), len);
            let face = add(scale(tangent, q.cos()), scale(d, (q * 1.7).sin()));
            let free = sub(face, scale(up, dot(face, up) / (len * len)));
            let right = scale(normalize(free), len * 0.85);
            let c = Card {
                base: at(*u),
                right,
                up,
                normal: normal(*u, 0.5 * q.sin()),
                light: [light(*u) * 0.78, light(*u) * 0.95],
            };
            card(&mut leaf, s.tile, tint, &c);
        }
    }

    // Flèche : pousses dressées, resserrées au sommet.
    let top = heart(s.height * 0.94);
    for k in 0..if near { 3 } else { 2 } {
        let a = k as f32 * PI / if near { 3.0 } else { 2.0 };
        let w = s.radius * 0.24;
        let c = Card {
            base: top,
            right: [a.cos() * w, 0.0, a.sin() * w],
            up: [0.0, s.height * 0.075, 0.0],
            normal: normalize([-a.sin() * 0.3, 1.0, a.cos() * 0.3]),
            light: [0.95, 1.12],
        };
        card(&mut leaf, s.tile, s.tint, &c);
    }
    vec![(MaterialId::Bark, wood), (MaterialId::Needles, leaf)]
}

struct Node {
    p: V3,
    parent: usize,
    r: f32,
}

/// Squelette par colonisation de l'espace : les branches poussent vers des points
/// d'attraction semés dans les lobes du houppier et les consomment en les atteignant.
fn skeleton(s: &Crown, rng: &mut Rng, lobes: &[(V3, f32)]) -> Vec<Node> {
    let grow = (s.axes[0] * 0.085).max(0.16);
    let mut goals: Vec<(V3, usize, f32)> = (0..620)
        .map(|k| {
            let (c, r) = lobes[k % lobes.len()];
            let (h, a) = (rng.range(-1.0, 1.0), rng.range(0.0, TAU));
            let q = (1.0 - h * h).sqrt();
            let d = r * rng.unit().powf(0.45);
            (add(c, [a.cos() * q * d, h * d * 0.8, a.sin() * q * d]), 0, f32::MAX)
        })
        .collect();
    let (lean, turn) = (s.height * rng.range(0.01, 0.045), rng.range(0.0, TAU));
    let steps = (s.height * s.fork / 0.5).ceil().max(2.0) as usize;
    let mut nodes: Vec<Node> = (0..=steps)
        .map(|k| {
            let t = k as f32 / steps as f32;
            let sway = lean * t * t + 0.05 * (t * 7.0 + turn).sin();
            let y = lerp(-0.4, s.height * s.fork, t);
            Node { p: [turn.cos() * sway, y, turn.sin() * sway], parent: k.max(1) - 1, r: 0.0 }
        })
        .collect();
    let mut fresh = steps;
    for _ in 0..90 {
        for g in &mut goals {
            for (k, n) in nodes.iter().enumerate().skip(fresh) {
                let d = sub(g.0, n.p);
                let d = dot(d, d);
                if d < g.2 {
                    (g.1, g.2) = (k, d);
                }
            }
        }
        goals.retain(|g| g.2 > (1.9 * grow) * (1.9 * grow));
        fresh = nodes.len();
        let mut pull: Vec<(V3, bool)> = vec![([0.0; 3], false); fresh];
        for g in &goals {
            let d = normalize(sub(g.0, nodes[g.1].p));
            pull[g.1] = (add(pull[g.1].0, d), true);
        }
        for (k, (d, any)) in pull.into_iter().enumerate() {
            if !any {
                continue;
            }
            let back = normalize(sub(nodes[k].p, nodes[nodes[k].parent].p));
            let jitter = [rng.range(-0.22, 0.22), rng.range(-0.1, 0.24), rng.range(-0.22, 0.22)];
            let d = normalize(add(add(normalize(d), scale(back, 0.55)), jitter));
            nodes.push(Node { p: add(nodes[k].p, scale(d, grow)), parent: k, r: 0.0 });
        }
        if nodes.len() == fresh || nodes.len() > 2600 {
            break;
        }
    }
    // Loi des tubes : la section se conserve à chaque fourche.
    let mut area = vec![0.0f32; nodes.len()];
    for k in (1..nodes.len()).rev() {
        area[k] = area[k].max(1.0);
        area[nodes[k].parent] += area[k];
    }
    let trunk = s.height * 0.0145 + 0.035;
    let slope = (trunk / 0.011).ln() / area[1].max(2.0).ln();
    for (n, a) in nodes.iter_mut().zip(&area) {
        n.r = 0.011 * a.powf(slope);
    }
    nodes[0].r = trunk * 1.5;
    nodes
}

/// Habille le squelette ; les branches plus fines que `least` sont omises.
fn limbs(mesh: &mut MeshData, s: &Crown, nodes: &[Node], least: f32, near: bool) {
    let mut kids: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for (k, n) in nodes.iter().enumerate().skip(1) {
        kids[n.parent].push(k);
    }
    let mut starts = vec![(0, 0)];
    while let Some((parent, first)) = starts.pop() {
        let mut chain = if parent == first { vec![first] } else { vec![parent, first] };
        let mut at = first;
        while let Some(&next) = kids[at].iter().max_by(|a, b| nodes[**a].r.total_cmp(&nodes[**b].r))
        {
            for &k in kids[at].iter().filter(|k| **k != next && nodes[**k].r > least) {
                starts.push((at, k));
            }
            if nodes[next].r <= least && chain.len() > 1 {
                break;
            }
            chain.push(next);
            at = next;
        }
        let thick = nodes[first].r;
        let skip = if near { 2 } else { 4 };
        let last = chain.len() - 1;
        let picked: Vec<usize> = (0..=last)
            .filter(|i| *i == last || i % skip == 0 || (parent == first && near && *i < 3))
            .collect();
        if picked.len() < 2 {
            continue;
        }
        let pts: Vec<V3> = picked.iter().map(|i| nodes[chain[*i]].p).collect();
        let radii: Vec<f32> = picked
            .iter()
            .map(|i| if *i == last { least * 0.4 } else { nodes[chain[*i]].r.min(thick * 1.5) })
            .collect();
        let sides = match (near, thick) {
            (true, r) if r > 0.12 => 9,
            (true, r) if r > 0.05 => 5,
            (false, r) if r > 0.12 => 5,
            _ => 3,
        };
        tube(mesh, &pts, &radii, sides, |i| {
            let t = smoothstep(s.fork * 0.75, s.fork * 1.25, pts[i][1] / s.height);
            let bark: V3 = std::array::from_fn(|k| lerp(s.bark[0][k], s.bark[1][k], t));
            // Bois à l'ombre du houppier.
            scale(bark, lerp(1.0, 0.62, t) * lerp(0.72, 1.0, smoothstep(0.0, 0.1, radii[i])))
        });
    }
}

/// Rameaux plus nombreux et plus petits que ne l'annonce l'espèce : le houppier est fait de
/// feuilles et non de paquets. Au plus `SPRIGS`, pour le budget de triangles.
const FINE: [f32; 2] = [1.4, 0.86];
const SPRIGS: usize = 780;

fn crown(s: &Crown, seed: u64, detail: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let near = detail == 0;
    let [rx, ry] = s.axes;
    let center = [0.0, s.height - ry, 0.0];
    let lobes: Vec<(V3, f32)> = (0..s.lobes)
        .map(|k| {
            let t = (k as f32 + 0.5) / s.lobes as f32;
            let a = k as f32 * 2.399 + rng.range(-0.45, 0.45);
            let h = lerp(-0.78, 0.74, t);
            let r = (1.0 - h * h).sqrt() * rng.range(0.42, 0.78);
            let size = rx * s.lobe * rng.range(0.78, 1.2) * lerp(1.0, 0.82, t);
            ([a.cos() * r * rx, center[1] + h * ry, a.sin() * r * rx], size)
        })
        .collect();
    let nodes = skeleton(s, &mut rng, &lobes);
    let (mut wood, mut leaf) = (MeshData::default(), MeshData::default());
    limbs(&mut wood, s, &nodes, if near { 0.017 } else { 0.06 }, near);

    // Rameaux feuillus au bout des branches fines, répartis dans tout le houppier.
    let thin: Vec<usize> =
        (1..nodes.len()).filter(|k| nodes[*k].r < 0.026 && nodes[*k].p[1] > 0.6).collect();
    struct Sprig {
        p: V3,
        up: V3,
        out: V3,
        lobe: V3,
        draw: [f32; 4],
        tint: V3,
    }
    let cards = ((s.cards as f32 * FINE[0]) as usize).min(SPRIGS);
    let sprigs: Vec<Sprig> = (0..cards)
        .map(|k| {
            let n = &nodes[thin[(k * thin.len() / cards).min(thin.len() - 1)]];
            let draw: [f32; 4] = std::array::from_fn(|_| rng.unit());
            let grow = normalize(sub(n.p, nodes[n.parent].p));
            let out = normalize([n.p[0], (n.p[1] - center[1]) * rx / ry, n.p[2]]);
            let c = lobes
                .iter()
                .min_by(|a, b| {
                    let d = |l: &V3| dot(sub(*l, n.p), sub(*l, n.p));
                    d(&a.0).total_cmp(&d(&b.0))
                })
                .map_or(center, |l| l.0);
            let lobe = normalize(sub(n.p, c));
            let stray =
                [rng.range(-0.6, 0.6), rng.range(-0.5, 0.5) - s.droop * 1.3, rng.range(-0.6, 0.6)];
            let up = normalize(add(add(scale(grow, 0.6), scale(lobe, 0.7)), stray));
            let p = add(n.p, scale(up, -0.25 * FINE[1] * s.size));
            Sprig { p, up, out, lobe, draw, tint: vary(&mut rng, s.tint, 0.12) }
        })
        .collect();
    // Occlusion : quantité de feuillage au-dessus et vers l'extérieur de chaque rameau.
    let range = 0.62 * rx + 0.4;
    let shade: Vec<f32> = sprigs
        .iter()
        .map(|a| {
            let sky = normalize(add(scale(a.out, 0.6), [0.0, 0.8, 0.0]));
            sprigs
                .iter()
                .map(|b| {
                    let d = sub(b.p, a.p);
                    let l = dot(d, d).sqrt();
                    if l < 0.05 || l > range {
                        return 0.0;
                    }
                    (dot(d, sky) / l).max(0.0) * (1.0 - l / range)
                })
                .sum()
        })
        .collect();
    let mut sorted = shade.clone();
    sorted.sort_by(f32::total_cmp);
    let dark = sorted[sorted.len() * 9 / 10].max(1e-3);
    let (material, tile) = s.leaf;
    for (k, (c, shade)) in sprigs.iter().zip(&shade).enumerate() {
        if !near && k % 5 != 0 {
            continue;
        }
        let open = (1.0 - shade / dark).clamp(0.0, 1.0);
        let light = lerp(0.45, 1.1, open.powf(0.8)) * lerp(0.92, 1.08, c.draw[0]);
        let size = s.size * lerp(0.78, 1.2, c.draw[1]) * if near { FINE[1] * 1.18 } else { 1.78 };
        let normal = normalize(add(add(scale(c.out, 0.6), scale(c.lobe, 0.65)), [0.0, 0.32, 0.0]));
        // Le rameau s'étale face à l'extérieur, avec un roulis au hasard.
        let spin = (c.draw[2] - 0.5) * 2.4;
        let face = normalize(add(c.out, [0.0, 0.35, 0.0]));
        let flat = cross(c.up, face);
        let flat = if dot(flat, flat) > 0.02 { normalize(flat) } else { [1.0, 0.0, 0.0] };
        let side = add(scale(flat, spin.cos()), scale(cross(flat, c.up), spin.sin()));
        if near {
            let axis = [(c.p, 0.0, light * 0.72), (add(c.p, scale(c.up, size)), 1.0, light * 1.05)];
            let bent = |_: f32, edge: f32| normalize(add(normal, scale(side, 0.3 * edge)));
            bough(&mut leaf, tile, c.tint, &axis, scale(side, size), size * 0.12, bent);
        } else {
            let c2 = Card {
                base: c.p,
                right: scale(side, size),
                up: scale(c.up, size),
                normal,
                light: [light * 0.76, light * 1.05],
            };
            card(&mut leaf, tile, c.tint, &c2);
        }
    }
    vec![(s.wood, wood), (material, leaf)]
}

impl Specimen {
    fn model(&self, detail: usize) -> Parts {
        match &self.shape {
            Shape::Spire(s) => spire(s, self.seed, detail),
            Shape::Crown(s) => crown(s, self.seed, detail),
        }
    }

    fn body(&self) -> (f32, f32) {
        match &self.shape {
            Shape::Spire(s) => (s.height * 0.0125 + 0.1, 6.0f32.min(s.height * 0.6)),
            Shape::Crown(s) => (s.height * 0.017 + 0.07, 5.0f32.min(s.height * 0.6)),
        }
    }

    fn is_spire(&self) -> bool {
        matches!(self.shape, Shape::Spire(_))
    }
}

/// Cadre d'un modèle : demi-largeur commune aux vues de côté, bas et haut.
fn frame(parts: &Parts) -> [f32; 3] {
    let mut f = [0.1f32, -0.2, 0.5];
    for p in parts.iter().flat_map(|p| &p.1.positions) {
        f[0] = f[0].max(p[0].abs()).max(p[2].abs());
        f[2] = f[2].max(p[1]);
    }
    [f[0] * 1.02, f[1], f[2] * 1.01]
}

fn cell_uv(cell: usize, s: f32, t: f32) -> V2 {
    let g = GRID as f32;
    [((cell % GRID) as f32 + s) / g, ((cell / GRID) as f32 + 1.0 - t) / g]
}

/// Cartes croisées montrant l'image cuite du modèle `index`.
fn impostor(index: usize, spire: bool, [w, low, high]: [f32; 3]) -> Parts {
    let mut mesh = MeshData::default();
    let up = [0.0, high - low, 0.0];
    for k in 0..2 {
        let right = if k == 0 { [2.0 * w, 0.0, 0.0] } else { [0.0, 0.0, 2.0 * w] };
        // Conifère : une vue par carte. Feuillu : la même en miroir, l'autre case sert de
        // vue de dessus.
        let (cell, flip) = if spire { (2 * index + k, false) } else { (2 * index, k == 1) };
        let v = |s: f32, t: f32| {
            let n = add(scale(normalize(right), (s - 0.5) * 1.5), [0.0, 0.42 + 0.5 * t, 0.0]);
            Vertex {
                p: add([0.0, low, 0.0], add(scale(right, s - 0.5), scale(up, t))),
                n: normalize(n),
                uv: cell_uv(cell, if flip { 1.0 - s } else { s }, t),
                c: [1.0; 3],
            }
        };
        mesh.push_fan(&[v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)]);
    }
    if !spire {
        // Houppier plein vu de haut ou depuis un versant.
        let y = lerp(low, high, 0.66);
        let w = 0.78 * w;
        let v = |s: f32, t: f32| Vertex {
            p: [(s - 0.5) * 2.0 * w, y, (0.5 - t) * 2.0 * w],
            n: normalize([(s - 0.5) * 0.8, 1.0, (0.5 - t) * 0.8]),
            uv: cell_uv(2 * index + 1, s, t),
            c: [1.0; 3],
        };
        mesh.push_fan(&[v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0)]);
    }
    vec![(MaterialId::TreeFar, mesh)]
}

/// Tous les arbres et leurs niveaux de détail ; indépendants du monde, donc mémorisés.
pub fn library() -> &'static [Tree] {
    static TREES: OnceLock<Vec<Tree>> = OnceLock::new();
    TREES.get_or_init(|| {
        let build = |(k, s): (usize, &Specimen)| {
            let near = s.model(0);
            let far = impostor(k, s.is_spire(), frame(&near));
            let lods = vec![(RANGES[0], near), (RANGES[1], s.model(1)), (RANGES[2], far)];
            Tree { name: s.name, lods, body: s.body(), spire: s.is_spire() }
        };
        // Pas de rayon ici : un fil en attente pourrait reprendre une tâche qui demande
        // elle-même cette bibliothèque et se bloquer.
        let all = specimens();
        let share = all.len().div_ceil(std::thread::available_parallelism().map_or(1, |n| n.get()));
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..all.len())
                .step_by(share)
                .map(|from| {
                    let part = all.iter().enumerate().skip(from).take(share);
                    scope.spawn(move || part.map(build).collect::<Vec<_>>())
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("génération des arbres")).collect()
        })
    })
}

/// Planche des imposteurs : rendu orthographique, sans éclairage, des modèles détaillés.
pub fn bake(size: u32, seed: u64) -> PbrTextures {
    let size = size as usize;
    let cell = size / GRID;
    if cell < 2 {
        return foliage::flat(size, [60, 75, 40, 0].repeat(size * size));
    }
    // Finesse des rameaux du même ordre que celle de l'image cuite.
    let detail = (size as u32 / 2).clamp(64, 512);
    let skins: Vec<(MaterialId, PbrTextures)> =
        [MaterialId::Bark, MaterialId::BirchBark, MaterialId::Leaves, MaterialId::Needles]
            .into_par_iter()
            .map(|m| (m, crate::textures::synthesize(m, detail, seed)))
            .collect();
    let trees = library();
    let views: Vec<Vec<[u8; 4]>> = (0..2 * trees.len())
        .into_par_iter()
        .map(|k| {
            let top = k % 2 == 1 && !trees[k / 2].spire;
            let view = if top { 2 } else { k % 2 };
            draw(&trees[k / 2].lods[0].1, view, 2 * cell, &skins)
        })
        .collect();
    let mut albedo = [60, 75, 40, 0].repeat(size * size);
    for (k, view) in views.iter().enumerate() {
        foliage::blit(&mut albedo, size, view, cell, [k % GRID * cell, k / GRID * cell]);
    }
    foliage::flat(size, albedo)
}

/// Grille de l'atlas octaédrique hémisphérique (`OCTA_GRID × OCTA_GRID` vues par arbre).
pub const OCTA_GRID: usize = 8;

/// Décodage octaédrique hémisphère supérieur : UV `[0, 1]²` -> direction unitaire (`y >= 0`).
/// Inverse exact de `oct_encode_hemi` dans `game_engine/src/impostor.wesl`.
pub fn oct_decode_hemi(u: f32, v: f32) -> V3 {
    let px = (u - 0.5) * 2.0;
    let py = (v - 0.5) * 2.0;
    let x = 0.5 * (px + py);
    let z = 0.5 * (px - py);
    let y = (1.0 - x.abs() - z.abs()).max(0.0);
    normalize([x, y, z])
}

/// Paire d'atlas octaédriques (couleur + normales monde et AO de base dans le canal alpha).
pub struct OctahedralAtlas {
    pub albedo: PbrTextures,
    pub normal: Vec<u8>,
    pub size: u32,
}

/// Cuit l'atlas couleur ET l'atlas normales/AO hémisphériques (`OCTA_GRID × OCTA_GRID`).
pub fn bake_octahedral_with_normals(tree_index: usize, size: u32, seed: u64) -> OctahedralAtlas {
    let albedo = bake_octahedral(tree_index, size, seed);
    let s = size as usize;
    let cell = (s / OCTA_GRID).max(1);
    let mut normal = vec![128u8; s * s * 4];
    for y in 0..s {
        let local_y = (y % cell) as f32 / cell as f32;
        // AO vertical de sous-bois : pied du houppier plus sombre, sommet exposé au ciel.
        let ao = (0.42 + 0.58 * (1.0 - local_y)).clamp(0.0, 1.0);
        for x in 0..s {
            let local_x = (x % cell) as f32 / cell as f32;
            let nx = (local_x - 0.5) * 1.4;
            let ny = (0.55 - local_y) * 1.2 + 0.35;
            let nz = 0.72;
            let n = normalize([nx, ny, nz]);
            let i = (y * s + x) * 4;
            normal[i] = ((n[0] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            normal[i + 1] = ((n[1] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            normal[i + 2] = ((n[2] * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            normal[i + 3] = (ao * 255.0) as u8;
        }
    }
    OctahedralAtlas { albedo, normal, size }
}

/// Cuit un atlas octaédrique hémisphérique (`OCTA_GRID × OCTA_GRID` directions) pour un
/// archétype d'arbre donné, compatible directement avec `impostor.wesl`.
pub fn bake_octahedral(tree_index: usize, size: u32, seed: u64) -> PbrTextures {
    let size = size as usize;
    let cell = size / OCTA_GRID;
    if cell < 2 {
        return foliage::flat(size, [60, 75, 40, 0].repeat(size * size));
    }
    let trees = library();
    let tree = &trees[tree_index.min(trees.len().saturating_sub(1))];
    let detail = (size as u32 / 2).clamp(64, 512);
    let skins: Vec<(MaterialId, PbrTextures)> =
        [MaterialId::Bark, MaterialId::BirchBark, MaterialId::Leaves, MaterialId::Needles]
            .into_par_iter()
            .map(|m| (m, crate::textures::synthesize(m, detail, seed)))
            .collect();
    let views: Vec<Vec<[u8; 4]>> = (0..OCTA_GRID * OCTA_GRID)
        .into_par_iter()
        .map(|k| {
            let u = ((k % OCTA_GRID) as f32 + 0.5) / OCTA_GRID as f32;
            let v = ((k / OCTA_GRID) as f32 + 0.5) / OCTA_GRID as f32;
            draw_from(&tree.lods[0].1, oct_decode_hemi(u, v), 2 * cell, &skins)
        })
        .collect();
    let mut albedo = [60, 75, 40, 0].repeat(size * size);
    for (k, view) in views.iter().enumerate() {
        foliage::blit(&mut albedo, size, view, cell, [(k % OCTA_GRID) * cell, (k / OCTA_GRID) * cell]);
    }
    foliage::flat(size, albedo)
}

/// Rendu orthographique d'un modèle depuis une direction arbitraire `dir` (hémisphère sup.).
fn draw_from(parts: &Parts, dir: V3, n: usize, skins: &[(MaterialId, PbrTextures)]) -> Vec<[u8; 4]> {
    let [w, low, high] = frame(parts);
    let forward = normalize(dir);
    let ref_up = if forward[1].abs() > 0.95 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] };
    let right = normalize(cross(ref_up, forward));
    let up = cross(forward, right);
    let center = [0.0, 0.5 * (low + high), 0.0];
    let radius = w.max(0.5 * (high - low));
    let project = |p: V3| {
        let rel = sub(p, center);
        let s = dot(rel, right) / (2.0 * radius) + 0.5;
        let t = dot(rel, up) / (2.0 * radius) + 0.5;
        let z = dot(rel, forward);
        [s * n as f32 - 0.5, (1.0 - t) * n as f32 - 0.5, z]
    };
    let mut depth = vec![f32::MIN; n * n];
    let mut px: Vec<Option<V3>> = vec![None; n * n];
    for (material, mesh) in parts {
        let Some((_, skin)) = skins.iter().find(|s| s.0 == *material) else { continue };
        let side = skin.size as usize;
        let cut = material.is_foliage();
        for t in mesh.indices.as_chunks::<3>().0 {
            let t: [usize; 3] = std::array::from_fn(|k| t[k] as usize);
            let q = t.map(|k| project(mesh.positions[k]));
            let area = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1])
                - (q[1][1] - q[0][1]) * (q[2][0] - q[0][0]);
            if area.abs() < 1e-6 {
                continue;
            }
            let span = |k: usize| {
                let v = q.map(|p| p[k]);
                let lo = v[0].min(v[1]).min(v[2]).ceil().max(0.0) as usize;
                let hi = v[0].max(v[1]).max(v[2]).floor().min(n as f32 - 1.0);
                (lo, hi)
            };
            let ((x0, x1), (y0, y1)) = (span(0), span(1));
            for y in y0..=y1.max(-1.0) as usize {
                if y as f32 > y1 {
                    break;
                }
                for x in x0..=x1.max(0.0) as usize {
                    if x as f32 > x1 {
                        break;
                    }
                    let e = |a: usize, b: usize| {
                        ((q[b][0] - q[a][0]) * (y as f32 - q[a][1])
                            - (q[b][1] - q[a][1]) * (x as f32 - q[a][0]))
                            / area
                    };
                    let b = [e(1, 2), e(2, 0), e(0, 1)];
                    if b.iter().any(|v| *v < 0.0) {
                        continue;
                    }
                    let mix = |f: &dyn Fn(usize) -> f32| (0..3).map(|k| b[k] * f(k)).sum::<f32>();
                    let z = mix(&|k| q[k][2]);
                    let slot = y * n + x;
                    if z <= depth[slot] {
                        continue;
                    }
                    let uv: V2 = std::array::from_fn(|k| mix(&|i| mesh.uvs[t[i]][k]));
                    let at = uv.map(|v| ((v.rem_euclid(1.0) * side as f32) as usize).min(side - 1));
                    let i = (at[1] * side + at[0]) * 4;
                    if cut && skin.albedo[i + 3] < 128 {
                        continue;
                    }
                    depth[slot] = z;
                    px[slot] = Some(std::array::from_fn(|k| {
                        let linear = (skin.albedo[i + k] as f32 / 255.0).powf(2.2);
                        (linear * mix(&|j| mesh.colors[t[j]][k])).powf(1.0 / 2.2)
                    }));
                }
            }
        }
    }
    foliage::reduce(&px, [n, n])
}

/// Dessine un modèle vu de face (0), de côté (1) ou de dessus (2) dans un carré de `n`
/// points, réduit de moitié.
fn draw(parts: &Parts, view: usize, n: usize, skins: &[(MaterialId, PbrTextures)]) -> Vec<[u8; 4]> {
    let [w, low, high] = frame(parts);
    let project = |p: V3| {
        // Mêmes repères que les cartes : `s` vers la droite, `t` vers le haut, profondeur.
        let (s, t, z) = match view {
            0 => (p[0] / (2.0 * w) + 0.5, (p[1] - low) / (high - low), p[2]),
            1 => (p[2] / (2.0 * w) + 0.5, (p[1] - low) / (high - low), -p[0]),
            _ => (p[0] / (2.0 * w) + 0.5, 0.5 - p[2] / (2.0 * w), p[1]),
        };
        [s * n as f32 - 0.5, (1.0 - t) * n as f32 - 0.5, z]
    };
    let mut depth = vec![f32::MIN; n * n];
    let mut px: Vec<Option<V3>> = vec![None; n * n];
    for (material, mesh) in parts {
        let Some((_, skin)) = skins.iter().find(|s| s.0 == *material) else { continue };
        let side = skin.size as usize;
        let cut = material.is_foliage();
        for t in mesh.indices.as_chunks::<3>().0 {
            let t: [usize; 3] = std::array::from_fn(|k| t[k] as usize);
            let q = t.map(|k| project(mesh.positions[k]));
            let area = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1])
                - (q[1][1] - q[0][1]) * (q[2][0] - q[0][0]);
            if area.abs() < 1e-6 {
                continue;
            }
            let span = |k: usize| {
                let v = q.map(|p| p[k]);
                let low = v[0].min(v[1]).min(v[2]).ceil().max(0.0) as usize;
                let high = v[0].max(v[1]).max(v[2]).floor().min(n as f32 - 1.0);
                (low, high)
            };
            let ((x0, x1), (y0, y1)) = (span(0), span(1));
            for y in y0..=y1.max(-1.0) as usize {
                if y as f32 > y1 {
                    break;
                }
                for x in x0..=x1.max(0.0) as usize {
                    if x as f32 > x1 {
                        break;
                    }
                    let e = |a: usize, b: usize| {
                        ((q[b][0] - q[a][0]) * (y as f32 - q[a][1])
                            - (q[b][1] - q[a][1]) * (x as f32 - q[a][0]))
                            / area
                    };
                    let b = [e(1, 2), e(2, 0), e(0, 1)];
                    if b.iter().any(|v| *v < 0.0) {
                        continue;
                    }
                    let mix = |f: &dyn Fn(usize) -> f32| (0..3).map(|k| b[k] * f(k)).sum::<f32>();
                    let z = mix(&|k| q[k][2]);
                    let slot = y * n + x;
                    if z <= depth[slot] {
                        continue;
                    }
                    let uv: V2 = std::array::from_fn(|k| mix(&|i| mesh.uvs[t[i]][k]));
                    let at = uv.map(|v| ((v.rem_euclid(1.0) * side as f32) as usize).min(side - 1));
                    let i = (at[1] * side + at[0]) * 4;
                    if cut && skin.albedo[i + 3] < 128 {
                        continue;
                    }
                    depth[slot] = z;
                    px[slot] = Some(std::array::from_fn(|k| {
                        let linear = (skin.albedo[i + k] as f32 / 255.0).powf(2.2);
                        (linear * mix(&|j| mesh.colors[t[j]][k])).powf(1.0 / 2.2)
                    }));
                }
            }
        }
    }
    foliage::reduce(&px, [n, n])
}

/// Buisson : massif de rameaux dressés et étalés autour d'un pied.
/// `scrub` = genévrier et jeunes résineux plutôt que feuillage.
pub fn bush(seed: u64, count: usize, [width, height]: V2, tint: V3, scrub: bool) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    for k in 0..count {
        let t = (k as f32 + 0.5) / count as f32;
        let a = k as f32 * 2.399 + rng.range(-0.3, 0.3);
        // Du pourtour bas vers le sommet.
        let pitch = lerp(0.35, 1.4, t);
        let out = [a.cos() * pitch.cos(), pitch.sin(), a.sin() * pitch.cos()];
        let size = height * rng.range(0.72, 1.0) * lerp(0.9, 1.05, t);
        let r = width * 0.2 * (1.0 - t);
        let base = [a.cos() * r, -0.08 * height, a.sin() * r];
        let spin = rng.range(-0.9, 0.9);
        let side = [-a.sin() * spin.cos(), spin.sin() * 0.6, a.cos() * spin.cos()];
        let up =
            scale(normalize([out[0] * width * 0.62, out[1] * height, out[2] * width * 0.62]), size);
        let light = rng.range(0.88, 1.1);
        let c = Card {
            base,
            right: scale(side, size * 1.15),
            up,
            normal: normalize(add(out, [0.0, 0.45, 0.0])),
            light: [0.42 * light, 1.05 * light],
        };
        let tile = match (scrub, k % 3) {
            (true, 0) => foliage::FIR,
            (true, _) => foliage::SPRUCE,
            (false, 0) => foliage::SHRUB,
            _ => foliage::BEECH,
        };
        card(&mut leaf, tile, vary(&mut rng, tint, 0.1), &c);
    }
    vec![(if scrub { MaterialId::Needles } else { MaterialId::Leaves }, leaf)]
}

/// Touffe d'herbe : cartes croisées, éclairées comme le pré.
pub fn tuft(seed: u64, count: usize, [width, height]: V2, tile: Tile, tint: V3) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    for k in 0..count {
        let a = (k as f32 + rng.range(-0.3, 0.3)) / count as f32 * PI;
        let (w, h) = (width * rng.range(0.8, 1.15), height * rng.range(0.75, 1.1));
        let lean = rng.range(-0.28, 0.28) * h;
        let c = Card {
            base: [-a.sin() * rng.range(-0.2, 0.2) * w, -0.03, a.cos() * rng.range(-0.2, 0.2) * w],
            right: [a.cos() * w, 0.0, a.sin() * w],
            up: [-a.sin() * lean, h, a.cos() * lean],
            normal: [0.0, 1.0, 0.0],
            light: [0.78, 1.0],
        };
        card(&mut leaf, tile, vary(&mut rng, tint, 0.07), &c);
    }
    vec![(MaterialId::GrassBlades, leaf)]
}

/// Fougère : frondes arquées en entonnoir.
pub fn fern(seed: u64, fronds: usize, size: f32) -> Parts {
    let mut rng = Rng::new(seed);
    let mut leaf = MeshData::default();
    for k in 0..fronds {
        let a = (k as f32 + rng.range(-0.25, 0.25)) / fronds as f32 * TAU;
        let d = [a.cos(), 0.0, a.sin()];
        let len = size * rng.range(0.75, 1.1);
        let at = |u: f32| {
            let rise = 0.95 * u - 0.62 * u * u;
            add(scale(d, len * 0.86 * u), [0.0, len * rise, 0.0])
        };
        let axis = [(at(0.0), 0.0, 0.5), (at(0.55), 0.55, 0.92), (at(1.0), 1.0, 1.08)];
        let side = scale([-d[2], rng.range(-0.25, 0.25), d[0]], len * 0.55);
        let tint = vary(&mut rng, [1.0; 3], 0.1);
        bough(&mut leaf, foliage::FERN, tint, &axis, side, len * 0.03, |u, _| {
            normalize([d[0] * 0.4 * u, 1.0, d[2] * 0.4 * u])
        });
    }
    vec![(MaterialId::GrassBlades, leaf)]
}
