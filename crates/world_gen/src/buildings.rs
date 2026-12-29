//! Bâtiments extrudés : murs, ouvertures, toits et cheminées.

use crate::geom::{MeshBank, Polygon, V2, V3, chunk_of, dist2, lerp, triangulate};
use crate::map::Building;
use crate::noise::Rng;
use crate::relief::Relief;
use crate::{Collider, ColliderShape, GroundIndex, MaterialId, MeshData, PhysicsClass};
use track_core::{BuildingKind, RoofKind};

const EAVES: f32 = 0.4;

/// Emprise rectangulaire orientée : centre, axe long, demi-dimensions.
struct Rect {
    center: V2,
    axis: V2,
    half: V2,
}

impl Rect {
    /// Plus petit rectangle aligné sur un côté, si le contour le remplit presque.
    fn fit(poly: &Polygon) -> Option<Self> {
        let mut best: Option<(f32, Self)> = None;
        for (a, b) in poly.edges() {
            let l = dist2(a, b);
            let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for p in &poly.ring {
                let q = [p[0] * u[0] + p[1] * u[1], p[1] * u[0] - p[0] * u[1]];
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let size = [hi[0] - lo[0], hi[1] - lo[1]];
            let area = size[0] * size[1];
            if best.as_ref().is_none_or(|(s, _)| area < *s) {
                let m = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
                let center = [m[0] * u[0] - m[1] * u[1], m[0] * u[1] + m[1] * u[0]];
                let rect = if size[0] >= size[1] {
                    Self { center, axis: u, half: [size[0] * 0.5, size[1] * 0.5] }
                } else {
                    Self { center, axis: [-u[1], u[0]], half: [size[1] * 0.5, size[0] * 0.5] }
                };
                best = Some((area, rect));
            }
        }
        best.filter(|(area, _)| poly.signed_area().abs() > 0.9 * area).map(|b| b.1)
    }

    fn at(&self, u: f32, v: f32) -> V2 {
        let a = self.axis;
        [self.center[0] + a[0] * u - a[1] * v, self.center[1] + a[1] * u + a[0] * v]
    }
}

struct Style {
    kind: BuildingKind,
    wall: MaterialId,
    wall_tint: V3,
    roof: MaterialId,
    roof_tint: V3,
    shutters: V3,
}

fn srgb_to_linear(rgb: [u8; 3]) -> V3 {
    rgb.map(|c| {
        let s = c as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    })
}

impl Style {
    fn for_building(b: &Building, rng: &mut Rng) -> Self {
        let plaster = [[1.0, 0.98, 0.94], [0.92, 0.82, 0.68], [0.86, 0.86, 0.84], [1.0, 0.9, 0.78]];
        let colors = [[0.1, 0.17, 0.2], [0.2, 0.09, 0.05], [0.09, 0.16, 0.09], [0.32, 0.31, 0.28]];
        let pick = |r: f32, n: usize| ((r * n as f32) as usize).min(n - 1);
        let light = rng.range(0.88, 1.08);
        let (default_wall, default_wt, default_roof, default_rt) = match b.kind {
            BuildingKind::Industrial => {
                (MaterialId::Metal, [0.76, 0.78, 0.80], MaterialId::Metal, [0.42, 0.45, 0.48])
            }
            BuildingKind::Commercial => {
                (MaterialId::Plaster, [0.90, 0.88, 0.84], MaterialId::RoofSlate, [0.65, 0.68, 0.72])
            }
            BuildingKind::Church => (
                MaterialId::DryStone,
                [0.96, 0.94, 0.88],
                MaterialId::RoofSlate,
                [0.55, 0.58, 0.65],
            ),
            BuildingKind::Apartments => (
                MaterialId::Plaster,
                plaster[pick(rng.unit(), 4)],
                MaterialId::RoofSlate,
                [light; 3],
            ),
            BuildingKind::Garage => {
                (MaterialId::Plaster, [0.84, 0.82, 0.78], MaterialId::RoofTile, [light; 3])
            }
            BuildingKind::House => {
                let stone = rng.unit() < 0.28;
                (
                    if stone { MaterialId::DryStone } else { MaterialId::Plaster },
                    if stone { [light; 3] } else { plaster[pick(rng.unit(), 4)] },
                    if rng.unit() < 0.45 { MaterialId::RoofSlate } else { MaterialId::RoofTile },
                    [light; 3],
                )
            }
        };
        let (wall, wall_tint) = match b.wall_color {
            Some(rgb) => (MaterialId::Plaster, srgb_to_linear(rgb)),
            None => (default_wall, default_wt),
        };
        let (roof, roof_tint) = match b.roof_color {
            Some(rgb) => {
                let mat = if b.kind == BuildingKind::Industrial {
                    MaterialId::Metal
                } else {
                    MaterialId::RoofTile
                };
                // Compensate albedo brightness of RoofTile/Metal slightly so OSM colors stay accurate.
                let lin = srgb_to_linear(rgb);
                (mat, lin.map(|v| (v * 1.45).clamp(0.06, 1.4)))
            }
            None => (default_roof, default_rt),
        };
        Self {
            kind: b.kind,
            wall,
            wall_tint,
            roof,
            roof_tint,
            shutters: colors[pick(rng.unit(), 4)],
        }
    }
}

struct Site<'a> {
    bank: &'a mut MeshBank,
    chunk: (i32, i32),
}

