//! Bâtiments extrudés : murs, ouvertures, toits et cheminées.

use crate::geom::{MeshBank, Polygon, V2, V3, Vertex, chunk_of, dist2, lerp, triangulate};
use crate::map::Building;
use crate::noise::Rng;
use crate::relief::Relief;
use crate::{Collider, ColliderShape, GroundIndex, MaterialId, MeshData, PhysicsClass};
use track_core::{BuildingKind, RoofKind, SurfaceType};

const EAVES: f32 = 0.4;
/// Au-delà de cette distance à la spéciale, façades simplifiées.
const DETAIL_REACH: f32 = 95.0;
const TIMBER: V3 = [0.98, 0.66, 0.42];
const STONE: V3 = [0.98, 0.95, 0.88];

/// Emprise rectangulaire orientée : centre, axe long, demi-dimensions.
pub struct Rect {
    pub center: V2,
    pub axis: V2,
    pub half: V2,
}

impl Rect {
    /// Plus petit rectangle aligné sur un côté, si le contour le remplit presque.
    pub fn fit(poly: &Polygon) -> Option<Self> {
        let rect = Self::around(poly);
        let area = 4.0 * rect.half[0] * rect.half[1];
        (poly.signed_area().abs() > 0.9 * area).then_some(rect)
    }

    /// Plus petit rectangle aligné sur un côté du contour.
    pub fn around(poly: &Polygon) -> Self {
        let mut best: Option<(f32, Self)> = None;
        for (a, b) in poly.edges() {
            let l = dist2(a, b);
            let u = [(b[0] - a[0]) / l, (b[1] - a[1]) / l];
            let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
            for p in &poly.ring {
                let q = [p[0] * u[0] + p[1] * u[1], p[1] * u[0] - p[0] * u[1]];
                for k in 0..2 {
                    lo[k] = lo[k].min(q[k]);
                    hi[k] = hi[k].max(q[k]);
                }
            }
            let size = [hi[0] - lo[0], hi[1] - lo[1]];
            let area = size[0] * size[1];
            if best.as_ref().is_none_or(|(s, _)| area < *s) {
                let m = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];
                let center = [m[0] * u[0] - m[1] * u[1], m[0] * u[1] + m[1] * u[0]];
                let rect = if size[0] >= size[1] {
                    Self { center, axis: u, half: [size[0] * 0.5, size[1] * 0.5] }
                } else {
                    Self { center, axis: [-u[1], u[0]], half: [size[1] * 0.5, size[0] * 0.5] }
                };
                best = Some((area, rect));
            }
        }
        best.expect("un contour a des côtés").1
    }

    pub fn at(&self, u: f32, v: f32) -> V2 {
        let a = self.axis;
        [self.center[0] + a[0] * u - a[1] * v, self.center[1] + a[1] * u + a[0] * v]
    }
}

struct Style {
    kind: BuildingKind,
    wall: MaterialId,
    wall_tint: V3,
    roof: MaterialId,
    roof_tint: V3,
    shutters: V3,
    /// Étage et pignons en bois, larges débords, balcon.
    chalet: bool,
    /// Assez près de la spéciale pour modéliser menuiseries et chaînages.
    detailed: bool,
}

impl Style {
    /// Débord de toit à l'égout, puis au pignon.
    fn overhang(&self) -> [f32; 2] {
        if self.chalet { [0.75, 0.85] } else { [EAVES, 0.3] }
    }

    fn gable(&self) -> (MaterialId, V3) {
        if self.chalet { (MaterialId::Bark, TIMBER) } else { (self.wall, self.wall_tint) }
    }
}

fn srgb_to_linear(rgb: [u8; 3]) -> V3 {
    rgb.map(|c| {
        let s = c as f32 / 255.0;
        if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    })
}

impl Style {
    fn for_building(b: &Building, altitude: f32, detailed: bool, rng: &mut Rng) -> Self {
        // Palette variée de bourgs d'Auvergne : blanc cassé, crème chaud, gris pierre, ocre clair.
        let plaster = [
            [0.97, 0.95, 0.91],
            [0.95, 0.89, 0.79],
            [0.80, 0.79, 0.76],
            [0.88, 0.80, 0.67],
            [0.92, 0.91, 0.88],
        ];
        let colors = [
            [0.08, 0.16, 0.11],
            [0.18, 0.11, 0.07],
            [0.12, 0.17, 0.21],
            [0.34, 0.33, 0.30],
        ];
        let pick = |r: f32, n: usize| ((r * n as f32) as usize).min(n - 1);
        let light = rng.range(0.88, 1.06);
        let (default_wall, default_wt, default_roof, default_rt) = match b.kind {
            BuildingKind::Industrial => {
                (MaterialId::Metal, [0.76, 0.78, 0.80], MaterialId::Metal, [0.42, 0.45, 0.48])
            }
            BuildingKind::Commercial => {
                (MaterialId::Plaster, [0.90, 0.88, 0.84], MaterialId::RoofSlate, [0.65, 0.68, 0.72])
            }
            BuildingKind::Church => (
                MaterialId::DryStone,
                [0.96, 0.94, 0.88],
                MaterialId::RoofSlate,
                [0.55, 0.58, 0.65],
            ),
            BuildingKind::Apartments => (
                MaterialId::Plaster,
                plaster[pick(rng.unit(), plaster.len())],
                MaterialId::RoofSlate,
                [light; 3],
            ),
            BuildingKind::Garage => {
                (MaterialId::Plaster, [0.84, 0.82, 0.78], MaterialId::RoofTile, [light; 3])
            }
            BuildingKind::House => {
                let stone = rng.unit() < 0.42;
                let slate = rng.unit() < 0.34;
                let roof_tint = if slate {
                    [light; 3]
                } else {
                    [light * rng.range(0.88, 1.04), light * rng.range(0.78, 0.94), light * rng.range(0.70, 0.86)]
                };
                (
                    if stone { MaterialId::DryStone } else { MaterialId::Plaster },
                    if stone { [light * 0.96; 3] } else { plaster[pick(rng.unit(), plaster.len())] },
                    if slate { MaterialId::RoofSlate } else { MaterialId::RoofTile },
                    roof_tint,
                )
            }
        };
        let (wall, wall_tint) = match b.wall_color {
            Some(rgb) => (MaterialId::Plaster, srgb_to_linear(rgb)),
            None => (default_wall, default_wt),
        };
        let (roof, roof_tint) = match b.roof_color {
            Some(rgb) => {
                let mat = if b.kind == BuildingKind::Industrial {
                    MaterialId::Metal
                } else {
                    MaterialId::RoofTile
                };
                // Teinte tuile/métal contenue pour éviter les toits rouge fluo.
                let lin = srgb_to_linear(rgb);
                (mat, lin.map(|v| (v * 1.12).clamp(0.08, 0.92)))
            }
            None => (default_roof, default_rt),
        };
        // Chalets bois réservés à la haute montagne (> 1 280 m) : les villages de moyenne
        // montagne (Auvergne, Massif central, Jura…) gardent pierre, crépi et ardoise/tuile.
        let chalet = b.kind == BuildingKind::House
            && b.wall_color.is_none()
            && b.roof == RoofKind::Gabled
            && altitude > 1_280.0
            && crate::noise::mix(b.id as u64) % 10 < 6;
        Self {
            chalet,
            detailed,
            kind: b.kind,
            wall,
            wall_tint,
            roof,
            roof_tint,
            shutters: colors[pick(rng.unit(), 4)],
        }
    }
}

