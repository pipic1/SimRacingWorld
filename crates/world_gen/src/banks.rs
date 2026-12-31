//! Talus entaillés : masses rocheuses prises dans la terre, éboulis à leur pied, crête herbue.
//!
//! La roche n'est pas semée au hasard. Un bruit lent le long de la route décide où elle
//! affleure ; là, les gros blocs se serrent d'abord les uns contre les autres, des moyens
//! puis des petits comblent les joints, tous enfoncés et couchés selon la pente. Ailleurs, le
//! talus reste de terre, avec quelques pierres affleurantes.

use crate::cliffs::{Cliffs, vein};
use crate::flora::Placement;
use crate::geom::{V2, V3, add, lerp, normalize, scale, smoothstep};
use crate::noise::{Rng, fbm, mix};
use crate::path::Node;
use crate::rocks::{self, ROCK, STONE};
use crate::site::Site;
use std::collections::HashMap;
use std::f32::consts::TAU;

/// Objet posé, et l'inclinaison qui le couche dans la pente (rad, autour de X puis de Z).
#[derive(Debug, Clone, Copy)]
pub struct Set {
    pub item: Placement,
    pub tilt: V2,
    /// Étirement exact ; à défaut, tiré de la position comme pour toute plante.
    pub stretch: Option<V3>,
}

/// En deçà, un bloc est une pierre sans collision, au modèle plus simple.
const SMALL: f32 = 0.42;
/// Blocs et pierres au plus, sur l'ensemble de la spéciale.
const MAX_BLOCKS: f32 = 26_000.0;

/// Coupe d'un talus au droit d'un nœud de la route.
struct Cut {
    node: usize,
    side: f32,
    /// Distances du pied et de la crête au bord de l'emprise, et dénivelé (m).
    foot: f32,
    run: f32,
    tall: f32,
    /// Part de roche : négative pour un talus de terre.
    rock: f32,
    /// Paroi continue : ni blocs ni touffes dans sa pente.
    cliff: bool,
}

/// Centre et rayon d'un bloc.
type Ball = ([f32; 3], f32);

/// Blocs déjà posés, par cases.
#[derive(Default)]
struct Packed(HashMap<(i32, i32), Vec<Ball>>);

impl Packed {
    const BIN: f32 = 2.0;

    fn key(p: [f32; 3]) -> (i32, i32) {
        ((p[0] / Self::BIN).floor() as i32, (p[2] / Self::BIN).floor() as i32)
    }

    fn add(&mut self, p: [f32; 3], r: f32) {
        self.0.entry(Self::key(p)).or_default().push((p, r));
    }

    /// Vrai si un bloc plus gros touche presque le cercle de rayon `r`.
    fn joined(&self, p: [f32; 3], r: f32) -> bool {
        let (x, z) = Self::key(p);
        (z - 2..=z + 2).any(|z| {
            (x - 2..=x + 2).any(|x| {
                self.0.get(&(x, z)).into_iter().flatten().any(|(q, s)| {
                    let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
                    *s > 1.2 * r
                        && d.iter().map(|v| v * v).sum::<f32>().sqrt() < 0.62 * (r + s) + 0.05
                })
            })
        })
    }

    /// Vrai si un cercle de rayon `r` reste à `share` fois la somme des rayons de tout bloc.
    fn free(&self, p: [f32; 3], r: f32, share: f32) -> bool {
        let (x, z) = Self::key(p);
        (z - 2..=z + 2).all(|z| {
            (x - 2..=x + 2).all(|x| {
                self.0.get(&(x, z)).into_iter().flatten().all(|(q, s)| {
                    let d = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
                    d.iter().map(|v| v * v).sum::<f32>().sqrt() >= share * (r + s)
                })
            })
        })
    }
}

