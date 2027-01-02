//! Rubans routiers : chaussée, lignes de rive, accotements, fossés et jupes.

use crate::geom::{MeshBank, V2, V3, Vertex, chunk_of, cross, lerp, normalize, smoothstep, sub};
use crate::ground::{GroundTriangle, Leaf, edge_vertex, leaf_at, leaf_table};
use crate::noise::{fbm, hash2};
use crate::path::{Node, Path};
use crate::relief::{Buffers, Relief};
use crate::terrain::{LAND, LandCover, Tint};
use crate::{CHUNK_SIZE, GroundPatch, MaterialId, PhysicsClass};
use rayon::prelude::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use track_core::{ShoulderKind, SurfaceType};

/// Débord et chute de la jupe qui plonge sous le terrain.
const SKIRT: [f32; 2] = [0.45, 0.6];
/// Soulèvement des routes secondaires au-dessus du terrain.
pub const LIFT: f32 = 0.06;

pub fn material_of(s: SurfaceType) -> MaterialId {
    match s {
        SurfaceType::Asphalt => MaterialId::Asphalt,
        SurfaceType::Gravel => MaterialId::Gravel,
        SurfaceType::Dirt => MaterialId::Dirt,
        SurfaceType::Grass => MaterialId::Grass,
    }
}

pub fn shoulder_surface(kind: ShoulderKind) -> SurfaceType {
    if kind == ShoulderKind::Gravel { SurfaceType::Gravel } else { SurfaceType::Grass }
}

/// Colonne du profil : position latérale signée et rôle de la bande qui la suit.
#[derive(Clone, Copy, PartialEq)]
enum Band {
    Pavement,
    Line,
    Shoulder,
    Skirt,
}

struct Column {
    /// Écart latéral en fonction de la demi-largeur : `side * half + offset`.
    half: f32,
    offset: f32,
    drop: f32,
}

fn columns(path: &Path, lines: bool) -> (Vec<Column>, Vec<Band>) {
    let c = |half: f32, offset: f32| Column { half, offset, drop: 0.0 };
    let edges = path.section.stations();
    let last = *edges.last().unwrap_or(&0.0);
    let mut left = vec![Column { half: -1.0, offset: -last - SKIRT[0], drop: SKIRT[1] }];
    let mut bands = vec![Band::Skirt];
    for e in edges.iter().skip(1).rev() {
        left.push(c(-1.0, -e));
        bands.push(Band::Shoulder);
    }
    left.push(c(-1.0, 0.0));
    if lines {
        left.extend([c(-1.0, 0.18), c(-1.0, 0.3)]);
        bands.extend([Band::Pavement, Band::Line]);
    }
    left.push(c(-0.5, 0.0));
    bands.extend([Band::Pavement, Band::Pavement]);
    let mut all: Vec<Column> = left.iter().map(|c| Column { ..*c }).collect();
    all.push(c(0.0, 0.0));
    all.extend(left.iter().rev().map(|c| Column {
        half: -c.half,
        offset: -c.offset,
        drop: c.drop,
    }));
    let mirrored: Vec<Band> = bands.iter().rev().copied().collect();
    bands.extend(mirrored);
    (all, bands)
}

/// Positions du profil le long de l'axe. À l'intérieur des virages plus serrés que
/// l'emprise, les points sont fusionnés pour ne jamais retourner de triangle.
fn grid(path: &Path, cols: &[Column], town: Option<&Sidewalk>) -> Vec<Vec<V3>> {
    let n = path.nodes.len();
    let turn = |i: usize| -> f32 {
        // Courbure locale signée (positive à droite), maximale au voisinage.
        let at = |k: isize| {
            let k = i as isize + k;
            if path.closed {
                k.rem_euclid(n as isize) as usize
            } else {
                k.clamp(0, n as isize - 1) as usize
            }
        };
        let mut worst = 0.0f32;
        for k in -2..=2 {
            let (a, b) = (&path.nodes[at(k - 1)], &path.nodes[at(k + 1)]);
            let len = (b.pos[0] - a.pos[0]).hypot(b.pos[2] - a.pos[2]).max(1e-3);
            let k = (a.forward[0] * b.forward[1] - a.forward[1] * b.forward[0]) / len;
            if k.abs() > worst.abs() {
                worst = k;
            }
        }
        worst
    };
    let mut rows: Vec<Vec<V3>> = path
        .nodes
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let k = turn(i);
            let limit = 0.94 / k.abs().max(1e-6);
            cols.iter()
                .map(|c| {
                    let mut l = c.half * node.half + c.offset;
                    // Lisière cassée sur spéciale rallye ; un circuit ou une rue à trottoir garde un bord net.
                    let side_idx = if c.half < 0.0 { 0 } else { 1 };
                    let curbed = town.is_some_and(|t| t.sides[side_idx][i]);
                    if !path.closed
                        && !curbed
                        && node.surface == SurfaceType::Asphalt
                        && c.offset == 0.0
                        && c.half.abs() == 1.0
                    {
                        let ragged = fbm(0xED6E, node.dist / 1.3, c.half, 0, 3);
                        l += c.half * 0.22 * ragged.max(0.0);
                    }
                    if l * k > 0.0 {
                        l = l.clamp(-limit, limit);
                    }
                    let mut p = node.at(&path.section, l);
                    p[1] -= c.drop;
                    p
                })
                .collect()
        })
        .collect();
    let steps = if path.closed { n } else { n - 1 };
    for c in 0..cols.len() {
        for i in 0..steps {
            let j = path.next(i);
            let (a, b) = (rows[i][c], rows[j][c]);
            let f = path.nodes[i].forward;
            if (b[0] - a[0]) * f[0] + (b[2] - a[2]) * f[1] < 0.02 && j != 0 {
                rows[j][c][0] = a[0];
                rows[j][c][2] = a[2];
            }
        }
    }
    rows
}

/// Sol meuble des routes, par case : chaussées non revêtues et accotements, fondus au
/// pixel dans la prairie.
pub type Verges = RefCell<BTreeMap<(i32, i32), GroundPatch>>;

/// Décalage de l'écart latéral dans [`GroundPatch::weights`] : toujours négatif, il
/// distingue le bord de route du terrain.
const ACROSS: f32 = -40.0;