struct Site<'a> {
    bank: &'a mut MeshBank,
    chunk: (i32, i32),
}

impl Site<'_> {
    /// Menuiseries et ornements en saillie : aucun effet sur la conduite.
    fn trim(&mut self, material: MaterialId) -> &mut MeshData {
        self.bank.mesh("facade", material, PhysicsClass::Visual, self.chunk)
    }

    fn mesh(&mut self, material: MaterialId) -> &mut MeshData {
        self.bank.mesh("building", material, PhysicsClass::Wall, self.chunk)
    }

    /// Facette dont les UV suivent la plus grande pente (toits) ou l'horizontale.
    fn face(&mut self, material: MaterialId, ps: &[V3], along: V2, c: V3) {
        let tile = material.tile_size();
        let uvs: Vec<V2> = ps
            .iter()
            .map(|p| {
                let d = [p[0] - ps[0][0], p[2] - ps[0][2]];
                let u = d[0] * along[0] + d[1] * along[1];
                let across = d[0] * along[1] - d[1] * along[0];
                [u / tile, -across.hypot(p[1] - ps[0][1]).copysign(p[1] - ps[0][1]) / tile]
            })
            .collect();
        self.mesh(material).push_facet(ps, &uvs, c);
    }
}

/// Retire uniquement les bâtiments réellement traversés par l'axe d'une route.
/// Les maisons de village accolées au bord de chaussée sont conservées (leur façade
/// est recalée juste au bord dans [`build`] si le cadastre OSM déborde légèrement).
pub fn usable(relief: &Relief, b: &Building) -> bool {
    let mid = [(b.ring.min[0] + b.ring.max[0]) * 0.5, (b.ring.min[1] + b.ring.max[1]) * 0.5];
    let reach = dist2(b.ring.min, b.ring.max) * 0.5 + 12.0;
    let clear = |path: &crate::path::Path, center_margin: f32, lane_frac: f32| {
        if !path.may_reach(mid, reach) {
            return true;
        }
        // L'axe central ne doit pas traverser franchement l'intérieur du bâtiment.
        let center_ok = path
            .nearest(mid, reach)
            .is_none_or(|h| b.ring.sdf([h.node.pos[0], h.node.pos[2]]) > -center_margin);
        if !center_ok {
            return false;
        }
        // Aucun mur ne doit barrer plus de la moitié de la chaussée.
        b.ring.edges().all(|(a, c)| {
            let n = (dist2(a, c) / 1.5).ceil().max(1.0) as usize;
            (0..n).all(|k| {
                let t = k as f32 / n as f32;
                let p = [lerp(a[0], c[0], t), lerp(a[1], c[1], t)];
                path.nearest(p, 16.0).is_none_or(|h| h.gap > h.node.half * lane_frac)
            })
        })
    };
    clear(&relief.main, 0.35, 0.45) && relief.roads.iter().all(|r| clear(r, 0.85, 0.20))
}

