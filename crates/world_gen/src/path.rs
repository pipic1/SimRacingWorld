//! Route en travers : axe échantillonné, profil transversal et recherche des
//! tronçons voisins.

use crate::geom::{V2, V3, dist2, lerp};
use std::collections::HashMap;
use track_core::{Centerline, ShoulderKind, SurfaceType};

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub pos: V3,
    pub forward: V2,
    pub right: V2,
    pub grade: f32,
    pub tan_bank: f32,
    pub half: f32,
    /// Abscisse ; négative ou supérieure à la longueur sur les prolongements.
    pub dist: f32,
    pub surface: SurfaceType,
    /// Profondeur relative du fossé à gauche et à droite (nulle aux carrefours).
    pub ditch: V2,
    /// Part de falaise de chaque côté, voir `cliffs.rs`.
    pub cliff: V2,
}

/// Profil transversal au-delà de la chaussée.
#[derive(Debug, Clone, Copy)]
pub struct Section {
    /// Bombement : chute au bord pour 1 m de demi-largeur.
    pub crown: f32,
    pub shoulder: f32,
    pub ditch: bool,
}

/// Fossé de drainage rural arrondi (~38 cm de profondeur) pour évacuer l'eau en campagne.
const DITCH: [V2; 6] = [
    [0.0, 0.0],
    [0.50, -0.22],
    [0.95, -0.38],
    [1.45, -0.34],
    [2.15, 0.0],
    [2.7, 0.02],
];
/// Noue de drainage naturelle (~18 cm) sur l'accotement herbeux rural : une cuvette ronde.
const SWALE: [V2; 7] = [
    [0.0, 0.0],
    [0.18, -0.02],
    [0.36, -0.10],
    [0.54, -0.18],
    [0.68, -0.16],
    [0.84, -0.07],
    [1.0, 0.0],
];
const SHOULDER_SLOPE: f32 = 0.05;

impl Section {
    pub fn new(kind: ShoulderKind, width: f32) -> Self {
        let shoulder = if kind == ShoulderKind::None { 0.0 } else { width.max(0.0) };
        // Bombé central de ~3 à 4 cm selon la largeur de la chaussée.
        Self { crown: 0.014, shoulder, ditch: kind == ShoulderKind::Ditch }
    }

    /// Écarts au bord de chaussée des lignes de cassure, dans l'ordre.
    pub fn stations(&self) -> Vec<f32> {
        let mut v = vec![0.0];
        if self.shoulder > 0.0 {
            if self.ditch {
                v.push(self.shoulder);
            } else {
                v.extend(SWALE[1..].iter().map(|p| self.shoulder * p[0]));
            }
        }
        if self.ditch {
            v.extend(DITCH[1..].iter().map(|p| self.shoulder + p[0]));
        }
        v
    }

    /// Largeur aménagée au-delà de la chaussée.
    pub fn extra(&self) -> f32 {
        self.shoulder + if self.ditch { DITCH[DITCH.len() - 1][0] } else { 0.0 }
    }

    /// Accotement creusé d'un léger fossé (voir `SWALE`).
    pub fn swale(&self) -> bool {
        !self.ditch && self.shoulder >= 0.35
    }

    fn ditch_depth(&self, o: f32) -> f32 {
        if o <= 0.0 {
            return 0.0;
        }
        if !self.ditch {
            if !self.swale() || o >= self.shoulder {
                return 0.0;
            }
            let t = (o / self.shoulder).clamp(0.0, 1.0);
            return SWALE
                .windows(2)
                .find(|w| t <= w[1][0])
                .map_or(0.0, |w| lerp(w[0][1], w[1][1], (t - w[0][0]) / (w[1][0] - w[0][0])));
        }
        let o = o - self.shoulder;
        if o <= 0.0 {
            return 0.0;
        }
        DITCH
            .windows(2)
            .find(|w| o <= w[1][0])
            .map_or(DITCH[DITCH.len() - 1][1], |w| {
                lerp(w[0][1], w[1][1], (o - w[0][0]) / (w[1][0] - w[0][0]))
            })
    }
}

impl Node {
    /// Écart d'altitude avec l'axe à `l` mètres (positif à droite).
    pub fn drop(&self, sec: &Section, l: f32) -> f32 {
        let a = l.abs().min(self.half);
        let o = l.abs() - a;
        -l * self.tan_bank - sec.crown * a * a / self.half - SHOULDER_SLOPE * o
            + sec.ditch_depth(o) * self.ditch[(l > 0.0) as usize]
    }

    pub fn at(&self, sec: &Section, l: f32) -> V3 {
        [
            self.pos[0] + self.right[0] * l,
            self.pos[1] + self.drop(sec, l),
            self.pos[2] + self.right[1] * l,
        ]
    }