/// Talus montant au droit d'un nœud : distances du pied et de la crête à l'emprise, dénivelé.
pub fn profile(site: &Site, n: &Node, side: f32) -> Option<[f32; 3]> {
    let sec = &site.relief.main.section;
    let edge = n.half + sec.extra();
    let probe = |away: f32| {
        let q = n.at(sec, side * (edge + away));
        site.ground.terrain(q[0], q[2]).filter(|g| g.height > n.pos[1] + 0.15)
    };
    let heights: Vec<Option<f32>> = (0..28)
        .map(|k| probe(0.5 + 0.5 * k as f32))
        .map(|g| g.filter(|g| g.normal[1] < 0.87).map(|g| g.height))
        .collect();
    let first = heights.iter().position(Option::is_some).filter(|k| *k <= 14)?;
    let steep: Vec<f32> = heights[first..].iter().map_while(|h| *h).collect();
    let tall = steep[steep.len() - 1] - steep[0];
    let foot = 0.5 + 0.5 * first as f32;
    (tall >= 0.7).then_some([foot, foot + 0.5 * steep.len() as f32, tall])
}

fn cuts(site: &Site, cliffs: &Cliffs) -> Vec<Cut> {
    let path = &site.relief.main;
    let seed = site.relief.project.seed;
    let mut out = Vec::new();
    for (node, n) in path.nodes.iter().enumerate().take(path.segments()) {
        for side in [-1.0f32, 1.0] {
            let Some([foot, crest, tall]) = profile(site, n, side) else { continue };
            let run = crest - foot;
            let along = vein(seed, n.dist, side);
            // Une paroi haute et raide est plus souvent rocheuse.
            let bias = 0.02 + 0.04 * (tall - 2.0).clamp(-1.0, 4.0) + 0.2 * (tall / run - 0.8);
            out.push(Cut {
                node,
                side,
                foot,
                run,
                tall,
                // Même la paroi la plus rocheuse garde ses coulées de terre.
                rock: (0.9 * along + bias).min(0.14),
                cliff: cliffs.at(node, side),
            });
        }
    }
    out
}

