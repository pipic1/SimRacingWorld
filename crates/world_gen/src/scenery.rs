//! Mise en scène : public et logistique de la spéciale, puis vie de la vallée
//! (ligne électrique, prés clôturés et troupeaux, petit patrimoine, fleurs).

use crate::flora::Placement;
use crate::geom::{MeshBank, V2, V3, add, chunk_of, dist2, lerp, sub};
use crate::landscape::Climate;
use crate::map::MapData;
use crate::noise::{Rng, hash2, mix};
use crate::path::Node;
use crate::props::{CARS, FANS, FLOWERS, WIRE_HOOKS};
use crate::roadside::{bends, heading};
use crate::site::Site;
use crate::terrain::{Crop, LandCover};
use crate::{Collider, ColliderShape, MaterialId, PhysicsClass};
use std::f32::consts::{PI, TAU};
use track_core::{BuildingKind, SurfaceType};

/// Zones de public au plus, et distance minimale entre deux zones (m).
const MAX_ZONES: usize = 24;
const ZONE_GAP: f32 = 85.0;
/// Pas des poteaux électriques et longueur totale au plus.
const POLE_STEP: f32 = 46.0;
const MAX_POLES: usize = 90;
const MAX_FLOWERS: usize = 3000;

fn plus(p: V2, d: V2, l: f32) -> V2 {
    [p[0] + d[0] * l, p[1] + d[1] * l]
}

/// Direction unitaire vers la chaussée depuis le côté `side`.
fn inward(node: &Node, side: f32) -> V2 {
    [-side * node.right[0], -side * node.right[1]]
}

pub struct Scenery<'a, 'b> {
    pub site: &'a mut Site<'b>,
    pub bank: &'a mut MeshBank,
    pub colliders: &'a mut Vec<Collider>,
    pub items: Vec<Placement>,
    pub town_signs: Vec<crate::TownSign>,
}

impl Scenery<'_, '_> {
    fn edge(&self, node: &Node) -> f32 {
        node.half + self.site.relief.main.section.extra()
    }

    fn beside(&self, node: &Node, lateral: f32) -> V2 {
        let q = node.at(&self.site.relief.main.section, lateral);
        [q[0], q[2]]
    }

    /// Terrain libre à plus de `clear` m de toute chaussée : hauteur et pente.
    fn free(&self, p: V2, clear: f32, margin: f32) -> Option<(f32, f32)> {
        let site = &self.site;
        let gap = site.relief.main.nearest(p, 40.0).map_or(40.0, |h| h.gap - h.node.half);
        if gap < clear
            || site.barrier(p) < margin
            || site.road_outside(p) < 1.0
            || site.building(p) < 0.9
            || site.stream(p) < 0.8
        {
            return None;
        }
        let g = site.ground.terrain(p[0], p[1])?;
        Some((g.height, (1.0 / g.normal[1].max(0.05).powi(2) - 1.0).sqrt()))
    }

    /// Emprise orientée assez plane pour un objet rigide : altitude de pose.
    fn flat(&self, p: V2, yaw: f32, half: V2, clear: f32, tolerance: f32) -> Option<f32> {
        let (s, c) = yaw.sin_cos();
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for (u, v) in [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let (x, z) = (u * half[0], v * half[1]);
            let (y, _) = self.free([p[0] + x * c + z * s, p[1] + z * c - x * s], clear, 0.2)?;
            (lo, hi) = (lo.min(y), hi.max(y));
        }
        (hi - lo < tolerance).then_some((lo + hi) * 0.5 - 0.02)
    }

    fn push(&mut self, model: &'static str, p: V2, y: f32, yaw: f32, scale: f32) {
        self.items.push(Placement { model, pos: [p[0], y, p[1]], yaw, scale });
    }

    /// Pose un objet rigide et réserve son emprise.
    fn set(&mut self, model: &'static str, p: V2, yaw: f32, half: V2, tolerance: f32) -> bool {
        let Some(y) = self.flat(p, yaw, half, 1.2, tolerance) else { return false };
        self.push(model, p, y, yaw, 1.0);
        let (s, c) = yaw.sin_cos();
        // Réservation selon le grand axe.
        let (axis, long, wide) = if half[0] > half[1] {
            ([c, -s], half[0], half[1])
        } else {
            ([s, c], half[1], half[0])
        };
        let reach = (long - wide).max(0.0);
        self.site.block(plus(p, axis, -reach), plus(p, axis, reach), wide * 1.1);
        true
    }

    /// Personne debout : tolère la pente, pas le chevauchement.
    fn stand(&mut self, model: &'static str, p: V2, look: V2, scale: f32, clear: f32) -> bool {
        let Some((y, slope)) = self.free(p, clear, 0.12) else { return false };
        if slope > 0.75 {
            return false;
        }
        self.push(model, p, y - 0.02, heading(look), scale);
        self.site.block(p, p, 0.24);
        true
    }

    fn ribbon(&mut self, a: V3, b: V3, height: f32, steps: usize) {
        let mesh = self.bank.mesh(
            "tape",
            MaterialId::WhitePaint,
            PhysicsClass::Visual,
            chunk_of(a[0], a[2]),
        );
        let at = |t: f32| -> V3 {
            let sag = 0.10 * 4.0 * t * (1.0 - t);
            std::array::from_fn(|k| lerp(a[k], b[k], t) - if k == 1 { sag } else { 0.0 })
        };
        for k in 0..steps {
            let t0 = k as f32 / steps as f32;
            let t1 = (k + 1) as f32 / steps as f32;
            let (p, q) = (at(t0), at(t1));
            let up = [0.0, height, 0.0];
            let c = if k % 2 == 0 { [0.88, 0.04, 0.04] } else { [0.96; 3] };
            let ps = [p, q, add(q, up), add(p, up)];
            // `uv.x` court de 0 à 1 entre deux piquets : `tape.wesl` fixe les extrémités au vent.
            let uvs = [[t0, 0.0], [t1, 0.0], [t1, 1.0], [t0, 1.0]];
            let back_uvs = [[t0, 1.0], [t1, 1.0], [t1, 0.0], [t0, 0.0]];
            mesh.push_facet(&ps, &uvs, c);
            mesh.push_facet(&[ps[3], ps[2], ps[1], ps[0]], &back_uvs, c);
        }
    }

    /// Rubalise sur piquets ; rend les points tendus.
    fn tape(&mut self, nodes: &[Node], lateral: impl Fn(&Node) -> f32) -> Vec<V2> {
        let mut out: Vec<V2> = Vec::new();
        let mut last: Option<(V2, f32)> = None;
        for node in nodes {
            let p = self.beside(node, lateral(node));
            if last.is_some_and(|(q, _)| dist2(p, q) < 2.4) {
                continue;
            }
            let Some((y, slope)) = self.free(p, 1.5, 0.1).filter(|g| g.1 < 0.9) else {
                last = None;
                continue;
            };
            let _ = slope;
            self.push("tape_post", p, y, 0.0, 1.0);
            if let Some((q, z)) = last.filter(|(q, _)| dist2(p, *q) < 5.0) {
                self.ribbon([q[0], z + 0.98, q[1]], [p[0], y + 0.98, p[1]], 0.07, 6);
            }
            out.push(p);
            last = Some((p, y));
        }
        out
    }