    /// Normale de la surface aménagée.
    pub fn normal(&self, sec: &Section, l: f32) -> V3 {
        let s = (self.drop(sec, l + 0.05) - self.drop(sec, l - 0.05)) / 0.1;
        crate::geom::normalize([
            -(self.right[0] * s + self.forward[0] * self.grade),
            1.0,
            -(self.right[1] * s + self.forward[1] * self.grade),
        ])
    }

    pub fn mix(a: &Self, b: &Self, t: f32) -> Self {
        let m2 = |u: V2, v: V2| {
            let w = [lerp(u[0], v[0], t), lerp(u[1], v[1], t)];
            let l = w[0].hypot(w[1]).max(1e-6);
            [w[0] / l, w[1] / l]
        };
        Self {
            pos: std::array::from_fn(|k| lerp(a.pos[k], b.pos[k], t)),
            forward: m2(a.forward, b.forward),
            right: m2(a.right, b.right),
            grade: lerp(a.grade, b.grade, t),
            tan_bank: lerp(a.tan_bank, b.tan_bank, t),
            half: lerp(a.half, b.half, t),
            dist: lerp(a.dist, b.dist, t),
            surface: a.surface,
            ditch: std::array::from_fn(|k| lerp(a.ditch[k], b.ditch[k], t)),
            cliff: std::array::from_fn(|k| lerp(a.cliff[k], b.cliff[k], t)),
        }
    }
}

/// Point le plus proche sur un tronçon.
#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub node: Node,
    /// Écart latéral signé, borné à l'emprise en bout de route.
    pub lateral: f32,
    /// Distance horizontale à l'axe.
    pub gap: f32,
    /// Distance hors de l'emprise aménagée ; négative à l'intérieur.
    pub outside: f32,
}

#[derive(Debug, Clone)]
pub struct Path {
    pub nodes: Vec<Node>,
    pub closed: bool,
    pub section: Section,
    min: V2,
    max: V2,
    bins: HashMap<(i32, i32), Vec<u32>>,
}

const BIN: f32 = 16.0;
/// Longueur des dégagements au départ et à l'arrivée d'une spéciale ouverte.
pub const RUN_OFF: f32 = 40.0;

impl Path {
    pub fn new(nodes: Vec<Node>, closed: bool, section: Section) -> Self {
        let bound = |k: usize, pick: fn(f32, f32) -> f32, start: f32| {
            nodes.iter().map(|n| n.pos[k]).fold(start, pick)
        };
        let min = [bound(0, f32::min, f32::MAX), bound(2, f32::min, f32::MAX)];
        let max = [bound(0, f32::max, f32::MIN), bound(2, f32::max, f32::MIN)];
        let mut p = Self { nodes, closed, section, min, max, bins: HashMap::new() };
        for i in 0..p.segments() {
            let c = p.nodes[i].pos;
            p.bins.entry(bin(c[0], c[2])).or_default().push(i as u32);
        }
        p
    }

    /// Axe principal, prolongé en ligne droite aux deux bouts s'il est ouvert.
    pub fn main(line: &Centerline, section: Section) -> Self {
        let mut nodes: Vec<Node> = line
            .samples
            .iter()
            .map(|s| Node {
                pos: s.pos,
                forward: s.forward,
                right: s.right,
                grade: s.grade,
                tan_bank: s.banking.tan(),
                half: s.width * 0.5,
                dist: s.distance,
                surface: s.surface,
                ditch: [1.0; 2],
                cliff: [0.0; 2],
            })
            .collect();
        if !line.closed {
            let clear = nodes[0].half + section.extra() + 6.0;
            let run = |from: Node, sign: f32| -> Vec<Node> {
                let mut out = Vec::new();
                let mut cur = from;
                for i in 1..=(RUN_OFF / line.step) as usize {
                    let k = i as f32 * line.step;
                    cur.grade = from.grade * (1.0 - k / RUN_OFF);
                    cur.tan_bank = from.tan_bank * (1.0 - k / RUN_OFF).powi(2);
                    cur.pos[0] += sign * from.forward[0] * line.step;
                    cur.pos[2] += sign * from.forward[1] * line.step;
                    cur.pos[1] += sign * cur.grade * line.step;
                    cur.dist = from.dist + sign * k;
                    // Ne jamais prolonger à travers un autre tronçon.
                    let hit = line.nearest(cur.pos[0], cur.pos[2], clear);
                    if hit.is_some_and(|n| (n.distance - from.dist).abs() > clear * 1.5) {
                        break;
                    }
                    out.push(cur);
                }
                out
            };
            let mut head = run(nodes[0], -1.0);
            let tail = run(nodes[nodes.len() - 1], 1.0);
            head.reverse();
            head.append(&mut nodes);
            head.extend(tail);
            nodes = head;
        }
        Self::new(nodes, line.closed, section)
    }

