//! Obstacles linéaires : murets, haies et glissières, de la carte ou procéduraux.

use crate::flora::Placement;
use crate::geom::{MeshBank, Polygon, V2, V3, Vertex, chunk_of, dist2, lerp, normalize};
use crate::landscape::Climate;
use crate::noise::{hash2, value};
use crate::path::{Node, Path};
use crate::relief::Relief;
use crate::site::Site;
use crate::{Collider, ColliderShape, MaterialId, PhysicsClass};

const WALL: f32 = 0.28;
/// Écart de la glissière à l'emprise de la route.
const RAIL_GAP: f32 = 0.45;
/// Enfoncement de la glissière sous le profil de la route, vers l'accotement creusé.
const RAIL_SET: f32 = 0.10;
/// Teinte qui change la pierre grise en mousse.
pub const MOSS: V3 = [0.56, 0.80, 0.28];

/// Point d'une barrière avec l'altitude de son pied.
#[derive(Clone, Copy)]
pub struct Post {
    pub p: V2,
    pub y: f32,
}

pub struct Barriers<'a, 'b> {
    pub site: &'a mut Site<'b>,
    pub bank: &'a mut MeshBank,
    pub colliders: &'a mut Vec<Collider>,
    pub plants: &'a mut Vec<Placement>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    None,
    Wall,
    Hedge,
    BarbedFence,
    Rail,
}

impl Barriers<'_, '_> {
    /// Barrières cartographiées, interrompues sur les routes.
    pub fn mapped(
        &mut self,
        hedges: &[Vec<V2>],
        walls: &[(Vec<V2>, f32)],
        residential: &[Polygon],
    ) {
        let seed = self.site.relief.project.seed;
        for line in hedges {
            for run in self.clear_runs(line) {
                // Taillée autour des maisons, libre dans la campagne.
                if crate::parcels::by_a_garden(self, &run, residential) {
                    self.clipped(&run);
                } else {
                    crate::parcels::shade_hedge(self, &run, seed);
                    self.hedge(&run);
                }
            }
        }
        for (line, height) in walls {
            for run in self.clear_runs(line) {
                self.wall(&run, *height);
            }
        }
    }

    /// Clôtures cartographiées : piquets bois + barbelés en campagne ouverte, métal en ville.
    pub fn mapped_fences(
        &mut self,
        fences: &[(Vec<V2>, f32)],
        residential: &[Polygon],
        closed: bool,
    ) {
        for (line, height) in fences {
            for run in self.clear_runs(line) {
                let mid = run[run.len() / 2].p;
                let urban = residential.iter().any(|r| r.near(mid, 12.0) && r.sdf(mid) < 12.0)
                    || self.site.building(mid) < 10.0;
                if !closed && !urban && *height <= 1.55 {
                    self.barbed_fence(&run, *height);
                } else {
                    self.fence(&run, *height);
                }
            }
        }
    }

    pub fn clear_runs(&self, line: &[V2]) -> Vec<Vec<Post>> {
        let mut out = vec![Vec::new()];
        for p in line {
            let free = self.site.main_outside(*p) > 0.35
                && self.site.road_outside(*p) > 0.3
                && self.site.building(*p) > 0.1;
            match self.site.ground.terrain(p[0], p[1]).filter(|_| free) {
                Some(g) => out.last_mut().expect("non vide").push(Post { p: *p, y: g.height }),
                None => out.push(Vec::new()),
            }
        }
        out.retain(|r| r.len() >= 2);
        out
    }

