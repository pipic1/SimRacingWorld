//! Ouvrages de montagne : ponts en pierre sur les cours d'eau et murs de soutènement.

use crate::geom::{MeshBank, V2, V3, chunk_of, dist2};
use crate::path::Node;
use crate::relief::Relief;
use crate::site::Site;
use crate::{Collider, ColliderShape, MaterialId, PhysicsClass};

const PARAPET_W: f32 = 0.40;
const PARAPET_H: f32 = 0.82;
const WALL_BATTER: f32 = 0.18;

/// Ponts détectés le long de la spéciale : intervalles `(début, fin)` en mètres et niveau d'eau.
pub struct Crossing {
    pub start: f32,
    pub end: f32,
    pub water_y: f32,
}

/// Construit les ponts, buses de fossés et murs de soutènement, et réserve leur emprise dans `site`.
pub fn build(site: &mut Site, relief: &Relief, bank: &mut MeshBank, colliders: &mut Vec<Collider>) {
    let crossings = find_crossings(relief);
    for c in &crossings {
        bridge(site, relief, c, bank, colliders);
    }
    culverts(relief, bank);
    retaining_walls(site, relief, &crossings, bank);
}

fn find_crossings(relief: &Relief) -> Vec<Crossing> {
    let path = &relief.main;
    let mut raw: Vec<Crossing> = Vec::new();
    for node in &path.nodes {
        let p = [node.pos[0], node.pos[2]];
        let mut hit_water = None;
        for s in &relief.streams {
            if !s.may_reach(p, node.half + 12.0) {
                continue;
            }
            if let Some(h) = s.nearest(p, node.half + 4.0)
                && h.outside <= node.half + 1.2
            {
                let span = (h.node.half + 4.5).clamp(5.0, 12.0);
                hit_water = Some((node.dist - span, node.dist + span, h.node.pos[1]));
                break;
            }
        }
        let Some((start, end, water_y)) = hit_water else { continue };
        match raw.last_mut() {
            Some(prev) if start <= prev.end + 18.0 => {
                prev.end = prev.end.max(end);
                prev.water_y = prev.water_y.min(water_y);
            }
            _ => raw.push(Crossing { start, end, water_y }),
        }
    }
    raw
}

fn in_crossing(dist: f32, crossings: &[Crossing], margin: f32) -> bool {
    crossings.iter().any(|c| dist >= c.start - margin && dist <= c.end + margin)
}