pub fn build(
    list: &[&Building],
    relief: &Relief,
    ground: &GroundIndex,
    bank: &mut MeshBank,
    colliders: &mut Vec<Collider>,
) {
    for b in list {
        let mut rng = Rng::new(relief.project.seed ^ (b.id as u64).wrapping_mul(0x5851));
        let mid = [(b.ring.min[0] + b.ring.max[0]) * 0.5, (b.ring.min[1] + b.ring.max[1]) * 0.5];
        let altitude = ground.terrain(mid[0], mid[1]).map_or(0.0, |g| g.height);
        let road = relief.main.nearest(mid, DETAIL_REACH);
        let style = Style::for_building(b, altitude, road.is_some(), &mut rng);
        // Si une maison accolée frôle ou mord légèrement sur la chaussée (décalage cadastre/spline),
        // on recule doucement ses sommets au ras du bord avant de calculer le toit, pour garder
        // murs et toiture parfaitement alignés sans obstruer la voie.
        let mut raw = b.ring.ring.clone();
        let mut nudged = false;
        for p in &mut raw {
            if let Some(h) = relief.main.nearest(*p, 14.0) {
                let wanted = h.node.half + 0.16;
                if h.gap < wanted {
                    let sign = if h.lateral >= 0.0 { 1.0 } else { -1.0 };
                    let push = wanted - h.gap;
                    p[0] += h.node.right[0] * sign * push;
                    p[1] += h.node.right[1] * sign * push;
                    nudged = true;
                }
            }
        }
        let Some(poly) = Polygon::new(raw) else { continue };
        if poly.signed_area().abs() < 2.5 {
            continue;
        }
        let rect = Rect::fit(&poly).filter(|r| {
            !nudged
                || [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].into_iter().all(|(sx, sy)| {
                    let p = r.at(sx * r.half[0], sy * r.half[1]);
                    relief.main.nearest(p, 14.0).is_none_or(|h| h.gap >= h.node.half + 0.12)
                })
        });
        // Contour dans le sens horaire vu du dessus : l'extérieur est à gauche.
        let mut ring = match &rect {
            Some(r) => {
                let [u, v] = r.half;
                vec![r.at(-u, -v), r.at(u, -v), r.at(u, v), r.at(-u, v)]
            }
            None => poly.ring.clone(),
        };
        if poly.signed_area() < 0.0 && rect.is_none() {
            ring.reverse();
        }
        let heights: Vec<f32> =
            ring.iter().filter_map(|p| ground.terrain(p[0], p[1])).map(|h| h.height).collect();
        if heights.is_empty() {
            continue;
        }
        let low = heights.iter().copied().fold(f32::MAX, f32::min);
        let high = heights.iter().copied().fold(f32::MIN, f32::max);
        let floor = lerp(low, high, 0.7) + 0.15;
        let span = rect.as_ref().map_or(3.0, |r| r.half[1]);
        // Pente douce (~28°) sur les toits de village ; pente alpine réservée aux chalets.
        let pitch = if style.chalet { 0.75 } else { 0.56 };
        let rise = if b.roof == RoofKind::Flat { 0.0 } else { (span * pitch).clamp(0.75, 3.6) };
        let eaves = (floor + (b.height - rise * 0.8).max(2.6)).max(high + 2.0);
        let mut site = Site { bank, chunk: chunk_of(mid[0], mid[1]) };

        let n = ring.len();
        for i in 0..n {
            let (a, c) = (ring[i], ring[(i + 1) % n]);
            wall(&mut site, &style, a, c, [low - 0.6, floor, eaves], &mut rng);
            colliders.push(Collider {
                shape: ColliderShape::Capsule { a, b: c, radius: 0.15 },
                y: [low - 0.6, eaves],
                softness: 0.0,
            });
        }
        match (&rect, b.roof) {
            (Some(r), RoofKind::Gabled) => gabled(&mut site, &style, r, eaves, rise),
            (Some(r), RoofKind::Hipped) => hipped(&mut site, &style, r, eaves, rise),
            (_, RoofKind::Flat) => flat(&mut site, &style, &ring, eaves),
            _ => sloped(&mut site, &style, &ring, eaves),
        }
        if let (Some(r), Some(hit), RoofKind::Gabled, true) =
            (&rect, &road, b.roof, rise > 1.5 && b.kind != BuildingKind::Industrial)
        {
            let to_road = [hit.node.pos[0] - r.center[0], hit.node.pos[2] - r.center[1]];
            let facing = to_road[0] * r.axis[0] + to_road[1] * r.axis[1] > 0.0;
            for s in [-1.0f32, 1.0] {
                attic(&mut site, &style, r, s, [floor, eaves, rise], facing == (s > 0.0), ground);
            }
        }
        if let (Some(r), true) =
            (&rect, b.roof != RoofKind::Flat && b.kind == BuildingKind::House && b.height < 12.0)
        {
            let u = r.half[0] * rng.range(-0.55, 0.55);
            let c = r.at(u, r.half[1] * 0.25);
            let top = eaves + rise + 0.55;
            let mesh = site.mesh(MaterialId::DryStone);
            mesh.push_box(
                [c[0] - 0.35, eaves + 0.1, c[1] - 0.35],
                [c[0] + 0.35, top, c[1] + 0.35],
                2.0,
                [0.9; 3],
            );
            if style.detailed {
                // Couronnement et mitrons.
                let stone = site.trim(MaterialId::DryStone);
                stone.push_box(
                    [c[0] - 0.44, top, c[1] - 0.44],
                    [c[0] + 0.44, top + 0.10, c[1] + 0.44],
                    2.0,
                    STONE,
                );
                let pots = site.trim(MaterialId::RoofTile);
                for o in [-0.16f32, 0.16] {
                    let foot = [c[0] + o, top + 0.08, c[1]];
                    let tip = [foot[0], foot[1] + 0.34, foot[2]];
                    pots.push_cone(foot, tip, 0.11, 0.085, 8, [1.0; 3]);
                }
                // Antenne râteau discrète sur environ un tiers des cheminées de village.
                if rng.unit() < 0.38 {
                    let ant = site.trim(MaterialId::Metal);
                    let dark_m = [0.22, 0.24, 0.26];
                    let mx = c[0] + 0.26;
                    let mz = c[1];
                    ant.push_box([mx - 0.015, top, mz - 0.015], [mx + 0.015, top + 1.55, mz + 0.015], 1.0, dark_m);
                    ant.push_box([mx - 0.45, top + 1.38, mz - 0.012], [mx + 0.45, top + 1.41, mz + 0.012], 1.0, dark_m);
                    for bx in [-0.36f32, -0.14, 0.14, 0.36] {
                        ant.push_box([mx + bx - 0.01, top + 1.37, mz - 0.26], [mx + bx + 0.01, top + 1.41, mz + 0.26], 1.0, dark_m);
                    }
                }
            }
        }
        // Fenêtre de toit (Velux) sur une partie des toits à deux pans de village.
        if let (Some(r), RoofKind::Gabled, true) =
            (&rect, b.roof, style.detailed && b.kind == BuildingKind::House && rise > 1.2 && rng.unit() < 0.40)
        {
            let [u, v] = r.half;
            let k = rise / v.max(0.5);
            let s_side = if rng.unit() < 0.5 { 1.0f32 } else { -1.0 };
            let su = u * rng.range(-0.35, 0.35);
            let sv = v * 0.48;
            let hw = 0.42f32;
            let hd = 0.52f32;
            let lift = 0.05;
            let roof_y = |vv: f32| eaves + rise - vv.abs() * k + lift;
            let mut quad = [
                at(r.at(su - hw, s_side * (sv + hd)), roof_y(sv + hd)),
                at(r.at(su + hw, s_side * (sv + hd)), roof_y(sv + hd)),
                at(r.at(su + hw, s_side * (sv - hd)), roof_y(sv - hd)),
                at(r.at(su - hw, s_side * (sv - hd)), roof_y(sv - hd)),
            ];
            if s_side < 0.0 {
                quad.reverse();
            }
            site.face(MaterialId::Water, &quad, r.axis, [0.05, 0.08, 0.12]);
        }
    }
}