impl Site<'_> {
    fn mesh(&mut self, material: MaterialId) -> &mut MeshData {
        self.bank.mesh("building", material, PhysicsClass::Wall, self.chunk)
    }

    /// Facette dont les UV suivent la plus grande pente (toits) ou l'horizontale.
    fn face(&mut self, material: MaterialId, ps: &[V3], along: V2, c: V3) {
        let tile = material.tile_size();
        let uvs: Vec<V2> = ps
            .iter()
            .map(|p| {
                let d = [p[0] - ps[0][0], p[2] - ps[0][2]];
                let u = d[0] * along[0] + d[1] * along[1];
                let across = d[0] * along[1] - d[1] * along[0];
                [u / tile, -across.hypot(p[1] - ps[0][1]).copysign(p[1] - ps[0][1]) / tile]
            })
            .collect();
        self.mesh(material).push_facet(ps, &uvs, c);
    }
}

/// Retire les bâtiments qui empiètent sur la spéciale ou sur une route.
pub fn usable(relief: &Relief, b: &Building) -> bool {
    let mid = [(b.ring.min[0] + b.ring.max[0]) * 0.5, (b.ring.min[1] + b.ring.max[1]) * 0.5];
    let reach = dist2(b.ring.min, b.ring.max) * 0.5 + 12.0;
    let clear = |path: &crate::path::Path, margin: f32| {
        if !path.may_reach(mid, reach) {
            return true;
        }
        b.ring.edges().all(|(a, c)| {
            let n = (dist2(a, c) / 1.5).ceil() as usize;
            (0..n).all(|k| {
                let t = k as f32 / n as f32;
                let p = [lerp(a[0], c[0], t), lerp(a[1], c[1], t)];
                path.nearest(p, 16.0).is_none_or(|h| h.gap - h.node.half > margin)
            })
        }) && path
            .nearest(mid, reach)
            .is_none_or(|h| b.ring.sdf([h.node.pos[0], h.node.pos[2]]) > 0.0)
    };
    clear(&relief.main, 0.6) && relief.roads.iter().all(|r| clear(r, 0.0))
}