/// Garnit les talus. `lush` : densité d'herbe, nulle dans un pays nu.
pub fn dress(site: &Site, cliffs: &Cliffs, lush: f32) -> Vec<Set> {
    let path = &site.relief.main;
    let seed = site.relief.project.seed;
    let cuts = cuts(site, cliffs);
    let mut rng = Rng::new(mix(seed ^ 0xBA9C));
    let mut packed = Packed::default();
    let mut out = Vec::new();
    // Une longue spéciale s'éclaircit partout pareil, au lieu de finir nue.
    let area: f32 = cuts.iter().map(|c| 2.0 * c.run).sum();
    let thin = (MAX_BLOCKS / (4.4 * area).max(1.0)).min(1.0);

    // Emplacement tiré dans la coupe, et masse rocheuse à cet endroit.
    let spot = |cut: &Cut, rng: &mut Rng, low: f32, high: f32| {
        let node = &path.nodes[cut.node];
        let edge = node.half + path.section.extra();
        let up = low + (high - low) * rng.unit();
        let (away, along) = (cut.foot + up * cut.run, rng.range(0.0, 2.0));
        let q = node.at(&path.section, cut.side * (edge + away));
        let p = [q[0] + node.forward[0] * along, q[2] + node.forward[1] * along];
        let mass = cut.rock + 1.15 * fbm(seed ^ 0x57A7, p[0] / 4.6, p[1] / 4.6, 0, 2)
            - 0.30 * smoothstep(0.70, 1.05, up);
        (p, mass, up)
    };
    // Place libre pour un objet de rayon `r` : chaussées, bâtiments, eau et barrières.
    let clear = |p: V2, r: f32, margin: f32| {
        path.nearest(p, 40.0).is_none_or(|h| h.outside > r + margin)
            && site.road_outside(p) > r + margin
            && site.building(p) > r + 0.4
            && site.stream(p) > 0.5 * r + 0.1
            && site.barrier(p) > (0.8 * r).min(1.2)
    };
    // Un bloc couché dans la pente, enfoncé d'autant plus qu'il est gros.
    let bed = |p: V2, r: f32, sunk: f32, rng: &mut Rng| {
        let g = site.ground.terrain(p[0], p[1])?;
        let n = g.normal;
        let jitter = [rng.range(-0.13, 0.13), 0.0, rng.range(-0.13, 0.13)];
        let up = normalize(add([0.62 * n[0], lerp(1.0, n[1], 0.62), 0.62 * n[2]], jitter));
        // La face la plus franche regarde vers l'aval ; petites pierres tournées au hasard.
        let flat = n[0].hypot(n[2]) < 0.15 || r < SMALL;
        let yaw = if flat { rng.range(0.0, TAU) } else { n[0].atan2(n[2]) + rng.range(-0.5, 0.5) };
        let size = [rng.range(1.6, 2.4), rng.range(1.1, 1.8), rng.range(1.5, 2.1)].map(|s| s * r);
        let at = [p[0], g.height, p[1]];
        let mid = add(at, scale(n, 0.24 * size[1] - sunk * r));
        let model = if r < SMALL { STONE } else { ROCK };
        let turn = (rng.unit() * 24.0) as u32 % 24;
        Some((rocks::lay(model, mid, rocks::frame(up, rocks::heading(yaw)), size, turn), at))
    };

    // Du plus gros au plus petit : masse exigée, rayons, tirages par m², enfoncement et écart.
    for (need, sizes, tries, sunk, tight) in [
        (0.16, [0.80, 1.35], 4.0, 0.13, 0.36),
        (0.06, [0.42, 0.75], 6.0, 0.10, 0.36),
        (0.00, [0.20, 0.42], 5.0, 0.10, 0.50),
        (-0.05, [0.07, 0.17], 5.0, 0.08, 0.62),
    ] {
        for cut in cuts.iter().filter(|c| !c.cliff) {
            for _ in 0..(tries * 2.0 * cut.run * thin + rng.unit()) as usize {
                let (p, mass, _) = spot(cut, &mut rng, -0.04, 1.0);
                let draw = rng.unit();
                // Hors des masses, de rares pierres affleurent encore dans la terre.
                let tiny = sizes[1] < 0.2;
                if mass < need && !(tiny && draw < 0.06) {
                    continue;
                }
                let r = (sizes[0] + (sizes[1] - sizes[0]) * draw * draw).min(0.62 * cut.tall);
                if r < 0.9 * sizes[0] || !clear(p, r, 0.35) {
                    continue;
                }
                let Some((set, at)) = bed(p, r, sunk, &mut rng) else { continue };
                // Un bloc moyen ne traîne jamais seul : il prolonge un plus gros.
                let loner = sizes[0] < 0.8 && !tiny && !packed.joined(at, r);
                if loner || !packed.free(at, r, tight) {
                    continue;
                }
                packed.add(at, r);
                out.push(set);
            }
        }
    }

    // Éboulis : au pied de la roche seulement, de plus en plus fin vers la route.
    for cut in cuts.iter().filter(|c| c.cliff || c.rock > -0.02) {
        let node = &path.nodes[cut.node];
        let edge = node.half + path.section.extra();
        let much = if cut.cliff { 0.45 } else { smoothstep(-0.02, 0.30, cut.rock) } * thin;
        for _ in 0..(11.0 * much + rng.unit()) as usize {
            let back = rng.unit().powf(1.6);
            let away = cut.foot + 0.35 - 1.5 * back;
            let along = rng.range(0.0, 2.0);
            let q = node.at(&path.section, cut.side * (edge + away));
            let p = [q[0] + node.forward[0] * along, q[2] + node.forward[1] * along];
            let r = 0.035 + (0.24 * (1.0 - 0.7 * back)) * rng.unit().powi(3);
            if !clear(p, r, 0.12) {
                continue;
            }
            let Some((set, at)) = bed(p, r, 0.12, &mut rng) else { continue };
            if packed.free(at, r, 0.7) {
                packed.add(at, r);
                out.push(set);
            }
        }
    }

    // Herbes : rares dans la roche, accrochées aux joints, retombantes sur la crête.
    let thin = thin.max(0.35) * lush;
    for cut in &cuts {
        let slope = if cut.cliff { 0.0 } else { 10.0 };
        for _ in 0..(slope * 2.0 * cut.run * thin + rng.unit()) as usize {
            let (p, mass, up) = spot(cut, &mut rng, 0.0, 1.0);
            let tuft = fbm(seed ^ 0x97A5, p[0] / 2.6, p[1] / 2.6, 0, 2);
            let share =
                0.42 + 1.1 * tuft + 0.40 * smoothstep(0.5, 1.0, up) - 0.35 * mass.clamp(0.0, 0.35);
            if rng.unit() > share {
                continue;
            }
            let model = match rng.unit() {
                v if v < 0.30 => "grass_c",
                v if v < 0.55 => "grass_b",
                v if v < 0.80 => "grass_dry",
                v if v < 0.92 => "grass_d",
                _ => "fern",
            };
            let scale = rng.range(0.6, 1.35);
            out.extend(sprout(site, &packed, &clear, p, model, scale, &mut rng));
        }
        for _ in 0..(18.0 * thin + rng.unit()) as usize {
            let (p, _, _) = spot(cut, &mut rng, 1.0 - 0.6 / cut.run, 1.0 + 1.5 / cut.run);
            let model = if rng.unit() < 0.7 { "grass_c" } else { "grass_b" };
            let scale = rng.range(0.9, 1.7);
            out.extend(sprout(site, &packed, &clear, p, model, scale, &mut rng));
        }
        // Arbrisseaux de crête, et quelques-uns pris dans la pente.
        let crest = cut.cliff || rng.unit() < 0.7;
        if rng.unit() < 0.8 * thin {
            let (low, high) = if crest { (0.95, 1.0 + 1.6 / cut.run) } else { (0.35, 0.9) };
            let (p, mass, _) = spot(cut, &mut rng, low, high);
            if (crest || mass < 0.0) && clear(p, 0.7, 0.8) {
                let model = ["bush_a", "bush_b", "bush_b"][(rng.unit() * 3.0) as usize % 3];
                let scale = crate::flora::growth(seed, p) * if crest { 0.85 } else { 0.55 };
                out.extend(sprout(site, &packed, &clear, p, model, scale, &mut rng));
            }
        }
    }
    out
}