fn at(p: V2, y: f32) -> V3 {
    [p[0], y, p[1]]
}

/// Plan de façade : `s` le long du mur, `h` en altitude, `o` vers l'extérieur.
struct Facade {
    a: V2,
    u: V2,
    out: V2,
}

impl Facade {
    fn new(a: V2, b: V2) -> Self {
        let len = dist2(a, b);
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        Self { a, u, out: [u[1], -u[0]] }
    }

    fn point(&self, s: f32, h: f32, o: f32) -> V3 {
        let (a, u, out) = (self.a, self.u, self.out);
        [a[0] + u[0] * s + out[0] * o, h, a[1] + u[1] * s + out[1] * o]
    }

    fn quad(&self, m: &mut MeshData, tile: f32, s: [f32; 2], h: [f32; 2], o: f32, c: V3) {
        let ps = [(1, 0), (0, 0), (0, 1), (1, 1)].map(|(i, j)| self.point(s[i], h[j], o));
        let uvs = [[s[1], h[0]], [s[0], h[0]], [s[0], h[1]], [s[1], h[1]]]
            .map(|q| [-q[0] / tile, -q[1] / tile]);
        m.push_facet(&ps, &uvs, c);
    }

    /// Mur vieilli : terre projetée au pied, coulures sous l'égout, plages plus ternes.
    /// `ground` et `eaves` situent le pied et le haut de la façade entière.
    #[allow(clippy::too_many_arguments)]
    fn aged(
        &self,
        m: &mut MeshData,
        tile: f32,
        s: [f32; 2],
        h: [f32; 2],
        [ground, eaves]: [f32; 2],
        c: V3,
        seed: u64,
    ) {
        let columns = ((s[1] - s[0]) / 0.45).ceil().clamp(1.0, 80.0) as usize;
        let rows = ((h[1] - h[0]) / 0.6).ceil().clamp(1.0, 24.0) as usize;
        let draw =
            |k: u64| (crate::noise::mix(seed ^ k.wrapping_mul(0x9E37)) % 1024) as f32 / 1023.0;
        let vertex = |i: usize, j: usize| {
            let x = lerp(s[0], s[1], i as f32 / columns as f32);
            let y = lerp(h[0], h[1], j as f32 / rows as f32);
            let speck = draw((i * 131 + j) as u64);
            // Une coulure sur trois descend loin du toit.
            let run = 0.35 + 2.4 * draw(7_000 + i as u64).powi(4);
            let drip =
                (1.0 - (eaves - y) / run).clamp(0.0, 1.0) * (0.4 + 0.6 * draw(900 + i as u64));
            let splash =
                (1.0 - (y - ground) / (0.7 + 0.8 * draw(5_000 + i as u64))).clamp(0.0, 1.0);
            let shade = 1.0 - 0.08 * speck - 0.24 * drip;
            let earth = 0.36 * splash;
            let k = [[1.0, 0.70], [1.0, 0.58], [1.0, 0.44]].map(|[a, b]| lerp(a, b, earth) * shade);
            Vertex {
                p: self.point(x, y, 0.0),
                n: [self.out[0], 0.0, self.out[1]],
                uv: [-x / tile, -y / tile],
                c: std::array::from_fn(|q| c[q] * k[q]),
            }
        };
        for j in 0..rows {
            for i in 0..columns {
                m.push_fan(&[
                    vertex(i + 1, j),
                    vertex(i, j),
                    vertex(i, j + 1),
                    vertex(i + 1, j + 1),
                ]);
            }
        }
    }

    /// Relief plaqué au mur, de `o[0]` à `o[1]` : toutes les faces sauf le dos.
    fn block(
        &self,
        site: &mut Site,
        material: MaterialId,
        s: [f32; 2],
        h: [f32; 2],
        o: [f32; 2],
        c: V3,
    ) {
        let tile = material.tile_size();
        let m = site.trim(material);
        self.quad(m, tile, s, h, o[1], c);
        let p = |i: usize, j: usize, k: usize| self.point(s[i], h[j], o[k]);
        let d = (o[1] - o[0]) / tile;
        let (w, t) = ((s[1] - s[0]) / tile, (h[1] - h[0]) / tile);
        let side = [[0.0, 0.0], [d, 0.0], [d, -t], [0.0, -t]];
        let flat = [[0.0, 0.0], [w, 0.0], [w, d], [0.0, d]];
        m.push_facet(&[p(0, 0, 1), p(0, 0, 0), p(0, 1, 0), p(0, 1, 1)], &side, c);
        m.push_facet(&[p(1, 0, 0), p(1, 0, 1), p(1, 1, 1), p(1, 1, 0)], &side, c);
        m.push_facet(&[p(1, 1, 1), p(0, 1, 1), p(0, 1, 0), p(1, 1, 0)], &flat, c);
        m.push_facet(&[p(0, 0, 1), p(1, 0, 1), p(1, 0, 0), p(0, 0, 0)], &flat, c);
    }