    /// Bords de la spéciale : glissières dans les virages exposés, puis tronçons de
    /// murets et de haies tirés au sort (coupés en zone résidentielle / parking).
    pub fn roadside(
        &mut self,
        relief: &Relief,
        cover: &crate::terrain::LandCover,
        town: &crate::road::Sidewalk,
    ) {
        let biome = relief.project.biome;
        let path = &relief.main;
        let sec = path.section;
        let n = path.nodes.len();
        let seed = relief.project.seed;
        // Pas de haies dans les alpages.
        let climate = Climate::new(relief.project);
        let hedge_top = climate.timber_line() - 450.0;
        let fence_top = climate.timber_line() - 100.0;
        let in_area = |areas: &[Polygon], p: V2, pad: f32| {
            areas.iter().any(|a| a.near(p, pad) && a.sdf(p) < pad)
        };
        for side in [-1.0f32, 1.0] {
            let which = (side > 0.0) as i32;
            let height = |l: f32, i: usize| {
                let p = path.nodes[i].at(&sec, l);
                self.site.ground.terrain(p[0], p[2]).map_or(p[1], |g| g.height)
            };
            // Vide côté extérieur : dénivelé à quelques mètres de la chaussée.
            let mut exposed: Vec<bool> = (0..n)
                .map(|i| {
                    let node = &path.nodes[i];
                    let (a, b) = (i.saturating_sub(3), (i + 3).min(n - 1));
                    let (f, g) = (path.nodes[a].forward, path.nodes[b].forward);
                    let turn = (f[0] * g[1] - f[1] * g[0]).asin()
                        / (path.nodes[b].dist - path.nodes[a].dist).abs().max(1.0);
                    let edge = node.half + sec.extra();
                    let drop = node.pos[1]
                        - height(side * (edge + 5.0), i).min(height(side * (edge + 9.0), i));
                    let outer = -turn * side;
                    if path.closed {
                        biome.guardrails
                            && (outer > 1.0 / 120.0 || (outer > 1.0 / 220.0 && drop > 0.8) || drop > 2.2)
                    } else {
                        biome.guardrails && ((outer > 1.0 / 160.0 && drop > 1.2) || drop > 3.4)
                    }
                })
                .collect();
            exposed = spread(&exposed, 4);
            // En ville, le trottoir remplace la glissière.
            for (e, paved) in exposed.iter_mut().zip(&town.sides[which as usize]) {
                *e &= !paved;
            }
            let mut kinds = vec![Kind::None; n];
            let (mut i, mut block) = (0, 0);
            while i < n {
                let r = hash2(seed ^ 61, block, which);
                let r_fence = hash2(seed ^ 64, block, which);
                let len = 12 + (hash2(seed ^ 62, block, which) * 24.0) as usize;
                let cliff = path.nodes[i].cliff[which as usize] > crate::cliffs::LEAST;
                let node = &path.nodes[i];
                let q = node.at(&sec, side * (node.half + sec.extra() + 2.0));
                let p = [q[0], q[2]];
                let far = node.at(&sec, side * (node.half + sec.extra() + 8.0));
                let is_meadow = in_area(&cover.meadows, p, 4.0);
                // Forêt = polygone OSM, ou couvert dense VU AU LOIN : la bande de ronces d'une
                // clôture, collée à la route, ne doit pas compter comme un bois.
                let is_forest = in_area(&cover.forests, p, 3.0)
                    || cover.seen([far[0], far[2]]).is_some_and(|s| s.wood > 0.40);
                let is_field = in_area(&cover.fields, p, 3.0);
                let fence_chance = if is_meadow {
                    0.62
                } else if !is_field {
                    0.24
                } else {
                    0.0
                };
                // Si photo satellite présente : mesure la bande non fauchée/roncière au bord de
                // route par rapport au champ derrière (évite de clôturer un côté ras et ouvert).
                let sat_fence = cover.survey.as_ref().and_then(|survey| {
                    let end = (i + len).min(n);
                    let (mut sum, mut cnt) = (0.0f32, 0u32);
                    for k in (i..end).step_by(2) {
                        let kn = &path.nodes[k];
                        let pe = kn.at(&sec, side * (kn.half + sec.shoulder + 1.9));
                        let pf = kn.at(&sec, side * (kn.half + sec.shoulder + 7.5));
                        if let Some(sig) = survey.verge_fence_signal([pe[0], pe[2]], [pf[0], pf[2]])
                        {
                            sum += sig;
                            cnt += 1;
                        }
                    }
                    (cnt > 0).then_some(sum / cnt as f32)
                });
                // Signal net -> décide ; zone grise -> on garde la clôture (la plupart des
                // prés bordant une D-route en ont une) avec forte probabilité.
                let want_fence = match sat_fence {
                    Some(sig) if sig >= 0.18 => true,
                    Some(sig) if sig < 0.06 => false,
                    Some(_) => r_fence < 0.55,
                    None => r_fence < fence_chance,
                };
                let kind = if cliff || path.closed {
                    Kind::None
                } else if r < biome.wall_density {
                    Kind::Wall
                } else if r < biome.wall_density + biome.hedge_density
                    && node.pos[1] < hedge_top
                {
                    Kind::Hedge
                } else if !is_forest && node.pos[1] < fence_top && want_fence {
                    Kind::BarbedFence
                } else {
                    Kind::None
                };
                kinds[i..(i + len).min(n)].fill(kind);
                (i, block) = (i + len, block + 1);
            }
            let beam = beam(path, side);
            let mut run: Vec<Post> = Vec::new();
            let mut current = Kind::None;
            for i in 0..=n {
                let mut next = None;
                if i < n {
                    let kind = if exposed[i] { Kind::Rail } else { kinds[i] };
                    let node = &path.nodes[i];
                    let gap = match kind {
                        Kind::Rail => RAIL_GAP,
                        Kind::Wall => 1.0,
                        Kind::BarbedFence => 1.25,
                        _ => 1.4,
                    };
                    let l = match kind {
                        Kind::Rail => beam[i][0],
                        _ => node.half + sec.extra() + gap,
                    };
                    let q = node.at(&sec, side * l);
                    let p = [q[0], q[2]];
                    let urban = kind != Kind::Rail
                        && (town.sides[which as usize][i]
                            || in_area(&cover.residential, p, 14.0)
                            || in_area(&cover.parkings, p, 4.0)
                            || self.site.building(p) < 16.0);
                    let open_pasture = kind != Kind::BarbedFence || {
                        let pf = node.at(&sec, side * (node.half + sec.extra() + 6.5));
                        !in_area(&cover.forests, p, 2.0)
                            && cover.seen([pf[0], pf[2]]).is_none_or(|s| s.wood < 0.32)
                            && self.site.building(p) > 2.5
                    };
                    let fits = kind != Kind::None
                        && !urban
                        && open_pasture
                        && self.site.main_outside(p) > gap - 0.2
                        && self.site.road_outside(p) > 2.5
                        && self.site.building(p) > 1.2
                        && self.site.barrier(p) > 0.2
                        && self.site.stream(p) > 0.5;
                    let y = self.site.ground.terrain(p[0], p[1]).filter(|g| {
                        if kind != Kind::BarbedFence {
                            return true;
                        }
                        let up = g.normal[1].max(0.05);
                        let slope = [-g.normal[0] / up, -g.normal[2] / up];
                        slope[0].hypot(slope[1]) < 0.50
                            && (cover.seen(p).is_some()
                                || cover.woods(&climate, p, g.height, slope, 4.0) < 0.28)
                    }).map(|g| if kind == Kind::Rail { beam[i][1] } else { g.height });
                    next = y.filter(|_| fits).map(|y| (kind, Post { p, y }));
                }
                let kind = next.map_or(Kind::None, |k| k.0);
                if kind != current {
                    if run.len() >= 4 {
                        match current {
                            Kind::Wall => {
                                let h = 0.75 + 0.35 * hash2(seed ^ 63, i as i32, which);
                                self.field_wall(&run, h);
                            }
                            Kind::Hedge => self.hedge(&run),
                            Kind::BarbedFence => {
                                let h = 1.04 + 0.14 * hash2(seed ^ 65, i as i32, which);
                                self.barbed_fence(&run, h);
                            }
                            Kind::Rail => self.rail(&run, side),
                            Kind::None => {}
                        }
                    }
                    run.clear();
                    current = kind;
                }
                if let Some((_, post)) = next {
                    run.push(post);
                }
            }
        }
    }

    fn collide(&mut self, run: &[Post], height: f32, radius: f32, softness: f32) {
        for w in run.windows(2) {
            let shape = ColliderShape::Capsule { a: w[0].p, b: w[1].p, radius };
            let y = [w[0].y.min(w[1].y) - 0.3, w[0].y.max(w[1].y) + height];
            self.colliders.push(Collider { shape, y, softness });
            self.site.block(w[0].p, w[1].p, radius + 0.35);
        }
    }