    pub fn segments(&self) -> usize {
        if self.closed { self.nodes.len() } else { self.nodes.len() - 1 }
    }

    pub fn next(&self, i: usize) -> usize {
        (i + 1) % self.nodes.len()
    }

    fn project(&self, i: usize, p: V2) -> Hit {
        let (a, b) = (&self.nodes[i], &self.nodes[self.next(i)]);
        let d = [b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]];
        let len = d[0].hypot(d[1]).max(1e-6);
        let e = [p[0] - a.pos[0], p[1] - a.pos[2]];
        let raw = (e[0] * d[0] + e[1] * d[1]) / len;
        let across = (d[0] * e[1] - d[1] * e[0]) / len;
        let t = (raw / len).clamp(0.0, 1.0);
        let gap = across.hypot(raw - t * len);
        let node = Node::mix(a, b, t);
        let edge = node.half + self.section.extra();
        let over = if self.closed {
            0.0
        } else if i == 0 && raw < 0.0 {
            -raw
        } else if i + 1 == self.segments() && raw > len {
            raw - len
        } else {
            0.0
        };
        let (lateral, outside) = if over > 0.0 {
            (across.clamp(-edge, edge), over.hypot((across.abs() - edge).max(0.0)))
        } else {
            (gap.copysign(across), gap - edge)
        };
        Hit { node, lateral, gap, outside }
    }

    fn for_each_near(&self, p: V2, reach: f32, mut f: impl FnMut(usize)) {
        let r = ((reach + 4.0) / BIN).ceil() as i32;
        let (cx, cz) = bin(p[0], p[1]);
        for z in cz - r..=cz + r {
            for x in cx - r..=cx + r {
                self.bins.get(&(x, z)).into_iter().flatten().for_each(|i| f(*i as usize));
            }
        }
    }

    /// Test rapide sur la boîte englobante.
    pub fn may_reach(&self, p: V2, reach: f32) -> bool {
        (0..2).all(|k| p[k] >= self.min[k] - reach && p[k] <= self.max[k] + reach)
    }

    pub fn nearest(&self, p: V2, reach: f32) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        self.for_each_near(p, reach, |i| {
            let h = self.project(i, p);
            if h.gap <= reach && best.is_none_or(|b| h.gap < b.gap) {
                best = Some(h);
            }
        });
        best
    }

    /// Distance approchée au nœud le plus proche, à toute portée.
    pub fn nearest_node(&self, p: V2) -> f32 {
        let step = (self.nodes.len() / 64).max(1);
        let d = |n: &Node| dist2(p, [n.pos[0], n.pos[2]]);
        self.nodes.iter().step_by(step).map(d).fold(f32::MAX, f32::min)
    }

    /// Un point par tronçon voisin (minimum local de la distance le long de l'axe) :
    /// deux brins d'un lacet donnent deux résultats.
    pub fn branches(&self, p: V2, reach: f32, scratch: &mut Vec<(u32, f32)>, out: &mut Vec<Hit>) {
        out.clear();
        scratch.clear();
        self.for_each_near(p, reach, |i| {
            let (a, b) = (self.nodes[i].pos, self.nodes[self.next(i)].pos);
            let gap = crate::geom::seg_dist(p, [a[0], a[2]], [b[0], b[2]]).0;
            scratch.push((i as u32, gap));
        });
        scratch.sort_unstable_by_key(|s| s.0);
        let n = scratch.len();
        let count = self.segments() as u32;
        for k in 0..n {
            let (i, gap) = scratch[k];
            if gap > reach {
                continue;
            }
            let prev = scratch[(k + n - 1) % n];
            let next = scratch[(k + 1) % n];
            let linked = |a: u32, b: u32| a + 1 == b || (self.closed && (a + 1) % count == b);
            let falls = n == 1 || !linked(prev.0, i) || gap <= prev.1;
            let rises = n == 1 || !linked(i, next.0) || gap < next.1;
            if falls && rises {
                out.push(self.project(i as usize, p));
            }
        }
    }

    /// Points de l'axe espacés d'environ `spacing` mètres.
    pub fn outline(&self, spacing: f32) -> Vec<V2> {
        let mut out: Vec<V2> = Vec::new();
        for n in &self.nodes {
            let p = [n.pos[0], n.pos[2]];
            if out.last().is_none_or(|q| dist2(*q, p) >= spacing) {
                out.push(p);
            }
        }
        if let Some(n) = self.nodes.last() {
            out.push([n.pos[0], n.pos[2]]);
        }
        out
    }
}

fn bin(x: f32, z: f32) -> (i32, i32) {
    ((x / BIN).floor() as i32, (z / BIN).floor() as i32)
}