    /// Fenêtre française : vitrage sombre profond, cadre fin, appui et linteau en pierre.
    fn window(&self, site: &mut Site, s: f32, half: f32, h: [f32; 2], wood: V3) {
        let white = MaterialId::WhitePaint;
        // Fond de tableau sombre + vitrage profond (évite l'aspect autocollant bleu clair).
        let m = site.trim(MaterialId::Water);
        self.quad(m, 8.0, [s - half, s + half], h, 0.012, [0.045, 0.060, 0.085]);
        for q in [[s - half - 0.02, s - half + 0.04], [s + half - 0.04, s + half + 0.02]] {
            self.block(site, white, q, h, [0.0, 0.040], wood);
        }
        for y in [h[0], h[1] - 0.045] {
            self.block(site, white, [s - half, s + half], [y, y + 0.045], [0.0, 0.038], wood);
        }
        let m = site.trim(white);
        self.quad(m, 1.0, [s - 0.022, s + 0.022], [h[0] + 0.04, h[1] - 0.04], 0.026, wood);
        let bar = lerp(h[0], h[1], 0.64);
        self.quad(m, 1.0, [s - half + 0.04, s + half - 0.04], [bar, bar + 0.025], 0.024, wood);
        let stone = MaterialId::Plaster;
        let wide = [s - half - 0.10, s + half + 0.10];
        self.block(site, stone, wide, [h[0] - 0.09, h[0]], [0.0, 0.11], STONE);
        self.block(site, stone, wide, [h[1], h[1] + 0.13], [0.0, 0.04], STONE);
    }

    /// Volet à lames : cadre plein et deux barres.
    fn shutter(&self, site: &mut Site, s: [f32; 2], h: [f32; 2], c: V3) {
        let white = MaterialId::WhitePaint;
        self.block(site, white, s, h, [0.02, 0.055], c);
        let m = site.trim(white);
        let dark = c.map(|v| v * 0.55);
        let n = 5;
        for k in 0..n {
            let y = lerp(h[0] + 0.08, h[1] - 0.08, k as f32 / (n - 1) as f32);
            self.quad(m, 1.0, [s[0] + 0.05, s[1] - 0.05], [y - 0.02, y + 0.02], 0.058, dark);
        }
    }

    /// Jardinière fleurie posée sur l'appui.
    fn planter(&self, site: &mut Site, s: f32, half: f32, y: f32, rng: &mut Rng) {
        self.block(
            site,
            MaterialId::Bark,
            [s - half, s + half],
            [y, y + 0.17],
            [0.05, 0.25],
            TIMBER,
        );
        let bloom = if rng.unit() < 0.7 { [0.72, 0.02, 0.04] } else { [0.80, 0.22, 0.42] };
        let n = (half * 11.0) as usize;
        for k in 0..n {
            let x = lerp(s - half + 0.05, s + half - 0.05, (k as f32 + 0.5) / n as f32);
            let r = rng.range(0.05, 0.09);
            let c = if k % 3 == 1 {
                [0.05, 0.12, 0.02]
            } else {
                bloom.map(|v| v * rng.range(0.8, 1.1))
            };
            let low = y + rng.range(0.10, 0.17);
            let near = rng.range(0.20, 0.33);
            self.block(
                site,
                MaterialId::WhitePaint,
                [x - r, x + r],
                [low, low + 1.9 * r],
                [0.06, near],
                c,
            );
        }
    }
}

/// Pignon : porte-fenêtre et balcon des chalets côté route, sinon fenêtre de comble.
/// `y` = plancher, égout, hauteur du comble.
fn attic(
    site: &mut Site,
    style: &Style,
    r: &Rect,
    s: f32,
    y: [f32; 3],
    front: bool,
    ground: &GroundIndex,
) {
    let [floor, eaves, rise] = y;
    let [u, v] = r.half;
    // Même sens de parcours que les murs : l'extérieur est à gauche.
    let face = Facade::new(r.at(u * s, -v * s), r.at(u * s, v * s));
    let mid = v;
    // Un balcon ne surplombe jamais une chaussée.
    let clear = [0.1, 0.5, 0.9].iter().all(|t| {
        let p = face.point(2.0 * v * t, 0.0, 1.9);
        ground.hit(p[0], p[2]).is_some_and(|g| g.surface == SurfaceType::Grass)
    });
    if !(style.chalet && front && clear && rise > 2.0 && v > 2.2) {
        if rise > 1.9 {
            let h = [eaves + 0.25, eaves + 0.25 + (rise * 0.36).min(1.0)];
            face.window(site, mid, 0.36, h, [0.85; 3]);
        }
        return;
    }
    let wood = MaterialId::Bark;
    let deck = (eaves - 0.25).max(floor + 2.35);
    let top = (deck + 2.05).min(eaves + rise * 0.72);
    face.window(site, mid, 0.62, [deck + 0.12, top], [0.80, 0.62, 0.42]);
    let half = (v * 0.86).min(4.0);
    let ends = [mid - half, mid + half];
    face.block(site, wood, ends, [deck - 0.10, deck], [0.0, 1.10], TIMBER);
    for k in 0..4 {
        let x = lerp(ends[0] + 0.15, ends[1] - 0.15, k as f32 / 3.0);
        face.block(
            site,
            wood,
            [x - 0.07, x + 0.07],
            [deck - 0.27, deck - 0.10],
            [0.0, 1.0],
            [0.8, 0.52, 0.33],
        );
    }
    // Garde-corps : lisses, puis planches découpées devant et sur les côtés.
    let rail = [0.9, 0.6, 0.38];
    for h in [[deck + 0.12, deck + 0.18], [deck + 0.92, deck + 1.0]] {
        face.block(site, wood, ends, h, [1.0, 1.08], rail);
        for x in ends {
            face.block(site, wood, [x - 0.03, x + 0.03], h, [0.0, 1.05], rail);
        }
    }
    let n = (2.0 * half / 0.21) as usize;
    for k in 0..=n {
        let x = lerp(ends[0] + 0.06, ends[1] - 0.06, k as f32 / n as f32);
        face.block(
            site,
            wood,
            [x - 0.065, x + 0.065],
            [deck + 0.08, deck + 0.95],
            [1.02, 1.05],
            TIMBER,
        );
    }
    let mut rng = Rng::new(r.center[0].to_bits() as u64 ^ 0x9A);
    for x in [mid - half * 0.55, mid + half * 0.55] {
        let mut hung = Facade::new(face.a, [face.a[0] + face.u[0], face.a[1] + face.u[1]]);
        hung.a = [hung.a[0] + hung.out[0] * 1.03, hung.a[1] + hung.out[1] * 1.03];
        hung.planter(site, x, half * 0.34, deck + 0.80, &mut rng);
    }
}