    /// Muret de pré : tantôt un vrai mur couronné de grosses pierres, tantôt un petit muret de
    /// pierre sèche, bas, moussu et mangé par l'herbe.
    pub fn field_wall(&mut self, run: &[Post], height: f32) {
        let draw = hash2(74, (run[0].p[0] * 4.0) as i32, (run[0].p[1] * 4.0) as i32);
        let low = draw < 0.5;
        let (height, moss) = if low { (0.30 + 0.35 * draw, 1.0) } else { (height, 0.12) };
        self.stone(run, height, 0.34, moss);
        let tops = crests(run, height, 0.34);
        for (w, top) in run.windows(2).zip(tops.windows(2)) {
            // Au loin, le faîte bosselé suffit.
            if self.site.relief.main.nearest(w[0].p, 90.0).is_none() {
                continue;
            }
            let len = dist2(w[0].p, w[1].p).max(1e-3);
            let out = [-(w[1].p[1] - w[0].p[1]) / len, (w[1].p[0] - w[0].p[0]) / len];
            for k in 0..if low { 4 } else { 3 } {
                let t = (k as f32 + 0.5) / if low { 4.0 } else { 3.0 };
                let p = [lerp(w[0].p[0], w[1].p[0], t), lerp(w[0].p[1], w[1].p[1], t)];
                let r = |n: u64| hash2(91 + n, (p[0] * 16.0) as i32, (p[1] * 16.0) as i32);
                let top = lerp(top[0], top[1], t);
                let ground = lerp(w[0].y, w[1].y, t);
                // Sans hauteur imposée, posé sur le terrain, qui peut pencher en travers du muret.
                let mut put = |model, away: f32, y: Option<f32>, scale: f32, n: u64| {
                    let [x, z] = [p[0] + out[0] * away, p[1] + out[1] * away];
                    let soil = || self.site.ground.terrain(x, z).map_or(ground, |g| g.height);
                    let p = [x, y.unwrap_or_else(|| soil() - 0.02), z];
                    let yaw = r(n) * std::f32::consts::TAU;
                    self.plants.push(Placement { model, pos: p, yaw, scale });
                };
                let size = (0.27 * len).clamp(0.35, 0.6) * lerp(0.75, 1.2, r(2));
                // La mousse suit l'humidité : par plaques le long du muret.
                let damp = value(75, p[0] * 0.21, p[1] * 0.21, 0) * 0.5 + 0.5;
                let model = match (r(0) < 0.5, r(3) < damp * if low { 1.1 } else { 0.25 }) {
                    (true, false) => "coping_a",
                    (false, false) => "coping_b",
                    (_, true) => crate::rocks::STONE,
                };
                // Un petit muret a perdu des pierres : certaines gisent à son pied.
                let side = if r(4) < 0.5 { -1.0 } else { 1.0 };
                if low && r(5) < 0.22 {
                    put(model, side * (0.38 + 0.4 * r(6)), None, 0.8 * size, 1);
                } else {
                    put(model, 0.12 * (r(6) - 0.5), Some(top - 0.05), size, 1);
                }
                if low {
                    // Herbe entre les pierres et touffes qui remontent le long du pied.
                    if r(7) < 0.30 {
                        put("grass_a", 0.1 * side, Some(top - 0.06), 0.30 + 0.25 * r(8), 9);
                    }
                    if r(10) < 0.75 {
                        let model = if r(11) < 0.6 { "grass_b" } else { "grass_c" };
                        put(model, side * 0.36, None, 0.45 + 0.4 * r(12), 13);
                    }
                    if r(14) < 0.20 {
                        put("fern", -side * 0.45, None, 0.8 + 0.45 * r(15), 16);
                    }
                }
            }
        }
    }

    /// Muret de cour / clôture de village : pierre propre couronnée de piliers aux extrémités,
    /// parfois surmontée d'un grillage vert fin comme dans les bourgs d'Auvergne.
    pub fn village_wall(&mut self, run: &[Post], height: f32, topped_with_wire: bool) {
        let h = height.clamp(0.65, 1.35);
        self.stone(run, h, 0.05, 0.03);
        if topped_with_wire {
            let green_metal = [0.10, 0.22, 0.14];
            let wire_h = 0.72;
            for w in run.windows(2) {
                let (a, b) = (w[0], w[1]);
                let mid = [(a.p[0] + b.p[0]) * 0.5, (a.p[1] + b.p[1]) * 0.5];
                let mesh = self.bank.mesh(
                    "fence",
                    MaterialId::Metal,
                    PhysicsClass::Visual,
                    chunk_of(mid[0], mid[1]),
                );
                mesh.push_box(
                    [a.p[0] - 0.022, a.y + h - 0.05, a.p[1] - 0.022],
                    [a.p[0] + 0.022, a.y + h + wire_h, a.p[1] + 0.022],
                    1.0,
                    green_metal,
                );
                let len = dist2(a.p, b.p).max(1e-3);
                for frac in [0.35, 0.68, 0.96] {
                    let ya = a.y + h + wire_h * frac;
                    let yb = b.y + h + wire_h * frac;
                    let ps = [
                        [a.p[0], ya - 0.012, a.p[1]],
                        [b.p[0], yb - 0.012, b.p[1]],
                        [b.p[0], yb + 0.012, b.p[1]],
                        [a.p[0], ya + 0.012, a.p[1]],
                    ];
                    let uvs = [[0.0, 0.0], [len, 0.0], [len, 0.03], [0.0, 0.03]];
                    mesh.push_facet(&ps, &uvs, green_metal);
                    mesh.push_facet(&[ps[1], ps[0], ps[3], ps[2]], &uvs, green_metal);
                }
            }
        }
        for &end in [run.first(), run.last()].into_iter().flatten() {
            let chunk = chunk_of(end.p[0], end.p[1]);
            let pillar = self.bank.mesh("wall", MaterialId::DryStone, PhysicsClass::Wall, chunk);
            let r = 0.21;
            pillar.push_box(
                [end.p[0] - r, end.y - 0.3, end.p[1] - r],
                [end.p[0] + r, end.y + h + 0.14, end.p[1] + r],
                1.2,
                [0.72, 0.71, 0.68],
            );
            let cap = self.bank.mesh("wall", MaterialId::Plaster, PhysicsClass::Visual, chunk);
            let cr = 0.25;
            cap.push_box(
                [end.p[0] - cr, end.y + h + 0.14, end.p[1] - cr],
                [end.p[0] + cr, end.y + h + 0.22, end.p[1] + cr],
                1.0,
                [0.76, 0.75, 0.72],
            );
        }
    }