/// Parapet en pierre sèche (`Wall`) et culées / tympans avec arche (`Visual`).
fn bridge(
    site: &mut Site,
    relief: &Relief,
    crossing: &Crossing,
    bank: &mut MeshBank,
    colliders: &mut Vec<Collider>,
) {
    let path = &relief.main;
    let sec = path.section;
    let nodes: Vec<&Node> =
        path.nodes.iter().filter(|n| n.dist >= crossing.start && n.dist <= crossing.end).collect();
    if nodes.len() < 2 {
        return;
    }
    let tile = MaterialId::DryStone.tile_size();
    let mid_dist = 0.5 * (crossing.start + crossing.end);
    let half_span = (0.5 * (crossing.end - crossing.start)).max(1.0);

    for side in [-1.0f32, 1.0] {
        let mut along = 0.0;
        let mut prev_cap: Option<V2> = None;
        for w in nodes.windows(2) {
            let (a, b) = (w[0], w[1]);
            let inner = |n: &Node| side * (n.half + sec.extra() + 0.25);
            let outer = |n: &Node| side * (n.half + sec.extra() + 0.25 + PARAPET_W);
            let (ai, bi) = (a.at(&sec, inner(a)), b.at(&sec, inner(b)));
            let (ao, bo) = (a.at(&sec, outer(a)), b.at(&sec, outer(b)));
            let len = dist2([ai[0], ai[2]], [bi[0], bi[2]]);
            if len < 0.05 {
                continue;
            }
            let next = along + len;
            let chunk = chunk_of(ai[0], ai[2]);

            // Parapet de pont (Wall, > 0.25 m hors chaussée).
            let wall = bank.mesh("bridge_parapet", MaterialId::DryStone, PhysicsClass::Wall, chunk);
            let (ait, bit) = ([ai[0], ai[1] + PARAPET_H, ai[2]], [bi[0], bi[1] + PARAPET_H, bi[2]]);
            let (aot, bot) = ([ao[0], ao[1] + PARAPET_H, ao[2]], [bo[0], bo[1] + PARAPET_H, bo[2]]);
            let (aib, bib) = ([ai[0], ai[1] - 0.3, ai[2]], [bi[0], bi[1] - 0.3, bi[2]]);
            let (aob, bob) = ([ao[0], ao[1] - 0.3, ao[2]], [bo[0], bo[1] - 0.3, bo[2]]);
            let uv = |u: f32, y: f32| [u / tile, -y / tile];
            let (inner_q, outer_q, top_q) = if side > 0.0 {
                ([bib, aib, ait, bit], [aob, bob, bot, aot], [ait, aot, bot, bit])
            } else {
                ([aib, bib, bit, ait], [bob, aob, aot, bot], [bit, bot, aot, ait])
            };
            wall.push_facet(
                &inner_q,
                &[uv(along, 0.0), uv(next, 0.0), uv(next, PARAPET_H), uv(along, PARAPET_H)],
                [0.95; 3],
            );
            wall.push_facet(
                &outer_q,
                &[uv(along, 0.0), uv(next, 0.0), uv(next, PARAPET_H), uv(along, PARAPET_H)],
                [0.90; 3],
            );
            wall.push_facet(
                &top_q,
                &[
                    [along / tile, 0.0],
                    [along / tile, PARAPET_W / tile],
                    [next / tile, PARAPET_W / tile],
                    [next / tile, 0.0],
                ],
                [1.04; 3],
            );

            // Collider et réservation pour éviter glissières / arbres sur le pont.
            let ca = [0.5 * (ai[0] + ao[0]), 0.5 * (ai[2] + ao[2])];
            let cb = [0.5 * (bi[0] + bo[0]), 0.5 * (bi[2] + bo[2])];
            colliders.push(Collider {
                shape: ColliderShape::Capsule { a: ca, b: cb, radius: 0.22 },
                y: [ai[1].min(bi[1]) - 0.4, ai[1].max(bi[1]) + PARAPET_H],
                softness: 0.0,
            });
            site.block(ca, cb, 0.9);
            prev_cap = Some(cb);

            // Tympan / culée sous le parapet (Visual), échancré au centre pour l'arche.
            let arch_h = |d: f32| {
                let u = ((d - mid_dist) / (half_span * 0.55)).clamp(-1.0, 1.0);
                if u.abs() >= 1.0 {
                    crossing.water_y - 0.8
                } else {
                    let drop = (ao[1] - 0.5 - crossing.water_y).max(0.4);
                    crossing.water_y + drop * (1.0 - u * u).sqrt() * 0.72
                }
            };
            let (ya, yb) = (arch_h(a.dist).min(ao[1] - 0.25), arch_h(b.dist).min(bo[1] - 0.25));
            let spandrel =
                bank.mesh("bridge_arch", MaterialId::DryStone, PhysicsClass::Visual, chunk);
            let sq = if side > 0.0 {
                [
                    [ao[0], ya, ao[2]],
                    [bo[0], yb, bo[2]],
                    [bo[0], bo[1], bo[2]],
                    [ao[0], ao[1], ao[2]],
                ]
            } else {
                [
                    [bo[0], yb, bo[2]],
                    [ao[0], ya, ao[2]],
                    [ao[0], ao[1], ao[2]],
                    [bo[0], bo[1], bo[2]],
                ]
            };
            spandrel.push_facet(
                &sq,
                &[uv(along, ya), uv(next, yb), uv(next, bo[1]), uv(along, ao[1])],
                [0.84; 3],
            );
            along = next;
        }
        let _ = prev_cap;
        // Extrémités du parapet + bornes / piliers de tête de pont en pierre claire.
        for (idx, flip) in [(0, side > 0.0), (nodes.len() - 1, side < 0.0)] {
            let n = nodes[idx];
            let pi = n.at(&sec, side * (n.half + sec.extra() + 0.25));
            let po = n.at(&sec, side * (n.half + sec.extra() + 0.25 + PARAPET_W));
            let quad = if flip {
                [
                    [pi[0], pi[1] - 0.3, pi[2]],
                    [po[0], po[1] - 0.3, po[2]],
                    [po[0], po[1] + PARAPET_H, po[2]],
                    [pi[0], pi[1] + PARAPET_H, pi[2]],
                ]
            } else {
                [
                    [po[0], po[1] - 0.3, po[2]],
                    [pi[0], pi[1] - 0.3, pi[2]],
                    [pi[0], pi[1] + PARAPET_H, pi[2]],
                    [po[0], po[1] + PARAPET_H, po[2]],
                ]
            };
            let wall = bank.mesh(
                "bridge_parapet",
                MaterialId::DryStone,
                PhysicsClass::Wall,
                chunk_of(pi[0], pi[2]),
            );
            wall.push_facet(
                &quad,
                &[[0.0, 0.0], [PARAPET_W / tile, 0.0], [PARAPET_W / tile, 0.5], [0.0, 0.5]],
                [0.92; 3],
            );
            // Pilier / borne de tête de pont (+14 cm au-dessus du parapet).
            let cx = 0.5 * (pi[0] + po[0]);
            let cz = 0.5 * (pi[2] + po[2]);
            let base_y = pi[1].min(po[1]) - 0.25;
            let top_y = pi[1].max(po[1]) + PARAPET_H + 0.14;
            let r = n.right;
            let f = n.forward;
            let hw = PARAPET_W * 0.56;
            let hd = 0.28;
            let pt = |u: f32, v: f32, y: f32| {
                [cx + r[0] * u + f[0] * v, y, cz + r[1] * u + f[1] * v]
            };
            let c0 = [-hw, -hd];
            let c1 = [hw, -hd];
            let c2 = [hw, hd];
            let c3 = [-hw, hd];
            for (a, b) in [(c0, c1), (c1, c2), (c2, c3), (c3, c0)] {
                wall.push_facet(
                    &[
                        pt(a[0], a[1], base_y),
                        pt(b[0], b[1], base_y),
                        pt(b[0], b[1], top_y),
                        pt(a[0], a[1], top_y),
                    ],
                    &[[0.0, 0.0], [0.3, 0.0], [0.3, 0.6], [0.0, 0.6]],
                    [1.06, 1.04, 1.00],
                );
            }
            wall.push_facet(
                &[
                    pt(c0[0], c0[1], top_y),
                    pt(c3[0], c3[1], top_y),
                    pt(c2[0], c2[1], top_y),
                    pt(c1[0], c1[1], top_y),
                ],
                &[[0.0, 0.0], [0.3, 0.0], [0.3, 0.3], [0.0, 0.3]],
                [1.10, 1.08, 1.03],
            );
        }
    }
}

