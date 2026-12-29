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

/// Construit les ponts et murs de soutènement, et réserve leur emprise dans `site`.
pub fn build(site: &mut Site, relief: &Relief, bank: &mut MeshBank, colliders: &mut Vec<Collider>) {
    let crossings = find_crossings(relief);
    for c in &crossings {
        bridge(site, relief, c, bank, colliders);
    }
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
        // Extrémités du parapet.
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
            bank.mesh(
                "bridge_parapet",
                MaterialId::DryStone,
                PhysicsClass::Wall,
                chunk_of(pi[0], pi[2]),
            )
            .push_facet(
                &quad,
                &[[0.0, 0.0], [PARAPET_W / tile, 0.0], [PARAPET_W / tile, 0.5], [0.0, 0.5]],
                [0.92; 3],
            );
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