/// Mur vu de l'extérieur, avec fenêtres et portes ; `y` = pied, plancher, égout.
fn wall(site: &mut Site, style: &Style, a: V2, b: V2, y: [f32; 3], rng: &mut Rng) {
    let len = dist2(a, b);
    if len < 0.1 {
        return;
    }
    let face = Facade::new(a, b);
    let panel = |site: &mut Site, material: MaterialId, s: [f32; 2], h: [f32; 2], o: f32, c: V3| {
        face.quad(site.mesh(material), material.tile_size(), s, h, o, c);
    };
    // Soubassement en pierre puis façade.
    let layers = [
        (MaterialId::DryStone, [y[0], y[1] + 0.35], [0.8; 3]),
        (style.wall, [y[1] + 0.35, y[2]], style.wall_tint),
    ];
    let seed = (a[0].to_bits() as u64) << 32 | a[1].to_bits() as u64;
    for (material, h, tint) in layers {
        if style.detailed {
            let tile = material.tile_size();
            face.aged(site.mesh(material), tile, [0.0, len], h, [y[1], y[2]], tint, seed);
        } else {
            panel(site, material, [0.0, len], h, 0.0, tint);
        }
    }
    let plain = matches!(style.kind, BuildingKind::Garage | BuildingKind::Industrial);
    if style.detailed && !plain {
        // Chaînages d'angle discrets sur quelques maisons anciennes seulement (~22 %).
        if style.wall == MaterialId::Plaster && len > 1.5 && rng.unit() < 0.22 {
            let n = ((y[2] - y[1] - 0.4) / 0.34) as usize;
            for k in 0..n {
                let low = y[1] + 0.38 + 0.34 * k as f32;
                let w = if k % 2 == 0 { 0.44 } else { 0.26 };
                for s in [[-0.02, w], [len - 0.70 + w, len + 0.02]] {
                    face.block(
                        site,
                        MaterialId::Plaster,
                        s,
                        [low, low + 0.31],
                        [0.0, 0.025],
                        [0.92, 0.90, 0.84],
                    );
                }
            }
        }
        // Bandeau du soubassement et planche de rive sous l'égout.
        face.block(
            site,
            MaterialId::DryStone,
            [-0.03, len + 0.03],
            [y[1] + 0.30, y[1] + 0.38],
            [0.0, 0.05],
            STONE,
        );
        // Gouttière en zinc le long de l'égout + descente d'eau sur un angle.
        let band = [y[2] - 0.16, y[2]];
        face.block(site, MaterialId::Bark, [0.0, len], band, [0.0, 0.05], TIMBER.map(|v| v * 0.7));
        let zinc = [0.46, 0.48, 0.50];
        face.block(site, MaterialId::Metal, [0.0, len], [y[2] - 0.08, y[2] + 0.03], [0.16, 0.25], zinc);
        if len > 4.5 && rng.unit() < 0.55 {
            face.block(site, MaterialId::Metal, [0.14, 0.22], [y[1], y[2] - 0.04], [0.02, 0.10], zinc);
        }
    }
    if len < 3.2 {
        return;
    }
    if style.kind == BuildingKind::Garage {
        if len >= 3.4 {
            let s = len * 0.5;
            panel(
                site,
                MaterialId::Metal,
                [s - 1.2, s + 1.2],
                [y[1], (y[1] + 2.2).min(y[2] - 0.15)],
                0.03,
                [0.62, 0.64, 0.66],
            );
        }
        return;
    }
    if style.kind == BuildingKind::Industrial {
        if len >= 8.0 && rng.unit() < 0.65 {
            let s = len * 0.5;
            panel(
                site,
                MaterialId::Metal,
                [s - 2.0, s + 2.0],
                [y[1], (y[1] + 4.0).min(y[2] - 0.4)],
                0.04,
                [0.28, 0.30, 0.33],
            );
        }
        if y[2] - y[1] > 4.2 {
            let bays = (len / 5.5).floor().max(1.0) as usize;
            for k in 0..bays {
                let s = len * (k as f32 + 0.5) / bays as f32;
                panel(
                    site,
                    MaterialId::Water,
                    [s - 1.4, s + 1.4],
                    [y[2] - 1.4, y[2] - 0.5],
                    0.03,
                    [0.45, 0.49, 0.54],
                );
            }
        }
        return;
    }
    let bays = ((len - 0.8) / 3.1).floor().max(1.0) as usize;
    let floors = (((y[2] - y[1]) / 2.7).floor() as usize).clamp(1, 12);
    let door = (rng.unit() * bays as f32) as usize;
    let has_door = rng.unit() < 0.6;
    let has_shutters = style.kind == BuildingKind::House && rng.unit() < 0.48;
    let frame_tint = if rng.unit() < 0.45 { [0.24, 0.16, 0.10] } else { [0.84, 0.83, 0.80] };
    let has_garage_door = style.kind == BuildingKind::House && len > 7.5 && rng.unit() < 0.32;
    let garage_bay = if door == 0 { bays.saturating_sub(1) } else { 0 };
    for f in 0..floors {
        for k in 0..bays {
            let s = len * (k as f32 + 0.5) / bays as f32;
            let base = y[1] + f as f32 * 2.7;
            if f == 0 && style.kind == BuildingKind::Commercial && base + 2.5 < y[2] {
                panel(
                    site,
                    MaterialId::Water,
                    [s - 1.15, s + 1.15],
                    [base + 0.15, base + 2.4],
                    0.04,
                    [0.48, 0.54, 0.60],
                );
                continue;
            }
            if f == 0 && has_garage_door && k == garage_bay && k != door && base + 2.3 < y[2] {
                let frame = MaterialId::Plaster;
                let metal = MaterialId::Metal;
                face.block(site, frame, [s - 1.25, s + 1.25], [base + 2.12, base + 2.28], [0.0, 0.07], STONE);
                face.block(site, metal, [s - 1.12, s + 1.12], [base, base + 2.12], [0.0, 0.035], [0.46, 0.44, 0.40]);
                // Lames horizontales de porte sectionnelle / basculante.
                for slat in 1..=4 {
                    let sy = base + slat as f32 * 0.42;
                    let m = site.trim(metal);
                    face.quad(m, 1.0, [s - 1.10, s + 1.10], [sy - 0.015, sy + 0.015], 0.040, [0.22, 0.21, 0.20]);
                }
                continue;
            }
            if f == 0 && has_door && k == door && style.detailed {
                let white = MaterialId::WhitePaint;
                let stone = MaterialId::Plaster;
                for x in [[s - 0.66, s - 0.48], [s + 0.48, s + 0.66]] {
                    face.block(site, stone, x, [base, base + 2.1], [0.0, 0.07], STONE);
                }
                face.block(
                    site,
                    stone,
                    [s - 0.72, s + 0.72],
                    [base + 2.1, base + 2.32],
                    [0.0, 0.09],
                    STONE,
                );
                face.block(
                    site,
                    white,
                    [s - 0.48, s + 0.48],
                    [base, base + 2.1],
                    [0.0, 0.03],
                    style.shutters,
                );
                let light = style.shutters.map(|v| v * 1.6 + 0.02);
                for (x, h) in [(-0.22, [0.2, 0.95]), (0.22, [0.2, 0.95])] {
                    let m = site.trim(white);
                    face.quad(
                        m,
                        1.0,
                        [s + x - 0.15, s + x + 0.15],
                        h.map(|v| base + v),
                        0.036,
                        light,
                    );
                }
                let m = site.trim(MaterialId::Water);
                face.quad(
                    m,
                    8.0,
                    [s - 0.32, s + 0.32],
                    [base + 1.15, base + 1.9],
                    0.036,
                    [0.42, 0.45, 0.5],
                );
                face.block(
                    site,
                    MaterialId::Metal,
                    [s + 0.38, s + 0.42],
                    [base + 0.98, base + 1.1],
                    [0.03, 0.08],
                    [0.8; 3],
                );
                // Perron descendant jusqu'au sol.
                face.block(
                    site,
                    MaterialId::DryStone,
                    [s - 0.85, s + 0.85],
                    [y[0], base],
                    [0.0, 0.62],
                    STONE,
                );
                if style.chalet {
                    face.block(
                        site,
                        MaterialId::Bark,
                        [s - 0.95, s + 0.95],
                        [base + 2.42, base + 2.52],
                        [0.0, 0.8],
                        TIMBER,
                    );
                }
                continue;
            }
            if f == 0 && has_door && k == door {
                panel(
                    site,
                    MaterialId::WhitePaint,
                    [s - 0.6, s + 0.6],
                    [base, base + 2.2],
                    0.02,
                    [0.55, 0.53, 0.5],
                );
                panel(
                    site,
                    MaterialId::WhitePaint,
                    [s - 0.48, s + 0.48],
                    [base, base + 2.08],
                    0.04,
                    style.shutters,
                );
                continue;
            }
            if rng.unit() < 0.18 || base + 2.25 > y[2] {
                continue;
            }
            let h = if style.kind == BuildingKind::Church {
                [base + 0.7, (base + 2.6).min(y[2] - 0.25)]
            } else {
                [base + 0.86, (base + 2.30).min(y[2] - 0.22)]
            };
            if style.detailed {
                face.window(site, s, 0.46, h, frame_tint);
                if has_shutters {
                    for x in [[s - 0.96, s - 0.50], [s + 0.50, s + 0.96]] {
                        face.shutter(site, x, h, style.shutters);
                    }
                    if rng.unit() < 0.18 {
                        face.planter(site, s, 0.44, h[0], rng);
                    }
                }
                continue;
            }
            panel(
                site,
                MaterialId::WhitePaint,
                [s - 0.56, s + 0.56],
                [h[0] - 0.08, h[1] + 0.08],
                0.02,
                [0.65, 0.63, 0.58],
            );
            panel(site, MaterialId::Water, [s - 0.45, s + 0.45], h, 0.04, [0.06, 0.08, 0.11]);
            panel(site, MaterialId::WhitePaint, [s - 0.025, s + 0.025], h, 0.05, frame_tint);
            if has_shutters {
                for side in [-1.0, 1.0] {
                    let (p, q) = (s + side * 0.5, s + side * 1.0);
                    panel(
                        site,
                        MaterialId::WhitePaint,
                        [p.min(q), p.max(q)],
                        [h[0] - 0.03, h[1] + 0.03],
                        0.06,
                        style.shutters,
                    );
                }
            }
        }
    }
}