/// Buses de fossé en béton/pierre sous les entrées de chemins agricoles et pistes secondaires.
fn culverts(relief: &Relief, bank: &mut MeshBank) {
    let sec = relief.main.section;
    if !sec.ditch {
        return;
    }
    let nodes = &relief.main.nodes;
    let mut done: Vec<V2> = Vec::new();
    for side_road in &relief.roads {
        if side_road.nodes.first().is_none_or(|n| n.surface == track_core::SurfaceType::Asphalt) {
            continue;
        }
        for end in [side_road.nodes.first(), side_road.nodes.last()].into_iter().flatten() {
            let q = [end.pos[0], end.pos[2]];
            let Some(hit) = relief.main.nearest(q, 10.0) else { continue };
            let center = [hit.node.pos[0], hit.node.pos[2]];
            if done.iter().any(|p| dist2(*p, center) < 14.0) {
                continue;
            }
            done.push(center);
            let away = side_road
                .nodes
                .iter()
                .find(|n| dist2([n.pos[0], n.pos[2]], center) > 5.0)
                .map_or(q, |n| [n.pos[0], n.pos[2]]);
            let rel = [away[0] - center[0], away[1] - center[1]];
            let side = if rel[0] * hit.node.right[0] + rel[1] * hit.node.right[1] >= 0.0 {
                1.0
            } else {
                -1.0
            };
            let span = (end.half + 1.8).clamp(2.4, 5.5);
            for dir in [-1.0f32, 1.0] {
                let target = (hit.node.dist + dir * span).clamp(0.0, nodes[nodes.len() - 1].dist);
                let n = &nodes[nodes.partition_point(|x| x.dist < target).min(nodes.len() - 1)];
                let lat = side * (n.half + sec.shoulder + 0.95);
                let p = n.at(&sec, lat);
                let f = n.forward;
                let r = n.right;
                let chunk = chunk_of(p[0], p[2]);
                let head =
                    bank.mesh("culvert_head", MaterialId::DryStone, PhysicsClass::Visual, chunk);
                let pt = |u: f32, v: f32, y: f32| {
                    [p[0] + r[0] * u + f[0] * v, p[1] + y, p[2] + r[1] * u + f[1] * v]
                };
                // Muret de tête de buse (béton/pierre gris clair, 0.9 m large × 0.55 m haut).
                let hw = 0.48;
                let t = 0.14;
                let y0 = -0.36;
                let y1 = 0.16;
                let face_v = dir * t;
                let back_v = -dir * t;
                let (fa, fb) = if dir > 0.0 { (-hw, hw) } else { (hw, -hw) };
                head.push_facet(
                    &[pt(fa, face_v, y0), pt(fb, face_v, y0), pt(fb, face_v, y1), pt(fa, face_v, y1)],
                    &[[0.0, 0.0], [0.5, 0.0], [0.5, 0.3], [0.0, 0.3]],
                    [0.78, 0.77, 0.74],
                );
                head.push_facet(
                    &[pt(-hw, back_v, y1), pt(hw, back_v, y1), pt(hw, face_v, y1), pt(-hw, face_v, y1)],
                    &[[0.0, 0.0], [0.5, 0.0], [0.5, 0.15], [0.0, 0.15]],
                    [0.86, 0.85, 0.82],
                );
                // Bouche sombre de la buse (encastrée devant le muret).
                let hole =
                    bank.mesh("culvert_pipe", MaterialId::Asphalt, PhysicsClass::Visual, chunk);
                let hv = dir * (t + 0.02);
                let hr = 0.17;
                let yc = -0.14;
                hole.push_facet(
                    &[
                        pt(fa * 0.38, hv, yc - hr),
                        pt(fb * 0.38, hv, yc - hr),
                        pt(fb * 0.38, hv, yc + hr),
                        pt(fa * 0.38, hv, yc + hr),
                    ],
                    &[[0.0, 0.0], [0.2, 0.0], [0.2, 0.2], [0.0, 0.2]],
                    [0.08, 0.08, 0.09],
                );
            }
        }
    }
}