/// Position dans le profil : écart latéral, demi-largeur, revêtement, accotement gravillonné.
fn profile(l: f32, half: f32, surface: SurfaceType, gravel: f32) -> [f32; 4] {
    let kind = match surface {
        SurfaceType::Asphalt => 0.0,
        SurfaceType::Gravel => 1.0,
        SurfaceType::Dirt => 2.0,
        SurfaceType::Grass => 3.0,
    };
    [ACROSS + l, half, kind, gravel]
}

/// Écarts au bord de l'accotement des colonnes de la bande de raccord (m).
const LINK: [f32; 7] = [0.0, 0.35, 0.7, 1.05, 1.4, 1.75, 2.1];

/// Bande de raccord entre l'accotement creusé et le talus. Le terrain y est enfoncé pour que
/// sa maille de 1 m ne perce pas la noue (`relief.rs`, `beside`) : sans cette bande, le bord
/// de l'accotement reste en arête au-dessus d'une tranchée en dents de scie.
pub fn link(
    relief: &Relief,
    leaves: &[Leaf],
    tint: &Tint,
    cover: &LandCover,
    verges: &Verges,
    ground: &mut Vec<GroundTriangle>,
) {
    let path = &relief.main;
    let sec = &path.section;
    if !sec.swale() {
        return;
    }
    let table = leaf_table(leaves);
    for side in [-1.0f32, 1.0] {
        let cols = LINK.map(|o| Column { half: side, offset: side * (sec.extra() + o), drop: 0.0 });
        let rows = grid(path, &cols, None);
        let strip: Vec<Vec<Option<Knot>>> = rows
            .par_iter()
            .map_init(Buffers::default, |buf, row| {
                let knot = |(p, o): (&V3, &f32)| {
                    let leaf = &leaves[leaf_at(&table, p[0], p[2])?];
                    let mut v = edge_vertex(leaf, p[0], p[2]);
                    let s = relief.sample(p[0], p[2], buf);
                    let shown = s.smooth.max(v.h + 0.02);
                    let y = if s.outside < o - 0.3 || s.outside_road < 0.2 {
                        // Lacet ou carrefour : l'autre chaussée passe devant.
                        v.h - 0.1
                    } else if *o == 0.0 {
                        p[1]
                    } else {
                        // La fin de la bande rentre sous le terrain.
                        let under = smoothstep(1.4, 1.75, *o);
                        lerp(shown, v.h - 0.04, under) - 0.2 * smoothstep(1.75, 2.1, *o)
                    };
                    v.n = relief.normal([p[0], p[2]], buf);
                    let p = [p[0], y, p[2]];
                    let (color, weights) = tint.dress(cover, p, &v, leaf.cell);
                    let surface = (0..4)
                        .find(|k| v.land[*k] > 0.0)
                        .map_or(SurfaceType::Grass, |k| LAND[k].1);
                    Some(Knot { p, n: v.n, color, weights, surface })
                };
                row.iter().zip(&LINK).map(knot).collect()
            })
            .collect();
        let mut verges = verges.borrow_mut();
        for i in 0..path.segments() {
            let j = path.next(i);
            for c in 0..LINK.len() - 1 {
                let quad = [&strip[i][c], &strip[i][c + 1], &strip[j][c + 1], &strip[j][c]];
                let [Some(a), Some(b), Some(d), Some(e)] = quad else { continue };
                let mut quad = [a, b, d, e];
                if side < 0.0 {
                    quad.reverse();
                }
                let mid = [(a.p[0] + d.p[0]) * 0.5, (a.p[2] + d.p[2]) * 0.5];
                let patch = verges.entry(chunk_of(mid[0], mid[1])).or_default();
                let base = patch.positions.len() as u32;
                for k in quad {
                    patch.positions.push(k.p);
                    patch.normals.push(k.n);
                    patch.tints.push(k.color);
                    patch.weights.push(k.weights);
                }
                let corners = quad.map(|k| Vertex { p: k.p, n: k.n, uv: [0.0; 2], c: [1.0; 3] });
                for (t, v) in upward(&corners) {
                    patch.indices.extend(t.map(|k| base + k as u32));
                    ground.push(GroundTriangle {
                        p: v.map(|v| v.p),
                        n: v.map(|v| v.n),
                        surface: a.surface,
                    });
                }
            }
        }
    }
}

/// Sommet de la bande de raccord, avec les sols du terrain.
struct Knot {
    p: V3,
    n: V3,
    color: [f32; 4],
    weights: [f32; 4],
    surface: SurfaceType,
}

pub struct Paving<'a> {
    /// Destination des sols meubles si le rendu sait les mélanger.
    pub verges: Option<&'a Verges>,
    pub relief: &'a Relief<'a>,
    pub shoulder: ShoulderKind,
    pub tint: &'a dyn Fn(V2) -> V3,
}