fn sprout(
    site: &Site,
    packed: &Packed,
    clear: &impl Fn(V2, f32, f32) -> bool,
    p: V2,
    model: &'static str,
    scale: f32,
    rng: &mut Rng,
) -> Option<Set> {
    let g = site.ground.terrain(p[0], p[1])?;
    if !clear(p, 0.0, 0.2) || !packed.free([p[0], g.height, p[1]], 0.0, 0.52) {
        return None;
    }
    let pos = [p[0], g.height - 0.03, p[1]];
    // L'herbe part un peu dans le sens de la pente, puis retombe.
    let tilt = [0.35 * g.normal[2].atan2(g.normal[1]), -0.35 * g.normal[0].asin()];
    let item = Placement { model, pos, yaw: rng.range(0.0, TAU), scale };
    Some(Set { item, tilt, stretch: None })
}

/// Retire les petites plantes prises sous un bloc.
pub fn uncover(items: &mut Vec<Placement>, set: &[Set]) {
    let mut packed = Packed::default();
    for s in set.iter().filter(|s| s.item.model == ROCK) {
        packed.add(s.item.pos, s.item.scale);
    }
    let small = ["grass", "fern", "flower", "bush", "stone", "rock"];
    items.retain(|p| !small.iter().any(|k| p.model.starts_with(k)) || packed.free(p.pos, 0.0, 0.7));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medium_rocks_need_a_bigger_neighbour() {
        let mut packed = Packed::default();
        packed.add([0.0, 0.0, 0.0], 1.5);
        assert!(packed.joined([1.2, 0.0, 0.0], 0.7));
        assert!(!packed.joined([3.0, 0.0, 0.0], 0.7), "trop loin");
        assert!(!packed.joined([0.5, 0.0, 0.0], 1.4), "pas plus gros");
        assert!(!packed.free([0.5, 0.0, 0.0], 0.7, 0.36));
        assert!(packed.free([1.2, 0.0, 0.0], 0.7, 0.36));
    }

    #[test]
    fn plants_under_a_block_go() {
        let at = |model, x: f32| Placement { model, pos: [x, 0.0, 0.0], yaw: 0.0, scale: 1.0 };
        let block = Set { item: at(ROCK, 0.0), tilt: [0.0; 2], stretch: None };
        let mut items = vec![at("grass_b", 0.4), at("grass_b", 4.0), at("spruce_a", 0.4)];
        uncover(&mut items, &[block]);
        assert_eq!(items.iter().map(|p| p.model).collect::<Vec<_>>(), ["grass_b", "spruce_a"]);
    }
}
