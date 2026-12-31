//! Jardins : autour de chaque maison, une parcelle close de haies, de murets ou de grillage,
//! ouverte côté route, avec ses arbres, ses massifs au pied des murs et ses fleurs.

use crate::barriers::{Barriers, Post};
use crate::buildings::Rect;
use crate::flora::Placement;
use crate::geom::{Polygon, V2, chunk_of, dist2, lerp};
use crate::landscape::Climate;
use crate::map::{Building, MapData};
use crate::noise::{Rng, mix};
use crate::{MaterialId, PhysicsClass};
use std::f32::consts::TAU;
use track_core::{BuildingKind, SurfaceType};

/// Portée autour de la spéciale (m).
const REACH: f32 = 260.0;
const STEP: f32 = 2.0;
/// Demi-largeur du portail (m).
const GATE: f32 = 2.1;
/// Recul par rapport à la spéciale : juste derrière le trottoir de village.
const SETBACK: f32 = crate::road::SIDEWALK + 0.22;
const FLOWERS: [&str; 3] = ["flowers_yellow", "flowers_purple", "flowers_white"];

#[derive(Clone, Copy, PartialEq)]
enum Fence {
    Hedge,
    Wall,
    Wire,
    None,
}

/// Maison et sa parcelle, dans le repère de ses murs.
struct Home<'a> {
    rect: Rect,
    ring: &'a Polygon,
    floor: f32,
}

pub fn build(barriers: &mut Barriers, homes: &[&Building], map: &MapData) {
    let relief = barriers.site.relief;
    let list: Vec<(Home, i64)> = homes
        .iter()
        .filter(|b| matches!(b.kind, BuildingKind::House | BuildingKind::Apartments))
        .filter_map(|b| {
            let rect = Rect::fit(&b.ring).unwrap_or_else(|| Rect::around(&b.ring));
            let c = rect.center;
            let big = rect.half[0] * rect.half[1] * 4.0 > 32.0;
            if !big || relief.main.nearest(c, REACH).is_none() {
                return None;
            }
            let floor = barriers.site.ground.terrain(c[0], c[1])?.height;
            Some((Home { rect, ring: &b.ring, floor }, b.id))
        })
        .collect();
    let hedge_top = Climate::new(relief.project).timber_line() - 300.0;
    for (k, (home, id)) in list.iter().enumerate() {
        let near: Vec<&Polygon> = homes
            .iter()
            .map(|b| &b.ring)
            .filter(|r| !std::ptr::eq(*r, home.ring) && r.near(home.rect.center, 60.0))
            .collect();
        let seed = mix(relief.project.seed ^ 0x6A2D) ^ mix(*id as u64 ^ (k as u64) << 40);
        plot(barriers, home, &near, map, home.floor < hedge_top, Rng::new(seed));
    }
}

/// Le point peut appartenir au jardin : pelouse, plus près de cette maison que des autres.
fn mine(b: &Barriers, home: &Home, near: &[&Polygon], map: &MapData, p: V2) -> bool {
    let inside = |areas: &[Polygon]| areas.iter().any(|a| a.near(p, 1.0) && a.sdf(p) < 1.0);
    let own = home.ring.sdf(p);
    near.iter().all(|r| r.sdf(p) > own + 0.5)
        && b.site.main_outside(p) > SETBACK
        && b.site.road_outside(p) > 1.0
        && b.site.stream(p) > 1.0
        && !inside(&map.cover.fields)
        && !inside(&map.cover.parkings)
        && b.site.ground.terrain(p[0], p[1]).is_some_and(|g| {
            g.surface == SurfaceType::Grass
                && g.normal[1] > 0.78
                && (g.height - home.floor).abs() < 6.0
        })
}