impl Paving<'_> {
    /// Spéciale : chaussée, marquage, accotements.
    pub fn main(&self, town: &Sidewalk, bank: &mut MeshBank, ground: &mut Vec<GroundTriangle>) {
        let path = &self.relief.main;
        let (cols, bands) = columns(path, true);
        let rows = grid(path, &cols, Some(town));
        let wear = self.relief.project.biome.road_wear;
        let seed = self.relief.project.seed;
        // Courbure locale signée (positive à droite) : alimente le débordement terre/gravier
        // dans les cordes de virage (`colors.a = 1.0 - apex_cut`).
        let n = path.nodes.len();
        let curvature: Vec<f32> = (0..n)
            .map(|i| {
                let at = |k: isize| {
                    let k = i as isize + k;
                    if path.closed {
                        k.rem_euclid(n as isize) as usize
                    } else {
                        k.clamp(0, n as isize - 1) as usize
                    }
                };
                let (a, b) = (&path.nodes[at(i as isize - 2)], &path.nodes[at(i as isize + 2)]);
                let len = (b.pos[0] - a.pos[0]).hypot(b.pos[2] - a.pos[2]).max(1.0);
                (a.forward[0] * b.forward[1] - a.forward[1] * b.forward[0]) / len
            })
            .collect();
        let apex_alpha = |idx: usize, node: &Node, col: usize| -> f32 {
            let l = cols[col].half * node.half + cols[col].offset;
            // En village (côté bordé d'un trottoir), `alpha = STREET - distance à la bordure` sur
            // toute la demi-chaussée (y compris l'axe si un trottoir existe) : supprime les lignes
            // de rive et le gravier, et situe le caniveau au centimètre quelle que soit la largeur.
            let curbed = if l.abs() < 1e-3 {
                town.sides[0][idx] || town.sides[1][idx]
            } else {
                town.sides[(l > 0.0) as usize][idx]
            };
            if curbed {
                return STREET - (node.half - l.abs()).max(0.0);
            }
            if path.closed {
                return 1.0;
            }
            let k = curvature[idx];
            // Côté intérieur du virage : `l * k > 0`.
            let inside = if l * k > 0.0 { smoothstep(1.0 / 60.0, 1.0 / 18.0, k.abs()) } else { 0.0 };
            let edge = smoothstep(0.20, 0.95, (l.abs() / node.half.max(0.5)).clamp(0.0, 1.0));
            (1.0 - inside * edge).clamp(0.0, 1.0)
        };
        let normals = self.verge_normals(path, &cols, &rows);
        for i in 0..path.segments() {
            let j = path.next(i);
            let (a, b) = (&path.nodes[i], &path.nodes[j]);
            let step = (b.pos[0] - a.pos[0]).hypot(b.pos[2] - a.pos[2]);
            for (c, band) in bands.iter().enumerate() {
                let side = if c < bands.len() / 2 { 0 } else { 1 };
                let gone = 0.25 + 0.75 * wear;
                let worn = fbm(seed ^ (31 + side), i as f32 / 9.0, 0.5, 0, 2) * 0.5 + 0.5;
                // Avec `verges` (moteur Bevy), les lignes latérales usées/craquelées sont rendues
                // directement dans `tarmac.wesl` pour un vrai height-blending avec le gravier.
                let painted = self.verges.is_none()
                    && *band == Band::Line
                    && a.surface == SurfaceType::Asphalt
                    && worn > gone * 0.55
                    && hash2(seed ^ 37, i as i32, side as i32) > wear * 0.25;
                let (material, surface) = match band {
                    Band::Line if painted => (MaterialId::WhitePaint, a.surface),
                    Band::Pavement | Band::Line => (material_of(a.surface), a.surface),
                    _ if path.section.extra() == 0.0 => (material_of(a.surface), a.surface),
                    _ => {
                        let s = shoulder_surface(self.shoulder);
                        (material_of(s), s)
                    }
                };
                let patch = paved_patch(seed, i, c, wear);
                let paved = matches!(band, Band::Pavement | Band::Line);
                let tile = material.tile_size();
                let vertex = |at: usize, k: usize, v: f32| {
                    let (node, p) = (&path.nodes[at], rows[at][k]);
                    let l = cols[k].half * node.half + cols[k].offset;
                    let l = if cols[k].drop > 0.0 { l - SKIRT[0].copysign(l) } else { l };
                    let uv = if paved { [l / tile, v / tile] } else { [p[0] / tile, p[2] / tile] };
                    let c = match material {
                        MaterialId::Grass => {
                            let g = (self.tint)([p[0], p[2]]);
                            let edge = l.abs() - node.half;
                            let bare = 1.0 - 0.35 * smoothstep(0.5, 0.0, edge);
                            [g[0] * bare.sqrt(), g[1] * bare, g[2] * bare]
                        }
                        MaterialId::WhitePaint => {
                            let k = 0.75 - 0.35 * wear;
                            [k, k, k * 0.97]
                        }
                        _ if paved => pavement_tint(l / node.half, p, seed).map(|v| v * patch),
                        _ => [1.0; 3],
                    };
                    // La jupe plonge sous le terrain : elle garde la normale du profil.
                    let n = match band {
                        Band::Skirt => node.normal(&path.section, l),
                        _ => normals[at][k],
                    };
                    Vertex { p, n, uv, c }
                };
                // L'abscisse du nœud suivant est recalculée : continue au bouclage.
                let quad = [
                    vertex(i, c, a.dist),
                    vertex(i, c + 1, a.dist),
                    vertex(j, c + 1, a.dist + step),
                    vertex(j, c, a.dist + step),
                ];
                if let Some(verges) = self.verges
                    && !(paved && a.surface == SurfaceType::Asphalt)
                {
                    let gravel = if self.shoulder == ShoulderKind::Gravel {
                        path.section.extra()
                    } else {
                        0.0
                    };
                    let around = [(a, c), (a, c + 1), (b, c + 1), (b, c)].map(|(node, k)| {
                        let l = cols[k].half * node.half + cols[k].offset;
                        profile(l, node.half, a.surface, gravel)
                    });
                    self.soften(verges, ground, surface, &quad, &around, path.section.extra());
                    continue;
                }
                let family = if paved { "road" } else { "shoulder" };
                if paved && material == MaterialId::Asphalt {
                    let alphas = [
                        apex_alpha(i, a, c),
                        apex_alpha(i, a, c + 1),
                        apex_alpha(j, b, c + 1),
                        apex_alpha(j, b, c),
                    ];
                    emit_rgba(bank, ground, family, material, surface, &quad, &alphas);
                } else {
                    emit(bank, ground, family, material, surface, &quad);
                }
            }
        }
        self.caps(path, &cols, &rows, bank, ground);
        if path.closed {
            self.circuit_kerbs(path, &curvature, bank);
            self.start_grid(path, bank);
        }
    }

    /// Vibreurs rouge et blanc en relief aux cordes et sorties de virage d'un circuit.
    fn circuit_kerbs(&self, path: &Path, curvature: &[f32], bank: &mut MeshBank) {
        let n = path.nodes.len();
        if n < 8 {
            return;
        }
        let red = [0.76, 0.045, 0.035];
        let white = [0.90, 0.90, 0.88];
        let tile = MaterialId::WhitePaint.tile_size();
        for side in [-1.0f32, 1.0] {
            let mut active = vec![false; n];
            for (i, &k) in curvature.iter().enumerate() {
                if path.nodes[i].surface != SurfaceType::Asphalt {
                    continue;
                }
                // Corde intérieure : `side * k > 0`.
                if side * k > 1.0 / 90.0 {
                    for d in -2isize..=2 {
                        active[(i as isize + d).rem_euclid(n as isize) as usize] = true;
                    }
                }
                // Sortie extérieure d'un virage prononcé : `side * k < 0`, décalé en aval.
                if -side * k > 1.0 / 50.0 {
                    for d in 3isize..=10 {
                        active[(i as isize + d).rem_euclid(n as isize) as usize] = true;
                    }
                }
            }
            for i in 0..n {
                let j = path.next(i);
                if !(active[i] && active[j]) {
                    continue;
                }
                let (a, b) = (&path.nodes[i], &path.nodes[j]);
                if a.surface != SurfaceType::Asphalt || b.surface != SurfaceType::Asphalt {
                    continue;
                }
                let color = if ((a.dist / 1.8).floor() as i32).rem_euclid(2) == 0 {
                    red
                } else {
                    white
                };
                // Profil incliné : attaque 2,5 cm au bord du bitume, crête 6,5 cm, retour au sol.
                let profile = [(-0.08, 0.025), (0.35, 0.065), (0.82, 0.015)];
                let pt = |node: &Node, (off, lift): (f32, f32)| {
                    let mut p = node.at(&path.section, side * (node.half + off));
                    p[1] += lift;
                    p
                };
                for w in profile.windows(2) {
                    let ps = [pt(a, w[0]), pt(a, w[1]), pt(b, w[1]), pt(b, w[0])];
                    emit_painted_quad(bank, "kerb", ps, color, tile);
                }
            }
        }
    }

    /// Ligne damier départ/arrivée et 8 cases de grille de départ en quinconce.
    fn start_grid(&self, path: &Path, bank: &mut MeshBank) {
        let n = path.nodes.len();
        if n < 8 || path.nodes[0].surface != SurfaceType::Asphalt {
            return;
        }
        let tile = MaterialId::WhitePaint.tile_size();
        let white = [0.90, 0.90, 0.88];
        let black = [0.04, 0.04, 0.045];
        let lift = 0.016;
        let sample = |dist: f32| -> (&Node, f32) {
            let total = path.nodes.last().map_or(1.0, |node| node.dist).max(1.0);
            let d = dist.rem_euclid(total);
            let idx = path.nodes.partition_point(|node| node.dist < d).min(n - 1);
            (&path.nodes[idx], d - path.nodes[idx].dist)
        };
        let point_at = |dist: f32, lateral: f32| -> V3 {
            let (node, along) = sample(dist);
            let mut p = node.at(&path.section, lateral);
            p[0] += node.forward[0] * along;
            p[2] += node.forward[1] * along;
            p[1] += lift;
            p
        };
        let strip = |bank: &mut MeshBank, d0: f32, d1: f32, l0: f32, l1: f32, color: V3| {
            let ps = [
                point_at(d0, l0),
                point_at(d0, l1),
                point_at(d1, l1),
                point_at(d1, l0),
            ];
            emit_painted_quad(bank, "start_grid", ps, color, tile);
        };

        // Ligne damier (2 rangées × 12 carreaux) à l'abscisse 0.
        let half = (path.nodes[0].half - 0.25).max(1.5);
        let cols = 12usize;
        for row in 0..2 {
            let (d0, d1) = (row as f32 * 0.55 - 0.55, row as f32 * 0.55);
            for col in 0..cols {
                let l0 = -half + 2.0 * half * col as f32 / cols as f32;
                let l1 = -half + 2.0 * half * (col + 1) as f32 / cols as f32;
                let color = if (row + col).is_multiple_of(2) { white } else { black };
                strip(bank, d0, d1, l0, l1, color);
            }
        }

        // 8 emplacements de grille en quinconce derrière le départ.
        let total = path.nodes.last().map_or(0.0, |node| node.dist);
        if total < 80.0 || half < 2.2 {
            return;
        }
        let slot_half_w = (half * 0.34).clamp(0.85, 1.35);
        let lane_offset = (half * 0.48).clamp(1.25, half - slot_half_w - 0.25);
        for k in 0..8 {
            let side = if k % 2 == 0 { -1.0 } else { 1.0 };
            let center_l = side * lane_offset;
            let front = -(7.0 + k as f32 * 4.5);
            let t = 0.16;
            // Barre avant et deux retours latéraux formant la case de grille FIA.
            strip(bank, front - t, front, center_l - slot_half_w, center_l + slot_half_w, white);
            strip(
                bank,
                front - 1.35,
                front,
                center_l - slot_half_w,
                center_l - slot_half_w + t,
                white,
            );
            strip(
                bank,
                front - 1.35,
                front,
                center_l + slot_half_w - t,
                center_l + slot_half_w,
                white,
            );
        }
    }

    fn soften(
        &self,
        verges: &Verges,
        ground: &mut Vec<GroundTriangle>,
        surface: SurfaceType,
        quad: &[Vertex; 4],
        around: &[[f32; 4]; 4],
        extra: f32,
    ) {
        let mid = [(quad[0].p[0] + quad[2].p[0]) * 0.5, (quad[0].p[2] + quad[2].p[2]) * 0.5];
        let mut verges = verges.borrow_mut();
        let patch = verges.entry(chunk_of(mid[0], mid[1])).or_default();
        let base = patch.positions.len() as u32;
        for (v, w) in quad.iter().zip(around) {
            // Part de bosselé que `ground.wesl` ajoute à l'accotement : nulle au ras de la
            // chaussée et contre le terrain, qui n'en a pas.
            let out = (w[0] - ACROSS).abs() - w[1];
            let uneven = if extra > 0.0 {
                smoothstep(0.0, 0.25, out) * smoothstep(0.0, 0.3, extra - out)
            } else {
                0.0
            };
            let [r, g, b] = (self.tint)([v.p[0], v.p[2]]);
            patch.positions.push(v.p);
            patch.normals.push(v.n);
            patch.tints.push([r, g, b, uneven]);
            patch.weights.push(*w);
        }
        for (t, v) in upward(quad) {
            patch.indices.extend(t.map(|k| base + k as u32));
            ground.push(GroundTriangle { p: v.map(|v| v.p), n: v.map(|v| v.n), surface });
        }
    }

    /// Jupe fermant les extrémités d'un ruban ouvert.
    fn caps(
        &self,
        path: &Path,
        cols: &[Column],
        rows: &[Vec<V3>],
        bank: &mut MeshBank,
        ground: &mut Vec<GroundTriangle>,
    ) {
        if path.closed {
            return;
        }
        for (i, sign) in [(0, -1.0f32), (path.nodes.len() - 1, 1.0)] {
            let node = &path.nodes[i];
            let material = material_of(node.surface);
            let tile = material.tile_size();
            for c in 1..cols.len() - 2 {
                let vertex = |k: usize, out: f32| {
                    let q = rows[i][k];
                    let p = [
                        q[0] + sign * node.forward[0] * out,
                        q[1] - out / SKIRT[0] * SKIRT[1],
                        q[2] + sign * node.forward[1] * out,
                    ];
                    let l = cols[k].half * node.half + cols[k].offset;
                    let uv = [l / tile, (node.dist + sign * out) / tile];
                    Vertex { p, n: node.normal(&path.section, l), uv, c: [1.0; 3] }
                };
                let mut quad = [
                    vertex(c, 0.0),
                    vertex(c + 1, 0.0),
                    vertex(c + 1, SKIRT[0]),
                    vertex(c, SKIRT[0]),
                ];
                if sign < 0.0 {
                    quad.reverse();
                }
                emit(bank, ground, "road", material, node.surface, &quad);
            }
        }
    }

    /// Route secondaire, raccordée à la spéciale au droit des carrefours.
    pub fn side(
        &self,
        path: &Path,
        lift: f32,
        bank: &mut MeshBank,
        ground: &mut Vec<GroundTriangle>,
    ) {
        let (cols, bands) = columns(path, false);
        let mut rows = grid(path, &cols, None);
        let mut buf = Buffers::default();
        for (row, node) in rows.iter_mut().zip(&path.nodes) {
            // Évasement doux du carrefour à l'approche de la chaussée principale (5 m).
            let mid_s = self.relief.main_shape([node.pos[0], node.pos[2]], node.pos[1], &mut buf);
            let flare = 1.0 + 0.32 * (1.0 - smoothstep(0.5, 6.0, mid_s.outside));
            for p in row {
                if flare > 1.001 {
                    let dx = p[0] - node.pos[0];
                    let dz = p[2] - node.pos[2];
                    p[0] = node.pos[0] + dx * flare;
                    p[2] = node.pos[2] + dz * flare;
                }
                let s = self.relief.main_shape([p[0], p[2]], p[1], &mut buf);
                let half = self.relief.main.section.extra();
                // Sous la chaussée principale, visible par-dessus son accotement.
                let under = smoothstep(-half - 0.25, -half + 0.05, s.outside);
                p[1] = s.smooth + lift * under - 0.35 * (1.0 - under);
            }
        }
        for i in 0..path.segments() {
            let j = path.next(i);
            let (a, b) = (&path.nodes[i], &path.nodes[j]);
            let material = material_of(a.surface);
            let tile = material.tile_size();
            for c in 0..bands.len() {
                let vertex = |node: &Node, p: V3, k: usize| {
                    let l = cols[k].half * node.half + cols[k].offset;
                    let c = if material == MaterialId::Grass {
                        (self.tint)([p[0], p[2]])
                    } else {
                        [1.06, 1.06, 1.05]
                    };
                    let uv = [l / tile, node.dist / tile];
                    Vertex { p, n: node.normal(&path.section, l), uv, c }
                };
                let quad = [
                    vertex(a, rows[i][c], c),
                    vertex(a, rows[i][c + 1], c + 1),
                    vertex(b, rows[j][c + 1], c + 1),
                    vertex(b, rows[j][c], c),
                ];
                if let Some(verges) = self.verges
                    && a.surface != SurfaceType::Asphalt
                {
                    let around = [(a, c), (a, c + 1), (b, c + 1), (b, c)].map(|(node, k)| {
                        let l = cols[k].half * node.half + cols[k].offset;
                        // Le ruban est étroit : la chaussée visible s'arrête avant son bord.
                        profile(l, node.half - 0.2, a.surface, 0.0)
                    });
                    self.soften(verges, ground, a.surface, &quad, &around, 0.0);
                    continue;
                }
                emit(bank, ground, "side", material, a.surface, &quad);
            }
        }
    }

    /// Normales du ruban : celles du profil sur la chaussée, celles du terrain sur le bord
    /// extérieur de l'accotement. Sans ce fondu, la lumière se casse en « V » au pied du talus.
    fn verge_normals(&self, path: &Path, cols: &[Column], rows: &[Vec<V3>]) -> Vec<Vec<V3>> {
        let sec = &path.section;
        let extra = sec.extra();
        path.nodes
            .par_iter()
            .zip(rows)
            .map_init(Buffers::default, |buf, (node, row)| {
                let normal = |(c, p): (&Column, &V3)| {
                    let l = c.half * node.half + c.offset;
                    let own = node.normal(sec, l);
                    let out = l.abs() - node.half;
                    if extra <= 0.0 || out <= 0.0 || c.drop > 0.0 {
                        return own;
                    }
                    let t = smoothstep(0.35, 1.0, out / extra);
                    let land = self.relief.normal([p[0], p[2]], buf);
                    normalize(std::array::from_fn(|k| lerp(own[k], land[k], t)))
                };
                cols.iter().zip(row).map(normal).collect()
            })
            .collect()
    }

    /// Trottoirs en ville, de part et d'autre des chaussées revêtues : bordure de pierre
    /// claire (béton/granit) au ras du bitume et dalle grise, franchissables.
    pub fn sidewalks(
        &self,
        towns: &[Sidewalk],
        bank: &mut MeshBank,
        ground: &mut Vec<GroundTriangle>,
    ) {
        // Le moteur dessine bordure et trottoir avec `tarmac.wesl`, qui y trace les joints et la
        // saleté ; les formats d'échange gardent la pierre ordinaire.
        let shaded = self.verges.is_some();
        let stone = if shaded { MaterialId::Asphalt } else { MaterialId::Plaster };
        let paths = std::iter::once(&self.relief.main).chain(&self.relief.roads);
        for (path, town) in paths.zip(towns) {
            for (side, nodes) in [-1.0f32, 1.0].into_iter().zip(&town.sides) {
                for i in 0..path.segments() {
                    let j = path.next(i);
                    if !(nodes[i] && nodes[j]) {
                        continue;
                    }
                    let (a, b) = (&path.nodes[i], &path.nodes[j]);
                    // L'abscisse du nœud suivant est recalculée : continue au bouclage.
                    let end = a.dist + (b.pos[0] - a.pos[0]).hypot(b.pos[2] - a.pos[2]);
                    let at = |node: &Node, [out, lift]: V2| {
                        let mut p = node.at(&path.section, side * (node.half + out));
                        p[1] += lift;
                        p
                    };
                    let mid = [(a.pos[0] + b.pos[0]) * 0.5, (a.pos[2] + b.pos[2]) * 0.5];
                    let stone_var = 0.94 + 0.10 * hash2(0xC08B, i as i32, (side > 0.0) as i32);
                    // Profil de la chaussée vers les maisons : face, arête abattue et dessus de la
                    // bordure, trottoir, puis retombée dans la terre.
                    let profile = [
                        [CURB_AT, -0.02],
                        [CURB_AT + 0.015, CURB - 0.02],
                        [CURB_AT + 0.035, CURB],
                        [CURB_AT + 0.165, CURB],
                        [CURB_AT + SIDEWALK, CURB],
                        [CURB_AT + SIDEWALK + 0.05, -0.16],
                    ];
                    let mut reach = 0.0;
                    for (k, (family, mat, grey, mark, walkable)) in [
                        ("curb", stone, [0.40, 0.42, 0.45], KERB, false),
                        ("curb", stone, [0.47, 0.49, 0.52], KERB, false),
                        ("curb", stone, [0.54, 0.56, 0.59], KERB, true),
                        ("sidewalk", MaterialId::Asphalt, [1.10, 1.13, 1.17], FOOTWAY, true),
                        ("sidewalk", stone, [0.40, 0.42, 0.44], FOOTWAY, false),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let (from, to) = (profile[k], profile[k + 1]);
                        let start = reach;
                        reach += (to[0] - from[0]).hypot(to[1] - from[1]);
                        let tile = mat.tile_size();
                        let rgb = match mat {
                            MaterialId::Plaster => grey.map(|c: f32| c * stone_var),
                            // Sans `tarmac.wesl` (qualité basse), la teinte éclaircit le bitume
                            // jusqu'au béton.
                            _ if mark == KERB => grey.map(|c: f32| c * stone_var * KERB_GAIN),
                            _ => grey,
                        };
                        let corner = |node: &Node, along: f32, place: V2, across: f32| {
                            let p = at(node, place);
                            // Profil développé (signé par le côté) et abscisse, en mètres.
                            let uv = if shaded {
                                [side * across / tile, along / tile]
                            } else {
                                [(p[0] + 4_000.0) / tile, p[2] / tile]
                            };
                            Vertex { p, n: [0.0, 1.0, 0.0], uv, c: rgb }
                        };
                        let mut quad = [
                            corner(a, a.dist, from, start),
                            corner(a, a.dist, to, reach),
                            corner(b, end, to, reach),
                            corner(b, end, from, start),
                        ];
                        let mut n = cross(sub(quad[1].p, quad[0].p), sub(quad[3].p, quad[0].p));
                        if n[1] < 0.0 {
                            quad.reverse();
                            n = n.map(|v| -v);
                        }
                        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
                        quad.iter_mut().for_each(|v| v.n = n.map(|c| c / len));
                        let class = PhysicsClass::Ground(SurfaceType::Asphalt);
                        let mesh = bank.mesh(family, mat, class, chunk_of(mid[0], mid[1]));
                        mesh.push_fan_rgba(&quad, &[if shaded { mark } else { 1.0 }; 4]);
                        if walkable {
                            ground.extend(upward(&quad).map(|(_, v)| GroundTriangle {
                                p: v.map(|v| v.p),
                                n: v.map(|v| v.n),
                                surface: SurfaceType::Asphalt,
                            }));
                        }
                    }
                }
            }
        }
    }

    /// Aires de stationnement en enrobé léger, roulables.
    pub fn parkings(
        &self,
        polys: &[crate::geom::Polygon],
        bank: &mut MeshBank,
        ground: &mut Vec<GroundTriangle>,
    ) {
        let tile = MaterialId::Asphalt.tile_size();
        for poly in polys {
            let mut ring = poly.ring.clone();
            if poly.signed_area() < 0.0 {
                ring.reverse();
            }
            for [i, j, k] in crate::geom::triangulate(&ring) {
                let ps = [k, j, i].map(|q| ring[q]);
                let mid = [
                    (ps[0][0] + ps[1][0] + ps[2][0]) / 3.0,
                    (ps[0][1] + ps[1][1] + ps[2][1]) / 3.0,
                ];
                if self.relief.main.nearest(mid, 12.0).is_some_and(|h| h.outside < 0.2) {
                    continue;
                }
                let mut buf = Buffers::default();
                let verts = ps.map(|p| {
                    let s = self.relief.sample(p[0], p[1], &mut buf);
                    Vertex {
                        p: [p[0], s.smooth + 0.04, p[1]],
                        n: [0.0, 1.0, 0.0],
                        uv: [p[0] / tile, p[1] / tile],
                        c: [0.84, 0.84, 0.82],
                    }
                });
                let area = cross(sub(verts[1].p, verts[0].p), sub(verts[2].p, verts[0].p))[1];
                if area <= 1e-3 {
                    continue;
                }
                bank.mesh(
                    "parking",
                    MaterialId::Asphalt,
                    PhysicsClass::Ground(SurfaceType::Asphalt),
                    chunk_of(mid[0], mid[1]),
                )
                .push_fan(&verts);
                ground.push(GroundTriangle {
                    p: verts.map(|v| v.p),
                    n: verts.map(|v| v.n),
                    surface: SurfaceType::Asphalt,
                });
            }
        }
    }

    /// Voies ferrées : ballast en gravier et deux rails métalliques (écartement 1,435 m).
    pub fn railways(&self, lines: &[Vec<V2>], bank: &mut MeshBank) {
        let mut buf = Buffers::default();
        let tile = MaterialId::Gravel.tile_size();
        for line in lines {
            if line.len() < 2 {
                continue;
            }
            for w in line.windows(2) {
                let (a, b) = (w[0], w[1]);
                let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                if len < 0.2 {
                    continue;
                }
                let r = [-(b[1] - a[1]) / len, (b[0] - a[0]) / len];
                let ya = self.relief.sample(a[0], a[1], &mut buf).smooth + 0.06;
                let yb = self.relief.sample(b[0], b[1], &mut buf).smooth + 0.06;
                let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                let chunk = chunk_of(mid[0], mid[1]);
                let ballast = [
                    Vertex {
                        p: [a[0] - r[0] * 1.6, ya, a[1] - r[1] * 1.6],
                        n: [0.0, 1.0, 0.0],
                        uv: [-1.6 / tile, 0.0],
                        c: [0.68, 0.66, 0.64],
                    },
                    Vertex {
                        p: [a[0] + r[0] * 1.6, ya, a[1] + r[1] * 1.6],
                        n: [0.0, 1.0, 0.0],
                        uv: [1.6 / tile, 0.0],
                        c: [0.68, 0.66, 0.64],
                    },
                    Vertex {
                        p: [b[0] + r[0] * 1.6, yb, b[1] + r[1] * 1.6],
                        n: [0.0, 1.0, 0.0],
                        uv: [1.6 / tile, len / tile],
                        c: [0.68, 0.66, 0.64],
                    },
                    Vertex {
                        p: [b[0] - r[0] * 1.6, yb, b[1] - r[1] * 1.6],
                        n: [0.0, 1.0, 0.0],
                        uv: [-1.6 / tile, len / tile],
                        c: [0.68, 0.66, 0.64],
                    },
                ];
                bank.mesh("railway", MaterialId::Gravel, PhysicsClass::Visual, chunk)
                    .push_fan(&ballast);
                for rail_off in [-0.7175f32, 0.7175] {
                    let ra = [a[0] + r[0] * rail_off, ya + 0.09, a[1] + r[1] * rail_off];
                    let rb = [b[0] + r[0] * rail_off, yb + 0.09, b[1] + r[1] * rail_off];
                    let quad = [
                        Vertex {
                            p: [ra[0] - r[0] * 0.05, ra[1], ra[2] - r[1] * 0.05],
                            n: [0.0, 1.0, 0.0],
                            uv: [0.0, 0.0],
                            c: [0.55, 0.56, 0.58],
                        },
                        Vertex {
                            p: [ra[0] + r[0] * 0.05, ra[1], ra[2] + r[1] * 0.05],
                            n: [0.0, 1.0, 0.0],
                            uv: [0.1, 0.0],
                            c: [0.55, 0.56, 0.58],
                        },
                        Vertex {
                            p: [rb[0] + r[0] * 0.05, rb[1], rb[2] + r[1] * 0.05],
                            n: [0.0, 1.0, 0.0],
                            uv: [0.1, len],
                            c: [0.55, 0.56, 0.58],
                        },
                        Vertex {
                            p: [rb[0] - r[0] * 0.05, rb[1], rb[2] - r[1] * 0.05],
                            n: [0.0, 1.0, 0.0],
                            uv: [0.0, len],
                            c: [0.55, 0.56, 0.58],
                        },
                    ];
                    bank.mesh("railway", MaterialId::Metal, PhysicsClass::Visual, chunk)
                        .push_fan(&quad);
                }
            }
        }
    }

    /// Passages piétons zébrés sur la spéciale ou les routes secondaires.
    pub fn crossings(&self, pts: &[V2], bank: &mut MeshBank) {
        let pick = |p: V2| -> Option<(Node, &Path, f32)> {
            if let Some(h) = self.relief.main.nearest(p, 10.0)
                && h.gap <= h.node.half + 1.5
            {
                return Some((h.node, &self.relief.main, 0.025));
            }
            for road in &self.relief.roads {
                if road.may_reach(p, 12.0)
                    && let Some(h) = road.nearest(p, 10.0)
                    && h.gap <= h.node.half + 1.5
                {
                    return Some((h.node, road, LIFT + 0.025));
                }
            }
            None
        };
        for &p in pts {
            let Some((node, path, lift)) = pick(p) else { continue };
            let fwd = node.forward;
            let right = [-fwd[1], fwd[0]];
            let chunk = chunk_of(node.pos[0], node.pos[2]);
            let mesh = bank.mesh("crossing", MaterialId::WhitePaint, PhysicsClass::Visual, chunk);
            let span = (node.half - 0.35).max(1.2);
            let stripes = ((span * 2.0) / 0.95).round().max(3.0) as usize;
            for k in 0..stripes {
                let lat = -span + (k as f32 + 0.5) * (span * 2.0 / stripes as f32);
                let y = node.pos[1] + node.drop(&path.section, lat) + lift;
                let c = [node.pos[0] + right[0] * lat, node.pos[2] + right[1] * lat];
                let corner = |s: f32, l: f32| Vertex {
                    p: [c[0] + fwd[0] * s + right[0] * l, y, c[1] + fwd[1] * s + right[1] * l],
                    n: [0.0, 1.0, 0.0],
                    uv: [l, s],
                    c: [0.85, 0.85, 0.82],
                };
                mesh.push_fan(&[
                    corner(-1.4, -0.22),
                    corner(-1.4, 0.22),
                    corner(1.4, 0.22),
                    corner(1.4, -0.22),
                ]);
            }
        }
    }
}

