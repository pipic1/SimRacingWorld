//! Falaises : là où la roche domine, le talus se redresse en une paroi continue.
//!
//! [`plan`] choisit les tronçons avant le terrassement (`relief.rs` y raidit le déblai), puis
//! [`build`] monte la paroi en assises de grands blocs imbriqués, tous tirés du même modèle
//! (`rocks.rs`).

use crate::banks::Set;
use crate::flora::Placement;
use crate::geom::{Polygon, V2, V3, add, lerp, normalize, scale, smoothstep};
use crate::noise::{Rng, fbm, mix};
use crate::path::{Node, Path};
use crate::relief::Relief;
use crate::rocks::{ROCK, frame, lay, ledge};
use crate::site::Site;
use crate::{Collider, ColliderShape};
use std::f32::consts::TAU;

/// Pas des coupes le long de la route (m).
const STEP: f32 = 0.5;
/// Longueur de la plus courte paroi (m).
const SHORTEST: f32 = 10.0;
/// En deçà, le talus reste de terre et de blocs.
pub const LEAST: f32 = 0.35;

/// Roche dominante le long de la route : bruit lent, propre à chaque côté.
pub fn vein(seed: u64, dist: f32, side: f32) -> f32 {
    fbm(seed ^ 0xC4A6, dist / 47.0, side * 9.0, 0, 2)
}

/// Marque les nœuds bordés d'une falaise, loin des maisons, des autres routes et de l'eau.
pub fn plan(relief: &mut Relief, keep_off: &[&Polygon]) {
    let seed = relief.project.seed;
    let sec = relief.main.section;
    let count = relief.main.nodes.len();
    let length = relief.main.nodes[count - 1].dist;
    let raw: Vec<V2> = relief
        .main
        .nodes
        .iter()
        .map(|n| {
            [-1.0f32, 1.0].map(|side| {
                let rock = smoothstep(0.06, 0.20, vein(seed, n.dist, side));
                // Départ, arrivée et raccord d'un circuit gardent leur relief.
                let ends = smoothstep(60.0, 90.0, n.dist.min(length - n.dist));
                if rock * ends <= 0.0 {
                    return 0.0;
                }
                let q = n.at(&sec, side * (n.half + sec.extra() + 7.0));
                let p = [q[0], q[2]];
                let crossed = |paths: &[Path]| {
                    paths.iter().any(|r| r.may_reach(p, 16.0) && r.nearest(p, 16.0).is_some())
                };
                let taken = keep_off.iter().any(|b| b.near(p, 16.0) && b.sdf(p) < 16.0)
                    || relief.lakes.iter().any(|l| l.polygon.near(p, 16.0))
                    || crossed(&relief.roads)
                    || crossed(&relief.streams);
                if taken { 0.0 } else { rock * ends }
            })
        })
        .collect();
    // Moyenne glissante : une paroi naît et meurt en quelques mètres.
    for (i, n) in relief.main.nodes.iter_mut().enumerate() {
        let around = &raw[i.saturating_sub(3)..(i + 4).min(count)];
        for k in 0..2 {
            n.cliff[k] = around.iter().map(|c| c[k]).sum::<f32>() / around.len() as f32;
        }
    }
}

pub struct Cliffs {
    /// Par côté puis par nœud : pied et crête de la paroi, en mètres depuis l'emprise.
    spans: [Vec<Option<V2>>; 2],
    pub blocks: Vec<Set>,
    /// Touffes accrochées aux vires.
    pub tufts: Vec<Set>,
}

impl Cliffs {
    /// Vrai si une paroi borde le nœud `i`, à gauche (`side` négatif) ou à droite.
    pub fn at(&self, i: usize, side: f32) -> bool {
        self.spans[(side > 0.0) as usize][i].is_some()
    }

    /// Vrai si le point tombe dans l'épaisseur d'une paroi.
    pub fn covers(&self, path: &Path, p: V2) -> bool {
        let Some(hit) = path.nearest(p, 24.0) else { return false };
        let i = path.nodes.partition_point(|n| n.dist < hit.node.dist).min(path.nodes.len() - 1);
        self.spans[(hit.lateral > 0.0) as usize][i]
            .is_some_and(|[foot, crest]| (foot - 0.9..crest + 0.1).contains(&hit.outside))
    }
}

/// Tranche verticale de la paroi : écarts à l'emprise et altitudes du sol, du pied à la crête.
struct Column {
    node: Node,
    line: Vec<V2>,
    tall: f32,
}