pub fn build(
    list: &[&Building],
    ground: &GroundIndex,
    seed: u64,
    bank: &mut MeshBank,
    colliders: &mut Vec<Collider>,
) {
    for b in list {
        let mut rng = Rng::new(seed ^ (b.id as u64).wrapping_mul(0x5851));
        let style = Style::for_building(b, &mut rng);
        let rect = Rect::fit(&b.ring);
        // Contour dans le sens horaire vu du dessus : l'extérieur est à gauche.
        let mut ring = match &rect {
            Some(r) => {
                let [u, v] = r.half;
                vec![r.at(-u, -v), r.at(u, -v), r.at(u, v), r.at(-u, v)]
            }
            None => b.ring.ring.clone(),
        };
        if b.ring.signed_area() < 0.0 && rect.is_none() {
            ring.reverse();
        }
        let heights: Vec<f32> =
            ring.iter().filter_map(|p| ground.terrain(p[0], p[1])).map(|h| h.height).collect();
        if heights.is_empty() {
            continue;
        }
        let low = heights.iter().copied().fold(f32::MAX, f32::min);
        let high = heights.iter().copied().fold(f32::MIN, f32::max);
        let floor = lerp(low, high, 0.7) + 0.15;
        let span = rect.as_ref().map_or(3.0, |r| r.half[1]);
        let rise = if b.roof == RoofKind::Flat { 0.0 } else { (span * 0.75).clamp(0.8, 5.0) };
        let eaves = (floor + (b.height - rise * 0.8).max(2.6)).max(high + 2.0);
        let mid = [(b.ring.min[0] + b.ring.max[0]) * 0.5, (b.ring.min[1] + b.ring.max[1]) * 0.5];
        let mut site = Site { bank, chunk: chunk_of(mid[0], mid[1]) };

        let n = ring.len();
        for i in 0..n {
            let (a, c) = (ring[i], ring[(i + 1) % n]);
            wall(&mut site, &style, a, c, [low - 0.6, floor, eaves], &mut rng);
            colliders.push(Collider {
                shape: ColliderShape::Capsule { a, b: c, radius: 0.15 },
                y: [low - 0.6, eaves],
                softness: 0.0,
            });
        }
        match (&rect, b.roof) {
            (Some(r), RoofKind::Gabled) => gabled(&mut site, &style, r, eaves, rise),
            (Some(r), RoofKind::Hipped) => hipped(&mut site, &style, r, eaves, rise),
            (_, RoofKind::Flat) => flat(&mut site, &style, &ring, eaves),
            _ => sloped(&mut site, &style, &ring, eaves),
        }
        if let (Some(r), true) =
            (&rect, b.roof != RoofKind::Flat && b.kind == BuildingKind::House && b.height < 12.0)
        {
            let u = r.half[0] * rng.range(-0.55, 0.55);
            let c = r.at(u, r.half[1] * 0.25);
            let top = eaves + rise + 0.55;
            let mesh = site.mesh(MaterialId::DryStone);
            mesh.push_box(
                [c[0] - 0.35, eaves + 0.1, c[1] - 0.35],
                [c[0] + 0.35, top, c[1] + 0.35],
                2.0,
                [0.9; 3],
            );
        }
    }
}

fn at(p: V2, y: f32) -> V3 {
    [p[0], y, p[1]]
}