/// Bordure posée au ras de la chaussée, largeur et hauteur du trottoir de village (m).
const CURB_AT: f32 = -0.02;
pub const SIDEWALK: f32 = 1.05;
const CURB: f32 = 0.11;

/// Repères lus par `tarmac.wesl` dans l'alpha des sommets : chaussée bordée (moins la distance
/// à la bordure), bordure, trottoir. Hors village, l'alpha reste dans [0, 1].
const STREET: f32 = 20.0;
const KERB: f32 = 40.0;
const FOOTWAY: f32 = 60.0;
/// Rapport de clarté entre le béton d'une bordure et la texture du bitume.
const KERB_GAIN: f32 = 8.0;

/// Nœuds bordés d'un trottoir, à gauche puis à droite d'une chaussée.
pub struct Sidewalk {
    pub sides: [Vec<bool>; 2],
}

/// Repère la ville : zone résidentielle ou maisons proches, sur un revêtement en dur et
/// hors de l'emprise des autres routes. La spéciale vient en premier.
pub fn towns(
    relief: &Relief,
    residential: &[crate::geom::Polygon],
    buildings: &[&crate::geom::Polygon],
) -> Vec<Sidewalk> {
    let paths: Vec<&Path> = std::iter::once(&relief.main).chain(&relief.roads).collect();
    let dense = |p: V2| {
        let near_house = buildings.iter().any(|b| b.near(p, 9.5) && b.sdf(p) < 9.5)
            || buildings.iter().filter(|b| b.near(p, 16.0) && b.sdf(p) < 16.0).count() >= 2;
        let in_res = residential.iter().any(|r| r.near(p, 2.0) && r.sdf(p) < 2.0)
            && buildings.iter().any(|b| b.near(p, 24.0) && b.sdf(p) < 24.0);
        near_house || in_res
    };
    paths
        .iter()
        .enumerate()
        .map(|(k, path)| {
            let sides = [-1.0f32, 1.0].map(|side| {
                let mut nodes: Vec<bool> = path
                    .nodes
                    .iter()
                    .map(|node| {
                        let p = node.at(&path.section, side * (node.half + CURB_AT + 1.0));
                        let p = [p[0], p[2]];
                        node.surface == SurfaceType::Asphalt
                            && dense(p)
                            && !paths.iter().enumerate().any(|(o, other)| {
                                o != k && other.nearest(p, 14.0).is_some_and(|h| h.outside < 1.2)
                            })
                            && !buildings.iter().any(|b| b.near(p, 0.5) && b.sdf(p) < 0.5)
                    })
                    .collect();
                // Les tronçons trop courts disparaissent.
                let mut start = 0;
                for i in 0..=nodes.len() {
                    if i == nodes.len() || !nodes[i] {
                        if i - start < 5 {
                            nodes[start..i].fill(false);
                        }
                        start = i + 1;
                    }
                }
                nodes
            });
            Sidewalk { sides }
        })
        .collect()
}