    /// Public par petits groupes derrière une ligne ; `depth` = profondeur de la foule.
    fn crowd(
        &mut self,
        nodes: &[Node],
        side: f32,
        offset: impl Fn(&Node) -> f32,
        count: usize,
        rng: &mut Rng,
    ) -> usize {
        let mut placed = 0;
        let (mut k, mut who) = (0, 0);
        while placed < count && k < count {
            k += 1;
            // Répartition régulière le long de la rubalise, presque tous au premier rang.
            let t = (k as f32 - rng.unit()) / count as f32 * 2.0 % 1.0;
            let node = &nodes[((t * nodes.len() as f32) as usize).min(nodes.len() - 1)];
            let group = 1 + (rng.unit() * 2.8) as usize;
            let back = offset(node) + 2.4 * rng.unit().powi(5);
            for g in 0..group {
                let l = side * (self.edge(node) + back + rng.range(0.0, 0.22));
                let along = (g as f32 - group as f32 * 0.5) * 0.62 + rng.range(-0.1, 0.1);
                let p = plus(self.beside(node, l), node.forward, along);
                let turn = rng.range(-0.45, 0.45);
                let d = inward(node, side);
                let look = [d[0] + node.forward[0] * turn, d[1] + node.forward[1] * turn];
                // Jamais deux fois de suite le même personnage.
                who = (who + 1 + (rng.unit() * (FANS.len() - 1) as f32) as usize) % FANS.len();
                let model = FANS[who];
                let child = rng.unit() < 0.12 && model != "fan_h";
                let scale = if child { rng.range(0.62, 0.78) } else { rng.range(0.94, 1.06) };
                // Les chaises pliantes restent au premier rang, sur du plat.
                if model == "fan_h" && self.flat(p, 0.0, [0.3, 0.3], 1.8, 0.12).is_none() {
                    continue;
                }
                placed += self.stand(model, p, look, scale, 1.8) as usize;
            }
        }
        placed
    }

