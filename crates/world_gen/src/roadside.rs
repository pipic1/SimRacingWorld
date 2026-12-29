//! Mobilier de spéciale : chevrons et barrières des virages serrés, cônes du départ.

use crate::flora::Placement;
use crate::path::Node;
use crate::site::Site;
use std::f32::consts::PI;
use std::ops::Range;

/// Rayon sous lequel un virage reçoit des chevrons, puis des barrières (m).
const TIGHT: f32 = 45.0;
const HAIRPIN: f32 = 20.0;
/// Longueur d'un module de barrière.
pub const BARRIER: f32 = 1.2;

/// Emprise réservée dans `site` : la végétation générée ensuite l'évite.
pub fn furniture(site: &mut Site, start: f32, finish: f32) -> Vec<Placement> {
    let nodes = &site.relief.main.nodes;
    let mut out = Vec::new();
    for (bend, turn) in bends(nodes) {
        let side = -turn.signum();
        if turn.abs() > 1.0 / HAIRPIN {
            barriers(site, &nodes[bend.clone()], side, &mut out);
        }
        let model = if turn > 0.0 { "chevron_right" } else { "chevron_left" };
        let mut last = f32::MIN;
        for node in &nodes[bend] {
            if node.dist - last < 9.0 {
                continue;
            }
            // Derrière la glissière ou les barrières, face au pilote qui arrive.
            let yaw = heading(node.forward) + PI;
            let edge = node.half + site.relief.main.section.extra();
            if [1.9, 2.6].iter().any(|o| put(site, node, side * (edge + o), model, yaw, &mut out)) {
                last = node.dist;
            }
        }
    }
    for k in 0..4 {
        let d = start - 3.0 - 2.5 * k as f32;
        let Some(node) = nodes.iter().find(|n| n.dist >= d) else { continue };
        let l = node.half + 0.35;
        for side in [-1.0, 1.0] {
            put(site, node, side * l, "cone", heading(node.forward), &mut out);
        }
    }
    // Zones de chronométrage (départ et arrivée en spéciale ouverte), dégagées de l'arche.
    let lines = if site.relief.main.closed {
        vec![start + 3.2]
    } else {
        vec![start + 3.2, (finish - 3.2).max(start + 10.0)]
    };
    for d in lines {
        let Some(node) = nodes.iter().find(|n| n.dist >= d) else { continue };
        let edge = node.half + site.relief.main.section.extra();
        for side in [-1.0f32, 1.0] {
            let yaw = heading(node.forward) + if side > 0.0 { -PI * 0.5 } else { PI * 0.5 };
            put(site, node, side * (edge + 0.95), "time_board", yaw, &mut out);
        }
        // Tente commissaires sur le premier côté suffisamment plat.
        for side in [-1.0f32, 1.0] {
            if let Some(tent_node) = nodes.iter().find(|n| n.dist >= d + 2.8)
                && put_tent(
                    site,
                    tent_node,
                    side * (edge + 3.0),
                    heading(tent_node.forward),
                    &mut out,
                )
            {
                break;
            }
        }
    }
    // Barrières de public le long de la zone de départ.
    for k in 0..3 {
        let d = start + 10.0 + k as f32 * 2.2;
        let Some(node) = nodes.iter().find(|n| n.dist >= d) else { continue };
        let edge = node.half + site.relief.main.section.extra();
        let yaw = heading(node.forward) + PI * 0.5;
        for side in [-1.0f32, 1.0] {
            put(site, node, side * (edge + 1.4), "crowd_barrier", yaw, &mut out);
        }
    }
    out
}