/// Mur vu de l'extérieur, avec fenêtres et portes ; `y` = pied, plancher, égout.
fn wall(site: &mut Site, style: &Style, a: V2, b: V2, y: [f32; 3], rng: &mut Rng) {
    let len = dist2(a, b);
    if len < 0.1 {
        return;
    }
    let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    let out = [u[1], -u[0]];
    let point =
        |s: f32, h: f32, o: f32| [a[0] + u[0] * s + out[0] * o, h, a[1] + u[1] * s + out[1] * o];
    let mut panel = |material: MaterialId, s: [f32; 2], h: [f32; 2], o: f32, c: V3| {
        let tile = material.tile_size();
        let ps = [
            point(s[1], h[0], o),
            point(s[0], h[0], o),
            point(s[0], h[1], o),
            point(s[1], h[1], o),
        ];
        let uvs = [[s[1], h[0]], [s[0], h[0]], [s[0], h[1]], [s[1], h[1]]]
            .map(|q| [-q[0] / tile, -q[1] / tile]);
        site.mesh(material).push_facet(&ps, &uvs, c);
    };
    // Soubassement en pierre puis façade.
    panel(MaterialId::DryStone, [0.0, len], [y[0], y[1] + 0.35], 0.0, [0.8; 3]);
    panel(style.wall, [0.0, len], [y[1] + 0.35, y[2]], 0.0, style.wall_tint);
    if len < 3.2 {
        return;
    }
    if style.kind == BuildingKind::Garage {
        if len >= 3.4 {
            let s = len * 0.5;
            panel(
                MaterialId::Metal,
                [s - 1.2, s + 1.2],
                [y[1], (y[1] + 2.2).min(y[2] - 0.15)],
                0.03,
                [0.62, 0.64, 0.66],
            );
        }
        return;
    }
    if style.kind == BuildingKind::Industrial {
        if len >= 8.0 && rng.unit() < 0.65 {
            let s = len * 0.5;
            panel(
                MaterialId::Metal,
                [s - 2.0, s + 2.0],
                [y[1], (y[1] + 4.0).min(y[2] - 0.4)],
                0.04,
                [0.28, 0.30, 0.33],
            );
        }
        if y[2] - y[1] > 4.2 {
            let bays = (len / 5.5).floor().max(1.0) as usize;
            for k in 0..bays {
                let s = len * (k as f32 + 0.5) / bays as f32;
                panel(
                    MaterialId::Water,
                    [s - 1.4, s + 1.4],
                    [y[2] - 1.4, y[2] - 0.5],
                    0.03,
                    [0.45, 0.49, 0.54],
                );
            }
        }
        return;
    }
    let bays = ((len - 0.8) / 3.1).floor().max(1.0) as usize;
    let floors = (((y[2] - y[1]) / 2.7).floor() as usize).clamp(1, 12);
    let door = (rng.unit() * bays as f32) as usize;
    let has_door = rng.unit() < 0.6;
    let has_shutters = style.kind == BuildingKind::House;
    for f in 0..floors {
        for k in 0..bays {
            let s = len * (k as f32 + 0.5) / bays as f32;
            let base = y[1] + f as f32 * 2.7;
            if f == 0 && style.kind == BuildingKind::Commercial && base + 2.5 < y[2] {
                panel(
                    MaterialId::Water,
                    [s - 1.15, s + 1.15],
                    [base + 0.15, base + 2.4],
                    0.04,
                    [0.48, 0.54, 0.60],
                );
                continue;
            }
            if f == 0 && has_door && k == door {
                panel(
                    MaterialId::WhitePaint,
                    [s - 0.6, s + 0.6],
                    [base, base + 2.2],
                    0.02,
                    [0.55, 0.53, 0.5],
                );
                panel(
                    MaterialId::WhitePaint,
                    [s - 0.48, s + 0.48],
                    [base, base + 2.08],
                    0.04,
                    style.shutters,
                );
                continue;
            }
            if rng.unit() < 0.18 || base + 2.25 > y[2] {
                continue;
            }
            let h = if style.kind == BuildingKind::Church {
                [base + 0.7, (base + 2.6).min(y[2] - 0.25)]
            } else {
                [base + 0.95, base + 2.15]
            };
            panel(
                MaterialId::WhitePaint,
                [s - 0.58, s + 0.58],
                [h[0] - 0.1, h[1] + 0.1],
                0.02,
                [0.6, 0.58, 0.54],
            );
            panel(MaterialId::Water, [s - 0.45, s + 0.45], h, 0.04, [0.5, 0.52, 0.55]);
            panel(MaterialId::WhitePaint, [s - 0.03, s + 0.03], h, 0.05, [0.9; 3]);
            if has_shutters {
                for side in [-1.0, 1.0] {
                    let (p, q) = (s + side * 0.5, s + side * 1.0);
                    panel(
                        MaterialId::WhitePaint,
                        [p.min(q), p.max(q)],
                        [h[0] - 0.03, h[1] + 0.03],
                        0.06,
                        style.shutters,
                    );
                }
            }
        }
    }
}