    fn wall(&mut self, run: &[Post], height: f32) {
        self.stone(run, height, 0.09, 0.0);
    }

    /// Muret en pierre sèche au faîte irrégulier ; `wear` : part de hauteur qui varie.
    /// `moss` : part de mousse, de 0 à 1.
    fn stone(&mut self, run: &[Post], height: f32, wear: f32, moss: f32) {
        let tile = MaterialId::DryStone.tile_size();
        let sides = offsets(run);
        // Chaque muret commence ailleurs dans la texture et s'éclaircit par endroits.
        let mut along =
            tile * 7.0 * hash2(77, (run[0].p[0] * 4.0) as i32, (run[0].p[1] * 4.0) as i32);
        let raise = hash2(78, (run[0].p[0] * 4.0) as i32, (run[0].p[1] * 4.0) as i32);
        let tops = crests(run, height, wear);
        for i in 0..run.len() - 1 {
            let (a, b) = (&run[i], &run[i + 1]);
            let next = along + dist2(a.p, b.p);
            let tone = 0.92 + 0.17 * value(73, a.p[0] * 0.3, a.p[1] * 0.3, 0);
            let damp = value(75, a.p[0] * 0.21, a.p[1] * 0.21, 0) * 0.5 + 0.5;
            let mossy = |k: f32| -> V3 {
                std::array::from_fn(|c| tone * lerp(1.0, MOSS[c], (moss * k).clamp(0.0, 1.0)))
            };
            let mesh = self.bank.mesh(
                "wall",
                MaterialId::DryStone,
                PhysicsClass::Wall,
                chunk_of(a.p[0], a.p[1]),
            );
            // Fruit léger : base plus large que le faîte.
            let at = |q: &Post, d: V2, s: f32, top: Option<f32>| {
                let k = s * if top.is_some() { WALL * 0.85 } else { WALL };
                [q.p[0] + d[0] * k, top.unwrap_or(q.y - 0.4), q.p[1] + d[1] * k]
            };
            let (da, db) = (sides[i], sides[i + 1]);
            let (ta, tb) = (tops[i], tops[i + 1]);
            for s in [-1.0, 1.0] {
                let (pa, pb) = (at(a, da, s, None), at(b, db, s, None));
                let (qa, qb) = (at(a, da, s, Some(ta)), at(b, db, s, Some(tb)));
                let v = |p: V3, u: f32| [u / tile, raise - (p[1] - a.y) / tile];
                // Côté droit (s > 0) : le sens de marche va de droite à gauche.
                let (ps, uvs) = if s > 0.0 {
                    ([pa, pb, qb, qa], [v(pa, along), v(pb, next), v(qb, next), v(qa, along)])
                } else {
                    ([pb, pa, qa, qb], [v(pb, next), v(pa, along), v(qa, along), v(qb, next)])
                };
                mesh.push_facet(&ps, &uvs, mossy(0.75 * damp));
            }
            let top = [
                at(a, da, -1.0, Some(ta)),
                at(a, da, 1.0, Some(ta)),
                at(b, db, 1.0, Some(tb)),
                at(b, db, -1.0, Some(tb)),
            ];
            let w = 2.0 * WALL / tile;
            mesh.push_facet(
                &top,
                &[[along / tile, 0.0], [along / tile, w], [next / tile, w], [next / tile, 0.0]],
                mossy(0.6 + 0.5 * damp).map(|c| 1.1 * c),
            );
            along = next;
        }
        for (i, s) in [(0, -1.0f32), (run.len() - 1, 1.0)] {
            let (q, d, t) = (&run[i], sides[i], tops[i]);
            let at = |k: f32, y: f32| [q.p[0] + d[0] * k * WALL, y, q.p[1] + d[1] * k * WALL];
            let ps = [at(s, q.y - 0.4), at(-s, q.y - 0.4), at(-s, t), at(s, t)];
            let uvs = ps.map(|p| [0.0, -(p[1] - q.y) / tile]);
            let uvs = [uvs[0], [0.28, uvs[1][1]], [0.28, uvs[2][1]], uvs[3]];
            self.bank
                .mesh("wall", MaterialId::DryStone, PhysicsClass::Wall, chunk_of(q.p[0], q.p[1]))
                .push_facet(&ps, &uvs, [0.95; 3]);
        }
        self.collide(run, height, WALL, 0.0);
    }