fn column(site: &Site, node: &Node, side: f32) -> Option<Column> {
    const FINE: f32 = 0.12;
    let sec = &site.relief.main.section;
    let edge = node.half + sec.extra();
    let mut line: Vec<V2> = (0..110)
        .map_while(|k| {
            let d = 0.3 + FINE * k as f32;
            let q = node.at(sec, side * (edge + d));
            Some([d, site.ground.terrain(q[0], q[2])?.height])
        })
        .collect();
    let rise = |k: usize, over: usize| {
        let far = (k + over).min(line.len() - 1);
        (line[far][1] - line[k][1]) / (FINE * (far - k).max(1) as f32)
    };
    let foot = (0..line.len().saturating_sub(9)).take(24).find(|k| rise(*k, 4) > 0.9)?;
    let crest = (foot + 5..line.len() - 8).find(|k| rise(*k, 8) < 0.8)?;
    let tall = line[crest][1] - line[foot][1];
    line.truncate(crest + 1);
    line.drain(..foot);
    (tall > 1.1).then_some(Column { node: *node, line, tall })
}

impl Column {
    fn length(&self) -> f32 {
        self.line.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum()
    }

    /// Point de la pente à la distance `at` du pied, et direction de la pente.
    fn climb(&self, at: f32) -> (V2, V2) {
        let mut left = at.max(0.0);
        for w in self.line.windows(2) {
            let d = [w[1][0] - w[0][0], w[1][1] - w[0][1]];
            let l = d[0].hypot(d[1]);
            if left <= l {
                let t = left / l;
                return ([lerp(w[0][0], w[1][0], t), lerp(w[0][1], w[1][1], t)], self.slope());
            }
            left -= l;
        }
        (self.line[self.line.len() - 1], self.slope())
    }