/// Pan de toit avec sous-face, pour des débords visibles de partout.
fn slope(site: &mut Site, style: &Style, ps: &[V3], along: V2) {
    site.face(style.roof, ps, along, style.roof_tint);
    let under: Vec<V3> = ps.iter().rev().map(|p| [p[0], p[1] - 0.14, p[2]]).collect();
    site.face(MaterialId::Plaster, &under, along, [0.35, 0.3, 0.24]);
    // Chant de l'égout.
    let (a, b) = (ps[0], ps[1]);
    let edge = [[a[0], a[1] - 0.14, a[2]], [b[0], b[1] - 0.14, b[2]], b, a];
    site.face(MaterialId::WhitePaint, &edge, along, [0.16, 0.13, 0.11]);
}

fn gabled(site: &mut Site, style: &Style, r: &Rect, eaves: f32, rise: f32) {
    let [u, v] = r.half;
    let k = rise / v;
    let (uo, vo, low) = (u + 0.3, v + EAVES, eaves - EAVES * k);
    let ridge = eaves + rise;
    let back = [-r.axis[0], -r.axis[1]];
    // L'axe `v` du rectangle est à droite de l'axe long, vu du dessus.
    let south = [
        at(r.at(-uo, vo), low),
        at(r.at(uo, vo), low),
        at(r.at(uo, 0.0), ridge),
        at(r.at(-uo, 0.0), ridge),
    ];
    let north = [
        at(r.at(uo, -vo), low),
        at(r.at(-uo, -vo), low),
        at(r.at(-uo, 0.0), ridge),
        at(r.at(uo, 0.0), ridge),
    ];
    slope(site, style, &south, r.axis);
    slope(site, style, &north, back);
    for s in [-1.0f32, 1.0] {
        let tri = [
            at(r.at(u * s, v * s), eaves),
            at(r.at(u * s, -v * s), eaves),
            at(r.at(u * s, 0.0), ridge),
        ];
        let along = [-r.axis[1] * -s, r.axis[0] * -s];
        site.face(style.wall, &tri, along, style.wall_tint);
        // Rives du pignon.
        for side in [-1.0f32, 1.0] {
            let (p, q) = (at(r.at(uo * s, vo * side), low), at(r.at(uo * s, 0.0), ridge));
            let down = |p: V3| [p[0], p[1] - 0.18, p[2]];
            let quad =
                if side * s > 0.0 { [down(p), down(q), q, p] } else { [down(q), down(p), p, q] };
            site.face(MaterialId::WhitePaint, &quad, along, [0.16, 0.13, 0.11]);
        }
    }
}

fn hipped(site: &mut Site, style: &Style, r: &Rect, eaves: f32, rise: f32) {
    let [u, v] = r.half;
    let (uo, vo, low) = (u + EAVES, v + EAVES, eaves - EAVES * rise / v);
    let ridge = eaves + rise;
    let end = (u - v).max(0.0);
    let c = [
        at(r.at(-uo, -vo), low),
        at(r.at(uo, -vo), low),
        at(r.at(uo, vo), low),
        at(r.at(-uo, vo), low),
    ];
    let (w, e) = (at(r.at(-end, 0.0), ridge), at(r.at(end, 0.0), ridge));
    let a = r.axis;
    let side = [-a[1], a[0]];
    if end > 0.05 {
        slope(site, style, &[c[3], c[2], e, w], a);
        slope(site, style, &[c[1], c[0], w, e], [-a[0], -a[1]]);
    } else {
        slope(site, style, &[c[3], c[2], e], a);
        slope(site, style, &[c[1], c[0], w], [-a[0], -a[1]]);
    }
    slope(site, style, &[c[2], c[1], e], [-side[0], -side[1]]);
    slope(site, style, &[c[0], c[3], w], side);
}

