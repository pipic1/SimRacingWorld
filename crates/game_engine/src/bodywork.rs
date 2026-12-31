//! Carrosserie : la tôle fait le tour de la voiture d'un seul tenant, du milieu de la calandre
//! au milieu du hayon, puis se referme sur le capot.
//!
//! Un point se repère par `s`, distance le long du contour vu de dessus, et par sa hauteur.
//! La livrée (`livery.rs`) est peinte dans ces mêmes coordonnées : les prises d'air, optiques
//! et passages de roue creusés ici y sont noircis au même endroit.

use crate::shape::{Shape, sample};
use crate::vehicle::{AXLE_FRONT, AXLE_REAR};
use bevy::prelude::*;
use std::sync::LazyLock;

/// Rayon des passages de roue, et centre des roues au repos.
pub const ARCH: f32 = 0.385;
pub const HUB_Y: f32 = -0.17;

/// Demi-contour vu de dessus : (x, z), de l'avant vers l'arrière.
const OUTLINE: [(f32, f32); 21] = [
    (0.0, -2.030),
    (0.25, -2.018),
    (0.48, -1.978),
    (0.655, -1.905),
    (0.762, -1.795),
    (0.822, -1.640),
    (0.848, -1.440),
    (0.858, -1.200),
    (0.860, -0.880),
    (0.860, -0.550),
    (0.862, 0.000),
    (0.866, 0.500),
    (0.872, 0.950),
    (0.872, 1.300),
    (0.858, 1.560),
    (0.822, 1.740),
    (0.742, 1.870),
    (0.610, 1.945),
    (0.420, 1.982),
    (0.200, 1.996),
    (0.0, 2.000),
];

/// Hauteur du capot, de la ceinture de caisse puis du hayon.
pub const DECK: [(f32, f32); 9] = [
    (-2.03, 0.165),
    (-1.95, 0.205),
    (-1.80, 0.250),
    (-1.40, 0.320),
    (-0.78, 0.400),
    (0.40, 0.430),
    (1.55, 0.470),
    (1.88, 0.462),
    (2.00, 0.440),
];
/// Demi-largeur à la ceinture, où se pose l'habitacle.
pub const HALF_WIDTH: [(f32, f32); 6] =
    [(-1.24, 0.885), (-0.60, 0.865), (0.50, 0.870), (1.30, 0.895), (1.80, 0.830), (1.96, 0.720)];
const FLOOR: [(f32, f32); 6] =
    [(-2.03, -0.255), (-1.80, -0.262), (-1.0, -0.270), (1.1, -0.270), (1.62, -0.235), (2.0, -0.17)];

/// Saillie de la tôle selon la hauteur, sur les flancs, à l'avant puis à l'arrière.
const SIDE: [(f32, f32); 10] = [
    (-0.28, -0.050),
    (-0.23, -0.012),
    (-0.16, -0.008),
    (-0.04, -0.030),
    (0.08, -0.026),
    (0.175, 0.002),
    (0.205, 0.006),
    (0.228, -0.006),
    (0.33, -0.026),
    (0.45, -0.060),
];
const FRONT: [(f32, f32); 9] = [
    (-0.28, -0.050),
    (-0.235, 0.012),
    (-0.18, 0.016),
    (-0.02, 0.012),
    (0.020, 0.004),
    (0.040, -0.016),
    (0.11, -0.030),
    (0.17, -0.052),
    (0.25, -0.110),
];
const REAR: [(f32, f32); 11] = [
    (-0.27, -0.150),
    (-0.20, -0.085),
    (-0.13, -0.010),
    (-0.09, 0.012),
    (0.075, 0.012),
    (0.100, 0.000),
    (0.116, -0.034),
    (0.20, -0.038),
    (0.32, -0.050),
    (0.385, -0.058),
    (0.46, -0.090),
];

