//! Racines mises à nu par l'entaille de la route : celles des arbres de la crête courent dans
//! la pente, un chevelu plus fin pend sous la motte d'herbe.

use crate::cliffs::Cliffs;
use crate::flora::Placement;
use crate::geom::{MeshBank, V2, V3, chunk_of, lerp, smoothstep};
use crate::noise::{Rng, fbm, hash2, mix};
use crate::site::Site;
use crate::{MaterialId, PhysicsClass};

const TREES: [&str; 9] =
    ["spruce", "fir", "larch", "pine", "oak", "beech", "maple", "birch", "ash"];
/// Racines au plus, toutes tailles confondues.
const MAX: usize = 9_000;

struct Grower<'a, 'b> {
    site: &'a Site<'b>,
    bank: MeshBank,
    rng: Rng,
    left: usize,
    cliffs: &'a Cliffs,
}

impl Grower<'_, '_> {
    /// Racine qui part de `p` vers `heading` et suit le sol, de plus en plus fine.
    fn grow(&mut self, p: V2, heading: f32, length: f32, thick: f32, sides: u32) {
        // Dans une paroi, les blocs la cacheraient.
        if self.left == 0 || self.cliffs.covers(&self.site.relief.main, p) {
            return;
        }
        self.left -= 1;
        let step = (length / 14.0).clamp(0.10, 0.24);
        let steps = (length / step) as usize;
        let (mut at, mut angle) = (p, heading);
        let mut line: Vec<(V3, f32)> = Vec::with_capacity(steps + 1);
        for k in 0..=steps {
            let t = k as f32 / steps as f32;
            let Some(g) = self.site.ground.terrain(at[0], at[1]) else { break };
            // Le pied de la pente et la route restent nets.
            if self.site.main_outside(at) < 0.9 || self.site.road_outside(at) < 0.9 {
                break;
            }
            let r = thick * lerp(1.0, 0.18, t.powf(0.8));
            // Tantôt affleurante, tantôt décollée de la terre qui s'en est allée.
            let lift = 0.5 * r + 0.05 * (0.5 + fbm(77, at[0] * 1.7, at[1] * 1.7, 0, 1)).max(0.0);
            let sunk = 0.12 * smoothstep(0.88, 1.0, t) + 0.06 * smoothstep(0.08, 0.0, t);
            let n = g.normal;
            let d = lift - sunk;
            line.push(([at[0] + n[0] * d, g.height + n[1] * d, at[1] + n[2] * d], r));
            // La pente l'attire ; elle serpente.
            let down = n[2].atan2(n[0]);
            let steep = n[0].hypot(n[2]);
            let gap = (down - angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            angle += 0.30 * steep * gap + self.rng.range(-0.38, 0.38);
            let ahead = step * n[1].max(0.25);
            at = [at[0] + angle.cos() * ahead, at[1] + angle.sin() * ahead];
        }
        if line.len() < 3 {
            return;
        }
        let shade = self.rng.range(0.75, 1.15);
        let tint = [1.75 * shade, 1.45 * shade, 1.15 * shade];
        let chunk = chunk_of(line[0].0[0], line[0].0[2]);
        let mesh = self.bank.mesh("roots", MaterialId::Bark, PhysicsClass::Visual, chunk);
        for w in line.windows(2) {
            mesh.push_cone(w[0].0, w[1].0, w[0].1, w[1].1, sides, tint);
        }
    }
}

/// Racines des arbres `items` plantés en haut d'un talus, et chevelu des crêtes boisées.
pub fn build(site: &Site, items: &[Placement], cliffs: &Cliffs) -> MeshBank {
    let path = &site.relief.main;
    let rng = Rng::new(mix(site.relief.project.seed ^ 0x2007));
    let mut g = Grower { site, bank: MeshBank::default(), rng, left: MAX, cliffs };
    let mut crests: Vec<V2> = Vec::new();
    for tree in items {
        let kind = tree.model.split('_').next().unwrap_or("");
        if !TREES.contains(&kind) || tree.model.ends_with("_young") {
            continue;
        }
        let p = [tree.pos[0], tree.pos[2]];
        let Some(hit) = path.nearest(p, 24.0).filter(|h| h.outside < 17.0) else { continue };
        let side = hit.lateral.signum();
        let to_road = [-side * hit.node.right[0], -side * hit.node.right[1]];
        // Une rupture de pente à portée de racine, côté route.
        let drop = [0.8f32, 1.6, 2.6, 3.6].iter().any(|d| {
            let q = [p[0] + to_road[0] * d, p[1] + to_road[1] * d];
            site.ground
                .terrain(q[0], q[1])
                .is_some_and(|h| h.normal[1] < 0.86 && h.height < tree.pos[1] - 0.25 * d)
        });
        if !drop {
            continue;
        }
        crests.push(p);
        let main = to_road[1].atan2(to_road[0]);
        let big = tree.scale.clamp(0.6, 1.4);
        let count = 6 + (g.rng.unit() * 4.0) as usize;
        for k in 0..count {
            let spread = 2.5 * ((k as f32 + g.rng.unit()) / count as f32 - 0.5);
            let heading = main + spread;
            let from = [p[0] + 0.12 * big * heading.cos(), p[1] + 0.12 * big * heading.sin()];
            // Face à la route, plus longues : ce sont elles qu'on voit.
            let length = big * g.rng.range(2.0, 4.6) * (1.0 - 0.35 * spread.abs() / 1.25);
            let thick = big * g.rng.range(0.045, 0.10);
            g.grow(from, heading, length, thick, 5);
            for _ in 0..2 {
                let far = g.rng.range(0.5, 0.55 * length);
                let q = [from[0] + far * heading.cos(), from[1] + far * heading.sin()];
                let turn = heading + g.rng.range(-0.9, 0.9);
                let (length, thick) = (length * g.rng.range(0.3, 0.6), thick * 0.45);
                g.grow(q, turn, length, thick, 4);
            }
        }
    }

    // Chevelu : sous les crêtes de terre, près des arbres.
    let seed = site.relief.project.seed;
    for i in 0..path.segments() {
        let node = &path.nodes[i];
        for side in [-1.0f32, 1.0] {
            if cliffs.at(i, side) {
                continue;
            }
            let Some([_, crest, _]) = crate::banks::profile(site, node, side) else { continue };
            for k in 0..14 {
                let r = |j: u64| hash2(seed ^ j, i as i32 * 16 + k, side as i32);
                let l = side * (node.half + path.section.extra() + crest - 0.05 - 0.55 * r(0xA1));
                let q = node.at(&path.section, l);
                let along = 2.0 * r(0xA2);
                let p = [q[0] + node.forward[0] * along, q[2] + node.forward[1] * along];
                let woody = crests.iter().any(|c| (c[0] - p[0]).hypot(c[1] - p[1]) < 7.5);
                let patch = fbm(seed ^ 0xA3, p[0] / 3.0, p[1] / 3.0, 0, 2);
                if !woody || patch < -0.05 {
                    continue;
                }
                let main = (-side * node.right[1]).atan2(-side * node.right[0]);
                let (length, thick) = (0.6 + 1.6 * r(0xA5), 0.010 + 0.022 * r(0xA6).powi(2));
                g.grow(p, main + 1.6 * (r(0xA4) - 0.5), length, thick, 3);
            }
        }
    }
    g.bank
}
