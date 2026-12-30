//! Bocage : murets de pierre sèche et haies de frênes en limite de parcelle. Les contours
//! de champs de la carte priment ; sans carte ni photo aérienne, un parcellaire plausible
//! découpe les prés ouverts.

use crate::barriers::{Barriers, Post};
use crate::flora::Placement;
use crate::geom::{Polygon, V2, dist2, lerp, smoothstep};
use crate::landscape::{Climate, noise};
use crate::map::MapData;
use crate::noise::{hash2, mix};
use crate::relief::Relief;
use std::collections::BTreeMap;
use std::f32::consts::TAU;

/// Portée autour de la spéciale (m).
const REACH: f32 = 280.0;
/// Dimensions moyennes d'une parcelle (m).
const PLOT: V2 = [104.0, 58.0];
const STEP: f32 = 2.0;
/// Nombre de haies et murets à partir duquel la carte est jugée complète.
const SURVEYED: usize = 25;
const ASH: [&str; 3] = ["ash_a", "ash_b", "ash_c"];

#[derive(Clone, Copy, PartialEq)]
enum Edge {
    Wall,
    Ash,
    /// Frênes plantés le long d'un muret.
    Both,
}

/// Hasard commun à toute une limite, pour qu'un muret se poursuive d'une parcelle à l'autre.
fn edge(seed: u64, a: i32, b: i32) -> Option<Edge> {
    match hash2(seed ^ 0xB0C, a, b) {
        r if r < 0.34 => Some(Edge::Wall),
        r if r < 0.62 => Some(Edge::Ash),
        r if r < 0.84 => Some(Edge::Both),
        _ => None,
    }
}

pub fn build(barriers: &mut Barriers, relief: &Relief, map: &MapData) {
    let line = relief.main.outline(16.0);
    let seed = relief.project.seed;
    let mut lines: Vec<(Vec<V2>, Edge)> = Vec::new();
    for (k, ring) in map.cover.fields.iter().chain(&map.cover.meadows).enumerate() {
        for (i, (a, b)) in ring.edges().enumerate() {
            // Un contour fin (courbe d'une lisière) garde le même genre d'un segment à l'autre.
            if let Some(kind) = edge(seed, k as i32, i as i32 / 3) {
                lines.push((vec![a, b], kind));
            }
        }
    }
    // Une carte qui relève déjà haies et murets, ou une photo aérienne, montre les vraies
    // limites : ne rien inventer par-dessus.
    let surveyed = map.hedges.len() + map.walls.len() >= SURVEYED;
    if !surveyed && relief.project.imagery.is_none() {
        lines.extend(plots(seed, &line));
    }
    let climate = Climate::new(relief.project);
    for (points, kind) in lines {
        let points = crate::map::resample(&points, STEP);
        // Trop haut pour des frênes, la limite reste marquée par son muret.
        let high = points
            .first()
            .and_then(|p| barriers.site.ground.terrain(p[0], p[1]))
            .is_some_and(|g| g.height > 1700.0);
        let kind = if high { Edge::Wall } else { kind };
        // Sur une photo, les arbres des limites se voient : la lecture les plante elle-même.
        let photographed = points.first().is_some_and(|p| map.cover.seen(*p).is_some());
        let kind = match kind {
            Edge::Ash if photographed => continue,
            Edge::Both if photographed => Edge::Wall,
            k => k,
        };
        for run in runs(barriers, relief, map, &climate, &line, &points, kind != Edge::Wall) {
            if kind != Edge::Ash {
                let height = 0.72 + 0.25 * hash2(seed ^ 0xB1, run[0].p[0] as i32, 0);
                barriers.field_wall(&run, height);
                cairn(barriers, run[0].p, seed);
            }
            if kind != Edge::Wall {
                ashes(barriers, &run, seed, kind == Edge::Both);
            }
        }
    }
}