/// Pan de toit avec sous-face, pour des débords visibles de partout.
fn slope(site: &mut Site, style: &Style, ps: &[V3], along: V2) {
    site.face(style.roof, ps, along, style.roof_tint);
    let under: Vec<V3> = ps.iter().rev().map(|p| [p[0], p[1] - 0.14, p[2]]).collect();
    site.face(MaterialId::Plaster, &under, along, [0.35, 0.3, 0.24]);
    // Chant de l'égout.
    let (a, b) = (ps[0], ps[1]);
    let edge = [[a[0], a[1] - 0.14, a[2]], [b[0], b[1] - 0.14, b[2]], b, a];
    site.face(MaterialId::WhitePaint, &edge, along, [0.16, 0.13, 0.11]);
}

fn gabled(site: &mut Site, style: &Style, r: &Rect, eaves: f32, rise: f32) {
    let [u, v] = r.half;
    let k = rise / v;
    let [over, end] = style.overhang();
    let (uo, vo, low) = (u + end, v + over, eaves - over * k);
    let (gable, tint) = style.gable();
    let ridge = eaves + rise;
    let back = [-r.axis[0], -r.axis[1]];
    // L'axe `v` du rectangle est à droite de l'axe long, vu du dessus.
    let south = [
        at(r.at(-uo, vo), low),
        at(r.at(uo, vo), low),
        at(r.at(uo, 0.0), ridge),
        at(r.at(-uo, 0.0), ridge),
    ];
    let north = [
        at(r.at(uo, -vo), low),
        at(r.at(-uo, -vo), low),
        at(r.at(-uo, 0.0), ridge),
        at(r.at(uo, 0.0), ridge),
    ];
    slope(site, style, &south, r.axis);
    slope(site, style, &north, back);
    for s in [-1.0f32, 1.0] {
        let tri = [
            at(r.at(u * s, v * s), eaves),
            at(r.at(u * s, -v * s), eaves),
            at(r.at(u * s, 0.0), ridge),
        ];
        let along = [-r.axis[1] * -s, r.axis[0] * -s];
        site.face(gable, &tri, along, tint);
        // Rives du pignon.
        for side in [-1.0f32, 1.0] {
            let (p, q) = (at(r.at(uo * s, vo * side), low), at(r.at(uo * s, 0.0), ridge));
            let down = |p: V3| [p[0], p[1] - 0.18, p[2]];
            let quad =
                if side * s > 0.0 { [down(p), down(q), q, p] } else { [down(q), down(p), p, q] };
            site.face(MaterialId::WhitePaint, &quad, along, [0.16, 0.13, 0.11]);
        }
    }
}

