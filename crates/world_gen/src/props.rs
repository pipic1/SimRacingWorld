//! Vie de rallye et vie locale : public, commissaires, bétail, fanions, arche gonflable.
//! Tout est en teintes de sommets sur un seul matériau : un appel de dessin par objet.

use crate::geom::{V3, add, cross, dot, lerp, normalize, scale, sub};
use crate::models::{Model, Parts, embedded, model};
use crate::noise::Rng;
use crate::{MaterialId, MeshData};
use std::f32::consts::{PI, TAU};

/// Points d'accroche des fils sur `utility_pole`, dans le repère du poteau.
pub const WIRE_HOOKS: [V3; 3] = [[-0.8, 7.84, 0.0], [0.0, 8.36, 0.0], [0.8, 7.84, 0.0]];

/// Teintes unies : les UV de la peinture blanche visent la zone sans écaille.
pub fn plain(mut parts: Parts) -> Parts {
    for (_, mesh) in parts.iter_mut().filter(|p| p.0 == MaterialId::WhitePaint) {
        for (uv, p) in mesh.uvs.iter_mut().zip(&mesh.positions) {
            let q = [p[0] + 0.7 * p[2], p[1] + 0.4 * p[2]];
            *uv = q.map(|v| 0.5 + 0.03 * (v * 0.12).clamp(-1.0, 1.0));
        }
    }
    parts
}

/// Section elliptique d'un volume : centre et deux demi-axes.
type Ring = [V3; 3];

/// Peau lissée et fermée tendue entre des sections ; une teinte par section.
fn loft(mesh: &mut MeshData, rings: &[(Ring, V3)], sides: usize) {
    hull(mesh, rings, sides, true);
}

fn hull(mesh: &mut MeshData, rings: &[(Ring, V3)], sides: usize, caps: bool) {
    let axis = sub(rings[rings.len() - 1].0[0], rings[0].0[0]);
    let turn = dot(cross(rings[0].0[1], rings[0].0[2]), axis) > 0.0;
    let base = mesh.positions.len();
    for (k, ([c, u, v], color)) in rings.iter().enumerate() {
        for i in 0..sides {
            let (s, co) = (i as f32 / sides as f32 * TAU).sin_cos();
            let p = add(*c, add(scale(*u, co), scale(*v, s)));
            mesh.positions.push(p);
            mesh.uvs.push([i as f32 / sides as f32, k as f32 * 0.2]);
            mesh.colors.push([color[0], color[1], color[2], 1.0]);
        }
    }
    let last = (rings.len() - 1) * sides;
    let mut tris: Vec<[usize; 3]> = Vec::new();
    for k in 0..rings.len() - 1 {
        for i in 0..sides {
            let j = (i + 1) % sides;
            let (a, b) = (k * sides + i, k * sides + j);
            tris.extend([[a, b, b + sides], [a, b + sides, a + sides]]);
        }
    }
    for i in (1..sides - 1).filter(|_| caps) {
        tris.extend([[0, i + 1, i], [last, last + i, last + i + 1]]);
    }
    let mut normals = vec![[0.0; 3]; rings.len() * sides];
    for t in &mut tris {
        if !turn {
            t.swap(1, 2);
        }
        let [a, b, c] = t.map(|i| mesh.positions[base + i]);
        let n = cross(sub(b, a), sub(c, a));
        t.iter().for_each(|i| normals[*i] = add(normals[*i], n));
    }
    // Un repli extrême retournerait la normale : la facette garde alors la sienne.
    mesh.normals.extend(normals.into_iter().map(normalize));
    mesh.indices.extend(tris.iter().flatten().map(|i| (base + i) as u32));
}