    /// Haie : modules feuillus répétés le long de la ligne.
    pub fn hedge(&mut self, run: &[Post]) {
        for w in run.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = dist2(a.p, b.p);
            let segs = (len / 2.0).ceil().max(1.0) as usize;
            let seg_len = len / segs as f32;
            let across = [-(b.p[1] - a.p[1]) / len.max(0.1), (b.p[0] - a.p[0]) / len.max(0.1)];
            let base_yaw = (-(b.p[1] - a.p[1])).atan2(b.p[0] - a.p[0]);
            for s in 0..segs {
                let t = (s as f32 + 0.5) / segs as f32;
                let mid = [lerp(a.p[0], b.p[0], t), lerp(a.p[1], b.p[1], t)];
                let r = hash2(81, (mid[0] * 8.0) as i32, (mid[1] * 8.0) as i32);
                let v = |k: u64| hash2(k, (mid[0] * 8.0) as i32, (mid[1] * 8.0) as i32);
                let flip = if v(82) > 0.5 { std::f32::consts::PI } else { 0.0 };
                let aside = |d: f32| [mid[0] + across[0] * d, mid[1] + across[1] * d];
                let (p, y) = (aside(0.12 * (v(83) - 0.5)), lerp(a.y, b.y, t) - 0.08);
                self.plants.push(Placement {
                    model: ["hedge_a", "hedge_b", "hedge_c", "hedge_d"][(r * 4.0) as usize % 4],
                    pos: [p[0], y, p[1]],
                    // Module étendu selon X, jamais tout à fait dans l'alignement.
                    yaw: base_yaw + flip + 0.10 * (v(84) - 0.5),
                    scale: (seg_len / 2.0).clamp(0.82, 1.12) * lerp(0.94, 1.06, v(85)),
                });
                // Arbustes mêlés à la haie, tournés au hasard : ils en cassent la silhouette.
                let (model, scale) = match v(86) {
                    k if k < 0.06 => ("hawthorn", 0.40 + 0.22 * v(87)),
                    k if k < 0.12 => ("hazel", 0.36 + 0.20 * v(87)),
                    k if k < 0.15 => ("beech_young", 0.45 + 0.28 * v(87)),
                    _ => continue,
                };
                let p = aside(0.35 * (v(88) - 0.5));
                let yaw = v(89) * std::f32::consts::TAU;
                self.plants.push(Placement { model, pos: [p[0], y, p[1]], yaw, scale });
            }
        }
        self.collide(run, 1.25, 0.52, 0.75);
    }

    /// Haie de jardin, taillée : plus basse et sans arbuste échappé.
    pub fn clipped(&mut self, run: &[Post]) {
        for w in run.windows(2) {
            let (a, b) = (w[0], w[1]);
            let len = dist2(a.p, b.p);
            let segs = (len / 2.0).ceil().max(1.0) as usize;
            let seg_len = len / segs as f32;
            let base_yaw = (-(b.p[1] - a.p[1])).atan2(b.p[0] - a.p[0]);
            for s in 0..segs {
                let t = (s as f32 + 0.5) / segs as f32;
                let p = [lerp(a.p[0], b.p[0], t), lerp(a.p[1], b.p[1], t)];
                let v = |k: u64| hash2(k, (p[0] * 8.0) as i32, (p[1] * 8.0) as i32);
                let flip = if v(92) > 0.5 { std::f32::consts::PI } else { 0.0 };
                self.plants.push(Placement {
                    model: ["trim_a", "trim_b", "trim_c"][(v(91) * 3.0) as usize % 3],
                    pos: [p[0], lerp(a.y, b.y, t) - 0.08, p[1]],
                    yaw: base_yaw + flip,
                    scale: (seg_len / 2.0).clamp(0.84, 1.10) * lerp(0.98, 1.02, v(93)),
                });
            }
        }
        self.collide(run, 1.25, 0.38, 0.75);
    }

    /// Clôture de pâture rustique : piquets en bois brut irréguliers (légèrement penchés,
    /// espacement variable) reliés par trois fils de fer barbelés.
    pub fn barbed_fence(&mut self, run: &[Post], height: f32) {
        if run.len() < 2 {
            return;
        }
        let base_h = height.clamp(0.95, 1.30);
        // Rééchantillonnage à pas rustique (~3,1 m ± 0,45 m) avec léger déport latéral.
        let mut stakes: Vec<(V3, V3, f32)> = Vec::new();
        let mut along = 0.0f32;
        let mut next_at = 0.0f32;
        let mut idx = 0i32;
        let make_stake = |p: V2, y: f32, across: V2, id: i32| {
            let r = |salt: u64| hash2(salt, (p[0] * 4.0) as i32 + id, (p[1] * 4.0) as i32);
            let wobble = (r(0xF10) - 0.5) * 0.14;
            let sx = p[0] + across[0] * wobble;
            let sz = p[1] + across[1] * wobble;
            let sy = self.site.ground.terrain(sx, sz).map_or(y, |g| g.height);
            let h = base_h + (r(0xF11) - 0.5) * 0.16;
            // Inclinaison aléatoire douce (±4,5°) : donne le vécu d'une vieille clôture de pré.
            let lean_x = (r(0xF12) - 0.5) * 0.15;
            let lean_z = (r(0xF13) - 0.5) * 0.15;
            let foot = [sx, sy, sz];
            let top = [sx + lean_x * h, sy + h, sz + lean_z * h];
            (foot, top, h)
        };
        for w in run.windows(2) {
            let (a, b) = (w[0], w[1]);
            let seg = dist2(a.p, b.p);
            if seg < 1e-3 {
                continue;
            }
            let across = [-(b.p[1] - a.p[1]) / seg, (b.p[0] - a.p[0]) / seg];
            while next_at <= along + seg {
                let t = ((next_at - along) / seg).clamp(0.0, 1.0);
                let p = [lerp(a.p[0], b.p[0], t), lerp(a.p[1], b.p[1], t)];
                let y = lerp(a.y, b.y, t);
                stakes.push(make_stake(p, y, across, idx));
                let jitter = (hash2(0xF14, idx, (p[0] * 2.0) as i32) - 0.5) * 0.90;
                next_at += (3.1 + jitter).clamp(2.3, 4.0);
                idx += 1;
            }
            along += seg;
        }
        // Piquet terminal si le dernier tronçon dépasse 1,4 m.
        if let (Some(prev), Some(last)) = (run.get(run.len() - 2), run.last()) {
            let end_dist = stakes.last().map_or(f32::MAX, |(f, _, _)| dist2([f[0], f[2]], last.p));
            if end_dist > 1.4 {
                let seg = dist2(prev.p, last.p).max(1e-3);
                let across = [-(last.p[1] - prev.p[1]) / seg, (last.p[0] - prev.p[0]) / seg];
                stakes.push(make_stake(last.p, last.y, across, idx));
            }
        }
        if stakes.len() < 2 {
            return;
        }

        // Piquets en châtaignier / acacia grisé (prisme rustique à 5 faces, effilé vers la tête).
        const SIDES: usize = 5;
        for (k, &(foot, top, h)) in stakes.iter().enumerate() {
            let r = |salt: u64| hash2(salt, (foot[0] * 8.0) as i32 + k as i32, (foot[2] * 8.0) as i32);
            let r_bot = 0.040 + 0.014 * r(0xF20);
            let r_top = r_bot * (0.72 + 0.14 * r(0xF21));
            let spin = r(0xF22) * std::f32::consts::TAU;
            // Bois grisé / brun délavé, varié d'un piquet à l'autre.
            let tone = 0.58 + 0.24 * r(0xF23);
            let wood = [tone * 1.04, tone * 0.94, tone * 0.80];
            let buried = [
                foot[0] - (top[0] - foot[0]) * (0.18 / h.max(0.5)),
                foot[1] - 0.18,
                foot[2] - (top[2] - foot[2]) * (0.18 / h.max(0.5)),
            ];
            let ring = |center: V3, rad: f32, i: usize| -> V3 {
                let ang = spin + (i as f32 / SIDES as f32) * std::f32::consts::TAU;
                let (s, c) = ang.sin_cos();
                [center[0] + c * rad, center[1], center[2] + s * rad]
            };
            let mesh = self.bank.mesh(
                "barbed_post",
                MaterialId::Bark,
                PhysicsClass::Visual,
                chunk_of(foot[0], foot[2]),
            );
            let tile = MaterialId::Bark.tile_size();
            for i in 0..SIDES {
                let j = (i + 1) % SIDES;
                let ps = [ring(buried, r_bot, j), ring(buried, r_bot, i), ring(top, r_top, i), ring(top, r_top, j)];
                let u0 = i as f32 * 0.08 / tile;
                let u1 = (i + 1) as f32 * 0.08 / tile;
                let vh = (h + 0.18) / tile;
                mesh.push_facet(&ps, &[[u0, 0.0], [u1, 0.0], [u1, vh], [u0, vh]], wood);
            }
            let cap: [V3; SIDES] = std::array::from_fn(|i| ring(top, r_top, SIDES - 1 - i));
            let cap_uv: [V2; SIDES] = std::array::from_fn(|i| {
                let ang = (i as f32 / SIDES as f32) * std::f32::consts::TAU;
                [0.5 + 0.05 * ang.cos(), 0.5 + 0.05 * ang.sin()]
            });
            mesh.push_facet(&cap, &cap_uv, wood.map(|c| c * 1.12));
            // Végétation de bocage au pied des piquets : fougères, herbes hautes/orties, ronces.
            if self.site.relief.main.nearest([foot[0], foot[2]], 85.0).is_some() {
                for j in 0..3 {
                    let s = r(0xF40 + j * 3);
                    if s > 0.86 {
                        continue;
                    }
                    let ang = r(0xF41 + j * 3) * std::f32::consts::TAU;
                    let dist = 0.15 + 0.60 * r(0xF42 + j * 3);
                    let px = foot[0] + ang.cos() * dist;
                    let pz = foot[2] + ang.sin() * dist;
                    if self.site.main_outside([px, pz]) < 0.55 {
                        continue;
                    }
                    let py = self.site.ground.terrain(px, pz).map_or(foot[1], |g| g.height);
                    let sz = r(0xF45 + j);
                    let (model, scale) = match s {
                        v if v < 0.24 => ("fern_a", 0.65 + 0.55 * sz),
                        v if v < 0.42 => ("fern_b", 0.65 + 0.55 * sz),
                        v if v < 0.56 => ("grass_b", 0.72 + 0.50 * sz),
                        v if v < 0.68 => ("grass_c", 0.72 + 0.50 * sz),
                        v if v < 0.76 => ("bush_a", 0.42 + 0.36 * sz),
                        v if v < 0.82 => ("bush_b", 0.38 + 0.34 * sz),
                        _ => ("bush_c", 0.36 + 0.32 * sz),
                    };
                    self.plants.push(Placement {
                        model,
                        pos: [px, py - 0.04, pz],
                        yaw: r(0xF46 + j) * std::f32::consts::TAU,
                        scale,
                    });
                }
            }
        }

        // Trois rangs de fil de fer barbelé légèrement détendu + petits picots croisés.
        let wire_col = [0.22, 0.20, 0.19];
        for (k, w) in stakes.windows(2).enumerate() {
            let ((fa, ta, _), (fb, tb, _)) = (w[0], w[1]);
            let mid_xz = [(fa[0] + fb[0]) * 0.5, (fa[2] + fb[2]) * 0.5];
            let len = dist2([fa[0], fa[2]], [fb[0], fb[2]]).max(0.1);
            let across = [-(fb[2] - fa[2]) / len, (fb[0] - fa[0]) / len];
            // Touffes de fougères, orties, herbes folles et ronces poussant dans les fils.
            if self.site.relief.main.nearest(mid_xz, 85.0).is_some() {
                let cluster = value(0xF60, mid_xz[0] / 14.0, mid_xz[1] / 14.0, 0);
                for m in 0..2 {
                    let r = |salt: u64| {
                        hash2(salt, k as i32 * 5 + m, (mid_xz[0] * 4.0) as i32)
                    };
                    let frac = 0.28 + 0.44 * m as f32 + (r(0xF61) - 0.5) * 0.18;
                    let lat = (r(0xF62) - 0.5) * 0.72;
                    let px = lerp(fa[0], fb[0], frac) + across[0] * lat;
                    let pz = lerp(fa[2], fb[2], frac) + across[1] * lat;
                    if self.site.main_outside([px, pz]) < 0.60 {
                        continue;
                    }
                    let roll = r(0xF63);
                    let thresh = 0.48 + 0.36 * cluster;
                    if roll > thresh {
                        continue;
                    }
                    let py = self.site.ground.terrain(px, pz).map_or(lerp(fa[1], fb[1], frac), |g| g.height);
                    let sz = r(0xF64);
                    let (model, scale) = match roll / thresh {
                        v if v < 0.26 => ("fern_a", 0.65 + 0.55 * sz),
                        v if v < 0.44 => ("fern_b", 0.60 + 0.50 * sz),
                        v if v < 0.60 => ("grass_b", 0.75 + 0.55 * sz),
                        v if v < 0.74 => ("grass_c", 0.70 + 0.50 * sz),
                        v if v < 0.86 => ("bush_a", 0.40 + 0.40 * sz),
                        v if v < 0.95 => ("bush_b", 0.38 + 0.38 * sz),
                        _ => ("hawthorn", 0.36 + 0.24 * sz),
                    };
                    self.plants.push(Placement {
                        model,
                        pos: [px, py - 0.04, pz],
                        yaw: r(0xF65) * std::f32::consts::TAU,
                        scale,
                    });
                }
            }
            let mesh = self.bank.mesh(
                "barbed_wire",
                MaterialId::Metal,
                PhysicsClass::Visual,
                chunk_of(mid_xz[0], mid_xz[1]),
            );
            for (rank, frac) in [0.34f32, 0.61, 0.87].into_iter().enumerate() {
                let pa = [lerp(fa[0], ta[0], frac), lerp(fa[1], ta[1], frac), lerp(fa[2], ta[2], frac)];
                let pb = [lerp(fb[0], tb[0], frac), lerp(fb[1], tb[1], frac), lerp(fb[2], tb[2], frac)];
                let sag = 0.018 + 0.022 * hash2(0xF30 + rank as u64, k as i32, (mid_xz[0] * 4.0) as i32);
                let pm = [(pa[0] + pb[0]) * 0.5, (pa[1] + pb[1]) * 0.5 - sag, (pa[2] + pb[2]) * 0.5];
                for (p0, p1) in [(pa, pm), (pm, pb)] {
                    // Ruban fin vertical visible des deux faces.
                    let hw = 0.0075;
                    let ps = [
                        [p0[0], p0[1] - hw, p0[2]],
                        [p1[0], p1[1] - hw, p1[2]],
                        [p1[0], p1[1] + hw, p1[2]],
                        [p0[0], p0[1] + hw, p0[2]],
                    ];
                    let uvs = [[0.0, 0.0], [1.0, 0.0], [1.0, 0.02], [0.0, 0.02]];
                    mesh.push_facet(&ps, &uvs, wire_col);
                    mesh.push_facet(&[ps[1], ps[0], ps[3], ps[2]], &uvs, wire_col);
                }
                // Petits picots de barbelé sur les deux fils supérieurs.
                if rank >= 1 {
                    let barbs = (len / 0.85).floor().clamp(1.0, 4.0) as usize;
                    for b in 1..=barbs {
                        let t = b as f32 / (barbs + 1) as f32;
                        let sag_t = 4.0 * t * (1.0 - t) * sag;
                        let cx = lerp(pa[0], pb[0], t);
                        let cy = lerp(pa[1], pb[1], t) - sag_t;
                        let cz = lerp(pa[2], pb[2], t);
                        let d = 0.018;
                        let ps = [
                            [cx - across[0] * d, cy - d, cz - across[1] * d],
                            [cx + across[0] * d, cy - d * 0.4, cz + across[1] * d],
                            [cx + across[0] * d, cy + d, cz + across[1] * d],
                            [cx - across[0] * d, cy + d * 0.4, cz - across[1] * d],
                        ];
                        let uvs = [[0.0, 0.0], [0.05, 0.0], [0.05, 0.05], [0.0, 0.05]];
                        mesh.push_facet(&ps, &uvs, wire_col);
                        mesh.push_facet(&[ps[1], ps[0], ps[3], ps[2]], &uvs, wire_col);
                    }
                }
            }
        }
        // Clôture souple : freine en cas de sortie de route sans bloquer comme un mur en béton.
        self.collide(run, base_h, 0.08, 0.85);
    }

    /// Clôture métallique légère (poteaux + deux lisses horizontales).
    pub fn fence(&mut self, run: &[Post], height: f32) {
        let h = height.clamp(0.8, 2.5);
        for w in run.windows(2) {
            let (a, b) = (w[0], w[1]);
            let mid = [(a.p[0] + b.p[0]) * 0.5, (a.p[1] + b.p[1]) * 0.5];
            let mesh = self.bank.mesh(
                "fence",
                MaterialId::Metal,
                PhysicsClass::Wall,
                chunk_of(mid[0], mid[1]),
            );
            mesh.push_box(
                [a.p[0] - 0.035, a.y - 0.2, a.p[1] - 0.035],
                [a.p[0] + 0.035, a.y + h, a.p[1] + 0.035],
                1.0,
                [0.45, 0.48, 0.46],
            );
            let len = dist2(a.p, b.p).max(1e-3);
            let r = [-(b.p[1] - a.p[1]) / len * 0.025, (b.p[0] - a.p[0]) / len * 0.025];
            for frac in [0.48, 0.92] {
                let ya = a.y + h * frac;
                let yb = b.y + h * frac;
                let ps = [
                    [a.p[0] - r[0], ya - 0.03, a.p[1] - r[1]],
                    [b.p[0] - r[0], yb - 0.03, b.p[1] - r[1]],
                    [b.p[0] - r[0], yb + 0.03, b.p[1] - r[1]],
                    [a.p[0] - r[0], ya + 0.03, a.p[1] - r[1]],
                ];
                let uvs = [[0.0, 0.0], [len, 0.0], [len, 0.06], [0.0, 0.06]];
                mesh.push_facet(&ps, &uvs, [0.55, 0.58, 0.56]);
                let back = [ps[1], ps[0], ps[3], ps[2]];
                mesh.push_facet(&back, &uvs, [0.55, 0.58, 0.56]);
            }
        }
        self.collide(run, h, 0.08, 0.25);
    }

    /// Glissière métallique à profil ondulé, visible des deux côtés. `run` porte la ligne de la
    /// lisse (voir `beam`) ; seuls les poteaux descendent chercher le sol.
    fn rail(&mut self, run: &[Post], side: f32) {
        const PROFILE: [V2; 5] =
            [[0.0, 0.77], [0.07, 0.68], [0.01, 0.61], [0.07, 0.54], [0.0, 0.45]];
        let sides = offsets(run);
        for i in 0..run.len() - 1 {
            let (a, b) = (&run[i], &run[i + 1]);
            let chunk = chunk_of(a.p[0], a.p[1]);
            let mesh = self.bank.mesh("rail", MaterialId::Metal, PhysicsClass::Wall, chunk);
            // Extrémités enterrées en pente douce.
            let sink = |k: usize| {
                let e = k.min(run.len() - 1 - k) as f32;
                (1.0 - e / 2.0).max(0.0) * 0.55
            };
            // Profil métallique galvanisé vieilli : creux plus sombres, arêtes qui accrochent le ciel.
            let steel = |y: f32, out: f32, k: usize| -> V3 {
                let wear = 0.88 + 0.22 * value(77, a.p[0] * 0.35 + k as f32 * 0.17, a.p[1] * 0.35, 0);
                let ao = lerp(0.68, 1.0, ((y - 0.45) / 0.32).clamp(0.0, 1.0));
                let ridge = lerp(0.84, 1.06, (out / 0.07).clamp(0.0, 1.0));
                let s = 0.50 * wear * ao * ridge;
                [s * 0.96, s * 0.99, s * 1.03]
            };
            for w in PROFILE.windows(2) {
                let vertex = |q: &Post, d: V2, c: V2, k: usize, back: bool| {
                    let o = -side * c[0];
                    let slope = [w[0][1] - w[1][1], w[0][0] - w[1][0]];
                    let n =
                        normalize([-side * d[0] * slope[0], -slope[1], -side * d[1] * slope[0]]);
                    Vertex {
                        p: [q.p[0] + d[0] * o, q.y + c[1] - sink(k), q.p[1] + d[1] * o],
                        n: if back { n.map(|v| -v) } else { n },
                        uv: [k as f32 * 2.0, -c[1]],
                        c: steel(c[1], c[0], k),
                    }
                };
                for back in [false, true] {
                    let mut quad = [
                        vertex(a, sides[i], w[1], i, back),
                        vertex(b, sides[i + 1], w[1], i + 1, back),
                        vertex(b, sides[i + 1], w[0], i + 1, back),
                        vertex(a, sides[i], w[0], i, back),
                    ];
                    // Face avant tournée vers la chaussée.
                    if (side < 0.0) == back {
                        quad.reverse();
                    }
                    mesh.push_fan(&quad);
                }
            }
            if i % 2 == 0 {
                let d = sides[i];
                let c = [a.p[0] + side * d[0] * 0.09, a.p[1] + side * d[1] * 0.09];
                let soil = self.site.ground.terrain(c[0], c[1]).map_or(a.y, |g| g.height);
                mesh.push_box(
                    [c[0] - 0.05, soil.min(a.y) - 0.4, c[1] - 0.05],
                    [c[0] + 0.05, a.y + 0.72 - sink(i), c[1] + 0.05],
                    1.0,
                    [0.36, 0.38, 0.40],
                );
            }
        }
        self.collide(run, 0.8, 0.1, 0.15);
    }
}

