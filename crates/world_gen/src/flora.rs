//! Répartition de la végétation et des accessoires, puis regroupement par case.

use crate::geom::{Polygon, V2, chunk_of, smoothstep};
use crate::landscape::Climate;
use crate::models::Model;
use crate::noise::{Rng, fbm, hash2, mix};
use crate::site::Site;
use crate::terrain::{LandCover, nearby};
use crate::{CHUNK_SIZE, Collider, ColliderShape, Instance, InstanceBatch, Marker, World};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::f32::consts::TAU;
use track_core::{LeafKind, PropKind, SurfaceType, TrackProject};

/// Arbres au plus dans un monde.
const MAX_TREES: usize = 60_000;
const MAX_TUFTS: f32 = 200_000.0;
const MAX_STONES: f32 = 90_000.0;
const MAX_CLUMPS: f32 = 90_000.0;
const CELL: f32 = CHUNK_SIZE / 26.0;
/// Distance à la spéciale au-delà de laquelle le décor n'a plus de collision.
const COLLIDER_REACH: f32 = 120.0;

/// Objet posé, en attente de regroupement.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    pub model: &'static str,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
}

/// Portée des arbres autour de la spéciale, selon son nombre de tronçons de 24 m.
pub fn reach(points: usize) -> f32 {
    if points > 500 { 350.0 } else { 620.0 }
}

const SPRUCE: [&str; 3] = ["spruce_a", "spruce_b", "spruce_c"];
const FIR: [&str; 3] = ["fir_a", "fir_b", "fir_c"];
const LARCH: [&str; 3] = ["larch_a", "larch_b", "larch_c"];
const PINE: [&str; 3] = ["pine_a", "pine_b", "pine_c"];
const OAK: [&str; 3] = ["oak_a", "oak_b", "oak_c"];
const BEECH: [&str; 3] = ["beech_a", "beech_b", "beech_c"];
const MAPLE: [&str; 3] = ["maple_a", "maple_b", "maple_c"];
const BIRCH: [&str; 3] = ["birch_a", "birch_b", "birch_c"];

/// Essence d'un arbre : des peuplements dominés par une espèce, mêlés de quelques autres.
/// `deep` : profondeur dans le bois, 0 en lisière et 1 au cœur, où dominent les fûts élancés.
fn species(
    seed: u64,
    p: V2,
    height: f32,
    broad: bool,
    open: bool,
    deep: f32,
    r: &mut Rng,
) -> &'static str {
    let stand = fbm(seed ^ 0x57A4D, p[0] / 110.0, p[1] / 110.0, 0, 2) * 0.9 + 0.5;
    let pick =
        stand + r.range(-0.24, 0.24) + if r.unit() < 0.12 { r.range(-0.6, 0.6) } else { 0.0 };
    let kinds = if broad {
        // Le chêne reste en plaine, le bouleau colonise les clairières.
        let oak = 0.34 - 0.3 * smoothstep(600.0, 1100.0, height);
        let birch = if open { 0.68 } else { 0.86 };
        match pick {
            v if v < oak => OAK,
            v if v < 0.62 => BEECH,
            v if v < birch => MAPLE,
            _ => BIRCH,
        }
    } else {
        let larch = 0.16 + 0.24 * smoothstep(1100.0, 1700.0, height);
        match pick {
            v if v < larch => LARCH,
            v if v < 0.66 => SPRUCE,
            v if v < 0.87 => FIR,
            _ => PINE,
        }
    };
    if r.unit() < 0.6 * deep { kinds[2] } else { kinds[(r.unit() * 3.0) as usize] }
}

/// Échelle d'une plante, de 0,8 à 1,25 : tirée de sa seule position, elle ne dépend ni de
/// l'ordre de pose ni du reste du décor.
fn growth(seed: u64, p: V2) -> f32 {
    0.8 + 0.45 * hash2(seed ^ 0x6120, (p[0] * 32.0) as i32, (p[1] * 32.0) as i32)
}

/// Recul des arbres depuis le bord de la chaussée (m) : au plus près, fougères, herbes hautes
/// et buissons ancrent talus et murets.
const TREE_LINE: f32 = 4.5;

struct Candidate {
    item: Placement,
    /// Distance approximative à la spéciale, pour alléger d'abord les lointains.
    dist: f32,
    draw: f32,
}

pub fn trees(site: &Site, cover: &LandCover, leaves: &[LeafKind], single: &[V2]) -> Vec<Placement> {
    let relief = site.relief;
    let line = relief.main.outline(24.0);
    let reach = reach(line.len());
    let r = (reach / CHUNK_SIZE).ceil() as i32;
    let mut chunks: BTreeMap<(i32, i32), f32> = BTreeMap::new();
    for p in &line {
        let (cx, cz) = chunk_of(p[0], p[1]);
        for z in cz - r..=cz + r {
            for x in cx - r..=cx + r {
                let c = [(x as f32 + 0.5) * CHUNK_SIZE, (z as f32 + 0.5) * CHUNK_SIZE];
                let d = crate::geom::dist2(c, *p) - CHUNK_SIZE * 0.72;
                if d < reach {
                    let e = chunks.entry((x, z)).or_insert(d);
                    *e = e.min(d);
                }
            }
        }
    }
    let chunks: Vec<_> = chunks.into_iter().collect();
    let mut found: Vec<Candidate> = chunks
        .par_iter()
        .flat_map_iter(|&(chunk, dist)| scatter(site, cover, leaves, &line, chunk, dist))
        .collect();
    if found.len() > MAX_TREES {
        let near = found.iter().filter(|c| c.dist < 150.0).count();
        let keep = |near_part: bool| {
            let budget = MAX_TREES as f32 * 0.98;
            if near as f32 > budget {
                if near_part { budget / near as f32 } else { 0.0 }
            } else if near_part {
                1.0
            } else {
                (budget - near as f32) / (found.len() - near) as f32
            }
        };
        let (a, b) = (keep(true), keep(false));
        found.retain(|c| c.draw < if c.dist < 150.0 { a } else { b });
        found.truncate(MAX_TREES);
    }
    let mut out: Vec<Placement> = found.into_iter().map(|c| c.item).collect();
    for p in single {
        let free =
            site.main_outside(*p) > 0.6 && site.road_outside(*p) > 0.3 && site.building(*p) > 0.5;
        if let (true, Some(g)) = (free, site.ground.terrain(p[0], p[1])) {
            let mut rng = Rng::new(mix(p[0].to_bits() as u64) ^ p[1].to_bits() as u64);
            // Alignements et arbres de plein champ : le frêne domine jusqu'en moyenne montagne.
            let kind = species(site.relief.project.seed, *p, g.height, true, true, 0.0, &mut rng);
            let town = cover.residential.iter().any(|r| r.near(*p, 0.0) && r.sdf(*p) < 0.0);
            let ash = !town && g.height < 1600.0 && rng.unit() < 0.6;
            out.push(Placement {
                model: if ash {
                    ["ash_a", "ash_b", "ash_c"][(rng.unit() * 3.0) as usize]
                } else {
                    kind
                },
                pos: [p[0], g.height, p[1]],
                yaw: rng.range(0.0, TAU),
                scale: growth(site.relief.project.seed, *p),
            });
        }
    }
    out
}