/// Membre à sections rondes perpendiculaires au trajet.
fn limb(mesh: &mut MeshData, pts: &[(V3, f32)], sides: usize, color: V3) {
    let tangent = |k: usize| {
        let (a, b) = (pts[k.saturating_sub(1)].0, pts[(k + 1).min(pts.len() - 1)].0);
        normalize(sub(b, a))
    };
    // Un même axe de référence partout, le moins aligné avec le trajet : pas de vrille.
    let side = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]]
        .into_iter()
        .map(|a| (a, (0..pts.len()).map(|k| dot(tangent(k), a).abs()).fold(0.0, f32::max)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or([1.0, 0.0, 0.0], |c| c.0);
    let rings: Vec<(Ring, V3)> = (0..pts.len())
        .map(|k| {
            let d = tangent(k);
            let v = normalize(cross(d, side));
            let u = cross(v, d);
            (([pts[k].0, scale(u, pts[k].1), scale(v, pts[k].1)]), color)
        })
        .collect();
    loft(mesh, &rings, sides);
}

/// Ellipsoïde d'axe vertical, éventuellement tronqué par `from..to` (0 = bas, 1 = haut).
fn ball(mesh: &mut MeshData, c: V3, r: V3, sides: usize, rows: usize, span: [f32; 2], color: V3) {
    let rings: Vec<(Ring, V3)> = (0..=rows)
        .map(|k| {
            let t = lerp(span[0], span[1], k as f32 / rows as f32).clamp(0.03, 0.97);
            let (s, co) = (t * PI).sin_cos();
            let at = add(c, [0.0, -co * r[1], 0.0]);
            ([at, [r[0] * s, 0.0, 0.0], [0.0, 0.0, r[2] * s]], color)
        })
        .collect();
    loft(mesh, &rings, sides);
}

fn cube(mesh: &mut MeshData, c: V3, half: V3, color: V3) {
    mesh.push_box(sub(c, half), add(c, half), 1.0, color);
}

#[derive(Clone, Copy, PartialEq)]
enum Pose {
    Relaxed,
    Crossed,
    Pockets,
    Cheer,
    Point,
    Film,
    Clap,
    Seated,
    Flag,
    Photo,
}

#[derive(Clone, Copy)]
enum Hat {
    Hair,
    Cap,
    Beanie,
    Long,
}

struct Outfit {
    pose: Pose,
    top: V3,
    trousers: V3,
    shoes: V3,
    skin: V3,
    hair: V3,
    hat: (Hat, V3),
    /// Gilet haute visibilité par-dessus la veste.
    vest: bool,
    backpack: Option<V3>,
}

const SKINS: [V3; 4] =
    [[0.72, 0.45, 0.33], [0.62, 0.36, 0.25], [0.42, 0.22, 0.13], [0.18, 0.09, 0.05]];

/// Personnage de 1,76 m tourné vers −Z ; `detail` de 0 (près) à 2.
fn person(o: &Outfit, detail: usize) -> Parts {
    let mut m = MeshData::default();
    let sit = o.pose == Pose::Seated;
    let hip = if sit { 0.50 } else { 0.92 };
    let up = |y: f32| y - 0.92 + hip;
    let skin = o.skin;
    if detail == 2 {
        let legs = if sit { [0.17, 0.05, 0.2] } else { [0.14, 0.45, 0.09] };
        cube(&mut m, [0.0, hip * 0.5, 0.0], [legs[0], hip * 0.5, legs[2]], o.trousers);
        let chest = if o.vest { [1.0, 0.42, 0.04] } else { o.top };
        cube(&mut m, [0.0, up(1.2), 0.0], [0.22, 0.29, 0.12], chest);
        cube(&mut m, [0.0, up(1.64), 0.0], [0.085, 0.13, 0.1], scale(add(skin, o.hair), 0.5));
        if o.pose == Pose::Cheer {
            for s in [-1.0, 1.0] {
                cube(&mut m, [s * 0.3, 1.66, -0.05], [0.05, 0.22, 0.05], o.top);
            }
        }
        return vec![(MaterialId::WhitePaint, m)];
    }
    let (n, body) = if detail == 0 { (6, 8) } else { (4, 5) };

    // Jambes : hanche, genou, cheville, puis chaussure.
    for s in [-1.0f32, 1.0] {
        let wide =
            if matches!(o.pose, Pose::Cheer | Pose::Photo | Pose::Flag) { 0.06 } else { 0.0 };
        let (knee, ankle) = if sit {
            ([s * 0.12, 0.50, -0.42], [s * 0.13, 0.09, -0.40])
        } else {
            // Appui sur une jambe, l'autre légèrement avancée.
            let lead = if s > 0.0 { -0.07 } else { 0.03 };
            ([s * (0.10 + wide * 0.6), 0.49, lead - 0.02], [s * (0.11 + wide), 0.08, lead + 0.02])
        };
        let hip = [s * 0.085, up(0.93), 0.0];
        let thigh = scale(add(hip, knee), 0.5);
        let points = [(hip, 0.088), (thigh, 0.082), (knee, 0.058), (ankle, 0.047)];
        if detail == 0 {
            limb(&mut m, &points, n, o.trousers);
        } else {
            limb(&mut m, &[points[0], points[2], points[3]], n, o.trousers);
        }
        cube(&mut m, [ankle[0], ankle[1] - 0.035, ankle[2] - 0.05], [0.045, 0.045, 0.125], o.shoes);
    }

    // Buste.
    let vest = [1.0, 0.36, 0.03];
    let shell = if o.vest { vest } else { o.top };
    let row = |y: f32, rx: f32, rz: f32, z: f32, c: V3| {
        ([[0.0, up(y), z], [rx, 0.0, 0.0], [0.0, 0.0, rz]], c)
    };
    let hem = scale(shell, 0.75);
    let mut rows = vec![
        row(0.86, 0.150, 0.110, 0.0, hem),
        row(0.98, 0.158, 0.112, 0.0, shell),
        row(1.18, 0.160, 0.112, 0.0, shell),
        row(1.34, 0.186, 0.118, 0.005, shell),
        row(1.44, 0.150, 0.092, 0.01, shell),
        row(1.49, 0.062, 0.062, 0.0, o.top),
    ];
    if detail == 1 {
        rows.remove(1);
    }
    loft(&mut m, &rows, body);
    if o.vest && detail == 0 {
        // Bandes réfléchissantes.
        for y in [1.02, 1.17] {
            let band = [0.95, 0.95, 0.85];
            loft(
                &mut m,
                &[row(y, 0.168, 0.119, 0.0, band), row(y + 0.055, 0.168, 0.119, 0.0, band)],
                body,
            );
        }
    }
    if let Some(c) = o.backpack {
        ball(&mut m, [0.0, up(1.24), 0.17], [0.14, 0.24, 0.10], body, 3, [0.0, 1.0], c);
    }

    // Tête.
    limb(&mut m, &[([0.0, up(1.46), 0.0], 0.052), ([0.0, up(1.57), -0.01], 0.05)], n, skin);
    let head = [0.0, up(1.64), -0.012];
    ball(
        &mut m,
        head,
        [0.082, 0.122, 0.10],
        body,
        if detail == 0 { 5 } else { 3 },
        [0.0, 1.0],
        skin,
    );
    if detail == 0 {
        // Yeux et nez suffisent à donner un regard.
        for s in [-1.0f32, 1.0] {
            cube(&mut m, add(head, [s * 0.032, 0.012, -0.090]), [0.014, 0.008, 0.008], [0.02; 3]);
        }
        cube(&mut m, add(head, [0.0, -0.018, -0.100]), [0.011, 0.02, 0.012], scale(skin, 0.9));
    }
    let crown = add(head, [0.0, 0.02, 0.014]);
    match o.hat {
        (Hat::Hair, c) => {
            ball(&mut m, crown, [0.090, 0.118, 0.102], body, 3, [0.5, 1.0], c);
        }
        (Hat::Beanie, c) => {
            ball(&mut m, crown, [0.094, 0.135, 0.108], body, 3, [0.52, 1.0], c);
        }
        (Hat::Cap, c) => {
            ball(&mut m, crown, [0.092, 0.115, 0.106], body, 2, [0.55, 1.0], c);
            cube(&mut m, add(head, [0.0, 0.052, -0.135]), [0.065, 0.008, 0.055], c);
        }
        (Hat::Long, c) => {
            ball(&mut m, crown, [0.092, 0.118, 0.106], body, 3, [0.5, 1.0], c);
            ball(&mut m, add(head, [0.0, -0.08, 0.075]), [0.085, 0.16, 0.05], n, 2, [0.0, 1.0], c);
        }
    }

    // Bras : (coude, main) à droite puis à gauche, x positif vers l'extérieur.
    let relaxed = ([0.245, 1.14, 0.03], [0.25, 0.89, -0.05]);
    let arms = match o.pose {
        Pose::Relaxed => [relaxed; 2],
        Pose::Crossed => [
            ([0.26, 1.15, -0.08], [-0.10, 1.19, -0.17]),
            ([0.26, 1.13, -0.07], [-0.12, 1.24, -0.16]),
        ],
        Pose::Pockets => [([0.30, 1.13, 0.05], [0.18, 0.93, -0.06]); 2],
        Pose::Cheer => {
            [([0.33, 1.58, -0.04], [0.30, 1.86, -0.07]), ([0.38, 1.52, -0.05], [0.42, 1.80, -0.10])]
        }
        Pose::Point => [([0.27, 1.38, -0.24], [0.26, 1.46, -0.50]), relaxed],
        Pose::Film | Pose::Photo => [([0.21, 1.27, -0.24], [0.07, 1.55, -0.27]); 2],
        Pose::Clap => [([0.27, 1.17, -0.12], [0.03, 1.30, -0.32]); 2],
        Pose::Seated => [([0.25, 1.15, -0.10], [0.12, 1.02, -0.32]); 2],
        Pose::Flag => [([0.36, 1.30, -0.16], [0.42, 1.42, -0.42]), relaxed],
    };
    for (s, (elbow, hand)) in [1.0f32, -1.0].into_iter().zip(arms) {
        let at = |p: V3| [p[0] * s, up(p[1]), p[2]];
        let shoulder = at([0.172, 1.385, 0.0]);
        let (elbow, hand) = (at(elbow), at(hand));
        limb(&mut m, &[(shoulder, 0.058), (elbow, 0.046), (hand, 0.036)], n, o.top);
        if detail == 0 {
            ball(&mut m, shoulder, [0.063, 0.068, 0.066], n, 3, [0.0, 1.0], o.top);
        }
        let d = normalize(sub(hand, elbow));
        let tip = add(hand, scale(d, 0.10));
        if detail == 0 {
            limb(
                &mut m,
                &[(hand, 0.030), (add(hand, scale(d, 0.05)), 0.042), (tip, 0.024)],
                5,
                skin,
            );
        } else {
            limb(&mut m, &[(hand, 0.034), (tip, 0.028)], 3, skin);
        }
    }
    let dark = [0.03, 0.03, 0.035];
    match o.pose {
        Pose::Film => cube(&mut m, [0.0, 1.63, -0.345], [0.075, 0.04, 0.007], dark),
        Pose::Photo => {
            cube(&mut m, [0.0, 1.645, -0.20], [0.075, 0.055, 0.045], dark);
            limb(&mut m, &[([0.0, 1.64, -0.24], 0.042), ([0.0, 1.63, -0.50], 0.055)], 8, [0.5; 3]);
        }
        Pose::Flag => {
            let grip = [0.43, 1.47, -0.50];
            limb(
                &mut m,
                &[(add(grip, [0.0, -0.18, 0.0]), 0.010), (add(grip, [0.0, 0.62, 0.0]), 0.010)],
                3,
                [0.7; 3],
            );
            sail(
                &mut m,
                add(grip, [0.0, 0.60, 0.0]),
                [0.55, 0.0, 0.10],
                0.42,
                [[0.95, 0.72, 0.03]; 2],
                4,
            );
        }
        Pose::Seated => {
            let c = [0.06, 0.12, 0.22];
            cube(&mut m, [0.0, 0.41, -0.16], [0.25, 0.015, 0.24], c);
            cube(&mut m, [0.0, 0.68, 0.14], [0.25, 0.22, 0.012], c);
            for (x, z) in [(-0.24, -0.38), (0.24, -0.38), (-0.24, 0.12), (0.24, 0.12)] {
                cube(&mut m, [x, 0.2, z], [0.012, 0.22, 0.012], [0.45; 3]);
            }
        }
        _ => {}
    }
    vec![(MaterialId::WhitePaint, m)]
}

/// Toile ondulée visible des deux côtés, accrochée en `top` et tendue selon `run`.
fn sail(m: &mut MeshData, top: V3, run: V3, height: f32, colors: [V3; 2], steps: usize) {
    let across = normalize(cross(run, [0.0, 1.0, 0.0]));
    let at = |k: usize, low: bool| {
        let t = k as f32 / steps as f32;
        let wave = 0.05 * (t * 5.5).sin() * (0.3 + t);
        let drop = if low { -height } else { 0.0 } - 0.05 * t;
        add(add(top, scale(run, t)), add(scale(across, wave), [0.0, drop, 0.0]))
    };
    for k in 0..steps {
        let q = [at(k, true), at(k + 1, true), at(k + 1, false), at(k, false)];
        let c = colors[k % 2];
        let uv = [[0.0, 0.0]; 4];
        m.push_facet(&q, &uv, c);
        m.push_facet(&[q[3], q[2], q[1], q[0]], &uv, c);
    }
}

/// Drapeau-plume de 3,6 m, incurvé au sommet.
fn feather_flag(colors: [V3; 3]) -> Parts {
    let mut m = MeshData::default();
    let pole = |t: f32| [0.75 * (t - 0.62).max(0.0).powi(2) * 4.0, 3.7 * t - 0.35 * t.powi(6), 0.0];
    let pts: Vec<_> = (0..=8).map(|k| (pole(k as f32 / 8.0), 0.022 - 0.0015 * k as f32)).collect();
    limb(&mut m, &pts, 4, [0.6; 3]);
    cube(&mut m, [0.0, 0.03, 0.0], [0.24, 0.03, 0.24], [0.05; 3]);
    let edge = |t: f32| {
        add(
            pole(t),
            [0.62 * (1.0 - (t * 2.0 - 1.15).abs().powi(4)).max(0.0), 0.0, 0.05 * (t * 9.0).sin()],
        )
    };
    for k in 0..9 {
        let (a, b) = (0.18 + 0.8 * k as f32 / 9.0, 0.18 + 0.8 * (k + 1) as f32 / 9.0);
        let q = [pole(a), edge(a), edge(b), pole(b)];
        let c = colors[[0, 0, 0, 1, 2, 1, 0, 0, 0][k]];
        m.push_facet(&q, &[[0.0; 2]; 4], c);
        m.push_facet(&[q[3], q[2], q[1], q[0]], &[[0.0; 2]; 4], c);
    }
    vec![(MaterialId::WhitePaint, m)]
}

/// Bâche de 3 m sans aucune marque : chevrons ou bandes obliques, recto verso.
fn banner(ground: V3, ink: V3, chevrons: bool) -> Parts {
    let mut m = MeshData::default();
    let (w, lo, hi) = (1.5, 0.12, 0.90);
    cube(&mut m, [0.0, (lo + hi) * 0.5, 0.0], [w, (hi - lo) * 0.5, 0.012], ground);
    for x in [-w, 0.0, w] {
        cube(&mut m, [x, 0.40, 0.03], [0.02, 0.58, 0.02], [0.35; 3]);
    }
    let mid = (lo + hi) * 0.5;
    for face in [-1.0f32, 1.0] {
        let z = face * 0.016;
        let mut quad = |q: [[f32; 2]; 4]| {
            let mut ps = q.map(|p| [p[0], p[1], z]);
            if face < 0.0 {
                ps.reverse();
            }
            m.push_facet(&ps, &[[0.0; 2]; 4], ink);
        };
        for k in 0..5 {
            let x = -1.3 + 0.56 * k as f32;
            if chevrons {
                quad([[x, lo + 0.04], [x + 0.2, lo + 0.04], [x + 0.42, mid], [x + 0.22, mid]]);
                quad([[x + 0.22, mid], [x + 0.42, mid], [x + 0.2, hi - 0.04], [x, hi - 0.04]]);
            } else if k != 2 {
                quad([
                    [x - 0.1, lo + 0.04],
                    [x + 0.1, lo + 0.04],
                    [x + 0.35, hi - 0.04],
                    [x + 0.15, hi - 0.04],
                ]);
            }
        }
    }
    vec![(MaterialId::WhitePaint, m)]
}

/// Arche gonflable enjambant la route selon X : boudins cousus, damier et lests.
pub fn inflatable_arch(span: f32) -> Parts {
    let mut m = MeshData::default();
    let (x, top, bend) = (span * 0.5 + 0.375, 5.15, 1.25);
    // Trajet : montant gauche, coude arrondi, traverse, coude, montant droit.
    let mut path: Vec<V3> = Vec::new();
    path.extend((0..5).map(|k| [-x, -0.25 + (top - bend + 0.25) * k as f32 / 5.0, 0.0]));
    path.extend((0..=3).map(|k| {
        let (s, c) = (k as f32 / 3.0 * PI * 0.5).sin_cos();
        [-x + bend * (1.0 - c), top - bend + bend * s, 0.0]
    }));
    let n = ((2.0 * (x - bend)) / 0.95).round().max(2.0) as usize;
    path.extend((1..n).map(|k| [lerp(-x + bend, x - bend, k as f32 / n as f32), top, 0.0]));
    let back: Vec<V3> = path[..9].iter().rev().map(|p| [-p[0], p[1], p[2]]).collect();
    path.extend(back);
    let (red, white) = ([0.80, 0.035, 0.03], [0.95, 0.95, 0.93]);
    for (k, w) in path.windows(2).enumerate() {
        let d = normalize(sub(w[1], w[0]));
        let v = [0.0, 0.0, 1.0];
        let u = cross(v, d);
        let c = if k % 2 == 0 { red } else { white };
        // Extrémités pincées comme par une couture.
        let rings: Vec<(Ring, V3)> = [(0.0, 0.42), (0.5, 0.475), (1.0, 0.42)]
            .into_iter()
            .map(|(t, r)| {
                let at = std::array::from_fn(|k| lerp(w[0][k], w[1][k], t));
                (
                    [at, scale(u, r), scale(v, r)],
                    if t == 0.0 || t == 1.0 { scale(c, 0.8) } else { c },
                )
            })
            .collect();
        hull(&mut m, &rings, 10, false);
    }
    // Damier noir et blanc suspendu sous la traverse.
    let (half, size) = (x - bend, 0.28);
    let cols = (2.0 * half / size).floor().min(24.0) as usize;
    let step = 2.0 * half / cols as f32;
    cube(&mut m, [0.0, top - 0.72, 0.0], [half, size, 0.03], white);
    for (i, j) in
        (0..cols).flat_map(|i| (0..2).map(move |j| (i, j))).filter(|(i, j)| (i + j) % 2 == 0)
    {
        let (a, b) = (-half + i as f32 * step, top - 0.72 - size + j as f32 * size);
        for z in [-0.034f32, 0.034] {
            let mut q = [[a, b, z], [a + step, b, z], [a + step, b + size, z], [a, b + size, z]];
            if z < 0.0 {
                q.reverse();
            }
            m.push_facet(&q, &[[0.0; 2]; 4], [0.02; 3]);
        }
    }
    for s in [-1.0f32, 1.0] {
        cube(&mut m, [s * x, 0.10, 0.0], [0.40, 0.14, 0.72], [0.05, 0.05, 0.06]);
    }
    vec![(MaterialId::WhitePaint, m)]
}

fn tape_post() -> Parts {
    let mut m = MeshData::default();
    limb(&mut m, &[([0.0, -0.3, 0.0], 0.022), ([0.0, 1.12, 0.0], 0.022)], 5, [0.75, 0.55, 0.32]);
    vec![(MaterialId::WhitePaint, m)]
}

struct Beast {
    coat: V3,
    face: V3,
    /// Extrémités : pattes, mufle, bout de queue.
    points: V3,
    horns: bool,
    grazing: bool,
}

/// Vache de 1,4 m au garrot, tête vers −Z.
fn cow(b: &Beast, detail: usize) -> Parts {
    let mut m = MeshData::default();
    let (n, legs) = if detail == 0 { (8, 5) } else { (5, 3) };
    let ring = |z: f32, y: f32, rx: f32, ry: f32, c: V3| {
        ([[0.0, y, z], [rx, 0.0, 0.0], [0.0, ry, 0.0]], c)
    };
    let belly = scale(b.coat, 0.9);
    loft(
        &mut m,
        &[
            ring(-0.82, 1.12, 0.13, 0.22, b.coat),
            ring(-0.60, 1.04, 0.25, 0.36, b.coat),
            ring(-0.15, 0.98, 0.33, 0.39, belly),
            ring(0.35, 0.99, 0.34, 0.38, belly),
            ring(0.70, 1.07, 0.27, 0.32, b.coat),
            ring(0.88, 1.14, 0.13, 0.18, b.coat),
        ],
        n,
    );
    let (poll, muzzle) = if b.grazing {
        ([0.0, 0.52, -1.28], [0.0, 0.10, -1.42])
    } else {
        ([0.0, 1.42, -1.22], [0.0, 1.18, -1.60])
    };
    limb(
        &mut m,
        &[
            ([0.0, 1.13, -0.70], 0.23),
            (scale(add([0.0, 1.13, -0.70], poll), 0.5), 0.16),
            (poll, 0.125),
        ],
        n,
        b.coat,
    );
    let mid = scale(add(poll, muzzle), 0.5);
    limb(
        &mut m,
        &[
            (add(poll, scale(sub(poll, mid), 0.25)), 0.10),
            (add(poll, scale(sub(mid, poll), 0.3)), 0.125),
            (muzzle, 0.075),
        ],
        n,
        b.face,
    );
    for s in [-1.0f32, 1.0] {
        for (z, x) in [(-0.55, 0.17), (0.66, 0.18)] {
            let k = if z > 0.0 { 0.06 } else { -0.03 };
            limb(
                &mut m,
                &[([s * x, 0.85, z], 0.11), ([s * x, 0.45, z + k], 0.058), ([s * x, 0.0, z], 0.05)],
                legs,
                b.points,
            );
        }
        if detail == 0 {
            let ear = add(poll, [s * 0.12, 0.02, 0.0]);
            limb(
                &mut m,
                &[
                    (ear, 0.035),
                    (add(ear, [s * 0.15, 0.0, 0.03]), 0.04),
                    (add(ear, [s * 0.22, -0.03, 0.04]), 0.01),
                ],
                4,
                b.coat,
            );
            if b.horns {
                let h = add(poll, [s * 0.07, 0.09, 0.0]);
                limb(
                    &mut m,
                    &[
                        (h, 0.026),
                        (add(h, [s * 0.17, 0.05, -0.02]), 0.02),
                        (add(h, [s * 0.22, 0.20, -0.04]), 0.006),
                    ],
                    4,
                    [0.75, 0.68, 0.52],
                );
            }
        }
    }
    limb(
        &mut m,
        &[([0.0, 1.27, 0.86], 0.03), ([0.0, 0.95, 0.97], 0.022), ([0.0, 0.45, 0.95], 0.045)],
        3,
        b.points,
    );
    vec![(MaterialId::WhitePaint, m)]
}

fn sheep(grazing: bool, detail: usize) -> Parts {
    let mut m = MeshData::default();
    let (n, k) = if detail == 0 { (8, 4) } else { (5, 3) };
    let wool = [0.70, 0.64, 0.53];
    let ring =
        |z: f32, y: f32, r: f32, c: V3| ([[0.0, y, z], [r * 0.92, 0.0, 0.0], [0.0, r, 0.0]], c);
    loft(
        &mut m,
        &[
            ring(-0.44, 0.63, 0.13, wool),
            ring(-0.34, 0.62, 0.25, wool),
            ring(-0.05, 0.59, 0.31, scale(wool, 0.92)),
            ring(0.28, 0.61, 0.29, wool),
            ring(0.44, 0.64, 0.14, wool),
        ],
        n,
    );
    let dark = [0.10, 0.08, 0.065];
    let head = if grazing {
        [[0.0, 0.52, -0.46], [0.0, 0.26, -0.62], [0.0, 0.08, -0.68]]
    } else {
        [[0.0, 0.68, -0.44], [0.0, 0.88, -0.58], [0.0, 0.80, -0.78]]
    };
    limb(&mut m, &[(head[0], 0.13), (head[1], 0.085), (head[2], 0.045)], n.min(6), dark);
    for (x, z) in [(-0.12, -0.3), (0.12, -0.3), (-0.12, 0.32), (0.12, 0.32)] {
        limb(&mut m, &[([x, 0.42, z], 0.04), ([x, 0.0, z], 0.026)], k.min(4), dark);
    }
    if detail == 0 {
        for s in [-1.0f32, 1.0] {
            let e = add(head[1], [s * 0.07, 0.02, 0.02]);
            limb(&mut m, &[(e, 0.022), (add(e, [s * 0.13, -0.03, 0.02]), 0.012)], 3, dark);
        }
    }
    vec![(MaterialId::WhitePaint, m)]
}

/// Bouquet de fleurs des prés : corolles sur tiges au milieu de quelques brins.
fn flowers(seed: u64, palette: [V3; 3], heads: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let (mut petals, mut blades) = (MeshData::default(), MeshData::default());
    let bigger = if heads < 10 { 1.6 } else { 1.0 };
    for k in 0..heads {
        let (a, r) = (rng.range(0.0, TAU), 0.50 * rng.unit().sqrt());
        let h = rng.range(0.14, 0.32);
        let p = [a.cos() * r, h, a.sin() * r];
        let size = rng.range(0.020, 0.038) * bigger;
        let c = palette[k % 3];
        let tip = add(p, [0.0, size * 0.7, 0.0]);
        petals.push_cone(add(p, [0.0, -size * 0.3, 0.0]), tip, size * 0.3, size, 4, c);
        let q: [V3; 4] = std::array::from_fn(|i| {
            let (s, co) = (-(i as f32) * PI * 0.5).sin_cos();
            add(tip, [co * size, 0.0, s * size])
        });
        petals.push_facet(&q, &[[0.0; 2]; 4], scale(c, 1.1));
    }
    for _ in 0..(heads / 4).max(2) {
        let (a, r) = (rng.range(0.0, PI), 0.25);
        let c = [rng.range(-r, r), -0.03, rng.range(-r, r)];
        let (s, co) = a.sin_cos();
        crate::models::card(
            &mut blades,
            c,
            [0.8 * co, 0.0, 0.8 * s],
            [0.0, 0.40, 0.0],
            [0.0, 1.0, 0.0],
            [[0.8, 0.9, 0.7], [1.15, 1.2, 0.85]],
        );
    }
    vec![(MaterialId::GrassBlades, blades), (MaterialId::WhitePaint, petals)]
}

/// Poteau de bois à traverse et isolateurs ; voir [`WIRE_HOOKS`].
pub fn utility_pole() -> Parts {
    let (mut wood, mut light) = (MeshData::default(), MeshData::default());
    wood.push_cone([0.0, -0.5, 0.0], [0.0, 8.2, 0.0], 0.15, 0.10, 8, [0.62, 0.52, 0.42]);
    wood.push_box([-0.95, 7.52, -0.17], [0.95, 7.66, -0.07], 1.0, [0.55, 0.46, 0.37]);
    for s in [-1.0f32, 1.0] {
        wood.push_cone(
            [s * 0.05, 7.0, -0.12],
            [s * 0.62, 7.54, -0.12],
            0.03,
            0.03,
            4,
            [0.5, 0.42, 0.34],
        );
    }
    for [x, y, z] in WIRE_HOOKS {
        let z = if x == 0.0 { z } else { -0.12 };
        light.push_cone([x, y - 0.18, z], [x, y - 0.05, z], 0.030, 0.052, 6, [0.40, 0.46, 0.44]);
        light.push_cone([x, y - 0.05, z], [x, y + 0.02, z], 0.052, 0.012, 6, [0.40, 0.46, 0.44]);
    }
    vec![(MaterialId::Bark, wood), (MaterialId::WhitePaint, light)]
}

/// Lanterne de village sur mât, potence vers +Z.
pub fn street_lamp() -> Parts {
    let (mut iron, mut glass) = (MeshData::default(), MeshData::default());
    let c = [0.10, 0.115, 0.11];
    iron.push_cone([0.0, -0.3, 0.0], [0.0, 0.75, 0.0], 0.13, 0.10, 8, c);
    iron.push_cone([0.0, 0.75, 0.0], [0.0, 0.85, 0.0], 0.13, 0.065, 8, c);
    iron.push_cone([0.0, 0.85, 0.0], [0.0, 4.9, 0.0], 0.062, 0.045, 8, c);
    let arm: Vec<(V3, f32)> = (0..=6)
        .map(|k| {
            let (s, co) = (k as f32 / 6.0 * PI * 0.72).sin_cos();
            ([0.0, 4.55 + 0.55 * s, 0.55 * (1.0 - co)], 0.026)
        })
        .collect();
    limb(&mut iron, &arm, 5, c);
    let at = arm[6].0;
    let row = |y: f32, r: f32| ([add(at, [0.0, y, 0.0]), [r, 0.0, 0.0], [0.0, 0.0, r]], c);
    loft(&mut iron, &[row(0.06, 0.03), row(-0.06, 0.20), row(-0.09, 0.20)], 6);
    loft(&mut iron, &[row(-0.42, 0.10), row(-0.46, 0.07)], 6);
    let warm = [1.0, 0.93, 0.74];
    loft(&mut glass, &[(row(-0.09, 0.175).0, warm), (row(-0.42, 0.095).0, warm)], 6);
    vec![(MaterialId::Metal, iron), (MaterialId::WhitePaint, glass)]
}

/// Habille `white_paint+body` : la teinte blanche pure devient celle du coloris.
fn painted(parts: Parts, coat: V3) -> Parts {
    let mut parts = parts;
    for (material, mesh) in &mut parts {
        if *material == MaterialId::WhitePaint {
            for c in mesh.colors.iter_mut().filter(|c| c[..3] == [1.0; 3]) {
                *c = [coat[0], coat[1], coat[2], 1.0];
            }
        }
    }
    parts
}

/// Silhouette de voiture ou de fourgon pour les lointains.
fn vehicle_far(half: V3, belt: f32, cabin: [f32; 2], coat: V3) -> Parts {
    let mut m = MeshData::default();
    cube(&mut m, [0.0, (0.22 + belt) * 0.5, 0.0], [half[0], (belt - 0.22) * 0.5, half[2]], coat);
    let (a, b) = (cabin[0], cabin[1]);
    let top = 2.0 * half[1];
    cube(
        &mut m,
        [0.0, (belt + top) * 0.5 - 0.05, (a + b) * 0.5],
        [half[0] * 0.8, (top - belt) * 0.5 - 0.05, (b - a) * 0.5],
        [0.03, 0.035, 0.04],
    );
    cube(
        &mut m,
        [0.0, top - 0.05, (a + b) * 0.5 + 0.1],
        [half[0] * 0.76, 0.05, (b - a) * 0.38],
        coat,
    );
    for (s, z) in [(-1.0f32, -0.62f32), (1.0, -0.62), (-1.0, 0.62), (1.0, 0.62)] {
        cube(&mut m, [s * (half[0] - 0.08), 0.31, z * half[2]], [0.10, 0.30, 0.30], [0.02; 3]);
    }
    vec![(MaterialId::WhitePaint, m)]
}

/// Panneau de freinage circuit (3, 2 ou 1 barre noire FIA sur fond blanc, monté sur deux pieds).
fn brake_board(bars: usize) -> Parts {
    let mut paint = MeshData::default();
    let mut metal = MeshData::default();
    let white = [0.92, 0.92, 0.90];
    let black = [0.03, 0.03, 0.035];
    let red = [0.76, 0.045, 0.035];
    let post = [0.32, 0.34, 0.36];
    // Deux montants légers.
    for sx in [-0.28f32, 0.28] {
        cube(&mut metal, [sx, 0.48, 0.0], [0.025, 0.50, 0.025], post);
    }
    // Panneau blanc principal (face avant vers +Z) + liseré rouge en haut.
    cube(&mut paint, [0.0, 1.02, 0.0], [0.46, 0.36, 0.022], white);
    cube(&mut paint, [0.0, 1.34, 0.024], [0.45, 0.035, 0.008], red);
    // Barres noires horizontales FIA (3 = 150 m, 2 = 100 m, 1 = 50 m).
    let span = 0.44f32;
    for k in 0..bars {
        let y = 1.02 + ((k as f32 + 0.5) / bars as f32 - 0.5) * span;
        cube(&mut paint, [0.0, y, 0.026], [0.35, 0.048, 0.008], black);
    }
    vec![(MaterialId::WhitePaint, paint), (MaterialId::Metal, metal)]
}

/// Disque plein face à +Z (16 côtés) + dos gris galvanisé : `push_cone` n'a pas de bouchons.
fn sign_disc(mesh: &mut MeshData, center: V3, radius: f32, color: V3, back: Option<V3>) {
    const SIDES: usize = 16;
    let ring = |z: f32, rev: bool| -> ([V3; SIDES], [[f32; 2]; SIDES]) {
        let pts = std::array::from_fn(|i| {
            let k = if rev { SIDES - 1 - i } else { i };
            let a = k as f32 / SIDES as f32 * TAU;
            [center[0] + radius * a.cos(), center[1] + radius * a.sin(), z]
        });
        let uvs = std::array::from_fn(|i| {
            let k = if rev { SIDES - 1 - i } else { i };
            let a = k as f32 / SIDES as f32 * TAU;
            [0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]
        });
        (pts, uvs)
    };
    let (front_p, front_uv) = ring(center[2], false);
    mesh.push_facet(&front_p, &front_uv, color);
    if let Some(back_col) = back {
        let (back_p, back_uv) = ring(center[2] - 0.012, true);
        mesh.push_facet(&back_p, &back_uv, back_col);
    }
}

/// Panneau d'entrée d'agglomération français (rectangle blanc bordé de rouge + disque 50).
fn village_sign() -> Parts {
    let (mut paint, mut metal) = (MeshData::default(), MeshData::default());
    let white = [0.92, 0.92, 0.90];
    let red = [0.76, 0.04, 0.035];
    let black = [0.03, 0.03, 0.035];
    let post = [0.36, 0.38, 0.40];
    // Mât galvanisé.
    cube(&mut metal, [0.0, 1.12, -0.025], [0.030, 1.24, 0.030], post);
    // Panneau d'entrée de village (EB10) face à +Z.
    cube(&mut paint, [0.0, 2.16, 0.0], [0.56, 0.195, 0.014], red);
    cube(&mut paint, [0.0, 2.16, 0.011], [0.51, 0.15, 0.008], white);
    // Silhouette typographique sobre (deux blocs sombres centrés).
    cube(&mut paint, [-0.14, 2.16, 0.018], [0.22, 0.036, 0.004], black);
    cube(&mut paint, [0.21, 2.16, 0.018], [0.13, 0.036, 0.004], black);
    // Disque de limitation 50 km/h (B14) dessous : disque plein rouge + centre blanc.
    sign_disc(&mut paint, [0.0, 1.62, 0.012], 0.27, red, Some(post));
    sign_disc(&mut paint, [0.0, 1.62, 0.017], 0.20, white, None);
    // Chiffre « 50 » stylisé.
    cube(&mut paint, [-0.068, 1.62, 0.021], [0.044, 0.075, 0.004], black);
    cube(&mut paint, [0.068, 1.62, 0.021], [0.044, 0.075, 0.004], black);
    cube(&mut paint, [0.068, 1.62, 0.024], [0.020, 0.044, 0.004], white);
    vec![(MaterialId::WhitePaint, paint), (MaterialId::Metal, metal)]
}

/// Bac à fleurs de village en bois garni de géraniums rouges et roses.
fn flower_planter() -> Parts {
    let (mut wood, mut paint) = (MeshData::default(), MeshData::default());
    let timber = [0.46, 0.34, 0.22];
    let trim = [0.34, 0.24, 0.15];
    let soil = [0.09, 0.065, 0.045];
    // Pieds + caisse en planches.
    for sx in [-0.38f32, 0.38] {
        cube(&mut wood, [sx, 0.04, 0.0], [0.05, 0.04, 0.22], trim);
    }
    cube(&mut wood, [0.0, 0.26, 0.0], [0.48, 0.19, 0.23], timber);
    cube(&mut wood, [0.0, 0.45, 0.0], [0.51, 0.025, 0.26], trim);
    cube(&mut paint, [0.0, 0.44, 0.0], [0.44, 0.03, 0.19], soil);
    // Feuillage dense + touffes fleuries (géraniums de village).
    let leaf = [0.06, 0.18, 0.04];
    let blooms = [[0.76, 0.04, 0.06], [0.84, 0.18, 0.34], [0.92, 0.88, 0.84]];
    for i in 0..7 {
        let x = -0.36 + i as f32 * 0.12;
        let z = if i % 2 == 0 { -0.06 } else { 0.06 };
        let h = 0.54 + 0.04 * (i % 3) as f32;
        cube(&mut paint, [x, h, z], [0.10, 0.09, 0.10], leaf);
        let c = blooms[i % blooms.len()];
        cube(&mut paint, [x + 0.02, h + 0.09, z * 0.6], [0.065, 0.06, 0.065], c);
        cube(&mut paint, [x - 0.04, h + 0.06, -z * 0.7], [0.055, 0.05, 0.055], blooms[(i + 1) % 3]);
    }
    vec![(MaterialId::Bark, wood), (MaterialId::WhitePaint, paint)]
}

/// Poteau directionnel français de carrefour (mât vert DDE + cartouche jaune + 3 flèches).
fn direction_sign() -> Parts {
    let (mut paint, mut metal) = (MeshData::default(), MeshData::default());
    let white = [0.91, 0.91, 0.89];
    let yellow = [0.88, 0.68, 0.04];
    let black = [0.03, 0.03, 0.035];
    let post = [0.04, 0.20, 0.10];
    // Mât métallique vert foncé (type DDE / départementale d'Auvergne).
    cube(&mut metal, [0.0, 1.62, -0.02], [0.030, 1.72, 0.030], post);
    // Cartouche jaune départementale en tête.
    cube(&mut paint, [0.0, 2.80, 0.005], [0.16, 0.062, 0.012], yellow);
    cube(&mut paint, [0.0, 2.80, 0.018], [0.10, 0.022, 0.004], black);
    // Trois lames directionnelles blanches empilées avec double ligne de texte fine.
    for (y, dir) in [(2.56f32, -1.0f32), (2.30, 1.0), (2.06, 1.0)] {
        let shift = dir * 0.14;
        cube(&mut paint, [shift, y, 0.005], [0.48, 0.100, 0.012], white);
        // Pointe de flèche au bout de la lame.
        cube(&mut paint, [shift + dir * 0.50, y, 0.005], [0.065, 0.062, 0.012], white);
        for dy in [-0.026f32, 0.026] {
            let w = if dy > 0.0 { 0.34 } else { 0.26 };
            cube(&mut paint, [shift - dir * 0.04, y + dy, 0.018], [w, 0.014, 0.003], black);
            cube(&mut paint, [shift - dir * 0.04, y + dy, -0.009], [w, 0.014, 0.003], black);
        }
    }
    vec![(MaterialId::WhitePaint, paint), (MaterialId::Metal, metal)]
}

/// Panneau d'interdiction poids lourds (disque blanc cerclé de rouge + panonceau rectangulaire).
fn no_trucks_sign() -> Parts {
    let (mut paint, mut metal) = (MeshData::default(), MeshData::default());
    let white = [0.92, 0.92, 0.90];
    let red = [0.76, 0.04, 0.035];
    let black = [0.03, 0.03, 0.035];
    let post = [0.36, 0.38, 0.40];
    cube(&mut metal, [0.0, 1.15, -0.024], [0.028, 1.25, 0.028], post);
    // Disque B8 (interdit aux poids lourds) face à +Z : disque plein rouge + intérieur blanc.
    sign_disc(&mut paint, [0.0, 2.26, 0.012], 0.30, red, Some(post));
    sign_disc(&mut paint, [0.0, 2.26, 0.017], 0.22, white, None);
    // Silhouette de camion noire.
    cube(&mut paint, [-0.025, 2.28, 0.022], [0.095, 0.055, 0.004], black);
    cube(&mut paint, [0.10, 2.26, 0.022], [0.038, 0.038, 0.004], black);
    // Panonceau blanc dessous (ex. « 19 t / TRAVERSE »).
    cube(&mut paint, [0.0, 1.74, 0.004], [0.24, 0.145, 0.010], white);
    cube(&mut paint, [0.0, 1.79, 0.016], [0.16, 0.020, 0.004], black);
    cube(&mut paint, [0.0, 1.70, 0.016], [0.18, 0.020, 0.004], black);
    vec![(MaterialId::WhitePaint, paint), (MaterialId::Metal, metal)]
}

/// Coffret électrique / télécom en béton beige au bord des trottoirs et haies de village.
fn utility_box() -> Parts {
    let mut plaster = MeshData::default();
    let mut metal = MeshData::default();
    let body = [0.76, 0.74, 0.69];
    let door = [0.68, 0.66, 0.61];
    cube(&mut plaster, [0.0, 0.48, 0.0], [0.27, 0.50, 0.16], body);
    cube(&mut plaster, [0.0, 0.99, 0.0], [0.29, 0.03, 0.18], [0.64, 0.62, 0.58]);
    cube(&mut plaster, [0.0, 0.52, 0.165], [0.22, 0.36, 0.012], door);
    cube(&mut metal, [0.15, 0.52, 0.18], [0.02, 0.05, 0.015], [0.20, 0.22, 0.24]);
    vec![(MaterialId::Plaster, plaster), (MaterialId::Metal, metal)]
}

/// Spectateurs ; les enfants sont les mêmes à plus petite échelle.
pub const FANS: [&str; 12] = [
    "fan_a", "fan_b", "fan_c", "fan_d", "fan_e", "fan_f", "fan_g", "fan_h", "fan_i", "fan_j",
    "fan_k", "fan_l",
];
pub const CARS: [&str; 4] = ["car_red", "car_grey", "car_blue", "car_white"];
pub const FLOWERS: [&str; 3] = ["flowers_yellow", "flowers_purple", "flowers_white"];

pub fn library() -> Vec<Model> {
    let mut out = Vec::new();
    let fan = |pose, top, trousers, skin: usize, hair, hat, backpack| Outfit {
        pose,
        top,
        trousers,
        shoes: [0.06, 0.05, 0.045],
        skin: SKINS[skin],
        hair,
        hat,
        vest: false,
        backpack,
    };
    let (jean, dark, khaki) = ([0.035, 0.07, 0.16], [0.025, 0.027, 0.03], [0.22, 0.17, 0.09]);
    let (brown, black, blond) = ([0.07, 0.035, 0.018], [0.012, 0.01, 0.01], [0.42, 0.26, 0.09]);
    use Hat::{Beanie, Cap, Hair, Long};
    let outfits = [
        fan(Pose::Relaxed, [0.55, 0.04, 0.035], jean, 0, brown, (Hair, brown), None),
        fan(Pose::Crossed, [0.05, 0.13, 0.32], khaki, 1, black, (Cap, [0.6, 0.05, 0.04]), None),
        fan(
            Pose::Pockets,
            [0.10, 0.17, 0.08],
            jean,
            0,
            brown,
            (Beanie, [0.75, 0.32, 0.03]),
            Some([0.05, 0.05, 0.06]),
        ),
        fan(Pose::Cheer, [0.80, 0.42, 0.03], dark, 1, black, (Hair, black), None),
        fan(Pose::Point, [0.60, 0.62, 0.62], jean, 2, black, (Cap, [0.04, 0.08, 0.2]), None),
        fan(Pose::Film, [0.32, 0.05, 0.20], dark, 0, blond, (Long, blond), None),
        fan(Pose::Clap, [0.03, 0.26, 0.28], khaki, 3, black, (Hair, black), None),
        fan(Pose::Seated, [0.62, 0.50, 0.25], jean, 0, [0.35; 3], (Cap, [0.65, 0.62, 0.5]), None),
        fan(Pose::Crossed, [0.03, 0.10, 0.42], jean, 0, brown, (Long, brown), None),
        fan(
            Pose::Relaxed,
            [0.62, 0.60, 0.55],
            [0.10, 0.10, 0.11],
            1,
            brown,
            (Long, brown),
            Some([0.45, 0.06, 0.05]),
        ),
        fan(
            Pose::Pockets,
            [0.035, 0.037, 0.045],
            khaki,
            2,
            black,
            (Beanie, [0.05, 0.2, 0.25]),
            None,
        ),
        fan(
            Pose::Film,
            [0.16, 0.30, 0.05],
            [0.12, 0.08, 0.05],
            0,
            [0.4; 3],
            (Hair, [0.38, 0.36, 0.33]),
            None,
        ),
    ];
    let mut crowd = |name: &str, o: &Outfit| {
        let lods = vec![(24.0, person(o, 0)), (75.0, person(o, 1)), (330.0, person(o, 2))];
        // Jamais d'obstacle : le public se tient derrière une rubalise.
        out.push(model(name, lods, None, 1.0));
    };
    for (k, (name, mut o)) in FANS.iter().zip(outfits).enumerate() {
        // Bénévoles en gilet orange mêlés au public.
        o.vest = matches!(k, 4 | 10 | 11);
        // Teintes portées, moins vives que des couleurs de peinture.
        let gray = (o.top[0] + o.top[1] + o.top[2]) / 3.0;
        o.top = o.top.map(|c| 0.62 * lerp(gray, c, 0.8));
        crowd(name, &o);
    }
    let mut o =
        fan(Pose::Flag, [0.05, 0.06, 0.09], dark, 0, brown, (Cap, [0.95, 0.35, 0.03]), None);
    o.vest = true;
    crowd("marshal", &o);
    o.pose = Pose::Crossed;
    o.skin = SKINS[1];
    crowd("marshal_idle", &o);
    let mut o = fan(Pose::Photo, [0.10, 0.10, 0.11], khaki, 0, brown, (Cap, dark), Some([0.04; 3]));
    o.vest = true;
    crowd("photographer", &o);

    let (petrol, orange, white) = ([0.02, 0.12, 0.17], [0.85, 0.25, 0.02], [0.92; 3]);
    for (name, ground, ink, chevrons) in [
        ("banner_a", petrol, orange, false),
        ("banner_b", white, [0.75, 0.03, 0.03], true),
        ("banner_c", [0.80, 0.55, 0.03], [0.02; 3], true),
    ] {
        out.push(model(name, vec![(260.0, banner(ground, ink, chevrons))], Some((0.3, 0.9)), 0.95));
    }
    out.push(model("flag_a", vec![(320.0, feather_flag([petrol, orange, white]))], None, 1.0));
    out.push(model(
        "flag_b",
        vec![(320.0, feather_flag([[0.72, 0.03, 0.03], white, [0.03; 3]]))],
        None,
        1.0,
    ));
    out.push(model("tape_post", vec![(130.0, tape_post())], None, 1.0));
    for (name, bars) in [("brake_150", 3), ("brake_100", 2), ("brake_50", 1)] {
        out.push(model(name, vec![(260.0, brake_board(bars))], Some((0.45, 1.3)), 0.95));
    }
    out.push(model("village_sign", vec![(260.0, village_sign())], Some((0.15, 2.3)), 0.7));
    out.push(model("direction_sign", vec![(260.0, direction_sign())], Some((0.16, 3.3)), 0.7));
    out.push(model("no_trucks_sign", vec![(240.0, no_trucks_sign())], Some((0.14, 2.5)), 0.7));
    out.push(model("utility_box", vec![(160.0, utility_box())], Some((0.32, 1.0)), 0.3));
    out.push(model("flower_planter", vec![(170.0, flower_planter())], Some((0.45, 0.6)), 0.5));

    let glb = |bytes: &'static [u8]| embedded(bytes);
    let car = include_bytes!("../assets/models/parked_car.glb");
    for (name, coat) in CARS.iter().zip([
        [0.42, 0.02, 0.02],
        [0.16, 0.17, 0.18],
        [0.02, 0.09, 0.28],
        [0.78, 0.78, 0.76],
    ]) {
        let far = vehicle_far([0.84, 0.72, 2.0], 0.93, [-0.6, 1.75], coat);
        let lods = vec![(70.0, painted(glb(car), coat)), (400.0, far)];
        out.push(model(name, lods, Some((0.95, 1.4)), 0.0));
    }
    let van = include_bytes!("../assets/models/service_van.glb");
    let far = vehicle_far([0.97, 1.22, 2.58], 1.25, [-1.5, 2.55], white);
    out.push(model("service_van", vec![(80.0, glb(van)), (450.0, far)], Some((1.05, 2.4)), 0.0));
    for (name, bytes, reach, body, soft) in [
        (
            "service_awning",
            include_bytes!("../assets/models/service_awning.glb").as_slice(),
            420.0,
            Some((1.8, 2.6)),
            0.3,
        ),
        ("camera_tripod", include_bytes!("../assets/models/camera_tripod.glb"), 90.0, None, 1.0),
        (
            "wayside_cross",
            include_bytes!("../assets/models/wayside_cross.glb"),
            350.0,
            Some((0.65, 2.6)),
            0.0,
        ),
        (
            "water_trough",
            include_bytes!("../assets/models/water_trough.glb"),
            220.0,
            Some((0.75, 0.7)),
            0.0,
        ),
        (
            "log_pile",
            include_bytes!("../assets/models/log_pile.glb"),
            300.0,
            Some((1.25, 1.1)),
            0.0,
        ),
        ("bench", include_bytes!("../assets/models/bench.glb"), 160.0, Some((0.55, 0.8)), 0.4),
        (
            "letterbox",
            include_bytes!("../assets/models/letterbox.glb"),
            110.0,
            Some((0.08, 1.2)),
            0.8,
        ),
        (
            "alpine_hut",
            include_bytes!("../assets/models/alpine_hut.glb"),
            900.0,
            Some((3.0, 4.0)),
            0.0,
        ),
    ] {
        out.push(model(name, vec![(reach, glb(bytes))], body, soft));
    }

    let tawny = Beast {
        coat: [0.42, 0.20, 0.075],
        face: [0.36, 0.17, 0.07],
        points: [0.14, 0.075, 0.04],
        horns: true,
        grazing: true,
    };
    let red = Beast {
        coat: [0.20, 0.045, 0.02],
        face: [0.78, 0.74, 0.66],
        points: [0.62, 0.56, 0.48],
        horns: true,
        grazing: false,
    };
    for (name, b) in [("cow_a", tawny), ("cow_b", red)] {
        let lods = vec![(60.0, cow(&b, 0)), (420.0, cow(&b, 1))];
        out.push(model(name, lods, Some((0.6, 1.4)), 0.3));
    }
    for (name, grazing) in [("sheep_a", true), ("sheep_b", false)] {
        let lods = vec![(45.0, sheep(grazing, 0)), (300.0, sheep(grazing, 1))];
        out.push(model(name, lods, Some((0.35, 0.8)), 0.6));
    }
    let palettes = [
        [[0.90, 0.62, 0.02], [0.95, 0.75, 0.05], [0.85, 0.80, 0.55]],
        [[0.30, 0.08, 0.50], [0.55, 0.12, 0.40], [0.16, 0.14, 0.62]],
        [[0.90, 0.90, 0.86], [0.88, 0.86, 0.80], [0.80, 0.10, 0.06]],
    ];
    for (k, (name, palette)) in FLOWERS.iter().zip(palettes).enumerate() {
        let seed = 400 + k as u64;
        let lods = vec![(28.0, flowers(seed, palette, 16)), (75.0, flowers(seed, palette, 7))];
        out.push(model(name, lods, None, 1.0));
    }
    for model in &mut out {
        for lod in &mut model.archetype.lods {
            lod.parts = plain(std::mem::take(&mut lod.parts));
        }
    }
    out
}