/// Parcelles en quinconce : longues limites parallèles, refends décalés d'une bande à l'autre.
fn plots(seed: u64, line: &[V2]) -> Vec<(Vec<V2>, Edge)> {
    let turn = hash2(seed ^ 0xB2, 0, 0) * TAU;
    let (s, c) = turn.sin_cos();
    let to = |p: V2| [(p[0] * c + p[1] * s) / PLOT[0], (p[1] * c - p[0] * s) / PLOT[1]];
    let from = |q: V2| {
        let (x, y) = (q[0] * PLOT[0], q[1] * PLOT[1]);
        [x * c - y * s, x * s + y * c]
    };
    // Sommet d'une bande, légèrement déplacé : rien n'est droit à la campagne.
    let node = |i: i32, j: i32| {
        let shift = hash2(seed ^ 0xB3, j, 7);
        let wander = |k: u64| hash2(seed ^ k, i, j) - 0.5;
        [i as f32 + shift + 0.30 * wander(0xB4), j as f32 + 0.34 * wander(0xB5)]
    };
    let mut cells: BTreeMap<(i32, i32), ()> = BTreeMap::new();
    for p in line {
        let q = to(*p);
        let (ri, rj) = ((REACH / PLOT[0]) as i32 + 1, (REACH / PLOT[1]) as i32 + 1);
        for j in -rj..=rj {
            for i in -ri..=ri {
                cells.insert((q[0].floor() as i32 + i, q[1].floor() as i32 + j), ());
            }
        }
    }
    let mut out = Vec::new();
    for &(i, j) in cells.keys() {
        if let Some(kind) = edge(seed, i.div_euclid(3), j) {
            out.push((vec![from(node(i, j)), from(node(i + 1, j))], kind));
        }
        // Refend : de ce sommet jusqu'à la limite suivante, sans la dépasser.
        if let Some(kind) = edge(seed ^ 0x99, i, j) {
            let a = node(i, j);
            let shift = |j: i32| hash2(seed ^ 0xB3, j, 7);
            let k = (a[0] - shift(j + 1)).floor() as i32;
            let (l, r) = (node(k, j + 1), node(k + 1, j + 1));
            let t = ((a[0] - l[0]) / (r[0] - l[0]).max(0.1)).clamp(0.0, 1.0);
            out.push((vec![from(a), from([a[0], lerp(l[1], r[1], t)])], kind));
        }
    }
    out
}

/// Tronçons d'une limite où elle a sa place : pré ouvert, peu pentu, hors des routes, des
/// maisons, des bois et de l'eau, avec quelques brèches pour le bétail.
fn runs(
    barriers: &Barriers,
    relief: &Relief,
    map: &MapData,
    climate: &Climate,
    line: &[V2],
    points: &[V2],
    trees: bool,
) -> Vec<Vec<Post>> {
    let site = &barriers.site;
    let inside = |areas: &[Polygon], p: V2| areas.iter().any(|a| a.near(p, 3.0) && a.sdf(p) < 3.0);
    // Le frêne ne monte guère au-dessus de 1 750 m ; les murets suivent les alpages.
    let top =
        if trees { 1750.0f32.min(climate.timber_line()) } else { climate.timber_line() + 420.0 };
    let mut out = vec![Vec::new()];
    for p in points {
        // Ondulation du tracé, d'une amplitude inférieure au mètre.
        let sway = |k: u64| 0.9 * noise(climate.seed ^ k, *p, 23.0, 2, 1.0);
        let p = [p[0] + sway(0xB6), p[1] + sway(0xB7)];
        let near = line.iter().any(|q| dist2(p, *q) < REACH);
        let gate = hash2(climate.seed ^ 0xB8, (p[0] / 5.0) as i32, (p[1] / 5.0) as i32) < 0.035;
        let clear = near
            && !gate
            && site.main_outside(p) > 5.0
            && site.road_outside(p) > if trees { 2.5 } else { 1.2 }
            && site.building(p) > if trees { 5.0 } else { 1.5 }
            && site.stream(p) > 1.5
            && site.barrier(p) > 0.8
            && !inside(&map.cover.forests, p)
            && !inside(&map.cover.residential, p)
            && !inside(&map.cover.parkings, p);
        let ground = site.ground.terrain(p[0], p[1]).filter(|g| {
            let up = g.normal[1].max(0.05);
            let slope = [-g.normal[0] / up, -g.normal[2] / up];
            let bank = relief.main.nearest(p, 14.0).is_some();
            clear
                && g.height < top
                && slope[0].hypot(slope[1]) < if bank { 0.45 } else { 0.60 }
                && map.cover.woods(climate, p, g.height, slope, 6.0) < 0.2
        });
        match ground {
            Some(g) => out.last_mut().expect("non vide").push(Post { p, y: g.height }),
            None => out.push(Vec::new()),
        }
    }
    out.retain(|r| r.len() >= 5);
    out
}