/// Ligne d'une glissière en chaque nœud de la route : écart à l'axe et altitude de référence.
/// Elle suit le profil lissé de la chaussée, pas le terrain à son pied : ni les bosses de
/// l'accotement, ni les fossés, ni les variations de largeur ne la font onduler.
fn beam(path: &Path, side: f32) -> Vec<V2> {
    let n = path.nodes.len();
    // Fenêtre de `r` nœuds de part et d'autre, resserrée aux bouts d'une route ouverte.
    let window = |i: usize, r: usize| {
        let r = if path.closed { r.min((n - 1) / 2) } else { r.min(i).min(n - 1 - i) };
        (0..=2 * r).map(move |k| (i + n + k - r) % n)
    };
    let mean = |v: &[f32], r: usize| -> Vec<f32> {
        (0..n)
            .map(|i| window(i, r).map(|k| v[k]).sum::<f32>() / window(i, r).count() as f32)
            .collect()
    };
    // Le plus large du voisinage, puis la moyenne : jamais plus près que l'écart voulu.
    let gap = |k: usize| path.nodes[k].half + path.section.extra() + RAIL_GAP;
    let wide: Vec<f32> = (0..n).map(|i| window(i, 5).map(gap).fold(gap(i), f32::max)).collect();
    let away = mean(&wide, 5);
    let edge: Vec<f32> = path
        .nodes
        .iter()
        .zip(&away)
        .map(|(node, l)| Node { ditch: [0.0; 2], ..*node }.at(&path.section, side * l)[1])
        .collect();
    let level = mean(&mean(&edge, 3), 3);
    away.into_iter().zip(level).map(|(l, y)| [l, y - RAIL_SET]).collect()
}