/// Rustines : bitume plus sombre et net sur une portion de la largeur.
fn paved_patch(seed: u64, i: usize, column: usize, wear: f32) -> f32 {
    let (block, at) = ((i / 7) as i32, i % 7);
    let r = |k: u64| hash2(seed ^ k, block, 0);
    let start = (r(51) * 4.0) as usize;
    let len = 1 + (r(52) * 3.0) as usize;
    let left = column < 6;
    if r(53) < 0.55 * wear && (start..start + len).contains(&at) && left == (r(54) < 0.5) {
        0.74 + 0.1 * r(55)
    } else {
        1.0
    }
}

/// Traces de roulement légèrement plus claires et variations larges.
fn pavement_tint(across: f32, p: V3, seed: u64) -> V3 {
    let track = (-((across.abs() - 0.5) / 0.16).powi(2)).exp();
    let k = 0.93 + 0.1 * track + 0.1 * fbm(seed ^ 41, p[0] / 25.0, p[2] / 25.0, 0, 3);
    [k, k, k]
}

fn upward(q: &[Vertex; 4]) -> impl Iterator<Item = ([usize; 3], [Vertex; 3])> {
    [[0, 1, 2], [0, 2, 3]]
        .into_iter()
        .map(|t| (t, t.map(|k| q[k])))
        .filter(|(_, v)| cross(sub(v[1].p, v[0].p), sub(v[2].p, v[0].p))[1] > 1e-3)
}