/// Pose le mobilier urbain réellement cartographié dans OSM (lampadaires, feux,
/// panneaux stop, abribus, poteaux), en décalant hors chaussée les nœuds posés sur l'axe.
pub fn mapped_furniture(site: &mut Site, map: &crate::map::MapData) -> Vec<Placement> {
    let mut out = Vec::new();
    let mut place = |pts: &[[f32; 2]], model: &'static str, push_off: bool| {
        for &raw in pts {
            let near_main = site.relief.main.nearest(raw, 28.0);
            let (mut p, yaw) = if let Some(h) = near_main {
                let mut q = raw;
                if push_off && h.gap <= h.node.half + 0.5 {
                    let sign = if h.lateral >= 0.0 { 1.0 } else { -1.0 };
                    let lat = sign * (h.node.half + site.relief.main.section.extra() + 0.65);
                    let pos = h.node.at(&site.relief.main.section, lat);
                    q = [pos[0], pos[2]];
                }
                (q, heading(h.node.forward) + if h.lateral >= 0.0 { PI } else { 0.0 })
            } else {
                let side = site
                    .relief
                    .roads
                    .iter()
                    .filter(|r| r.may_reach(raw, 24.0))
                    .filter_map(|r| r.nearest(raw, 24.0))
                    .min_by(|a, b| a.gap.total_cmp(&b.gap));
                match side {
                    Some(h) => {
                        let mut q = raw;
                        if push_off && h.gap <= h.node.half + 0.5 {
                            let sign = if h.lateral >= 0.0 { 1.0 } else { -1.0 };
                            let lat = sign * (h.node.half + 0.65);
                            let pos = h.node.at(
                                &crate::path::Section { crown: 0.0, shoulder: 0.0, ditch: false },
                                lat,
                            );
                            q = [pos[0], pos[2]];
                        }
                        (q, heading(h.node.forward))
                    }
                    None => (raw, 0.0),
                }
            };
            if site.building(p) < 0.35 || site.stream(p) < 0.3 {
                continue;
            }
            // Évite de poser un lampadaire ou abribus en plein milieu de la chaussée principale.
            if let Some(h) = site.relief.main.nearest(p, 12.0)
                && h.gap <= h.node.half + 0.25
            {
                let sign = if h.lateral >= 0.0 { 1.0 } else { -1.0 };
                let lat = sign * (h.node.half + site.relief.main.section.extra() + 0.8);
                let pos = h.node.at(&site.relief.main.section, lat);
                p = [pos[0], pos[2]];
            }
            let Some(g) = site.ground.hit(p[0], p[1]) else { continue };
            out.push(Placement { model, pos: [p[0], g.height, p[1]], yaw, scale: 1.0 });
            site.block(p, p, 0.45);
        }
    };
    place(&map.lamps, "street_lamp", true);
    place(&map.signals, "traffic_signal", true);
    place(&map.stops, "stop_sign", true);
    place(&map.bus_stops, "bus_stop", true);
    place(&map.poles, "utility_pole", false);
    out
}

fn put_tent(
    site: &mut Site,
    node: &Node,
    lateral: f32,
    yaw: f32,
    out: &mut Vec<Placement>,
) -> bool {
    let sec = &site.relief.main.section;
    let q = node.at(sec, lateral);
    let p = [q[0], q[2]];
    let Some(item) = free(site, p, 0.4, "marshal_tent", yaw) else { return false };
    // Vérifie la planéité des 4 coins (tente 2,6 × 2,6 m).
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for (dx, dz) in [(-1.2, -1.2), (1.2, -1.2), (1.2, 1.2), (-1.2, 1.2)] {
        let Some(h) = site.ground.hit(p[0] + dx, p[1] + dz) else { return false };
        lo = lo.min(h.height);
        hi = hi.max(h.height);
    }
    if hi - lo > 0.65 {
        return false;
    }
    site.block([p[0] - 1.3, p[1] - 1.3], [p[0] + 1.3, p[1] + 1.3], 0.8);
    out.push(item);
    true
}

fn heading(forward: [f32; 2]) -> f32 {
    -forward[0].atan2(-forward[1])
}