fn scatter(
    site: &Site,
    cover: &LandCover,
    leaves: &[LeafKind],
    line: &[V2],
    chunk: (i32, i32),
    chunk_dist: f32,
) -> Vec<Candidate> {
    let project = site.relief.project;
    let (biome, seed) = (&project.biome, project.seed);
    let min = [chunk.0 as f32 * CHUNK_SIZE, chunk.1 as f32 * CHUNK_SIZE];
    let line: Vec<V2> = line
        .iter()
        .copied()
        .filter(|p| crate::geom::dist2(*p, [min[0] + 64.0, min[1] + 64.0]) < chunk_dist + 220.0)
        .collect();
    let forests: Vec<(&Polygon, LeafKind)> = cover
        .forests
        .iter()
        .zip(leaves)
        .filter(|(p, _)| p.overlaps(min, [min[0] + CHUNK_SIZE, min[1] + CHUNK_SIZE]))
        .map(|(p, l)| (p, *l))
        .collect();
    let fields = nearby(&cover.fields, min, 4.0);
    let meadows = nearby(&cover.meadows, min, 4.0);
    let residential = nearby(&cover.residential, min, 2.0);
    let parkings = nearby(&cover.parkings, min, 3.0);
    let climate = Climate::new(project);
    let mut out = Vec::new();
    let mut rng =
        Rng::new(mix(seed ^ 0xF0) ^ ((chunk.0 as u32 as u64) << 32 | chunk.1 as u32 as u64));
    let n = (CHUNK_SIZE / CELL).round() as usize;
    for k in 0..n * n {
        let mut r =
            Rng::new(mix(seed).wrapping_add(k as u64) ^ (rng.unit().to_bits() as u64) << 20);
        let p = [
            min[0] + ((k % n) as f32 + 0.5 + r.range(-0.36, 0.36)) * CELL,
            min[1] + ((k / n) as f32 + 0.5 + r.range(-0.36, 0.36)) * CELL,
        ];
        // Deux bois superposés : celui dont l'essence est connue l'emporte.
        let forest = forests
            .iter()
            .filter(|(f, _)| f.near(p, 0.0) && f.sdf(p) < -0.5)
            .map(|f| f.1)
            .min_by_key(|leaf| *leaf == LeafKind::Mixed);
        let Some(g) = site.ground.terrain(p[0], p[1]) else { continue };
        let slope = [-g.normal[0] / g.normal[1].max(0.05), -g.normal[2] / g.normal[1].max(0.05)];
        let open = forest.is_none();
        // Arbres isolés jusqu'à la limite, buissons nains un peu au-dessus.
        let limit = climate.tree_line(p, slope, CELL);
        let timber = smoothstep(limit + 40.0, limit - 200.0, g.height);
        let scrub = smoothstep(limit + 260.0, limit, g.height);
        let seen = cover.seen(p);
        let dense = 0.62 + 0.34 * biome.forest_density;
        let chance = match forest {
            // Clairière ou coupe visible dans un bois de la carte.
            Some(_) if seen.is_some_and(|s| s.straw > 0.5) => 0.0,
            Some(_) => dense,
            None if seen.is_some() => {
                let sparse = 0.004 * biome.forest_density * timber;
                (dense * cover.woods(&climate, p, g.height, slope, CELL)).max(sparse)
            }
            None if biome.forest_density <= 0.0 => 0.0,
            None => {
                let core = climate.forest(p, g.height, slope, CELL) * 0.68;
                let sparse = 0.012 * biome.forest_density * timber;
                let quiet = meadows.iter().any(|m| m.near(p, 0.0) && m.sdf(p) < 0.0);
                if quiet { sparse * 0.3 } else { core.max(sparse) }
            }
        };
        let in_residential = residential.iter().any(|m| m.near(p, 0.0) && m.sdf(p) < 0.0);
        // Un village sans photo reste dégagé ; sur la photo, les arbres des jardins sont les vrais.
        let chance = if in_residential && forest.is_none() && seen.is_none() {
            chance * 0.08
        } else {
            chance
        };
        let undergrowth = 0.22
            * biome.undergrowth_density
            * if chance > 0.2 { 1.0 } else { 0.12 }
            * scrub
            * if in_residential { 0.12 } else { 1.0 };
        let draw = r.unit();
        if draw > chance + undergrowth {
            continue;
        }
        let bush = draw > chance;
        let nearest = line
            .iter()
            .copied()
            .map(|q| (q, crate::geom::dist2(p, q)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((near_road, d)) = nearest else { continue };
        if bush && d > 170.0 {
            continue;
        }
        let margin = if bush { 0.9 } else { 2.0 };
        if fields.iter().any(|f| f.near(p, 2.0) && f.sdf(p) < 1.0)
            || parkings.iter().any(|f| f.near(p, 2.0) && f.sdf(p) < 1.5)
            || (d < 70.0 && site.main_outside(p) < if bush { margin } else { TREE_LINE })
            || (d < 90.0 && site.barrier(p) < 0.4)
            || site.road_outside(p) < 0.6 * margin
            || site.building(p) < 1.2 * margin
            || site.stream(p) < 0.8
        {
            continue;
        }
        if g.normal[1] < 0.66 || (open && g.surface != SurfaceType::Grass) {
            continue;
        }
        // Pré-culling hors-ligne : écarte les arbres lointains complètement masqués derrière
        // une crête ou un talus par rapport au tracé (marge de sécurité 28 m de cime + 22 m).
        if !bush && d > 140.0
            && let Some(rg) = site.ground.terrain(near_road[0], near_road[1])
        {
            let eye_h = rg.height + 2.0;
            let top_h = g.height + 28.0;
            let occluded = [0.3, 0.5, 0.7].iter().any(|&t| {
                let q = [near_road[0] + (p[0] - near_road[0]) * t, near_road[1] + (p[1] - near_road[1]) * t];
                let los_h = eye_h + (top_h - eye_h) * t;
                site.ground.terrain(q[0], q[1]).is_some_and(|m| m.height > los_h + 22.0)
            });
            if occluded {
                continue;
            }
        }
        let kind =
            fbm(seed ^ 0x62, p[0] / 45.0, p[1] / 45.0, 0, 3) * 0.5 + 0.5 + r.range(-0.12, 0.12);
        // La lisière et le bord de route, en pleine lumière, restent bas ; au cœur du bois,
        // les arbres montent chercher le soleil.
        let inner = match (seen, forest) {
            (Some(s), _) => 1.0 - s.narrow,
            (None, Some(_)) => {
                let depth = forests.iter().map(|(f, _)| -f.sdf(p)).fold(0.0, f32::max);
                smoothstep(4.0, 30.0, depth)
            }
            (None, None) => smoothstep(0.42, 0.68, climate.forest(p, g.height, slope, CELL) * 0.68),
        };
        let deep =
            if d < 70.0 { inner * smoothstep(3.0, 16.0, site.main_outside(p)) } else { inner }
                * timber;
        // Haie, bosquet ou arbre de plein champ aperçu sur la photo.
        let hedge = open && chance > 0.3 && seen.is_some_and(|s| s.narrow > 0.5);
        let ratio = match forest {
            // Essence inscrite sur la carte : la teinte de la photo ne la contredit pas.
            Some(LeafKind::Broadleaved) => 1.2,
            Some(LeafKind::Needleleaved) => -0.2,
            // Les feuillus cèdent la place aux conifères en altitude.
            _ => {
                (biome.broadleaf_ratio - 0.5) * 1.25 + 0.5 - smoothstep(900.0, 1700.0, g.height)
                    + seen.map_or(0.0, |s| 0.7 * (s.leafy - 0.5))
            }
        };
        let broad = kind < ratio;
        let young = if broad { "beech_young" } else { "spruce_young" };
        let gap = if d < 70.0 { site.main_outside(p) } else { f32::MAX };
        let model = if bush {
            match r.unit() {
                v if v < 0.34 => "bush_a",
                v if v < 0.62 => "bush_b",
                v if v < 0.78 => "bush_c",
                // Un jeune arbre reste derrière les buissons.
                _ if gap < TREE_LINE => "bush_b",
                _ => young,
            }
        } else if hedge && g.height < 1600.0 {
            match r.unit() {
                v if v < 0.22 => "hawthorn",
                v if v < 0.38 => "hazel",
                v if v < 0.52 => "ash_a",
                v if v < 0.66 => "ash_b",
                v if v < 0.74 => "ash_c",
                _ => species(seed, p, g.height, true, open, 0.0, &mut r),
            }
        } else if gap < 8.0 && r.unit() < 0.55 {
            // Lisière de la route : jeunes sujets sous les grands arbres.
            young
        } else if broad && r.unit() < 0.12 {
            // Les houppiers larges réclament plus de place.
            continue;
        } else {
            species(seed, p, g.height, broad, open, deep, &mut r)
        };
        // Quelques vieux sujets parmi les chênes.
        let age = if bush { 0.5 } else { r.unit() };
        let model = match model {
            "oak_a" | "oak_b" | "oak_c" if age > 0.80 => "oak_old",
            m => m,
        };
        out.push(Candidate {
            item: Placement {
                model,
                pos: [p[0], g.height - 0.05, p[1]],
                yaw: r.range(0.0, TAU),
                scale: growth(seed, p),
            },
            dist: d,
            draw: r.unit(),
        });
    }
    understory(site, cover, &climate, &line, min, &mut out);
    out
}

/// Étage bas des bois et cailloux des prés, là où le pilote les voit : aubépines et noisetiers
/// en lisière, perches, bois mort et blocs dessous.
fn understory(
    site: &Site,
    cover: &LandCover,
    climate: &Climate,
    line: &[V2],
    min: V2,
    out: &mut Vec<Candidate>,
) {
    const STEP: f32 = 3.2;
    const REACH: f32 = 115.0;
    let biome = &site.relief.project.biome;
    let seed = site.relief.project.seed;
    let n = (CHUNK_SIZE / STEP) as usize;
    let mut rng = Rng::new(
        mix(site.relief.project.seed ^ 0x05E5)
            ^ mix(min[0].to_bits() as u64 ^ (min[1].to_bits() as u64) << 32),
    );
    for k in 0..n * n {
        let p = [
            min[0] + ((k % n) as f32 + rng.unit()) * STEP,
            min[1] + ((k / n) as f32 + rng.unit()) * STEP,
        ];
        let (what, size, turn, keep) = (rng.unit(), rng.unit(), rng.range(0.0, TAU), rng.unit());
        let d = line.iter().map(|q| crate::geom::dist2(p, *q)).fold(f32::MAX, f32::min);
        // De moins en moins fourni en s'éloignant de la route, sans limite visible.
        if d > REACH || keep > thinning(d) {
            continue;
        }
        let gap = site.main_outside(p);
        if gap < 1.6 {
            continue;
        }
        let inside = |areas: &[Polygon]| areas.iter().any(|a| a.near(p, 1.0) && a.sdf(p) < 1.0);
        let Some(g) = site.ground.terrain(p[0], p[1]) else { continue };
        if g.surface != SurfaceType::Grass
            || g.normal[1] < 0.72
            || site.road_outside(p) < 1.0
            || site.building(p) < 2.0
            || site.stream(p) < 0.8
            || site.barrier(p) < 0.5
            || inside(&cover.fields)
            || inside(&cover.residential)
            || inside(&cover.parkings)
        {
            continue;
        }
        let up = g.normal[1].max(0.05);
        let slope = [-g.normal[0] / up, -g.normal[2] / up];
        let wood = if inside(&cover.forests) {
            1.0
        } else {
            cover.woods(climate, p, g.height, slope, STEP)
        };
        // Beaucoup de petits blocs, quelques gros.
        let block = 0.35 + 1.5 * size.powi(3);
        let low = g.height < 1500.0;
        let (model, scale) = if wood > 0.5 {
            if what > 0.62 * biome.undergrowth_density + 0.06 {
                continue;
            }
            let edge = smoothstep(16.0, 4.0, gap);
            match keep_share(what, 0.62 * biome.undergrowth_density + 0.06) {
                v if low && v < 0.10 + 0.10 * edge => ("hawthorn", 0.55 + 0.5 * size),
                v if low && v < 0.24 + 0.12 * edge => ("hazel", 0.5 + 0.55 * size),
                v if v < 0.42 => ("spruce_young", 0.35 + 0.9 * size),
                v if v < 0.56 => ("beech_young", 0.4 + 0.8 * size),
                v if v < 0.66 => ("bush_a", 0.5 + 0.6 * size),
                v if v < 0.76 => ("bush_c", 0.5 + 0.6 * size),
                v if v < 0.93 && block < 0.75 => {
                    (if v < 0.85 { "mossy_a" } else { "mossy_b" }, 1.25 * block)
                }
                v if v < 0.93 => (if v < 0.85 { "rock_a" } else { "rock_b" }, block),
                v if v < 0.95 => ("stump", 0.8 + 0.5 * size),
                v if v < 0.975 => ("log_a", 0.8 + 0.5 * size),
                _ => ("log_b", 0.8 + 0.5 * size),
            }
        } else {
            // Pierres affleurantes et buissons, groupés par taches dans les prés.
            let patch = fbm(seed ^ 0x57E, p[0] / 26.0, p[1] / 26.0, 0, 2);
            let scrub = fbm(seed ^ 0x5C2B, p[0] / 34.0, p[1] / 34.0, 0, 2);
            let stones = 0.10 * smoothstep(0.05, 0.35, patch) + 0.004;
            let bushes = biome.undergrowth_density
                * (0.30 * smoothstep(0.02, 0.34, scrub) + 0.022)
                * smoothstep(climate.timber_line() + 250.0, climate.timber_line(), g.height);
            match what {
                v if v < stones => (if size < 0.5 { "rock_a" } else { "rock_b" }, 0.8 * block),
                v if v < stones + bushes => match (v - stones) / bushes {
                    v if low && v < 0.22 => ("hawthorn", 0.35 + 0.45 * size),
                    v if low && v < 0.36 => ("hazel", 0.35 + 0.4 * size),
                    v if v < 0.62 => ("bush_a", 0.45 + 0.7 * size),
                    v if v < 0.84 => ("bush_b", 0.5 + 0.7 * size),
                    _ => ("bush_c", 0.4 + 0.5 * size),
                },
                _ => continue,
            }
        };
        if model.starts_with("log") && gap < 5.0 {
            continue;
        }
        // Les plantes varient peu autour de leur taille ; pierres et bois mort gardent la leur.
        let plant = ["haw", "haz", "spr", "bee", "bush"].iter().any(|k| model.starts_with(k));
        let (model, scale) = match (plant, gap < TREE_LINE) {
            (true, true) if !model.starts_with("bush") => ("bush_b", growth(seed, p)),
            (true, _) => (model, growth(seed, p)),
            _ => (model, scale),
        };
        let sunk = if model.starts_with("rock") || model.starts_with("mossy") {
            0.10 * scale
        } else {
            0.04
        };
        out.push(Candidate {
            item: Placement { model, pos: [p[0], g.height - sunk, p[1]], yaw: turn, scale },
            dist: d,
            draw: rng.unit(),
        });
    }
}

/// Part du décor gardée à cette distance de la spéciale (m) : tout au bord, la moitié vers 35 m,
/// un dixième vers 100 m.
fn thinning(d: f32) -> f32 {
    let far = (d - 8.0).max(0.0) / 28.0;
    1.0 / (1.0 + far * far)
}

/// Nappes d'herbe des prés et des clairières, dans le prolongement des bas-côtés.
pub fn meadows(site: &Site, cover: &LandCover) -> Vec<Placement> {
    const GRID: f32 = 1.9;
    const NEAR: f32 = 9.0;
    const FAR: f32 = 110.0;
    let relief = site.relief;
    let seed = relief.project.seed;
    let lush = relief.project.biome.undergrowth_density;
    if lush <= 0.0 {
        return Vec::new();
    }
    let climate = Climate::new(relief.project);
    let line = relief.main.outline(12.0);
    let length = 12.0 * line.len() as f32;
    // Environ 13 nappes par mètre de route ; une longue spéciale s'éclaircit partout pareil.
    let thin = (0.55 + 0.45 * lush) * (MAX_CLUMPS / (13.0 * length)).min(1.0);
    let r = (FAR / CHUNK_SIZE).ceil() as i32;
    let mut chunks: BTreeMap<(i32, i32), ()> = BTreeMap::new();
    for p in &line {
        let (cx, cz) = chunk_of(p[0], p[1]);
        (cz - r..=cz + r).for_each(|z| {
            (cx - r..=cx + r).for_each(|x| {
                chunks.insert((x, z), ());
            });
        });
    }
    let chunks: Vec<_> = chunks.into_keys().collect();
    let found: Vec<Vec<Placement>> = chunks
        .par_iter()
        .map(|&(cx, cz)| {
            let min = [cx as f32 * CHUNK_SIZE, cz as f32 * CHUNK_SIZE];
            let mid = [min[0] + 0.5 * CHUNK_SIZE, min[1] + 0.5 * CHUNK_SIZE];
            let line: Vec<V2> = line
                .iter()
                .copied()
                .filter(|q| crate::geom::dist2(*q, mid) < FAR + 0.75 * CHUNK_SIZE)
                .collect();
            let bare: Vec<&Polygon> = [&cover.fields, &cover.parkings, &cover.residential]
                .into_iter()
                .flat_map(|areas| nearby(areas, min, 2.0))
                .collect();
            let forests = nearby(&cover.forests, min, 0.0);
            let mut rng =
                Rng::new(mix(seed ^ 0x3EAD) ^ mix((cx as u32 as u64) << 32 | cz as u32 as u64));
            let mut out = Vec::new();
            let n = (CHUNK_SIZE / GRID) as usize;
            for k in 0..n * n {
                let p = [
                    min[0] + ((k % n) as f32 + rng.unit()) * GRID,
                    min[1] + ((k / n) as f32 + rng.unit()) * GRID,
                ];
                let (keep, what, size, yaw) =
                    (rng.unit(), rng.unit(), rng.unit(), rng.range(0.0, TAU));
                let d = line.iter().map(|q| crate::geom::dist2(p, *q)).fold(f32::MAX, f32::min);
                // Par plaques : un pré n'est pas uniforme.
                let patch = 0.7 + 1.2 * fbm(seed ^ 0x6A5, p[0] / 19.0, p[1] / 19.0, 0, 2);
                if !(NEAR..FAR).contains(&d) || keep > thinning(d) * thin * patch {
                    continue;
                }
                let Some(g) = site.ground.terrain(p[0], p[1]) else { continue };
                let up = g.normal[1].max(0.05);
                let slope = [-g.normal[0] / up, -g.normal[2] / up];
                if g.surface != SurfaceType::Grass
                    || g.normal[1] < 0.72
                    || g.height > climate.snow_line - 100.0
                    || site.main_outside(p) < 5.0
                    || site.road_outside(p) < 1.6
                    || site.building(p) < 6.0
                    || site.stream(p) < 0.8
                    || site.barrier(p) < 0.6
                    || bare.iter().any(|a| a.near(p, 1.5) && a.sdf(p) < 1.5)
                    || cover.crop(p, g.height, slope).is_some()
                {
                    continue;
                }
                // Sous les arbres, l'herbe manque de lumière.
                let shaded = forests.iter().any(|f| f.near(p, 0.0) && f.sdf(p) < 0.0)
                    || cover.woods(&climate, p, g.height, slope, GRID) > 0.5;
                if shaded && what < 0.75 {
                    continue;
                }
                let model = if size < 0.6 { "grass_e" } else { "grass_f" };
                // Fines près du pilote, plus larges au loin, où elles sont rares.
                let scale = (0.6 + 0.55 * rng.unit()) * (1.0 + 0.7 * smoothstep(20.0, 80.0, d));
                out.push(Placement { model, pos: [p[0], g.height, p[1]], yaw, scale });
            }
            out
        })
        .collect();
    found.into_iter().flatten().collect()
}

/// Ramène un tirage retenu sous `limit` à l'intervalle entier.
fn keep_share(draw: f32, limit: f32) -> f32 {
    (draw / limit.max(1e-3)).min(1.0)
}

/// Bas-côtés : touffes d'herbe, rochers, balises de virage et jalons à neige.
pub fn verges(site: &Site, cover: &LandCover, town: &crate::road::Sidewalk) -> Vec<Placement> {
    let relief = site.relief;
    let (path, project) = (&relief.main, relief.project);
    let biome = &project.biome;
    let sec = &path.section;
    let mut rng = Rng::new(project.seed ^ 0x7E);
    let mut out = Vec::new();
    let nodes = path.nodes.len();
    // Même une campagne rase garde des bas-côtés fournis : c'est ce que voit le pilote.
    let lush = match biome.undergrowth_density {
        d if d > 0.0 => 0.42 + 0.58 * d,
        _ => 0.0,
    };
    let tufts = (lush * 32.0).min(MAX_TUFTS / (2.0 * nodes as f32));
    let mountain = path.nodes.iter().map(|n| n.pos[1]).fold(f32::MIN, f32::max) > 850.0;
    let climate = Climate::new(project);
    let mut last_post = [f32::MIN; 2];
    // Sur une longue spéciale, tout s'éclaircit d'autant : aucune fin de parcours nue.
    let thin = (MAX_STONES / (14.0 * nodes as f32)).min(1.0);
    for i in 0..path.segments() {
        let node = &path.nodes[i];
        let (a, b) = (i.saturating_sub(3), (i + 3).min(nodes - 1));
        let (f, g) = (path.nodes[a].forward, path.nodes[b].forward);
        let turn = (f[0] * g[1] - f[1] * g[0]).asin()
            / (path.nodes[b].dist - path.nodes[a].dist).abs().max(1.0);
        for (which, side) in [-1.0f32, 1.0].into_iter().enumerate() {
            let edge = node.half + sec.extra();
            let paved = town.sides[which][i];
            let mut put = |model: &'static str,
                           l: f32,
                           along: f32,
                           yaw: f32,
                           scale: f32,
                           margin: f32| {
                // Trottoir net : rien n'y pousse ni n'y traîne.
                if paved && l < node.half + crate::road::SIDEWALK + 0.9 {
                    return None;
                }
                let q = node.at(sec, side * l);
                let p = [q[0] + node.forward[0] * along, q[2] + node.forward[1] * along];
                let hit = path.nearest(p, 40.0)?;
                // `margin < -0.05` : bande immédiate d'accotement (12–20 cm du bord du bitume).
                let edge_lip = margin < -0.05;
                let min_gap = if edge_lip { 0.12 } else { 0.20 };
                let bar_min = margin.max(0.0);
                // Jamais sur la chaussée, y compris celle d'un autre tronçon.
                if hit.gap - hit.node.half < min_gap
                    || site.road_outside(p) < 0.3 + bar_min
                    || site.building(p) < 0.4
                    || site.stream(p) < 0.1
                    || site.barrier(p) < bar_min
                {
                    return None;
                }
                let ground = site.ground.hit(p[0], p[1])?;
                // Dans un talus ou sur la lisière de gravier, des touffes s'accrochent entre les pierres.
                let clinging = margin < 0.0;
                if (model.starts_with("grass") || model == "fern")
                    && !clinging
                    && (ground.surface != SurfaceType::Grass
                            || cover.parkings.iter().any(|r| r.near(p, 1.0) && r.sdf(p) < 0.5)
                            // En village, des touffes éparses seulement.
                            || (model != "grass_a" && hash2(0x71F7, (p[0] * 8.0) as i32, (p[1] * 8.0) as i32) > 0.45
                                && cover.residential.iter().any(|r| r.near(p, 0.0) && r.sdf(p) < 0.0)))
                {
                    return None;
                }
                if edge_lip && ground.surface == SurfaceType::Asphalt {
                    return None;
                }
                // Ni buisson suspendu à une paroi, ni planté dans la roche nue.
                if model.starts_with("bush")
                    && (ground.surface != SurfaceType::Grass || ground.normal[1] < 0.74)
                {
                    return None;
                }
                // Un affleurement s'enfonce dans la pente.
                let sunk = if model.starts_with("crag") { 0.02 * scale } else { 0.0 };
                let y = ground.height - sunk;
                let plant =
                    model == "fern" || model.starts_with("bush") || model.ends_with("_young");
                let scale = if plant { growth(project.seed, p) } else { scale };
                out.push(Placement { model, pos: [p[0], y, p[1]], yaw, scale });
                Some(())
            };
            let count = (tufts + rng.unit()) as usize;
            let bank = node.at(sec, side * (node.half + 9.0));
            let at = [bank[0], bank[2]];
            let woody = cover.forests.iter().any(|f| f.near(at, 0.0) && f.sdf(at) < 0.0)
                || cover.woods(&climate, at, bank[1], [0.0; 2], 8.0) > 0.4;
            for _ in 0..count {
                let o = 0.35 + 11.0 * rng.unit().powi(2);
                // Herbe rase au bord, hautes herbes et fougères en retrait.
                let wild = smoothstep(0.8, 3.0, o);
                let model = match rng.unit() / wild.max(0.2) {
                    v if woody && v < 0.42 => "fern",
                    v if v < 0.5 => "grass_c",
                    v if v < 0.56 => "grass_d",
                    v if v < 0.95 => "grass_b",
                    _ => "grass_a",
                };
                let (along, yaw) = (rng.range(0.0, 2.0), rng.range(0.0, TAU));
                put(model, node.half + o, along, yaw, rng.range(0.55, 1.25), 0.0);
            }
            // Sous-bois : fougères, jeunes résineux, bois mort ; dense jusqu'à 15 m.
            if woody {
                for _ in 0..7 {
                    let away = 1.2 + 15.0 * rng.unit().powf(1.5);
                    let (l, along) = (edge + away, rng.range(0.0, 2.0));
                    let yaw = rng.range(0.0, TAU);
                    let (model, scale, margin) = match rng.unit() / (lush * thin).max(0.01) {
                        v if v < 0.42 => ("fern", rng.range(0.7, 1.35), 0.0),
                        v if v < 0.6 => ("grass_c", rng.range(0.6, 1.1), 0.0),
                        v if v < 0.68 => ("bush_b", rng.range(0.5, 1.0), 0.7),
                        v if v < 0.72 && l > node.half + TREE_LINE => ("spruce_young", 1.0, 0.7),
                        v if v < 0.735 && away > 3.5 => ("stump", rng.range(0.8, 1.3), 0.7),
                        v if v < 0.75 && away > 5.0 => ("log_a", rng.range(0.8, 1.3), 1.5),
                        v if v < 0.765 && away > 5.0 => ("log_b", rng.range(0.8, 1.3), 1.5),
                        _ => continue,
                    };
                    put(model, l, along, yaw, scale, margin);
                }
            }
            // Broussailles : le talus se referme derrière les hautes herbes.
            if rng.unit() < lush * if woody { 0.16 } else { 0.05 } {
                let (l, yaw) = (node.half + rng.range(3.2, 9.0), rng.range(0.0, TAU));
                let model = ["bush_b", "bush_a", "bush_c"][(rng.unit() * 3.0) as usize];
                put(model, l, 0.0, yaw, rng.range(0.55, 1.15), 0.7);
            }
            if rng.unit() < 0.012 {
                let model = if rng.unit() < 0.5 { "rock_a" } else { "rock_b" };
                let (l, yaw) = (edge + rng.range(1.2, 6.0), rng.range(0.0, TAU));
                put(model, l, 0.0, yaw, rng.range(0.5, 1.5), 0.6);
            }
            // Étagement des bas-côtés (0–20 cm, 20 cm–1 m, pied des murets/haies, cailloux 3D).
            // 1) 0 à 20 cm du bord du bitume : touffes rares, courtes et jaunâtres sur le gravier.
            for _ in 0..2 {
                if rng.unit() < 0.55 * lush * thin {
                    let (l, along) = (node.half + rng.range(0.03, 0.22), rng.range(0.0, 2.0));
                    put("grass_dry", l, along, rng.range(0.0, TAU), rng.range(0.38, 0.65), -0.1);
                }
            }
            // 2) 20 cm à 1 m : densité normale avec forte variation d'échelle et de rotation.
            for _ in 0..5 {
                if rng.unit() < 0.85 * lush * thin {
                    let t = rng.unit();
                    let l = node.half + 0.22 + 0.82 * t;
                    let model = match rng.unit() {
                        v if v < 0.42 => "grass_a",
                        v if v < 0.78 => "grass_b",
                        _ => "grass_d",
                    };
                    let (along, yaw) = (rng.range(0.0, 2.0), rng.range(0.0, TAU));
                    put(model, l, along, yaw, rng.range(0.45, 1.35), -0.01);
                }
            }
            // 3) Pied des murets / haies : touffes plus denses, hautes et sombres pour ancrer la base.
            for _ in 0..6 {
                if rng.unit() < lush * thin {
                    let along = rng.range(0.0, 2.0);
                    let l = node.half + rng.range(0.55, sec.extra() + 1.8);
                    let q = node.at(sec, side * l);
                    let p = [q[0] + node.forward[0] * along, q[2] + node.forward[1] * along];
                    let wall_gap = site.barrier(p);
                    if (0.06..0.62).contains(&wall_gap) {
                        // Fougères surtout sous bois, quelques-unes au frais des murets nus.
                        let model = if rng.unit() < if woody { 0.40 } else { 0.18 } {
                            "fern"
                        } else if rng.unit() < 0.72 {
                            "grass_wall"
                        } else {
                            "grass_c"
                        };
                        put(model, l, along, rng.range(0.0, TAU), rng.range(0.75, 1.35), -0.01);
                    }
                }
            }
            // Tapis d'herbe rase entre les touffes, de plus en plus lâche vers le pré.
            for _ in 0..14 {
                if rng.unit() < lush * thin {
                    let l = node.half + 0.65 + 10.0 * rng.unit().powf(1.4);
                    let (along, yaw) = (rng.range(0.0, 2.0), rng.range(0.0, TAU));
                    put("grass_a", l, along, yaw, rng.range(0.65, 1.35), 0.0);
                }
            }
            // 4) Cailloux 3D low-poly (3 variantes) concentrés sur la bande d'accotement en gravier.
            for _ in 0..6 {
                if rng.unit() < 0.75 * thin {
                    let band = sec.shoulder.clamp(0.45, 0.95);
                    let out_by = band * rng.unit().powf(1.5);
                    let (l, along) = (node.half + 0.04 + out_by, rng.range(0.0, 2.0));
                    let model = ["stone_a", "stone_b", "stone_c"][(rng.unit() * 3.0) as usize];
                    let (yaw, scale) = (rng.range(0.0, TAU), rng.range(0.032, 0.095));
                    put(model, l, along, yaw, scale, -0.1);
                }
            }
            // Pierres et blocs sur les pentes et à leur pied, d'autant plus que c'est raide.
            for _ in 0..7 {
                let away = 0.6 + 14.0 * rng.unit().powf(2.2);
                let (l, along) = (edge + away, rng.range(0.0, 2.0));
                let q = node.at(sec, side * l);
                let at = [q[0] + node.forward[0] * along, q[2] + node.forward[1] * along];
                let steep = site.ground.terrain(at[0], at[1]).map_or(0.0, |g| 1.0 - g.normal[1]);
                let chance =
                    smoothstep(0.06, 0.25, steep) * (1.0 - 0.8 * smoothstep(6.0, 15.0, away));
                if rng.unit() < chance * thin {
                    let model = if rng.unit() < 0.5 { "stone_a" } else { "stone_b" };
                    let (yaw, big) = (rng.range(0.0, TAU), rng.unit().powi(3));
                    put(model, l, along, yaw, 0.14 + 0.55 * big, 0.2);
                }
            }
            // Talus entaillé : affleurements au pied et à mi-pente, touffes dans les fentes,
            // crête herbue et buissonneuse.
            let slope_at = |away: f32| {
                let q = node.at(sec, side * (edge + away));
                site.ground
                    .terrain(q[0], q[2])
                    .filter(|g| g.height > node.pos[1] + 0.2)
                    .map_or(0.0, |g| 1.0 - g.normal[1])
            };
            let steep: Vec<bool> = (0..24).map(|k| slope_at(0.8 + 0.5 * k as f32) > 0.13).collect();
            if let Some(foot) = steep.iter().position(|s| *s) {
                let run = steep[foot..].iter().take_while(|s| **s).count();
                let (foot, tall) = (0.8 + 0.5 * foot as f32, 0.5 * run as f32);
                let along_road = (-node.forward[1]).atan2(node.forward[0]);
                // Tantôt la roche, tantôt la terre.
                let rocky = 0.5 + 0.9 * fbm(project.seed ^ 0xC4A6, node.dist / 21.0, side, 0, 2);
                if tall >= 1.0 {
                    let mut up = foot + 0.35;
                    while up < foot + tall.min(8.0) {
                        let size = rng.range(1.0, 2.1) * if up > foot + 2.5 { 0.75 } else { 1.0 };
                        let chance = 1.1 * rocky - 0.06 * (up - foot);
                        if rng.unit() < chance * thin {
                            let model = ["crag_a", "crag_b", "crag_c"][(rng.unit() * 3.0) as usize];
                            let turn = if rng.unit() < 0.5 { 0.0 } else { std::f32::consts::PI };
                            let yaw = along_road + turn + rng.range(-0.35, 0.35);
                            put(model, edge + up, rng.range(0.0, 2.0), yaw, size, 0.4);
                        }
                        up += rng.range(1.1, 1.8);
                    }
                    for _ in 0..(2.0 * tall.min(6.0)) as usize {
                        if rng.unit() < 0.45 * lush * thin {
                            let l = edge + foot + rng.unit() * tall;
                            let model = if rng.unit() < 0.6 { "grass_c" } else { "grass_b" };
                            let (along, yaw) = (rng.range(0.0, 2.0), rng.range(0.0, TAU));
                            put(model, l, along, yaw, rng.range(0.45, 0.95), -0.01);
                        }
                    }
                    // Pied du talus : herbes hautes et gravats éboulés.
                    for _ in 0..5 {
                        let (l, along) = (edge + foot + rng.range(-1.3, 0.5), rng.range(0.0, 2.0));
                        let yaw = rng.range(0.0, TAU);
                        if rng.unit() < 0.55 * lush * thin {
                            let model = match rng.unit() {
                                v if v < 0.28 => "fern",
                                v if v < 0.7 => "grass_b",
                                _ => "grass_c",
                            };
                            put(model, l, along, yaw, rng.range(0.5, 1.0), -0.01);
                        } else if rng.unit() < 0.7 * thin {
                            let model = if rng.unit() < 0.5 { "stone_a" } else { "stone_b" };
                            put(model, l, along, yaw, rng.range(0.08, 0.32), 0.0);
                        }
                    }
                    let crest = edge + foot + tall;
                    for _ in 0..3 {
                        if rng.unit() < lush * thin {
                            let (l, along) = (crest + rng.range(-0.3, 1.6), rng.range(0.0, 2.0));
                            put("grass_c", l, along, rng.range(0.0, TAU), rng.range(0.8, 1.4), 0.0);
                        }
                    }
                    if rng.unit() < 0.3 * lush {
                        let model = ["bush_a", "bush_b", "bush_b"][(rng.unit() * 3.0) as usize];
                        let l = crest + rng.range(0.2, 2.0);
                        put(model, l, 0.0, rng.range(0.0, TAU), rng.range(0.6, 1.1), 0.7);
                    }
                }
            }
            let heading = -node.forward[0].atan2(-node.forward[1]);
            let outer = -turn * side > 1.0 / 90.0;
            let spacing = if outer { 9.0 } else { 50.0 };
            if (outer || mountain) && node.dist - last_post[which] > spacing {
                let model = if outer { "marker_post" } else { "snow_pole" };
                if put(model, node.half + sec.shoulder.max(0.35) + 0.15, 0.0, heading, 1.0, 0.1)
                    .is_some()
                {
                    last_post[which] = node.dist;
                }
            }
        }
    }
    out
}

/// Objets placés à la main et arches de départ et d'arrivée.
pub fn props(project: &TrackProject, world: &World) -> Vec<Placement> {
    let proj = project.projection();
    let mut out = Vec::new();
    for (k, p) in project.props.iter().enumerate() {
        let [x, z] = proj.to_local(p.pos);
        if !x.is_finite() || !z.is_finite() || !p.yaw_deg.is_finite() {
            continue;
        }
        let model = match p.kind {
            PropKind::HayBale => "hay_bale",
            PropKind::TireStack => "tire_stack",
            PropKind::RoadSign => "road_sign",
            PropKind::StartArch => "start_arch",
            PropKind::Tree => [SPRUCE[0], OAK[0], BEECH[0]][k % 3],
            PropKind::Rock => ["rock_a", "rock_b"][k % 2],
        };
        let scale = if p.scale.is_finite() { p.scale.clamp(0.1, 10.0) } else { 1.0 };
        let y = world.ground(x, z).height;
        out.push(Placement { model, pos: [x, y, z], yaw: -p.yaw_deg.to_radians(), scale });
    }
    let mut arch = |[a, b]: [Marker; 2]| {
        let mid: [f32; 3] = std::array::from_fn(|k| (a.pos[k] + b.pos[k]) * 0.5);
        out.push(Placement { model: "start_arch", pos: mid, yaw: -a.heading, scale: 1.0 });
    };
    arch(world.markers.start_line);
    if world.markers.finish_line != world.markers.start_line {
        arch(world.markers.finish_line);
    }
    out
}

pub fn batches(models: &[Model], items: &[Placement]) -> Vec<InstanceBatch> {
    let mut map: BTreeMap<(usize, (i32, i32)), Vec<Instance>> = BTreeMap::new();
    for p in items {
        let Some(k) = models.iter().position(|m| m.archetype.name == p.model) else { continue };
        let (lean, stretch) = quirks(p);
        map.entry((k, chunk_of(p.pos[0], p.pos[2]))).or_default().push(Instance {
            pos: p.pos,
            yaw: p.yaw,
            scale: p.scale,
            lean,
            stretch,
        });
    }
    map.into_iter()
        .map(|((archetype, (x, z)), instances)| {
            let y = instances.iter().map(|i| i.pos[1]).sum::<f32>() / instances.len() as f32;
            let center = [(x as f32 + 0.5) * CHUNK_SIZE, y, (z as f32 + 0.5) * CHUNK_SIZE];
            InstanceBatch { archetype, center, instances }
        })
        .collect()
}

/// Aucun objet naturel n'est posé deux fois pareil : une pierre roule sur n'importe quelle
/// face, un arbre penche et s'étire un peu, un piquet n'est jamais tout à fait droit.
/// Renvoie l'inclinaison (rad) et l'étirement sur chaque axe.
fn quirks(p: &Placement) -> (V2, [f32; 3]) {
    let (lean, stretch) = match p.model.split('_').next().unwrap_or(p.model) {
        "rock" => (0.55, 0.24),
        "coping" | "mossy" => (0.22, 0.22),
        "crag" => (0.10, 0.14),
        "bush" | "fern" => (0.05, 0.12),
        "grass" | "flower" => (0.13, 0.18),
        "hedge" => (0.03, 0.06),
        "trim" => (0.0, 0.0),
        "stump" | "log" => (0.05, 0.12),
        "spruce" | "fir" | "larch" => (0.05, 0.10),
        "pine" | "oak" | "beech" | "maple" | "birch" | "ash" | "hawthorn" | "hazel" => (0.05, 0.12),
        "marker" | "snow" | "utility" => (0.03, 0.0),
        _ => return ([0.0; 2], [1.0; 3]),
    };
    let at = p.pos.map(|v| (v * 32.0) as i32);
    let r = |k: u64| 2.0 * hash2(k, at[0], at[2]) - 1.0;
    let wide = 1.0 + stretch * r(0x73);
    // Un arbre monté chercher la lumière s'élance sans s'élargir d'autant.
    let tree = lean <= 0.05 && (0.10..0.13).contains(&stretch) && !p.model.starts_with("log");
    let slim = if tree { 1.0 - 0.34 * smoothstep(1.05, 1.55, p.scale) } else { 1.0 };
    ([lean * r(0x71), lean * r(0x72)], [slim * wide, 1.0 / wide, slim * (2.0 - wide)])
}

/// Collisions des objets proches de la spéciale.
pub fn colliders(
    site: &Site,
    models: &[Model],
    items: &[Placement],
    span: f32,
    out: &mut Vec<Collider>,
) {
    let mut near = std::collections::HashMap::new();
    for p in items {
        let at = [p.pos[0], p.pos[2]];
        let circle = |center: V2, radius: f32, height: f32, softness: f32| Collider {
            shape: ColliderShape::Circle { center, radius },
            y: [p.pos[1] - 0.3, p.pos[1] + height],
            softness,
        };
        if p.model == "start_arch" {
            let (s, c) = p.yaw.sin_cos();
            for side in [-1.0f32, 1.0] {
                let l = side * (span * 0.5 + 0.375) * p.scale;
                out.push(circle(
                    [at[0] + c * l, at[1] - s * l],
                    0.42 * p.scale,
                    5.7 * p.scale,
                    0.0,
                ));
            }
            continue;
        }
        let Some(m) = models.iter().find(|m| m.archetype.name == p.model) else { continue };
        let Some((radius, height)) = m.body else { continue };
        let cell = ((at[0] / 16.0).floor() as i32, (at[1] / 16.0).floor() as i32);
        let close = *near.entry(cell).or_insert_with(|| {
            let c = [(cell.0 as f32 + 0.5) * 16.0, (cell.1 as f32 + 0.5) * 16.0];
            site.relief.main.nearest(c, COLLIDER_REACH).is_some()
        });
        if close {
            out.push(circle(at, radius * p.scale, height * p.scale, m.softness));
        }
    }
}