/// Deux triangles orientés vers le haut ; les triangles dégénérés sont écartés.
fn emit(
    bank: &mut MeshBank,
    ground: &mut Vec<GroundTriangle>,
    family: &'static str,
    material: MaterialId,
    surface: SurfaceType,
    q: &[Vertex; 4],
) {
    emit_rgba(bank, ground, family, material, surface, q, &[1.0; 4]);
}

fn emit_rgba(
    bank: &mut MeshBank,
    ground: &mut Vec<GroundTriangle>,
    family: &'static str,
    material: MaterialId,
    surface: SurfaceType,
    q: &[Vertex; 4],
    alphas: &[f32; 4],
) {
    let mid = [(q[0].p[0] + q[2].p[0]) * 0.5, (q[0].p[2] + q[2].p[2]) * 0.5];
    let tris: Vec<([usize; 3], [Vertex; 3])> = upward(q).collect();
    let mesh = bank.mesh(family, material, PhysicsClass::Ground(surface), chunk_of(mid[0], mid[1]));
    if tris.len() == 2 {
        mesh.push_fan_rgba(q, alphas);
    } else {
        for (idx, t) in &tris {
            mesh.push_fan_rgba(t, &idx.map(|k| alphas[k]));
        }
    }
    ground.extend(tris.iter().map(|(_, v)| GroundTriangle {
        p: v.map(|v| v.p),
        n: v.map(|v| v.n),
        surface,
    }));
}