/// Tas d'épierrement, au bout d'un muret sur trois : les cailloux sortis du champ.
fn cairn(barriers: &mut Barriers, at: V2, seed: u64) {
    let r = |k: u64| hash2(seed ^ k, (at[0] * 4.0) as i32, (at[1] * 4.0) as i32);
    if r(0xCA) > 0.34 {
        return;
    }
    let count = 9 + (12.0 * r(0xCB)) as u64;
    for k in 0..count {
        let (a, d) = (r(0x100 + k) * TAU, 1.5 * r(0x200 + k).sqrt());
        let p = [at[0] + a.cos() * d, at[1] + a.sin() * d];
        let Some(g) = barriers.site.ground.terrain(p[0], p[1]) else { continue };
        if barriers.site.main_outside(p) < 3.0 || barriers.site.road_outside(p) < 1.0 {
            continue;
        }
        let model = if r(0x300 + k) < 0.5 { "rock_a" } else { "rock_b" };
        let pile = 0.35 * (1.0 - d / 1.5);
        let pos = [p[0], g.height - 0.08 + pile, p[1]];
        let scale = 0.35 + 0.5 * r(0x400 + k);
        barriers.plants.push(Placement { model, pos, yaw: r(0x500 + k) * TAU, scale });
    }
}

/// Alignement de frênes, têtards et grands sujets mêlés, les pieds dans les buissons.
pub fn ashes(barriers: &mut Barriers, run: &[Post], seed: u64, along_wall: bool) {
    let mut wait = 1.5;
    let n = run.len();
    for (i, w) in run.windows(2).enumerate() {
        let len = dist2(w[0].p, w[1].p).max(1e-3);
        let out = [-(w[1].p[1] - w[0].p[1]) / len, (w[1].p[0] - w[0].p[0]) / len];
        let key = (w[0].p[0] * 4.0) as i32;
        let r = |k: u64| hash2(seed ^ k, key, (w[0].p[1] * 4.0) as i32);
        // Le long d'un muret, la plantation tient du même côté.
        let side = if along_wall { 1.5 } else { 0.7 * (r(1) - 0.5) };
        let mut put = |model: &'static str, away: f32, scale: f32, spin: f32| {
            let p = [w[0].p[0] + out[0] * away, w[0].p[1] + out[1] * away];
            let Some(g) = barriers.site.ground.terrain(p[0], p[1]) else { return };
            if barriers.site.main_outside(p) < 4.0 || barriers.site.road_outside(p) < 1.8 {
                return;
            }
            let pos = [p[0], g.height - 0.06, p[1]];
            barriers.plants.push(Placement { model, pos, yaw: spin * TAU, scale });
        };
        wait -= len;
        if wait <= 0.0 {
            // Un têtard sur deux ; les bouts de haie sont plus bas.
            let model = ASH[match r(2) {
                v if v < 0.48 => 2,
                v if v < 0.76 => 1,
                _ => 0,
            }];
            let end = smoothstep(0.0, 6.0, i.min(n - 1 - i) as f32);
            put(model, side, lerp(0.72, 1.0, end) * (0.82 + 0.34 * r(3)), r(4));
            wait = 4.5 + 5.5 * r(5);
        }
        let dense = if along_wall { 0.22 } else { 0.62 };
        if r(6) < dense {
            let model = ["bush_a", "bush_b", "bush_c"][(r(7) * 3.0) as usize % 3];
            put(model, side + 0.5 * (r(8) - 0.5), 0.7 + 0.5 * r(9), r(10));
        }
    }
    if !along_wall {
        for w in run.windows(2) {
            barriers.site.block(w[0].p, w[1].p, 0.6);
        }
    }
}

/// Frênes d'une haie de la carte : seulement en pleine campagne, pas autour des jardins.
pub fn shade_hedge(barriers: &mut Barriers, run: &[Post], residential: &[Polygon], seed: u64) {
    let middle = run[run.len() / 2].p;
    let garden = residential.iter().any(|r| r.near(middle, 10.0) && r.sdf(middle) < 10.0)
        || barriers.site.building(middle) < 25.0;
    let long = run.len() as f32 * STEP > 24.0;
    if long && !garden {
        ashes(barriers, run, mix(seed ^ 0xA5), false);
    }
}