/// Altitude du faîte en chaque point : bosselé de près, affaissé de loin en loin et éboulé
/// aux deux bouts. `wear` : part de hauteur qui varie ; un mur entretenu garde ses bouts.
fn crests(run: &[Post], height: f32, wear: f32) -> Vec<f32> {
    let last = run.len() - 1;
    let crest = |(i, q): (usize, &Post)| {
        let rough = 0.09 * value(71, q.p[0] * 0.9, q.p[1] * 0.9, 0);
        let sunk = (wear - 0.09) * value(72, q.p[0] * 0.11, q.p[1] * 0.11, 0);
        let fallen = if wear > 0.1 { [0.62, 0.24, 0.07] } else { [0.0; 3] };
        let end = fallen.get(i.min(last - i)).copied().unwrap_or(0.0);
        q.y + height * (1.0 + rough + 1.4 * sunk.min(0.0)) * (1.0 - end)
    };
    run.iter().enumerate().map(crest).collect()
}

fn spread(v: &[bool], r: usize) -> Vec<bool> {
    (0..v.len())
        .map(|i| v[i.saturating_sub(r)..(i + r + 1).min(v.len())].iter().any(|b| *b))
        .collect()
}

/// Vecteurs unitaires vers la droite de la ligne en chaque point.
fn offsets(run: &[Post]) -> Vec<V2> {
    (0..run.len())
        .map(|i| {
            let (a, b) = (run[i.saturating_sub(1)].p, run[(i + 1).min(run.len() - 1)].p);
            let l = dist2(a, b).max(1e-6);
            [-(b[1] - a[1]) / l, (b[0] - a[0]) / l]
        })
        .collect()
}