/// Virages serrés du tracé avec leur courbure la plus forte, positive à droite.
fn bends(nodes: &[Node]) -> Vec<(Range<usize>, f32)> {
    let turn = |i: usize| {
        let (a, b) = (&nodes[i.saturating_sub(3)], &nodes[(i + 3).min(nodes.len() - 1)]);
        let (f, g) = (a.forward, b.forward);
        let angle = (f[0] * g[1] - f[1] * g[0]).atan2(f[0] * g[0] + f[1] * g[1]);
        angle / (b.dist - a.dist).abs().max(1.0)
    };
    let mut out: Vec<(Range<usize>, f32)> = Vec::new();
    for i in 0..nodes.len() {
        let t = turn(i);
        if t.abs() < 1.0 / TIGHT {
            continue;
        }
        match out.last_mut() {
            Some((r, peak)) if r.end == i && *peak * t > 0.0 => {
                r.end = i + 1;
                *peak = if t.abs() > peak.abs() { t } else { *peak };
            }
            _ => out.push((i..i + 1, t)),
        }
    }
    // Une simple cassure du tracé n'est pas un virage.
    out.retain(|(r, _)| nodes[r.end - 1].dist - nodes[r.start].dist > 5.0);
    out
}

/// Rangée continue de modules rouges et blancs, fermée par des bottes de paille.
fn barriers(site: &mut Site, bend: &[Node], side: f32, out: &mut Vec<Placement>) {
    let sec = site.relief.main.section;
    let offset = |n: &Node| side * (n.half + sec.extra() + 1.0);
    let mut last: Option<[f32; 2]> = None;
    let mut count = 0;
    for w in bend.windows(2) {
        // Pas fin : les modules se suivent malgré l'écart entre nœuds sur l'extérieur.
        for k in 0..8 {
            let t = k as f32 / 8.0;
            let (p, q) = (w[0].at(&sec, offset(&w[0])), w[1].at(&sec, offset(&w[1])));
            let at = [p[0] + (q[0] - p[0]) * t, p[2] + (q[2] - p[2]) * t];
            if last.is_some_and(|l| crate::geom::dist2(l, at) < BARRIER) {
                continue;
            }
            let model = if count % 2 == 0 { "barrier_red" } else { "barrier_white" };
            let yaw = heading([q[0] - p[0], q[2] - p[2]]) + PI * 0.5;
            if let Some(item) = free(site, at, 0.1, model, yaw) {
                out.push(item);
                count += 1;
            }
            last = Some(at);
        }
    }
    // Réservation en fin de rangée : les modules voisins ne s'excluent pas.
    let first = out.len() - count;
    let row: Vec<_> = out[first..].iter().map(|p| [p.pos[0], p.pos[2]]).collect();
    row.iter().for_each(|p| site.block(*p, *p, BARRIER * 0.5));
    if count > 0 {
        for n in [&bend[0], &bend[bend.len() - 1]] {
            put(site, n, offset(n) + side * 0.9, "hay_bale", heading(n.forward), out);
        }
    }
}

fn put(
    site: &mut Site,
    node: &Node,
    lateral: f32,
    model: &'static str,
    yaw: f32,
    out: &mut Vec<Placement>,
) -> bool {
    let q = node.at(&site.relief.main.section, lateral);
    let p = [q[0], q[2]];
    let Some(item) = free(site, p, 0.25, model, yaw) else { return false };
    site.block(p, p, 0.7);
    out.push(item);
    true
}

/// Refuse tout point sur une chaussée, une route secondaire, un bâtiment ou l'eau.
fn free(site: &Site, p: [f32; 2], margin: f32, model: &'static str, yaw: f32) -> Option<Placement> {
    let hit = site.relief.main.nearest(p, 40.0)?;
    let clear = hit.gap - hit.node.half > 0.3
        && site.road_outside(p) > 1.0
        && site.building(p) > 1.0
        && site.stream(p) > 0.5
        && site.barrier(p) > margin;
    let y = site.ground.hit(p[0], p[1]).filter(|_| clear)?.height;
    Some(Placement { model, pos: [p[0], y, p[1]], yaw, scale: 1.0 })
}