    /// Pente d'ensemble : la paroi n'épouse pas chaque bosse du terrain.
    fn slope(&self) -> V2 {
        let (a, b) = (self.line[0], self.line[self.line.len() - 1]);
        let l = (b[0] - a[0]).hypot(b[1] - a[1]).max(1e-3);
        [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
    }
}

/// Monte les parois ; `lush` : densité d'herbe.
pub fn build(site: &Site, lush: f32, colliders: &mut Vec<Collider>) -> Cliffs {
    let path = &site.relief.main;
    let spans = [0, 1].map(|_| vec![None; path.nodes.len()]);
    let mut out = Cliffs { spans, blocks: Vec::new(), tufts: Vec::new() };
    for (which, side) in [-1.0f32, 1.0].into_iter().enumerate() {
        let mut run: Vec<Column> = Vec::new();
        for i in 0..path.segments() {
            let (a, b) = (&path.nodes[i], &path.nodes[path.next(i)]);
            let steps = ((b.dist - a.dist).abs() / STEP).round().clamp(1.0, 40.0) as usize;
            for k in 0..steps {
                let node = Node::mix(a, b, k as f32 / steps as f32);
                let cut = (node.cliff[which] > LEAST).then(|| column(site, &node, side)).flatten();
                match cut {
                    Some(c) => run.push(c),
                    None => wall(site, side, lush, &std::mem::take(&mut run), colliders, &mut out),
                }
            }
        }
        wall(site, side, lush, &run, colliders, &mut out);
    }
    out
}

/// Une paroi d'un seul tenant : de grands blocs par assises décalées, qui se recouvrent d'un bon
/// tiers, puis de plus petits pris dans les joints.
fn wall(
    site: &Site,
    side: f32,
    lush: f32,
    run: &[Column],
    colliders: &mut Vec<Collider>,
    out: &mut Cliffs,
) {
    // Trop court, ce ne serait qu'un bloc isolé : le talus reste de terre.
    if (run.len() as f32) < SHORTEST / STEP {
        return;
    }
    let path = &site.relief.main;
    for c in run {
        let i = path.nodes.partition_point(|n| n.dist < c.node.dist - 1e-3);
        out.spans[(side > 0.0) as usize][i.min(path.nodes.len() - 1)] =
            Some([c.line[0][0], c.line[c.line.len() - 1][0]]);
    }
    let sec = &site.relief.main.section;
    let start = run[0].node.dist;
    let mut rng =
        Rng::new(mix(site.relief.project.seed ^ (start * 8.0) as u64 ^ (side > 0.0) as u64));
    let far = STEP * (run.len() - 1) as f32;
    // Hauteur lissée : ni tour ni créneau quand la crête du terrain saute.
    let raw: Vec<f32> = run.iter().map(Column::length).collect();
    let lengths: Vec<f32> = (0..run.len())
        .map(|i| {
            let around = &raw[i.saturating_sub(7)..(i + 8).min(raw.len())];
            let low = around.iter().copied().fold(f32::MAX, f32::min);
            raw[i].min(lerp(low, around.iter().sum::<f32>() / around.len() as f32, 0.5))
        })
        .collect();
    let index = |s: f32| ((s / STEP).round().max(0.0) as usize).min(run.len() - 1);
    let tallest = lengths.iter().copied().fold(0.0, f32::max);
    // Pendage commun à toute la paroi : ses bancs penchent ensemble.
    let dip = rng.range(-0.12, 0.12);

    // Bloc de côtés `size` au point `s` de la route, à `up` du pied ; `ahead` : saillie.
    let mut put = |s: f32, up: f32, size: V3, ahead: f32, loose: f32, rng: &mut Rng| {
        let c = &run[index(s)];
        let ([away, y], slope) = c.climb(up);
        let r = c.node.right;
        let level = |a: f32, y: f32| [side * r[0] * a, y, side * r[1] * a];
        // Plus droit que la pente : chaque assise laisse une vire au-dessus d'elle.
        let face = normalize(add(level(-slope[1], slope[0]), level(-0.7, 0.0)));
        let sway = rng.range(-loose, loose);
        let along = [c.node.forward[0], 0.0, c.node.forward[1]];
        let face = normalize(add(face, scale(along, sway)));
        let tip = dip + rng.range(-loose, loose);
        let rise = add([0.0, tip.cos(), 0.0], scale(along, tip.sin()));
        let lean = crate::geom::dot(rise, face);
        let axes = frame(normalize(add(rise, scale(face, -lean))), face);
        // La face avant ne déborde jamais sur l'emprise.
        let ahead = ahead.min(away - 0.45);
        let q = c.node.at(sec, side * (c.node.half + sec.extra() + away));
        let at = add([q[0], y, q[2]], scale(axes[2], ahead - 0.5 * size[2]));
        let block = lay(ROCK, at, axes, size, (rng.unit() * 24.0) as u32 % 24);
        out.blocks.push(block);
        block
    };

    let mut base = -0.35;
    while base < tallest {
        let high = rng.range(1.5, 2.5);
        let mut s = rng.range(-1.2, 0.3);
        while s < far + 0.6 {
            let near = s.min(far - s).max(0.0);
            let grown = lerp(0.62, 1.0, smoothstep(0.0, 5.0, near));
            let wide = rng.range(2.3, 4.6) * grown;
            let mid = s + 0.5 * wide;
            s += 0.56 * wide;
            let (tall, length) = (high * grown * rng.range(0.9, 1.2), lengths[index(mid)]);
            if base + 0.25 * tall > length {
                continue;
            }
            // La dernière assise dépasse à peine la crête.
            let up = (base + 0.5 * tall).min(length - 0.40 * tall);
            let size = [wide, tall, rng.range(1.5, 2.3) * grown];
            let bulge = 0.35 * fbm(site.relief.project.seed ^ 0xB6, mid / 7.0, up / 4.0, 0, 2);
            let block = put(mid, up, size, 0.42 + bulge + rng.range(-0.16, 0.16), 0.09, &mut rng);
            if rng.unit() < 0.7 * lush
                && let Some(pos) = ledge(&block, rng.unit())
                // Côté versant, le dessus du bloc est pris dans la terre.
                && site.ground.terrain(pos[0], pos[2]).is_some_and(|g| g.height < pos[1])
            {
                let pos = [pos[0], pos[1] - 0.03, pos[2]];
                let model =
                    ["grass_dry", "grass_b", "grass_c", "fern"][(rng.unit() * 3.5) as usize];
                let (yaw, scale) = (rng.range(0.0, TAU), rng.range(0.6, 1.2));
                let item = Placement { model, pos, yaw, scale };
                out.tufts.push(Set { item, tilt: [0.0; 2], stretch: None });
            }
        }
        base += 0.55 * high;
    }
    let area: f32 = run.iter().map(|c| STEP * c.length()).sum();
    for _ in 0..(0.32 * area) as usize {
        let s = rng.range(0.0, far);
        let length = lengths[index(s)];
        let side = rng.range(0.7, 1.6);
        let size = [side * rng.range(1.0, 1.7), side * rng.range(0.6, 1.0), side];
        let up = rng.range(0.0, (length - 0.4 * size[1]).max(0.1));
        put(s, up, size, rng.range(0.25, 0.62), 0.24, &mut rng);
    }

    for i in (0..run.len()).step_by(4) {
        let at = |j: usize| {
            let c = &run[j.min(run.len() - 1)];
            let away = c.node.half + sec.extra() + c.line[0][0] + 0.7;
            let q = c.node.at(sec, side * away);
            [q[0], q[2]]
        };
        let c = &run[i];
        colliders.push(Collider {
            shape: ColliderShape::Capsule { a: at(i), b: at(i + 4), radius: 0.7 },
            y: [c.line[0][1] - 0.3, c.line[0][1] + c.tall],
            softness: 0.0,
        });
    }
}