/// Murs de soutènement en pierre sèche dans les fortes pentes transversales.
fn retaining_walls(site: &Site, relief: &Relief, crossings: &[Crossing], bank: &mut MeshBank) {
    let path = &relief.main;
    let sec = path.section;
    let tile = MaterialId::DryStone.tile_size();

    for side in [-1.0f32, 1.0] {
        let mut run: Vec<(V3, V3)> = Vec::new();
        let flush = |run: &mut Vec<(V3, V3)>, bank: &mut MeshBank| {
            if run.len() >= 3 {
                emit_retaining(run, side, tile, bank);
            }
            run.clear();
        };
        for node in &path.nodes {
            if in_crossing(node.dist, crossings, 1.0) {
                flush(&mut run, bank);
                continue;
            }
            let edge_l = side * (node.half + sec.extra() + 0.15);
            let probe_l = side * (node.half + sec.extra() + 2.8);
            let top = node.at(&sec, edge_l);
            let probe = node.at(&sec, probe_l);
            let outer_y = site.ground.terrain(probe[0], probe[2]).map(|g| g.height);
            let clear = site.road_outside([top[0], top[2]]) > 2.0;
            if let Some(gy) = outer_y
                && clear
                && top[1] - gy > 1.15
            {
                let foot_y = gy - 0.70;
                let h = (top[1] - foot_y).min(12.0);
                let top_p = [top[0], top[1] - 0.12, top[2]];
                let out_x = side * node.right[0] * WALL_BATTER * h;
                let out_z = side * node.right[1] * WALL_BATTER * h;
                let bot_p = [top[0] + out_x, top[1] - h, top[2] + out_z];
                run.push((top_p, bot_p));
            } else {
                flush(&mut run, bank);
            }
        }
        flush(&mut run, bank);
    }
}

fn emit_retaining(run: &[(V3, V3)], side: f32, tile: f32, bank: &mut MeshBank) {
    let mut along = 0.0;
    for w in run.windows(2) {
        let ((ta, ba), (tb, bb)) = (w[0], w[1]);
        let len = dist2([ta[0], ta[2]], [tb[0], tb[2]]);
        if len < 0.05 {
            continue;
        }
        let next = along + len;
        let mesh = bank.mesh(
            "retaining_wall",
            MaterialId::DryStone,
            PhysicsClass::Visual,
            chunk_of(ta[0], ta[2]),
        );
        let uv = |u: f32, y: f32| [u / tile, -y / tile];
        let quad = if side > 0.0 { [ba, bb, tb, ta] } else { [bb, ba, ta, tb] };
        mesh.push_facet(
            &quad,
            &[uv(along, ba[1]), uv(next, bb[1]), uv(next, tb[1]), uv(along, ta[1])],
            [0.86; 3],
        );
        along = next;
    }
}