fn plot(
    b: &mut Barriers,
    home: &Home,
    near: &[&Polygon],
    map: &MapData,
    leafy: bool,
    mut rng: Rng,
) {
    let r = &home.rect;
    let at = |u: f32, v: f32| r.at(u, v);
    // Chaque côté s'étend jusqu'à la route, au voisin ou à la taille voulue.
    let sides = [[1.0f32, 0.0f32], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let deep: [f32; 4] = std::array::from_fn(|k| {
        let ([su, sv], goal) = (sides[k], rng.range(6.0, 15.0));
        let mut reach = 0.0;
        while reach + 0.5 <= goal {
            let o = reach + 0.5;
            let free = [-0.8f32, 0.0, 0.8].iter().all(|t| {
                let u = su * (r.half[0] + o) + sv * t * r.half[0];
                let v = sv * (r.half[1] + o) + su * t * r.half[1];
                mine(b, home, near, map, at(u, v))
            });
            if !free {
                break;
            }
            reach = o;
        }
        reach
    });
    let (u1, v1) = (r.half[0] + deep[0], r.half[1] + deep[1]);
    let (u0, v0) = (-r.half[0] - deep[2], -r.half[1] - deep[3]);
    let area = (u1 - u0) * (v1 - v0) - 4.0 * r.half[0] * r.half[1];
    if area < 40.0 {
        return;
    }

    // Le portail regarde la route la plus proche.
    let front = {
        let relief = b.site.relief;
        let roads = relief.roads.iter().filter(|p| p.may_reach(r.center, 60.0));
        let hit = roads
            .filter_map(|p| p.nearest(r.center, 60.0))
            .chain(relief.main.nearest(r.center, 60.0))
            .min_by(|a, b| a.gap.total_cmp(&b.gap))
            .map(|h| [h.node.pos[0] - r.center[0], h.node.pos[2] - r.center[1]]);
        let to = hit.unwrap_or(r.axis);
        let along = [to[0] * r.axis[0] + to[1] * r.axis[1], to[1] * r.axis[0] - to[0] * r.axis[1]];
        let facing = |s: &V2| s[0] * along[0] + s[1] * along[1];
        (0..4).max_by(|a, b| facing(&sides[*a]).total_cmp(&facing(&sides[*b]))).unwrap_or(0)
    };
    let mut choose = |front: bool| match rng.unit() {
        v if front && v < 0.58 => Fence::Wall,
        v if leafy && v < if front { 0.86 } else { 0.64 } => Fence::Hedge,
        v if !front && v < 0.78 => Fence::Wall,
        v if v < 0.94 => Fence::Wire,
        _ => Fence::None,
    };
    let (back, face) = (choose(false), choose(true));
    let corners = [[u1, v0], [u1, v1], [u0, v1], [u0, v0]];
    let mut laid: Vec<(Vec<Post>, Fence, bool)> = Vec::new();
    let mut gate_pos: Option<V2> = None;
    for k in 0..4 {
        // Trop étroit pour qu'on y ait planté quoi que ce soit.
        let is_front = k == front;
        let kind = if is_front { face } else { back };
        let min_depth = if is_front { 0.65 } else { 2.0 };
        if deep[k] < min_depth || kind == Fence::None {
            continue;
        }
        let (a, c) = (corners[k], corners[(k + 1) % 4]);
        let (a, c) = (at(a[0], a[1]), at(c[0], c[1]));
        let len = dist2(a, c);
        let n = (len / STEP).round().max(1.0) as usize;
        let gate = len * rng.range(0.3, 0.7);
        if is_front && len > 1.0 {
            let gt = (gate / len).clamp(0.15, 0.85);
            gate_pos = Some([lerp(a[0], c[0], gt), lerp(a[1], c[1], gt)]);
        }
        let mut run = Vec::new();
        for i in 0..=n + 1 {
            let t = i as f32 / n as f32;
            let p = [lerp(a[0], c[0], t), lerp(a[1], c[1], t)];
            // Une haie ou un mur déjà relevé sur la carte suffit.
            let keep = i <= n
                && !(is_front && (t * len - gate).abs() < GATE)
                && b.site.barrier(p) > 0.9
                && mine(b, home, near, map, p);
            if keep {
                run.push(p);
            } else if !run.is_empty() {
                laid.extend(b.clear_runs(&run).into_iter().map(|r| (r, kind, is_front)));
                run.clear();
            }
        }
    }
    let height = rng.range(0.70, 1.10);
    let wire_top = rng.unit() < 0.50;
    for (run, kind, is_front) in &laid {
        match kind {
            Fence::Hedge => b.clipped(run),
            Fence::Wall if *is_front => b.village_wall(run, height, wire_top),
            Fence::Wall => b.field_wall(run, height),
            _ => b.fence(run, 1.1),
        }
    }
    for w in laid.iter().flat_map(|l| l.0.windows(2)) {
        b.site.block(w[0].p, w[1].p, 0.5);
    }

    // Allée / cour en gravier devant la maison vers le portail (68 % des maisons).
    if let Some(gp) = gate_pos
        && deep[front] >= 2.4
        && rng.unit() < 0.68
    {
        let [su, sv] = sides[front];
        let door = at(su * (r.half[0] + 0.35), sv * (r.half[1] + 0.35));
        let dx = gp[0] - door[0];
        let dz = gp[1] - door[1];
        let dlen = dx.hypot(dz);
        if dlen >= 1.8 && dlen <= 16.0 {
            let dir = [dx / dlen, dz / dlen];
            let perp = [-dir[1], dir[0]];
            let hw = 1.35f32;
            let pts = [
                [door[0] - perp[0] * hw, door[1] - perp[1] * hw],
                [door[0] + perp[0] * hw, door[1] + perp[1] * hw],
                [gp[0] + perp[0] * hw, gp[1] + perp[1] * hw],
                [gp[0] - perp[0] * hw, gp[1] - perp[1] * hw],
            ];
            let heights: Vec<f32> = pts
                .iter()
                .filter_map(|p| b.site.ground.terrain(p[0], p[1]).map(|g| g.height))
                .collect();
            if heights.len() == 4
                && heights.iter().copied().fold(f32::MIN, f32::max)
                    - heights.iter().copied().fold(f32::MAX, f32::min)
                    < 1.4
            {
                let tile = MaterialId::Gravel.tile_size();
                let quad: [[f32; 3]; 4] =
                    std::array::from_fn(|i| [pts[i][0], heights[i] + 0.032, pts[i][1]]);
                let uvs = [
                    [0.0, 0.0],
                    [2.0 * hw / tile, 0.0],
                    [2.0 * hw / tile, dlen / tile],
                    [0.0, dlen / tile],
                ];
                let mid = [(door[0] + gp[0]) * 0.5, (door[1] + gp[1]) * 0.5];
                b.bank
                    .mesh("driveway", MaterialId::Gravel, PhysicsClass::Visual, chunk_of(mid[0], mid[1]))
                    .push_facet(&quad, &uvs, [0.92, 0.90, 0.87]);
            }
        }
    }

    let put = |b: &mut Barriers, model: &'static str, p: V2, scale: f32, turn: f32| {
        if let Some(g) = b.site.ground.terrain(p[0], p[1]) {
            let pos = [p[0], g.height - 0.04, p[1]];
            b.plants.push(Placement { model, pos, yaw: turn * TAU, scale });
        }
    };
    // Arbres d'ornement et fruitiers. Sur une photo aérienne, les grands sont déjà relevés.
    let photo = map.cover.seen(r.center).is_some();
    let want = ((area / 85.0) as usize).clamp(1, 6).div_ceil(if photo { 2 } else { 1 });
    let mut trees: Vec<V2> = Vec::new();
    for _ in 0..want * 7 {
        let p = at(rng.range(u0 + 1.4, u1 - 1.4), rng.range(v0 + 1.4, v1 - 1.4));
        let (what, size, turn) = (rng.unit(), rng.unit(), rng.unit());
        if trees.len() >= want
            || home.ring.sdf(p) < 3.0
            || b.site.main_outside(p) < 3.2
            || b.site.barrier(p) < 1.0
            || trees.iter().any(|t| dist2(*t, p) < 5.0)
            || map.cover.seen(p).is_some_and(|s| s.wood > 0.35)
            || !mine(b, home, near, map, p)
        {
            continue;
        }
        let (model, scale) = match what {
            v if !leafy => (["spruce_young", "larch_a"][(v * 2.0) as usize % 2], 0.5 + 0.3 * size),
            v if v < 0.26 => ("hawthorn", 0.75 + 0.35 * size),
            v if v < 0.42 => ("hazel", 0.7 + 0.35 * size),
            v if v < 0.56 => ("birch_a", 0.5 + 0.25 * size),
            v if v < 0.70 => ("maple_b", 0.45 + 0.25 * size),
            v if v < 0.80 => ("spruce_a", 0.35 + 0.3 * size),
            v if v < 0.90 => ("oak_a", 0.42 + 0.25 * size),
            _ => ("beech_young", 0.9 + 0.5 * size),
        };
        put(b, model, p, scale, turn);
        trees.push(p);
    }
    // Massifs au pied des façades, sauf devant l'entrée.
    for (k, [su, sv]) in sides.into_iter().enumerate() {
        if deep[k] < 1.5 {
            continue;
        }
        let half = if su != 0.0 { r.half[1] } else { r.half[0] };
        let mut s = -half + 0.6;
        while s < half - 0.4 {
            let away = rng.range(0.65, 1.0);
            let p = if su != 0.0 {
                at(su * (r.half[0] + away), s)
            } else {
                at(s, sv * (r.half[1] + away))
            };
            let (what, size, turn) = (rng.unit(), rng.unit(), rng.unit());
            s += rng.range(0.8, 1.7);
            if (k == front && s.abs() < 2.2) || !mine(b, home, near, map, p) {
                continue;
            }
            match what {
                v if v < 0.20 => put(b, "bush_a", p, 0.34 + 0.25 * size, turn),
                v if v < 0.34 => put(b, "bush_c", p, 0.28 + 0.2 * size, turn),
                v if v < 0.66 => {
                    let model = FLOWERS[(size * 3.0) as usize % 3];
                    for _ in 0..3 {
                        let q = [p[0] + rng.range(-0.4, 0.4), p[1] + rng.range(-0.4, 0.4)];
                        if home.ring.sdf(q) > 0.25 {
                            put(b, model, q, 0.7 + 0.5 * rng.unit(), rng.unit());
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // La tondeuse ne passe pas au pied des clôtures : herbe haute, fleurs et arbustes.
    for w in laid.iter().flat_map(|l| l.0.windows(2)) {
        for _ in 0..3 {
            let (t, what, size, turn) = (rng.unit(), rng.unit(), rng.unit(), rng.unit());
            let q = [lerp(w[0].p[0], w[1].p[0], t), lerp(w[0].p[1], w[1].p[1], t)];
            // Vers la maison.
            let d = dist2(q, r.center).max(1.0);
            let k = rng.range(0.55, 1.1) / d;
            let p = [lerp(q[0], r.center[0], k), lerp(q[1], r.center[1], k)];
            match what {
                v if v < 0.42 => put(b, "grass_b", p, 0.35 + 0.3 * size, turn),
                v if v < 0.52 => put(b, FLOWERS[(size * 3.0) as usize % 3], p, 0.9, turn),
                v if v < 0.57 => put(b, "bush_b", p, 0.35 + 0.3 * size, turn),
                _ => {}
            }
        }
    }
}