/// Point du contour : abscisse, position (x, z) et normale vers l'extérieur.
#[derive(Clone, Copy)]
struct Mark {
    s: f32,
    at: Vec2,
    out: Vec2,
}

static RIM: LazyLock<Vec<Mark>> = LazyLock::new(|| {
    let p = |k: i32| {
        // Symétrie aux deux bouts : le contour coupe l'axe de la voiture à angle droit.
        let last = OUTLINE.len() as i32 - 1;
        let (i, flip) = match k {
            k if k < 0 => (-k, -1.0),
            k if k > last => (2 * last - k, -1.0),
            k => (k, 1.0),
        };
        let (x, z) = OUTLINE[i as usize];
        vec2(flip * x, z)
    };
    let mut points = Vec::new();
    for k in 0..OUTLINE.len() as i32 - 1 {
        let (a, b, c, d) = (p(k - 1), p(k), p(k + 1), p(k + 2));
        for n in 0..40 {
            let t = n as f32 / 40.0;
            let (t2, t3) = (t * t, t * t * t);
            points.push(
                0.5 * (2.0 * b
                    + (c - a) * t
                    + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
                    + (3.0 * b - a - 3.0 * c + d) * t3),
            );
        }
    }
    points.push(p(OUTLINE.len() as i32 - 1));
    let mut s = 0.0;
    (0..points.len())
        .map(|i| {
            if i > 0 {
                s += points[i].distance(points[i - 1]);
            }
            let ahead = match i {
                0 => Vec2::X,
                i if i + 1 == points.len() => Vec2::NEG_X,
                i => (points[i + 1] - points[i - 1]).normalize(),
            };
            Mark { s, at: points[i], out: vec2(ahead.y, -ahead.x) }
        })
        .collect()
});

/// Longueur du demi-contour.
pub fn length() -> f32 {
    RIM.last().unwrap().s
}

fn mark(s: f32) -> Mark {
    let rim = &*RIM;
    let i = rim.partition_point(|m| m.s <= s).clamp(1, rim.len() - 1);
    let (a, b) = (rim[i - 1], rim[i]);
    let t = ((s - a.s) / (b.s - a.s)).clamp(0.0, 1.0);
    Mark { s, at: a.at.lerp(b.at, t), out: a.out.lerp(b.out, t).normalize() }
}

/// Position (x, z) du contour à l'abscisse `s`.
pub fn plan(s: f32) -> Vec2 {
    mark(s).at
}

/// Abscisse du contour à la longueur `z`, sur le flanc.
pub fn along(z: f32) -> f32 {
    let rim = &*RIM;
    rim[rim.partition_point(|m| m.at.y <= z).clamp(1, rim.len() - 1)].s
}

/// Abscisse du contour à la largeur `x`, sur la face avant ou arrière.
pub fn across(x: f32, rear: bool) -> f32 {
    let rim = &*RIM;
    let mid = rim.len() / 2;
    if rear {
        rim[mid + rim[mid..].partition_point(|m| m.at.x >= x).min(rim.len() - mid - 1)].s
    } else {
        rim[rim[..mid].partition_point(|m| m.at.x <= x)].s
    }
}