/// Toit-terrasse ceinturé d'un acrotère.
fn flat(site: &mut Site, style: &Style, ring: &[V2], eaves: f32) {
    let inner = inset(ring, 0.3).unwrap_or_else(|| ring.to_vec());
    cap(site, MaterialId::Gravel, &inner, eaves - 0.05, [0.8; 3]);
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let top = eaves + 0.35;
        let along = [1.0, 0.0];
        let (a, b, c, d) = (ring[i], ring[j], inner[j], inner[i]);
        site.face(
            style.wall,
            &[at(b, eaves), at(a, eaves), at(a, top), at(b, top)],
            along,
            style.wall_tint,
        );
        site.face(
            MaterialId::Plaster,
            &[at(a, top), at(d, top), at(c, top), at(b, top)],
            along,
            [0.6; 3],
        );
        site.face(
            style.wall,
            &[at(d, eaves - 0.05), at(c, eaves - 0.05), at(c, top), at(d, top)],
            along,
            style.wall_tint,
        );
    }
}

/// Repli pour un contour quelconque : pans inclinés puis sommet plat.
fn sloped(site: &mut Site, style: &Style, ring: &[V2], eaves: f32) {
    let fitting = [3.0, 2.2, 1.5, 1.0].into_iter().find_map(|d| inset(ring, d).map(|i| (d, i)));
    let Some((d, inner)) = fitting else { return flat(site, style, ring, eaves) };
    let outer = inset(ring, -EAVES).unwrap_or_else(|| ring.to_vec());
    let (low, top) = (eaves - EAVES * 0.7, eaves + d * 0.7);
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let l = dist2(ring[i], ring[j]).max(1e-3);
        let along = [(ring[i][0] - ring[j][0]) / l, (ring[i][1] - ring[j][1]) / l];
        let quad = [at(outer[j], low), at(outer[i], low), at(inner[i], top), at(inner[j], top)];
        slope(site, style, &quad, along);
    }
    cap(site, style.roof, &inner, top, style.roof_tint);
}

fn cap(site: &mut Site, material: MaterialId, ring: &[V2], y: f32, c: V3) {
    let tile = material.tile_size();
    for [i, j, k] in triangulate(ring) {
        // Anneau horaire vu du dessus : ordre inversé pour regarder le ciel.
        let ps = [k, j, i].map(|q| at(ring[q], y));
        let uvs = [k, j, i].map(|q| [ring[q][0] / tile, ring[q][1] / tile]);
        site.mesh(material).push_facet(&ps, &uvs, c);
    }
}

/// Contour décalé vers l'intérieur ; `None` si le résultat se recoupe.
fn inset(ring: &[V2], d: f32) -> Option<Vec<V2>> {
    let n = ring.len();
    let poly = Polygon::new(ring.iter().copied())?;
    let dir = |a: V2, b: V2| {
        let l = dist2(a, b).max(1e-6);
        [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
    };
    let out: Vec<V2> = (0..n)
        .map(|i| {
            let p = ring[i];
            let (e, f) = (dir(ring[(i + n - 1) % n], p), dir(p, ring[(i + 1) % n]));
            let m = [-(e[1] + f[1]), e[0] + f[0]];
            let k = (1.0 + e[0] * f[0] + e[1] * f[1]).max(0.2);
            [p[0] + m[0] / k * d, p[1] + m[1] / k * d]
        })
        .collect();
    let valid = (0..n).all(|i| {
        let j = (i + 1) % n;
        let (a, b) = (dir(ring[i], ring[j]), dir(out[i], out[j]));
        a[0] * b[0] + a[1] * b[1] > 0.5
            && dist2(out[i], out[j]) > 0.02
            && (d < 0.0 || poly.sdf(out[i]) < -0.8 * d)
    });
    valid.then_some(out)
}