fn hipped(site: &mut Site, style: &Style, r: &Rect, eaves: f32, rise: f32) {
    let [u, v] = r.half;
    let (uo, vo, low) = (u + EAVES, v + EAVES, eaves - EAVES * rise / v);
    let ridge = eaves + rise;
    let end = (u - v).max(0.0);
    let c = [
        at(r.at(-uo, -vo), low),
        at(r.at(uo, -vo), low),
        at(r.at(uo, vo), low),
        at(r.at(-uo, vo), low),
    ];
    let (w, e) = (at(r.at(-end, 0.0), ridge), at(r.at(end, 0.0), ridge));
    let a = r.axis;
    let side = [-a[1], a[0]];
    if end > 0.05 {
        slope(site, style, &[c[3], c[2], e, w], a);
        slope(site, style, &[c[1], c[0], w, e], [-a[0], -a[1]]);
    } else {
        slope(site, style, &[c[3], c[2], e], a);
        slope(site, style, &[c[1], c[0], w], [-a[0], -a[1]]);
    }
    slope(site, style, &[c[2], c[1], e], [-side[0], -side[1]]);
    slope(site, style, &[c[0], c[3], w], side);
}

/// Toit-terrasse ceinturé d'un acrotère.
fn flat(site: &mut Site, style: &Style, ring: &[V2], eaves: f32) {
    let inner = inset(ring, 0.3).unwrap_or_else(|| ring.to_vec());
    cap(site, MaterialId::Gravel, &inner, eaves - 0.05, [0.8; 3]);
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let top = eaves + 0.35;
        let along = [1.0, 0.0];
        let (a, b, c, d) = (ring[i], ring[j], inner[j], inner[i]);
        site.face(
            style.wall,
            &[at(b, eaves), at(a, eaves), at(a, top), at(b, top)],
            along,
            style.wall_tint,
        );
        site.face(
            MaterialId::Plaster,
            &[at(a, top), at(d, top), at(c, top), at(b, top)],
            along,
            [0.6; 3],
        );
        site.face(
            style.wall,
            &[at(d, eaves - 0.05), at(c, eaves - 0.05), at(c, top), at(d, top)],
            along,
            style.wall_tint,
        );
    }
}

/// Repli pour un contour quelconque : pans inclinés puis sommet plat.
fn sloped(site: &mut Site, style: &Style, ring: &[V2], eaves: f32) {
    let fitting = [3.0, 2.2, 1.5, 1.0].into_iter().find_map(|d| inset(ring, d).map(|i| (d, i)));
    let Some((d, inner)) = fitting else { return flat(site, style, ring, eaves) };
    let outer = inset(ring, -EAVES).unwrap_or_else(|| ring.to_vec());
    let (low, top) = (eaves - EAVES * 0.7, eaves + d * 0.7);
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let l = dist2(ring[i], ring[j]).max(1e-3);
        let along = [(ring[i][0] - ring[j][0]) / l, (ring[i][1] - ring[j][1]) / l];
        let quad = [at(outer[j], low), at(outer[i], low), at(inner[i], top), at(inner[j], top)];
        slope(site, style, &quad, along);
    }
    cap(site, style.roof, &inner, top, style.roof_tint);
}

fn cap(site: &mut Site, material: MaterialId, ring: &[V2], y: f32, c: V3) {
    let tile = material.tile_size();
    for [i, j, k] in triangulate(ring) {
        // Anneau horaire vu du dessus : ordre inversé pour regarder le ciel.
        let ps = [k, j, i].map(|q| at(ring[q], y));
        let uvs = [k, j, i].map(|q| [ring[q][0] / tile, ring[q][1] / tile]);
        site.mesh(material).push_facet(&ps, &uvs, c);
    }
}

/// Contour décalé vers l'intérieur ; `None` si le résultat se recoupe.
fn inset(ring: &[V2], d: f32) -> Option<Vec<V2>> {
    let n = ring.len();
    let poly = Polygon::new(ring.iter().copied())?;
    let dir = |a: V2, b: V2| {
        let l = dist2(a, b).max(1e-6);
        [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
    };
    let out: Vec<V2> = (0..n)
        .map(|i| {
            let p = ring[i];
            let (e, f) = (dir(ring[(i + n - 1) % n], p), dir(p, ring[(i + 1) % n]));
            let m = [-(e[1] + f[1]), e[0] + f[0]];
            let k = (1.0 + e[0] * f[0] + e[1] * f[1]).max(0.2);
            [p[0] + m[0] / k * d, p[1] + m[1] / k * d]
        })
        .collect();
    let valid = (0..n).all(|i| {
        let j = (i + 1) % n;
        let (a, b) = (dir(ring[i], ring[j]), dir(out[i], out[j]));
        a[0] * b[0] + a[1] * b[1] > 0.5
            && dist2(out[i], out[j]) > 0.02
            && (d < 0.0 || poly.sdf(out[i]) < -0.8 * d)
    });
    valid.then_some(out)
}