    /// Rangée d'objets face à la route, du nœud `from` vers l'avant ; rend le nombre posé.
    /// `dry` : simple essai.
    fn row(
        &mut self,
        from: usize,
        side: f32,
        offset: f32,
        what: &[(&'static str, V2)],
        dry: bool,
    ) -> usize {
        let nodes = &self.site.relief.main.nodes;
        let (mut i, mut done) = (from, 0);
        for (model, half) in what {
            // Un auvent vaut plusieurs voitures dans le choix de l'emplacement.
            let worth = if *model == "service_awning" { 3 } else { 1 };
            let Some(node) = nodes.get(i) else { break };
            let p = self.beside(node, side * (self.edge(node) + offset + half[1]));
            let yaw = heading(inward(node, side));
            done += if dry {
                self.flat(p, yaw, *half, 1.2, 0.8).is_some() as usize * worth
            } else {
                self.set(model, p, yaw, *half, 0.8) as usize
            };
            let end = node.dist + 2.0 * half[0] + 0.9;
            while nodes.get(i).is_some_and(|n| n.dist < end) {
                i += 1;
            }
        }
        done
    }

    /// Meilleure rangée parmi plusieurs positions ; rien si moins de `least` objets tiennent.
    fn best_row(
        &mut self,
        dist: [f32; 2],
        what: &[(&'static str, V2)],
        least: usize,
    ) -> Option<(usize, f32, f32)> {
        let nodes = &self.site.relief.main.nodes;
        let (mut best, mut next) = ((least.max(1) - 1, None), dist[0]);
        for (i, n) in nodes.iter().enumerate() {
            if n.dist < next || n.dist > dist[1] {
                continue;
            }
            next = n.dist + 7.0;
            for side in [-1.0f32, 1.0] {
                for offset in [4.5, 9.0, 15.0, 22.0] {
                    let count = self.row(i, side, offset, what, true);
                    if count > best.0 {
                        best = (count, Some((i, side, offset)));
                    }
                }
            }
        }
        let (i, side, offset) = best.1?;
        self.row(i, side, offset, what, false);
        Some((i, side, offset))
    }

    /// Public, commissaires, fanions, assistance et voitures garées.
    pub fn rally_life(&mut self, start: f32, finish: f32) {
        let relief = self.site.relief;
        let nodes = &relief.main.nodes;
        let mut rng = Rng::new(mix(relief.project.seed ^ 0x5CE7));
        let index = |d: f32| nodes.partition_point(|n| n.dist < d).min(nodes.len() - 1);

        let mut lines = vec![start];
        if !relief.main.closed {
            lines.push(finish);
        }
        for (k, d) in lines.iter().enumerate() {
            let node = &nodes[index(d + 1.6)];
            let edge = self.edge(node);
            for side in [-1.0f32, 1.0] {
                // Plume tournée le long de la route.
                let yaw = heading(node.forward) + if side > 0.0 { 0.0 } else { PI };
                let p = self.beside(node, side * (edge + 2.6));
                if let Some((y, _)) = self.free(p, 1.0, 0.1) {
                    self.push(if side > 0.0 { "flag_a" } else { "flag_b" }, p, y, yaw, 1.0);
                    self.site.block(p, p, 0.35);
                }
                let marshal = if side > 0.0 { "marshal" } else { "marshal_idle" };
                let near = &nodes[index(d + if k == 0 { -1.8 } else { 5.0 })];
                let p = self.beside(near, side * (edge + 1.5));
                self.stand(marshal, p, inward(near, side), 1.0, 1.0);
            }
            // Bâches le long de la zone, public derrière.
            let zone = [d + if k == 0 { 9.0 } else { -26.0 }, d + if k == 0 { 34.0 } else { -4.0 }];
            for side in [-1.0f32, 1.0] {
                for b in 0..4 {
                    let node = &nodes[index(zone[0] + 8.0 + 3.6 * b as f32)];
                    let p = self.beside(node, side * (self.edge(node) + 1.7));
                    let model = ["banner_a", "banner_b", "banner_c", "banner_a"][(b + k) % 4];
                    let yaw = heading(inward(node, side));
                    if let Some(y) = self.flat(p, yaw, [1.5, 0.1], 1.0, 0.6) {
                        self.push(model, p, y, yaw, 1.0);
                        self.site.block(
                            plus(p, node.forward, -1.2),
                            plus(p, node.forward, 1.2),
                            0.3,
                        );
                    }
                }
                let span = &nodes[index(zone[0])..=index(zone[1])];
                self.crowd(span, side, |_| 2.6, 13, &mut rng);
            }
            let node = &nodes[index(d + if k == 0 { 6.0 } else { 9.0 })];
            for side in [-1.0f32, 1.0] {
                let p = self.beside(node, side * (self.edge(node) + 2.4));
                let back = inward(node, -side);
                if self.stand(
                    "camera_tripod",
                    p,
                    [-node.forward[0] - 0.5 * back[0], -node.forward[1] - 0.5 * back[1]],
                    1.0,
                    1.2,
                ) {
                    self.stand(
                        "photographer",
                        plus(p, node.forward, 0.9),
                        [-node.forward[0], -node.forward[1]],
                        1.0,
                        1.2,
                    );
                    break;
                }
            }
        }

        // Parc d'assistance au voisinage du départ.
        let (van, tent, car) = ([1.15, 2.7], [2.8, 2.2], [0.98, 2.1]);
        let park = [
            ("service_awning", tent),
            ("service_van", van),
            ("service_awning", tent),
            ("service_van", van),
            (CARS[3], car),
            (CARS[1], car),
        ];
        if let Some((i, side, offset)) = self.best_row([start - 40.0, start + 420.0], &park, 3) {
            let zone = &nodes[i..(i + 14).min(nodes.len())];
            self.crowd(zone, side, |_| (offset - 3.0).max(2.4), 5, &mut rng);
        }
        self.best_row(
            [start + 20.0, start + 420.0],
            &[(CARS[0], car), (CARS[2], car), (CARS[1], car), (CARS[3], car)],
            2,
        );

        // Virages et talus visibles : rubalise et spectateurs le long de la spéciale.
        // En mode circuit fermé, les dégagements sont habillés par `circuit_furniture()`.
        if relief.main.closed {
            return;
        }
        let mut last = f32::MIN;
        let mut zones = 0;
        let mut busy = Vec::new();
        let list: Vec<_> = bends(nodes).into_iter().filter(|(_, t)| t.abs() > 1.0 / 55.0).collect();
        for (range, turn) in list {
            let mid = nodes[(range.start + range.end) / 2].dist;
            if mid - last < ZONE_GAP
                || mid < start + 40.0
                || mid > finish - 40.0
                || zones >= MAX_ZONES
            {
                continue;
            }
            let half =
                (nodes[range.end - 1].dist - nodes[range.start].dist).clamp(18.0, 38.0) * 0.5;
            let span = &nodes[index(mid - half)..=index(mid + half)];
            let outer = -turn.signum();
            let score = |s: &Self, side: f32| {
                let open = span.iter().filter(|n| {
                    let p = s.beside(n, side * (s.edge(n) + 3.4));
                    s.free(p, 1.4, 0.15).is_some_and(|(y, slope)| {
                        slope < 0.72 && (-1.8..5.0).contains(&(y - n.pos[1]))
                    })
                });
                open.count() as f32 * if side == outer { 1.3 } else { 1.0 }
            };
            let side = if score(self, outer) >= score(self, -outer) { outer } else { -outer };
            if score(self, side) < 0.25 * span.len() as f32 {
                continue;
            }
            let rail = self.tape(span, |n| side * (n.half + relief.main.section.extra() + 2.5));
            if rail.len() < 3 {
                continue;
            }
            let count = 14 + (rng.unit() * 12.0) as usize;
            self.crowd(span, side, |_| 2.95, count, &mut rng);
            for w in rail.windows(2).filter(|w| dist2(w[0], w[1]) < 5.0) {
                // Clairière : aucun arbre au milieu du public.
                let d = inward(
                    span.iter()
                        .min_by(|a, b| {
                            let f = |n: &Node| dist2([n.pos[0], n.pos[2]], w[0]);
                            f(a).total_cmp(&f(b))
                        })
                        .expect("zone non vide"),
                    side,
                );
                self.site.block(plus(w[0], d, -2.0), plus(w[1], d, -2.0), 1.9);
            }
            let entry = &span[0];
            for s in [side, -side] {
                let p = self.beside(entry, s * (self.edge(entry) + 2.2));
                let back = inward(entry, s);
                let look = [back[0] - entry.forward[0], back[1] - entry.forward[1]];
                if self.stand("marshal", p, look, 1.0, 1.4) {
                    break;
                }
            }
            if zones % 2 == 0 {
                let exit = &span[span.len() - 1];
                let p = self.beside(exit, side * (self.edge(exit) + 2.9));
                let back = inward(exit, side);
                self.stand(
                    "photographer",
                    p,
                    [back[0] - exit.forward[0], back[1] - exit.forward[1]],
                    1.0,
                    1.4,
                );
            }
            if zones % 3 == 0 {
                self.best_row(
                    [mid + half + 15.0, mid + half + 80.0],
                    &[
                        (CARS[zones % 4], car),
                        (CARS[(zones + 1) % 4], car),
                        (CARS[(zones + 2) % 4], car),
                    ],
                    2,
                );
            }
            (last, zones) = (mid, zones + 1);
            busy.push(mid);
        }
        self.balconies([start + 60.0, finish - 60.0], &busy, &mut rng);
    }

    /// Mobilier dédié aux circuits fermés : panneaux de freinage 150/100/50 m et murs de pneus
    /// (`tire_stack`) à l'extérieur des virages serrés.
    pub fn circuit_furniture(&mut self) {
        let relief = self.site.relief;
        if !relief.main.closed {
            return;
        }
        let nodes = &relief.main.nodes;
        if nodes.len() < 12 {
            return;
        }
        let total = nodes.last().map_or(0.0, |n| n.dist);
        let index_wrap = |d: f32| {
            let d = d.rem_euclid(total.max(1.0));
            nodes.partition_point(|n| n.dist < d).min(nodes.len() - 1)
        };
        let mut last_bend_end = -1e6f32;
        for (range, turn) in bends(nodes).into_iter().filter(|(_, t)| t.abs() > 1.0 / 45.0) {
            let entry_dist = nodes[range.start].dist;
            let exit_dist = nodes[range.end - 1].dist;
            let outer = -turn.signum();

            // Panneaux de freinage 150 / 100 / 50 m sur l'approche dégagée, face au pilote.
            let straight = entry_dist - last_bend_end;
            for (board, back) in [("brake_150", 150.0f32), ("brake_100", 100.0), ("brake_50", 50.0)] {
                if straight < back + 20.0 {
                    continue;
                }
                let node = &nodes[index_wrap(entry_dist - back)];
                let p = self.beside(node, outer * (self.edge(node) + 1.45));
                if let Some((y, slope)) = self.free(p, 0.8, 0.15)
                    && slope < 0.75
                {
                    let yaw = heading([-node.forward[0], -node.forward[1]]);
                    self.push(board, p, y, yaw, 1.0);
                    self.site.block(p, p, 0.6);
                }
            }

            // Mur de pneus continu côté extérieur du virage (jusqu'à 16 piles espacées de 1,35 m).
            let span_len = (exit_dist - entry_dist).clamp(8.0, 28.0);
            let count = ((span_len / 1.35).floor() as usize).clamp(4, 16);
            for k in 0..count {
                let d = entry_dist + (k as f32 + 0.5) * (span_len / count as f32);
                let node = &nodes[index_wrap(d)];
                let p = self.beside(node, outer * (self.edge(node) + 1.85));
                if let Some((y, slope)) = self.free(p, 0.9, 0.15)
                    && slope < 0.70
                    && (-1.2..2.0).contains(&(y - node.pos[1]))
                {
                    let yaw = heading(inward(node, outer));
                    self.push("tire_stack", p, y, yaw, 1.0);
                    self.site.block(p, p, 0.75);
                }
            }
            last_bend_end = exit_dist;
        }
    }

    /// Public en surplomb : rubalise et petits groupes en haut des talus, face à la route.
    fn balconies(&mut self, [from, to]: [f32; 2], busy: &[f32], rng: &mut Rng) {
        // Nœuds d'une loge (une trentaine de mètres).
        const WIDE: usize = 15;
        const GAP: f32 = 130.0;
        let relief = self.site.relief;
        let nodes = &relief.main.nodes;
        let crest = |s: &Self, n: &Node, side: f32| {
            let [_, crest, tall] = crate::banks::profile(s.site, n, side)?;
            if !(1.3..7.0).contains(&tall) {
                return None;
            }
            // De la place pour se tenir debout derrière la rubalise.
            let flat = [0.9f32, 1.7, 2.5].iter().all(|d| {
                let p = s.beside(n, side * (s.edge(n) + crest + d));
                s.free(p, 1.5, 0.3).is_some_and(|(y, slope)| slope < 0.68 && y > n.pos[1] + 1.2)
            });
            flat.then_some(crest)
        };
        let mut found: Vec<(f32, usize, f32)> = Vec::new();
        for side in [-1.0f32, 1.0] {
            let open: Vec<bool> = nodes.iter().map(|n| crest(self, n, side).is_some()).collect();
            for (i, w) in open.windows(WIDE).enumerate().step_by(2) {
                let mid = nodes[i + WIDE / 2].dist;
                let share = w.iter().filter(|o| **o).count() as f32 / WIDE as f32;
                if share > 0.6 && (from..to).contains(&mid) {
                    found.push((share + 0.25 * rng.unit(), i, side));
                }
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut taken: Vec<f32> = Vec::new();
        for (_, i, side) in found {
            let mid = nodes[i + WIDE / 2].dist;
            if taken.len() >= MAX_ZONES
                || taken.iter().any(|d| (d - mid).abs() < GAP)
                || busy.iter().any(|d| (d - mid).abs() < 45.0)
            {
                continue;
            }
            taken.push(mid);
            let span = &nodes[i..i + WIDE];
            let rough: Vec<Option<f32>> = span.iter().map(|n| crest(self, n, side)).collect();
            let known = |k: usize| {
                let near = &rough[k.saturating_sub(2)..(k + 3).min(WIDE)];
                near.iter().flatten().copied().reduce(f32::max)
            };
            // Rubalise sans à-coups : la crête la plus en retrait des nœuds voisins.
            let (row, line): (Vec<Node>, Vec<f32>) =
                (0..WIDE).filter_map(|k| Some((span[k], known(k)?))).unzip();
            let extra = relief.main.section.extra();
            let at = |n: &Node| {
                line[row.partition_point(|m| m.dist < n.dist).min(row.len() - 1)]
            };
            let rail = self.tape(&row, |n| side * (n.half + extra + at(n) + 0.75));
            if rail.len() < 3 {
                continue;
            }
            let count = 9 + (rng.unit() * 8.0) as usize;
            self.crowd(&row, side, |n| at(n) + 1.25, count, rng);
            // Les arbres restent, mais derrière eux.
            for w in rail.windows(2).filter(|w| dist2(w[0], w[1]) < 5.0) {
                let d = inward(&row[row.len() / 2], side);
                self.site.block(plus(w[0], d, -0.9), plus(w[1], d, -0.9), 1.0);
            }
        }
    }

    /// Décor habité de la vallée, le long de la spéciale.
    pub fn countryside(&mut self, map: &MapData) {
        self.power_lines(map);
        self.village(map);
        self.bales(&map.cover);
        self.pastures(&map.cover);
        self.landmarks(&map.cover);
        self.wildflowers(&map.cover);
    }

    /// Part boisée en un point, selon la carte ou le climat.
    fn wooded(&self, cover: &LandCover, climate: &Climate, p: V2) -> f32 {
        if cover.forests.iter().any(|f| f.near(p, 0.0) && f.sdf(p) < 0.0) {
            return 1.0;
        }
        self.site.ground.terrain(p[0], p[1]).map_or(1.0, |g| {
            let k = g.normal[1].max(0.05);
            cover.woods(climate, p, g.height, [-g.normal[0] / k, -g.normal[2] / k], 5.0)
        })
    }

    fn power_lines(&mut self, map: &MapData) {
        let relief = self.site.relief;
        // Poteaux de la carte, chaînés de proche en proche.
        let mut left = map.poles.clone();
        let mut runs: Vec<Vec<V2>> = Vec::new();
        while let Some(first) = left.pop() {
            let mut run = vec![first];
            while let Some((k, _)) = left
                .iter()
                .enumerate()
                .map(|(k, p)| (k, dist2(*p, run[run.len() - 1])))
                .filter(|c| c.1 < 95.0)
                .min_by(|a, b| a.1.total_cmp(&b.1))
            {
                run.push(left.swap_remove(k));
            }
            runs.push(run);
        }
        if map.poles.is_empty() {
            // Ligne de vallée : grands alignements qui suivent la route de loin.
            let nodes = &relief.main.nodes;
            let limit = Climate::new(relief.project).timber_line() + 60.0;
            let mut rng = Rng::new(mix(relief.project.seed ^ 0xE1EC));
            let off = if rng.unit() < 0.5 { -22.0 } else { 22.0 };
            let (mut i, mut run) = (0, Vec::new());
            let mut total = 0;
            while i < nodes.len() && total < MAX_POLES {
                let from = [nodes[i].pos[0], nodes[i].pos[2]];
                let far = (i..nodes.len())
                    .find(|j| dist2([nodes[*j].pos[0], nodes[*j].pos[2]], from) > 380.0);
                let Some(j) = far else { break };
                let (a, b) = (self.beside(&nodes[i], off), self.beside(&nodes[j], off));
                let steps = (dist2(a, b) / POLE_STEP).ceil().max(1.0) as usize;
                for k in 0..steps {
                    let t = k as f32 / steps as f32;
                    let p = [lerp(a[0], b[0], t), lerp(a[1], b[1], t)];
                    let d = [(b[0] - a[0]) / dist2(a, b), (b[1] - a[1]) / dist2(a, b)];
                    let spot = [0.0, 5.0, -5.0, 10.0, -10.0]
                        .into_iter()
                        .map(|o| plus(p, d, o))
                        .find(|q| {
                            !map.cover.residential.iter().any(|r| r.near(*q, 6.0) && r.sdf(*q) < 6.0)
                                && self.site.building(*q) > 12.0
                                && self.free(*q, 4.0, 0.4).is_some_and(|(y, _)| y < limit)
                        });
                    match spot {
                        Some(q) => run.push(q),
                        None if !run.is_empty() => runs.push(std::mem::take(&mut run)),
                        None => {}
                    }
                    total += 1;
                }
                i = j;
            }
            runs.push(run);
        }
        for run in runs {
            self.wire_run(&run, map.poles.is_empty());
        }
    }

    fn wire_run(&mut self, run: &[V2], generated: bool) {
        if generated && run.len() < 3 {
            return;
        }
        let mut last: Option<(V2, [V3; 3])> = None;
        for (k, p) in run.iter().enumerate() {
            let (a, b) = (run[k.saturating_sub(1)], run[(k + 1).min(run.len() - 1)]);
            let d = if dist2(a, b) > 0.1 { [b[0] - a[0], b[1] - a[1]] } else { [0.0, -1.0] };
            let yaw = heading(d);
            let Some((y, _)) = self.free(*p, 0.5, if generated { 0.2 } else { -9.0 }) else {
                last = None;
                continue;
            };
            self.push("utility_pole", *p, y, yaw, 1.0);
            self.site.block(*p, *p, 0.45);
            let (s, c) = yaw.sin_cos();
            let hooks = WIRE_HOOKS.map(|h| {
                let z = if h[0] == 0.0 { h[2] } else { -0.12 };
                [p[0] + h[0] * c + z * s, y + h[1], p[1] + z * c - h[0] * s]
            });
            if let Some((q, from)) = last {
                for (a, b) in from.into_iter().zip(hooks) {
                    self.wire(a, b);
                }
                // Tranchée entretenue sous les fils.
                self.site.block(q, *p, 1.6);
            }
            last = Some((*p, hooks));
        }
    }

    /// Fil à section triangulaire, flèche proportionnelle au carré de la portée.
    fn wire(&mut self, a: V3, b: V3) {
        const STEPS: usize = 7;
        let len = dist2([a[0], a[2]], [b[0], b[2]]);
        let sag = 0.00055 * len * len;
        let at = |k: usize| -> V3 {
            let t = k as f32 / STEPS as f32;
            let p: V3 = std::array::from_fn(|i| lerp(a[i], b[i], t));
            [p[0], p[1] - sag * 4.0 * t * (1.0 - t), p[2]]
        };
        for k in 0..STEPS {
            let (p, q) = (at(k), at(k + 1));
            let chunk = chunk_of((p[0] + q[0]) * 0.5, (p[2] + q[2]) * 0.5);
            self.bank
                .mesh("wires", MaterialId::Rubber, PhysicsClass::Visual, chunk)
                .push_cone(p, q, 0.014, 0.014, 3, [0.7; 3]);
        }
    }

    /// Vie de village : panneau d'entrée d'agglomération, lampadaires, boîtes aux lettres,
    /// bacs fleuris, bancs et voitures garées le long des rues et sur les placettes.
    fn village(&mut self, map: &MapData) {
        let relief = self.site.relief;
        if relief.main.closed {
            return;
        }
        let nodes = &relief.main.nodes;
        let cover = &map.cover;
        let homes: Vec<V2> = map
            .buildings
            .iter()
            .filter(|b| !matches!(b.kind, BuildingKind::Industrial | BuildingKind::Garage))
            .map(|b| [(b.ring.min[0] + b.ring.max[0]) * 0.5, (b.ring.min[1] + b.ring.max[1]) * 0.5])
            .collect();
        let all_buildings: Vec<V2> = map
            .buildings
            .iter()
            .map(|b| [(b.ring.min[0] + b.ring.max[0]) * 0.5, (b.ring.min[1] + b.ring.max[1]) * 0.5])
            .collect();

        let in_village = |p: V2| -> bool {
            cover.residential.iter().any(|r| r.near(p, 8.0) && r.sdf(p) < 8.0)
                || all_buildings.iter().filter(|h| dist2(**h, p) < 42.0).count() >= 2
                || homes.iter().any(|h| dist2(*h, p) < 16.0)
        };

        // 1. Boîtes aux lettres au bord extérieur du trottoir devant les maisons.
        let curb_out = crate::road::SIDEWALK + 0.16;
        for (k, home) in homes.iter().enumerate() {
            let Some(hit) = relief.main.nearest(*home, 26.0) else { continue };
            let side = if hit.lateral >= 0.0 { 1.0 } else { -1.0 };
            let node = &nodes[relief
                .main
                .nodes
                .partition_point(|n| n.dist < hit.node.dist)
                .min(nodes.len() - 1)];
            if k % 2 == 0 {
                let p = self.beside(node, side * (node.half + curb_out));
                if let Some((y, _)) = self.free(p, 0.6, 0.25) {
                    self.push("letterbox", p, y, heading(inward(node, side)), 1.0);
                    self.site.block(p, p, 0.35);
                }
            }
        }

        let mut rng = Rng::new(mix(relief.project.seed ^ 0x711A));
        let mut last_lamp = f32::MIN;
        let mut lamp_side = 1.0f32;
        let mut last_prop = f32::MIN;
        let mut last_car = f32::MIN;
        let mut last_sign = f32::MIN;
        let mut need_entry_sign = false;
        let mut need_truck_sign = false;
        let mut was_village = false;
        let mut outside_dist = 150.0f32;
        let mut prev_dist = 0.0f32;

        // Pose un poteau/panneau au bord du trottoir avec tolérance sur les rues secondaires.
        let place_pole = |sc: &mut Self, p: V2, min_road: f32| -> Option<f32> {
            let gap = sc.site.relief.main.nearest(p, 30.0).map_or(30.0, |h| h.gap - h.node.half);
            if gap < 0.45
                || sc.site.road_outside(p) < min_road
                || sc.site.building(p) < 0.5
                || sc.site.stream(p) < 0.5
                || sc.site.barrier(p) < 0.08
            {
                return None;
            }
            let g = sc.site.ground.terrain(p[0], p[1])?;
            let slope = (1.0 / g.normal[1].max(0.05).powi(2) - 1.0).sqrt();
            (slope < 0.75).then_some(g.height)
        };

        let mut current_town: Option<(String, f32)> = None;
        let mut need_exit_sign: Option<(String, f32)> = None;
        let nearest_place = |p: V2| -> String {
            map.places
                .iter()
                .filter_map(|(q, name)| {
                    let d = dist2(*q, p);
                    (d < 1800.0).then_some((d, name.as_str()))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, n)| n.to_uppercase())
                .unwrap_or_else(|| "LE BOURG".to_owned())
        };

        for node in nodes {
            let here = [node.pos[0], node.pos[2]];
            let step = (node.dist - prev_dist).max(0.0);
            prev_dist = node.dist;
            let village = in_village(here);
            if !village {
                if was_village {
                    if let Some((name, entered_at)) = current_town.take()
                        && node.dist - entered_at >= 55.0
                    {
                        need_exit_sign = Some((name, node.dist));
                    }
                }
                if let Some((ref name, left_at)) = need_exit_sign {
                    if node.dist - left_at <= 30.0 {
                        let p = self.beside(node, node.half + curb_out);
                        if let Some(y) = place_pole(self, p, 0.5) {
                            self.town_signs.push(crate::TownSign {
                                pos: [p[0], y, p[1]],
                                yaw: heading(node.forward),
                                name: name.clone(),
                                exit: true,
                            });
                            self.site.block(p, p, 0.55);
                            need_exit_sign = None;
                        }
                    } else {
                        need_exit_sign = None;
                    }
                }
                outside_dist += step;
                was_village = false;
                need_entry_sign = false;
                need_truck_sign = false;
                continue;
            }

            if !was_village {
                was_village = true;
                need_exit_sign = None;
                if outside_dist > 80.0 && node.dist - last_sign > 220.0 {
                    need_entry_sign = true;
                    need_truck_sign = true;
                    current_town = Some((nearest_place(here), node.dist));
                }
                outside_dist = 0.0;
            }

            // 2. Panneau d'entrée d'agglomération (EB10 nommé OSM) puis 19 t.
            if need_entry_sign && node.dist >= 18.0 {
                let p = self.beside(node, node.half + curb_out);
                if let Some(y) = place_pole(self, p, 0.5) {
                    let name = current_town
                        .as_ref()
                        .map(|(n, _)| n.clone())
                        .unwrap_or_else(|| nearest_place(here));
                    self.town_signs.push(crate::TownSign {
                        pos: [p[0], y, p[1]],
                        yaw: heading(node.forward),
                        name,
                        exit: false,
                    });
                    self.site.block(p, p, 0.55);
                    last_sign = node.dist;
                    need_entry_sign = false;
                }
            } else if need_truck_sign && node.dist - last_sign >= 28.0 {
                let p = self.beside(node, node.half + curb_out);
                if let Some(y) = place_pole(self, p, 0.5) {
                    self.push("no_trucks_sign", p, y, heading(node.forward), 1.0);
                    self.site.block(p, p, 0.5);
                    need_truck_sign = false;
                }
            }

            // 3. Lampadaires de village au ras extérieur du trottoir.
            if node.dist - last_lamp >= 24.0 {
                for s in [lamp_side, -lamp_side] {
                    let p = self.beside(node, s * (node.half + curb_out));
                    let mapped_near = map.lamps.iter().any(|l| dist2(*l, p) < 24.0);
                    if !mapped_near
                        && let Some(y) = place_pole(self, p, 0.6)
                    {
                        self.push("street_lamp", p, y, heading(inward(node, s)) + PI, 1.0);
                        self.site.block(p, p, 0.5);
                        (last_lamp, lamp_side) = (node.dist, -s);
                        break;
                    }
                }
            }

            // 4. Coffrets électriques, bacs fleuris, bancs et fontaines au bord du trottoir.
            if node.dist - last_prop >= 24.0 {
                let first = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
                for s in [first, -first] {
                    let roll = rng.unit();
                    let (model, half, off) = if roll < 0.42 {
                        ("utility_box", [0.30, 0.20], node.half + curb_out + 0.14)
                    } else if roll < 0.72 {
                        ("flower_planter", [0.50, 0.26], node.half + curb_out + 0.16)
                    } else if roll < 0.92 {
                        ("bench", [0.88, 0.34], node.half + curb_out + 0.32)
                    } else {
                        ("water_trough", [1.35, 0.48], node.half + curb_out + 0.55)
                    };
                    let p = self.beside(node, s * off);
                    let yaw = heading(inward(node, s));
                    if self.set(model, p, yaw, half, 0.38) {
                        last_prop = node.dist + rng.range(0.0, 14.0);
                        break;
                    }
                }
            }

            // 5. Voitures d'habitants garées parallèlement à la rue sur les bas-côtés plats.
            if node.dist - last_car >= 44.0 {
                let first = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
                for s in [first, -first] {
                    let p = self.beside(node, s * (node.half + curb_out + 1.15));
                    let dir = if rng.unit() < 0.5 {
                        node.forward
                    } else {
                        [-node.forward[0], -node.forward[1]]
                    };
                    let yaw = heading(dir);
                    let car = CARS[(rng.unit() * CARS.len() as f32) as usize % CARS.len()];
                    if self.set(car, p, yaw, [0.95, 2.05], 0.34) {
                        last_car = node.dist + rng.range(12.0, 32.0);
                        break;
                    }
                }
            }
        }

        // 5b. Poteau directionnel vert français uniquement aux grands carrefours de village
        // (espacés >= 220 m, pas à chaque ruelle), bandes blanches stop sur rues secondaires,
        // et voiture garée dans la ruelle latérale.
        let mut junctions: Vec<V2> = Vec::new();
        for side_road in &relief.roads {
            let paved_side = side_road
                .nodes
                .first()
                .is_some_and(|n| n.surface == SurfaceType::Asphalt && n.half >= 1.9);
            for (is_start, end) in [(true, side_road.nodes.first()), (false, side_road.nodes.last())]
            {
                let Some(end) = end else { continue };
                let q = [end.pos[0], end.pos[2]];
                let Some(hit) = relief.main.nearest(q, 10.0) else { continue };
                let center = [hit.node.pos[0], hit.node.pos[2]];
                if !in_village(center) {
                    continue;
                }
                // Bande blanche de stop / cédez-le-passage sur la rue secondaire bitumée.
                if paved_side {
                    let bar_node = if is_start {
                        side_road.nodes.iter().find(|n| dist2([n.pos[0], n.pos[2]], center) > hit.node.half + 1.8)
                    } else {
                        side_road.nodes.iter().rev().find(|n| dist2([n.pos[0], n.pos[2]], center) > hit.node.half + 1.8)
                    };
                    if let Some(bn) = bar_node {
                        let bp = [bn.pos[0], bn.pos[2]];
                        if let Some(g) = self.site.ground.hit(bp[0], bp[1]) {
                            let y = g.height + 0.035;
                            let r = bn.right;
                            let f = bn.forward;
                            let w = (bn.half - 0.25).max(1.0);
                            let t = 0.20;
                            let pt = |u: f32, v: f32| {
                                [bp[0] + r[0] * u + f[0] * v, y, bp[1] + r[1] * u + f[1] * v]
                            };
                            let mesh = self.bank.mesh(
                                "stop_bar",
                                MaterialId::WhitePaint,
                                PhysicsClass::Visual,
                                chunk_of(bp[0], bp[1]),
                            );
                            mesh.push_facet(
                                &[pt(-w, -t), pt(w, -t), pt(w, t), pt(-w, t)],
                                &[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
                                [0.92; 3],
                            );
                        }
                    }
                }
                if !paved_side || junctions.iter().any(|j| dist2(*j, center) < 220.0) {
                    continue;
                }
                // Côté où débouche la rue secondaire.
                let away = side_road
                    .nodes
                    .iter()
                    .find(|n| dist2([n.pos[0], n.pos[2]], center) > 6.0)
                    .map_or(q, |n| [n.pos[0], n.pos[2]]);
                let rel = [away[0] - center[0], away[1] - center[1]];
                let side = if rel[0] * hit.node.right[0] + rel[1] * hit.node.right[1] >= 0.0 {
                    1.0
                } else {
                    -1.0
                };
                for delta in [4.5f32, -4.5, 6.5, -6.5] {
                    let target = (hit.node.dist + delta).clamp(0.0, nodes[nodes.len() - 1].dist);
                    let node = &nodes[relief
                        .main
                        .nodes
                        .partition_point(|n| n.dist < target)
                        .min(nodes.len() - 1)];
                    let p = self.beside(node, side * (node.half + curb_out));
                    if let Some(y) = place_pole(self, p, 0.20) {
                        self.push("direction_sign", p, y, heading(node.forward), 1.0);
                        self.site.block(p, p, 0.55);
                        junctions.push(center);
                        break;
                    }
                }
            }
            // Voiture garée le long d'une ruelle de village visible depuis la rue principale.
            for sn in &side_road.nodes {
                let sp = [sn.pos[0], sn.pos[2]];
                let d_main = relief.main.nearest(sp, 36.0).map_or(99.0, |h| h.gap);
                if !(9.0..=26.0).contains(&d_main) || !in_village(sp) {
                    continue;
                }
                let p = [
                    sn.pos[0] + sn.right[0] * (sn.half + 1.15),
                    sn.pos[2] + sn.right[1] * (sn.half + 1.15),
                ];
                let car = CARS[(rng.unit() * CARS.len() as f32) as usize % CARS.len()];
                if self.set(car, p, heading(sn.forward), [0.95, 2.05], 0.36) {
                    break;
                }
            }
        }

        // 6. Quelques voitures sur les parkings OSM proches du village.
        for poly in &cover.parkings {
            let center = [(poly.min[0] + poly.max[0]) * 0.5, (poly.min[1] + poly.max[1]) * 0.5];
            let Some(hit) = relief.main.nearest(center, 45.0) else { continue };
            let yaw = heading(hit.node.forward);
            let mut placed = 0;
            for k in 0..8 {
                if placed >= 3 {
                    break;
                }
                let p = [
                    lerp(poly.min[0] + 2.5, poly.max[0] - 2.5, rng.unit()),
                    lerp(poly.min[1] + 2.5, poly.max[1] - 2.5, rng.unit()),
                ];
                if poly.sdf(p) > -2.0 {
                    continue;
                }
                let car = CARS[(k + (rng.unit() * 4.0) as usize) % CARS.len()];
                if self.set(car, p, yaw, [0.95, 2.05], 0.35) {
                    placed += 1;
                }
            }
        }
    }

    /// Prés clôturés en bois avec leur troupeau, à flanc de route.
    fn pastures(&mut self, cover: &LandCover) {
        let relief = self.site.relief;
        let climate = Climate::new(relief.project);
        let nodes = &relief.main.nodes;
        let mut rng = Rng::new(mix(relief.project.seed ^ 0xC0E5));
        let mut next = 90.0 + 80.0 * rng.unit();
        for node in nodes {
            if node.dist < next {
                continue;
            }
            next = node.dist + 12.0;
            let first = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
            for side in [first, -first] {
                let half = [rng.range(16.0, 24.0), rng.range(9.0, 14.0)];
                let v = [-inward(node, side)[0], -inward(node, side)[1]];
                let mid = self.beside(node, side * (self.edge(node) + 4.5 + half[1]));
                let at =
                    |a: f32, b: f32| plus(plus(mid, node.forward, a * half[0]), v, b * half[1]);
                let mut grid =
                    (0..42).map(|k| at((k % 7) as f32 / 3.0 - 1.0, (k / 7) as f32 / 2.5 - 1.0));
                let fine = grid.all(|p| {
                    self.free(p, 3.0, 0.5)
                        .is_some_and(|(h, s)| s < 0.42 && h < climate.snow_line - 200.0)
                        && self.wooded(cover, &climate, p) < 0.45
                        && cover.crop(p, 0.0, [0.0; 2]).is_none()
                        && !cover
                            .fields
                            .iter()
                            .chain(&cover.residential)
                            .chain(&cover.parkings)
                            .any(|f| f.near(p, 0.0) && f.sdf(p) < 0.0)
                });
                if !fine {
                    continue;
                }
                let corners = [at(-1.0, -1.0), at(1.0, -1.0), at(1.0, 1.0), at(-1.0, 1.0)];
                for k in 0..4 {
                    self.fence(corners[k], corners[(k + 1) % 4]);
                }
                let height = self.site.ground.terrain(mid[0], mid[1]).map_or(0.0, |g| g.height);
                let flock = rng.unit() < if height > 1500.0 { 0.55 } else { 0.35 };
                let kinds = if flock { ["sheep_a", "sheep_b"] } else { ["cow_a", "cow_b"] };
                let trough = at(rng.range(-0.6, 0.6), -0.80);
                self.set("water_trough", trough, heading(inward(node, side)), [1.4, 0.5], 0.45);
                let count = if flock { 9 } else { 5 } + (rng.unit() * 4.0) as usize;
                let drift = rng.range(0.0, TAU);
                for _ in 0..count {
                    let p = at(rng.range(-0.88, 0.88), rng.range(-0.85, 0.85));
                    let Some((y, _)) = self.free(p, 3.0, 0.2) else { continue };
                    let model = kinds[(rng.unit() < 0.4) as usize];
                    // Un troupeau broute dans le même sens, à peu près.
                    self.push(
                        model,
                        p,
                        y - 0.02,
                        drift + rng.range(-1.1, 1.1),
                        rng.range(0.9, 1.08),
                    );
                    self.site.block(p, p, if flock { 0.5 } else { 1.0 });
                }
                let inner = half[1] * 0.85;
                self.site.block(
                    plus(mid, node.forward, inner - half[0]),
                    plus(mid, node.forward, half[0] - inner),
                    inner,
                );
                next = node.dist + rng.range(280.0, 520.0);
                break;
            }
        }
    }

    /// Bottes de paille rondes laissées dans les chaumes, à la densité vue sur les photos.
    fn bales(&mut self, cover: &LandCover) {
        const STEP: f32 = 15.0;
        const REACH: f32 = 190.0;
        let relief = self.site.relief;
        let seed = relief.project.seed;
        let mut cells = std::collections::BTreeSet::new();
        let r = (REACH / STEP) as i32;
        for p in relief.main.outline(24.0) {
            let (i, j) = ((p[0] / STEP).floor() as i32, (p[1] / STEP).floor() as i32);
            cells.extend((-r..=r).flat_map(|b| (-r..=r).map(move |a| (i + a, j + b))));
        }
        for (i, j) in cells {
            let v = |k: u64| hash2(seed ^ k, i, j);
            // Certains champs sont déjà ramassés.
            let gathered = hash2(seed ^ 0xBA1, i.div_euclid(9), j.div_euclid(9)) < 0.25;
            if gathered || v(0xBA2) > 0.55 {
                continue;
            }
            let p = [
                (i as f32 + 0.1 + 0.8 * v(0xBA3)) * STEP,
                (j as f32 + 0.1 + 0.8 * v(0xBA4)) * STEP,
            ];
            let inside =
                [[0.0, 0.0], [5.0, 0.0], [-5.0, 0.0], [0.0, 5.0], [0.0, -5.0]].iter().all(|d| {
                    let q = [p[0] + d[0], p[1] + d[1]];
                    self.site.ground.terrain(q[0], q[1]).is_some_and(|g| {
                        let up = g.normal[1].max(0.05);
                        let slope = [-g.normal[0] / up, -g.normal[2] / up];
                        cover.crop(q, g.height, slope) == Some(Crop::Stubble)
                            && slope[0].hypot(slope[1]) < 0.2
                    })
                });
            let town = cover.residential.iter().any(|t| t.near(p, 0.0) && t.sdf(p) < 0.0);
            if town || !inside {
                continue;
            }
            let Some((y, _)) = self.free(p, 4.0, 0.6) else { continue };
            // La presse suit les rangs : les bottes s'alignent à peu près.
            let yaw = 0.9 + 0.5 * (v(0xBA5) - 0.5);
            self.push("hay_bale", p, y - 0.03, yaw, 1.05 + 0.15 * v(0xBA6));
            self.site.block(p, p, 1.0);
        }
    }

    /// Clôture de pré : piquets et deux lisses qui suivent le terrain.
    fn fence(&mut self, a: V2, b: V2) {
        let n = (dist2(a, b) / 2.6).ceil().max(1.0) as usize;
        let u = [(b[0] - a[0]) / dist2(a, b), (b[1] - a[1]) / dist2(a, b)];
        let mut last: Option<V3> = None;
        for k in 0..=n {
            let t = k as f32 / n as f32;
            let p = [lerp(a[0], b[0], t), lerp(a[1], b[1], t)];
            let Some(g) = self.site.ground.terrain(p[0], p[1]) else { continue };
            let foot = [p[0], g.height, p[1]];
            let mesh = self.bank.mesh(
                "paddock",
                MaterialId::Bark,
                PhysicsClass::Visual,
                chunk_of(p[0], p[1]),
            );
            let c = [0.74, 0.66, 0.56];
            mesh.push_cone(
                add(foot, [0.0, -0.3, 0.0]),
                add(foot, [0.0, 1.18, 0.0]),
                0.055,
                0.050,
                5,
                c,
            );
            if let Some(from) = last {
                for h in [0.55, 0.98] {
                    // Lisses clouées à l'extérieur des piquets, jamais parfaitement droites.
                    let shift = |p: V3, k: usize| {
                        let wob = 0.035 * ((k * 7) as f32 + h * 9.0).sin();
                        [p[0] - u[1] * 0.07, p[1] + h + wob, p[2] + u[0] * 0.07]
                    };
                    let (p, q) = (shift(from, k), shift(foot, k + 1));
                    let over = [(q[0] - p[0]) * 0.05, (q[1] - p[1]) * 0.05, (q[2] - p[2]) * 0.05];
                    mesh.push_cone(sub(p, over), add(q, over), 0.042, 0.036, 4, [0.86, 0.77, 0.64]);
                }
                self.colliders.push(Collider {
                    shape: ColliderShape::Capsule { a: [from[0], from[2]], b: p, radius: 0.10 },
                    y: [from[1].min(foot[1]) - 0.3, from[1].max(foot[1]) + 1.1],
                    softness: 0.7,
                });
                self.site.block([from[0], from[2]], p, 0.25);
            }
            last = Some(foot);
        }
    }

    /// Petit patrimoine : croix, bancs, piles de bois, chalets d'alpage, éboulis.
    fn landmarks(&mut self, cover: &LandCover) {
        let relief = self.site.relief;
        let climate = Climate::new(relief.project);
        let nodes = &relief.main.nodes;
        let mut rng = Rng::new(mix(relief.project.seed ^ 0x1A4D));
        let (mut next, mut hut) = (110.0, 160.0);
        let mut turn = (rng.unit() * 4.0) as usize;
        for node in nodes {
            if node.dist > hut {
                hut = node.dist + 6.0;
                let side = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
                let p = self.beside(node, side * (self.edge(node) + rng.range(16.0, 75.0)));
                let high = node.pos[1] > 850.0;
                let yaw = heading(inward(node, side)) + rng.range(-0.5, 0.5);
                if high
                    && self.wooded(cover, &climate, p) < 0.5
                    && self.set("alpine_hut", p, yaw, [3.8, 3.0], 1.6)
                {
                    let d = inward(node, side);
                    self.set(
                        "bench",
                        plus(plus(p, d, 4.0), node.forward, 2.2),
                        yaw,
                        [0.9, 0.35],
                        0.4,
                    );
                    self.set(
                        "log_pile",
                        plus(p, node.forward, 6.0),
                        yaw + PI * 0.5,
                        [2.0, 1.1],
                        0.6,
                    );
                    hut = node.dist + rng.range(700.0, 1100.0);
                }
            }
            if node.dist < next {
                continue;
            }
            next = node.dist + 9.0;
            let side = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
            let edge = self.edge(node);
            let toward = heading(inward(node, side));
            let near = self.beside(node, side * (edge + 4.0));
            let dense = self.wooded(cover, &climate, near) > 0.55;
            let done = if dense {
                self.set("log_pile", near, toward, [2.0, 1.1], 1.0)
            } else {
                let p = self.beside(node, side * (edge + 3.0));
                match turn % 3 {
                    0 => self.set("bench", p, toward, [0.9, 0.35], 0.35),
                    1 => self.set("wayside_cross", p, toward, [0.7, 0.7], 0.4),
                    _ => self.set("water_trough", p, toward, [1.4, 0.5], 0.4),
                }
            };
            if done {
                turn += 1;
                next = node.dist + rng.range(130.0, 260.0);
            }
        }
    }

    /// Taches de fleurs d'une même espèce sur les talus et dans les prés.
    fn wildflowers(&mut self, cover: &LandCover) {
        let relief = self.site.relief;
        let climate = Climate::new(relief.project);
        let nodes = &relief.main.nodes;
        let mut rng = Rng::new(mix(relief.project.seed ^ 0xF10E));
        let spacing =
            (relief.main.nodes[nodes.len() - 1].dist / (MAX_FLOWERS as f32 / 14.0)).max(26.0);
        let (mut next, mut count) = (0.0, 0);
        for node in nodes {
            if node.dist < next {
                continue;
            }
            next = node.dist + spacing * rng.range(0.6, 1.4);
            let side = if rng.unit() < 0.5 { -1.0 } else { 1.0 };
            let center =
                self.beside(node, side * (self.edge(node) + 0.8 + 9.0 * rng.unit().powi(2)));
            let in_town = cover.residential.iter().any(|r| r.near(center, 12.0) && r.sdf(center) < 12.0)
                || self.site.building(center) < 26.0;
            if in_town || self.wooded(cover, &climate, center) > 0.6 {
                continue;
            }
            let model = FLOWERS[(rng.unit() * 3.0) as usize % 3];
            for _ in 0..8 + (rng.unit() * 10.0) as usize {
                let (a, r) = (rng.range(0.0, TAU), 3.8 * rng.unit());
                let p = [center[0] + a.cos() * r * 1.4, center[1] + a.sin() * r];
                let Some((y, slope)) = self.free(p, 0.9, 0.05) else { continue };
                let grass = self
                    .site
                    .ground
                    .hit(p[0], p[1])
                    .is_some_and(|g| g.surface == SurfaceType::Grass);
                if grass && slope < 1.0 && y < climate.snow_line - 150.0 && count < MAX_FLOWERS {
                    self.push(model, p, y, rng.range(0.0, TAU), rng.range(0.7, 1.25));
                    count += 1;
                }
            }
        }
    }
}