fn emit_painted_quad(
    bank: &mut MeshBank,
    family: &'static str,
    ps: [V3; 4],
    color: V3,
    tile: f32,
) {
    let mut quad = ps;
    let raw_n = cross(sub(quad[1], quad[0]), sub(quad[2], quad[0]));
    if raw_n[1] < 0.0 {
        quad.reverse();
    }
    let n = cross(sub(quad[1], quad[0]), sub(quad[2], quad[0]));
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if len < 1e-4 {
        return;
    }
    let normal = [n[0] / len, n[1] / len, n[2] / len];
    let mid = [(quad[0][0] + quad[2][0]) * 0.5, (quad[0][2] + quad[2][2]) * 0.5];
    let mesh = bank.mesh(family, MaterialId::WhitePaint, PhysicsClass::Visual, chunk_of(mid[0], mid[1]));
    let verts = quad.map(|p| Vertex { p, n: normal, uv: [p[0] / tile, p[2] / tile], c: color });
    mesh.push_fan(&verts);
}

/// Cases achevées, en coordonnées locales.
pub fn finish(verges: Verges) -> impl Iterator<Item = GroundPatch> {
    verges.into_inner().into_iter().map(|((cx, cz), mut patch)| {
        let low = patch.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min).floor();
        patch.origin = [(cx as f32 + 0.5) * CHUNK_SIZE, low, (cz as f32 + 0.5) * CHUNK_SIZE];
        for p in &mut patch.positions {
            *p = sub(*p, patch.origin);
        }
        patch
    })
}