pub fn ease(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Profondeur signée dans un quadrilatère convexe parcouru dans le sens trigonométrique
/// (positive à l'intérieur).
fn within(p: Vec2, corners: &[(f32, f32)]) -> f32 {
    (0..corners.len())
        .map(|k| {
            let (a, b) = (Vec2::from(corners[k]), Vec2::from(corners[(k + 1) % corners.len()]));
            let d = (b - a).normalize();
            d.perp_dot(p - a)
        })
        .fold(f32::MAX, f32::min)
}

/// Prises d'air de la face avant : profondeur signée dans l'ouverture.
pub fn intake(s: f32, y: f32) -> f32 {
    if s > 1.0 {
        return -1.0;
    }
    let p = vec2(s, y);
    let mouth = within(p, &[(-1.0, -0.195), (0.42, -0.195), (0.335, -0.030), (-1.0, -0.030)]);
    let grille = within(p, &[(-1.0, 0.052), (0.330, 0.062), (0.345, 0.108), (-1.0, 0.116)]);
    let duct = within(p, &[(0.535, -0.185), (0.720, -0.165), (0.700, -0.015), (0.500, -0.045)]);
    mouth.max(grille).max(duct)
}

/// Optique avant : profondeur signée dans la découpe.
pub fn headlamp(s: f32, y: f32) -> f32 {
    within(
        vec2(s, y),
        &[(0.400, 0.062), (0.640, 0.066), (1.130, 0.176), (1.060, 0.206), (0.400, 0.126)],
    )
}

/// Feu arrière, à cheval sur l'aile et le hayon ; `t` compte depuis le milieu du hayon.
pub fn taillamp(s: f32, y: f32) -> f32 {
    let t = length() - s;
    within(
        vec2(t, y),
        &[(0.420, 0.232), (0.700, 0.196), (1.060, 0.262), (1.000, 0.322), (0.420, 0.334)],
    )
}

/// Bas de bouclier arrière ajouré, d'où sort le diffuseur.
pub fn outlet(s: f32, y: f32) -> f32 {
    let t = length() - s;
    let p = vec2(t, y);
    let low = within(p, &[(-1.0, -0.40), (0.60, -0.40), (0.50, -0.105), (-1.0, -0.105)]);
    let duct = within(p, &[(0.640, -0.105), (0.800, -0.085), (0.790, 0.030), (0.680, 0.045)]);
    low.max(duct)
}

/// Logement de plaque du hayon.
pub fn recess(s: f32, y: f32) -> f32 {
    let p = vec2(length() - s, y);
    within(p, &[(-1.0, -0.062), (0.275, -0.062), (0.290, 0.062), (-1.0, 0.062)])
}

pub fn axle_z(z: f32) -> f32 {
    if z < 0.0 { -AXLE_FRONT } else { AXLE_REAR }
}

/// Hauteur du dessus de caisse ; `rim` est la demi-largeur à cette longueur.
fn deck(x: f32, z: f32, rim: f32) -> f32 {
    // Au nez, le contour est étroit mais le capot ne retombe pas pour autant vers les ailes.
    let rim = rim.max(0.80);
    let u = (x / rim).abs().min(1.0);
    let hood = ease(-2.0, -1.85, z) * (1.0 - ease(-0.9, -0.75, z));
    // Bossage central aux arêtes franches, qui s'ouvre vers le pare-brise.
    let edge = 0.27 + 0.10 * ease(-1.9, -0.9, z);
    let bulge = 0.016 * (1.0 - ease(edge - 0.012, edge + 0.045, x.abs()));
    // Dessus d'aile relevé, qui prolonge l'optique.
    let wing = 0.012 * (1.0 - ((x.abs() - rim + 0.13) / 0.10).abs()).max(0.0);
    sample(&DECK, z) - 0.030 * u.powi(4) + 0.012 * (1.0 - u) + hood * (bulge + wing)
}

/// Rayon du pli entre le flanc et le dessus.
const FOLD: f32 = 0.038;

/// Tôle verticale à l'abscisse `s` et à la hauteur `y`, écartée de `lift`.
pub fn skin(s: f32, y: f32, lift: f32) -> Vec3 {
    let m = mark(s);
    let front = ease(0.40, 0.88, -m.out.y);
    let rear = ease(0.40, 0.88, m.out.y);
    let side = 1.0 - front - rear;
    // La ligne de caisse monte vers l'arrière.
    let slope = 0.030 * m.at.y;
    let mut d =
        side * sample(&SIDE, y - slope) + front * sample(&FRONT, y) + rear * sample(&REAR, y);
    // Élargisseurs : face plate autour de la roue, puis cassure nette.
    let r = vec2(m.at.y, y).distance(vec2(axle_z(m.at.y), HUB_Y));
    let flare = 1.0 - ease(ARCH + 0.062, ARCH + 0.098, r);
    d = d.lerp(0.055, flare * (1.0 - front - rear).max(0.0));
    let sink = |depth: f32, inside: f32| depth * ease(0.0, 0.020, inside);
    d -= sink(0.055, intake(s, y));
    d -= sink(0.030, headlamp(s, y));
    d -= sink(0.022, taillamp(s, y));
    d -= sink(0.060, outlet(s, y));
    d -= sink(0.018, recess(s, y));
    let p = m.at + m.out * (d + lift);
    vec3(p.x.max(0.0), y, p.y)
}

/// Haut de la tôle verticale, là où commence le pli.
pub fn shoulder(s: f32) -> f32 {
    let m = mark(s);
    deck(m.at.x - 0.05, m.at.y, m.at.x) - FOLD
}

pub fn floor(s: f32) -> f32 {
    sample(&FLOOR, mark(s).at.y)
}

/// Rangées de la tôle verticale, du pli, puis du dessus.
const UP: usize = 40;
const TURN: usize = 6;
const OVER: usize = 12;

/// Carreau de la coque : tour de caisse ou dessus.
#[derive(Clone, Copy, PartialEq)]
pub enum Face {
    Around,
    Top,
}

/// Coordonnées de texture d'un sommet, selon son abscisse et sa position.
pub type Map<'a> = &'a dyn Fn(Face, f32, Vec3, bool) -> Vec2;

/// Coque inférieure. Sans `closed`, le dessus est ouvert sous l'habitacle vitré.
pub fn hull(closed: bool, map: Map) -> Mesh {
    let total = length();
    let mut marks = vec![0.0f32];
    let split = 0.5 * total;
    while *marks.last().unwrap() < total {
        let s = *marks.last().unwrap();
        let z = plan(s).y;
        let near = (z - axle_z(z)).abs();
        let step = if !(1.15..total - 1.10).contains(&s) || (0.33..0.52).contains(&near) {
            0.0165
        } else if near < 0.33 {
            0.030
        } else {
            0.055
        };
        let next = s + step;
        // Une station tombe juste au milieu, où la livrée change de bande.
        marks.push(if s < split && next > split - 0.01 { split } else { next.min(total) });
    }
    let points: Vec<Vec<Vec3>> = marks
        .iter()
        .map(|&s| {
            let m = mark(s);
            let (low, high) = (floor(s), shoulder(s));
            let mut line: Vec<Vec3> = (0..=UP)
                .map(|j| {
                    let y = low + (high - low) * j as f32 / UP as f32;
                    let mut p = skin(s, y, 0.0);
                    let center = vec2(axle_z(m.at.y), HUB_Y);
                    let d = vec2(m.at.y, y) - center;
                    if d.length() < ARCH && m.out.y.abs() < 0.5 {
                        let e = center + d.normalize_or(Vec2::Y) * ARCH;
                        p = vec3(skin(s, e.y, 0.0).x, e.y, e.x);
                    }
                    p
                })
                .collect();
            // Pli : quart d'ellipse entre la tôle et le dessus.
            let foot = line[UP];
            let inner = vec2(foot.x, foot.z) - m.out * FOLD;
            let rim = foot.x.max(0.02);
            let inner = vec2(inner.x.max(0.0), inner.y);
            let crest = deck(inner.x, inner.y, rim);
            for k in 1..=TURN {
                let (sin, cos) = (k as f32 / TURN as f32 * std::f32::consts::FRAC_PI_2).sin_cos();
                let at = inner.lerp(vec2(foot.x, foot.z), cos);
                line.push(vec3(at.x, foot.y + (crest - foot.y) * sin, at.y));
            }
            // Le dessus va droit vers l'axe de la voiture.
            for k in 1..=OVER {
                let x = inner.x * (1.0 - k as f32 / OVER as f32);
                line.push(vec3(x, deck(x, inner.y, rim), inner.y));
            }
            line
        })
        .collect();
    let inside = |i: usize, j: usize| {
        let s = 0.5 * (marks[i] + marks[i + 1]);
        let m = mark(s);
        let (low, high) = (floor(s), shoulder(s));
        let y = low + (high - low) * (j as f32 + 0.5) / UP as f32;
        m.out.y.abs() < 0.5 && vec2(m.at.y - axle_z(m.at.y), y - HUB_Y).length() < ARCH - 0.010
    };
    let open = |i: usize, j: usize| {
        let z = 0.5 * (points[i][UP].z + points[i + 1][UP].z);
        !closed && j > UP + TURN && (-0.72..1.72).contains(&z)
    };
    let mut shape = Shape::default();
    let seam = UP + TURN / 2;
    for back in [false, true] {
        let half = |i: usize| (0.5 * (marks[i] + marks[i + 1]) > split) == back;
        let uv = |i: usize, j: usize| map(Face::Around, marks[i], points[i][j], back);
        shape.sheet(&points, uv, |i, j| half(i) && j < seam && !(j < UP && inside(i, j)));
    }
    let uv = |i: usize, j: usize| map(Face::Top, marks[i], points[i][j], false);
    shape.sheet(&points, uv, |i, j| j >= seam && !open(i, j));
    shape.mirror();
    shape.build()
}

/// Pièce rapportée qui épouse la tôle : `edge(t)` donne pour `t` de 0 à 1 le bas puis le haut,
/// en (abscisse, hauteur). `lift` l'écarte de la tôle non creusée.
pub fn strip(shape: &mut Shape, n: usize, lift: f32, edge: impl Fn(f32) -> [(f32, f32); 2]) {
    let points: Vec<Vec<Vec3>> = (0..=n)
        .map(|i| {
            let [a, b] = edge(i as f32 / n as f32);
            (0..=3)
                .map(|j| {
                    let t = j as f32 / 3.0;
                    let (s, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                    // La tôle est creusée ici : on repart de sa surface d'origine.
                    let hole = 0.030 * ease(0.0, 0.020, headlamp(s, y))
                        + 0.022 * ease(0.0, 0.020, taillamp(s, y));
                    skin(s, y, lift + hole)
                })
                .collect()
        })
        .collect();
    shape.grid(&points, |_| Vec2::ZERO, |_, _| true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_covers_the_wheels_and_the_seam_is_shut() {
        assert!((3.9..4.2).contains(&(plan(length()).y - plan(0.0).y)));
        for z in [-AXLE_FRONT, AXLE_REAR] {
            let lip = skin(along(z), HUB_Y + ARCH + 0.02, 0.0).x;
            assert!((0.89..0.95).contains(&lip), "aile à {lip} m");
        }
        // Milieu de calandre et de hayon posés sur l'axe : les deux moitiés se rejoignent.
        for s in [0.0, length()] {
            assert!(skin(s, 0.0, 0.0).x < 1e-3);
        }
    }

    #[test]
    fn hull_faces_outward() {
        let mesh = hull(true, &|_, _, _, _| Vec2::ZERO);
        let points = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
        let normals = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap().as_float3().unwrap();
        let used: std::collections::HashSet<usize> = mesh.indices().unwrap().iter().collect();
        let bad = used
            .iter()
            .filter(|&&k| {
                let (p, n) = (Vec3::from(points[k]), Vec3::from(normals[k]));
                assert!(p.is_finite() && n.is_finite());
                n.dot((p - vec3(0.0, 0.0, 0.55 * p.z)) * vec3(1.0, 0.6, 1.0)) < -0.25
            })
            .count();
        assert!(bad * 50 < used.len(), "{bad} sommets retournés sur {}", used.len());
    }
}
