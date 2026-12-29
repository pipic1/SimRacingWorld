//! Rubans routiers : chaussée, lignes de rive, accotements, fossés et jupes.

use crate::geom::{MeshBank, V2, V3, Vertex, chunk_of, cross, smoothstep, sub};
use crate::ground::GroundTriangle;
use crate::noise::{fbm, hash2};
use crate::path::{Node, Path};
use crate::relief::{Buffers, Relief};
use crate::{MaterialId, PhysicsClass};
use track_core::{ShoulderKind, SurfaceType};

/// Débord et chute de la jupe qui plonge sous le terrain.
const SKIRT: [f32; 2] = [0.45, 0.6];
/// Soulèvement des routes secondaires au-dessus du terrain.
pub const LIFT: f32 = 0.05;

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
fn grid(path: &Path, cols: &[Column]) -> Vec<Vec<V3>> {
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

pub struct Paving<'a> {
    pub relief: &'a Relief<'a>,
    pub shoulder: ShoulderKind,
    pub tint: &'a dyn Fn(V2) -> V3,
}

impl Paving<'_> {
    /// Spéciale : chaussée, marquage, accotements.
    pub fn main(&self, bank: &mut MeshBank, ground: &mut Vec<GroundTriangle>) {
        let path = &self.relief.main;
        let (cols, bands) = columns(path, true);
        let rows = grid(path, &cols);
        let wear = self.relief.project.biome.road_wear;
        let seed = self.relief.project.seed;
        for i in 0..path.segments() {
            let j = path.next(i);
            let (a, b) = (&path.nodes[i], &path.nodes[j]);
            let step = (b.pos[0] - a.pos[0]).hypot(b.pos[2] - a.pos[2]);
            for (c, band) in bands.iter().enumerate() {
                let side = if c < bands.len() / 2 { 0 } else { 1 };
                let gone = 0.25 + 0.75 * wear;
                let worn = fbm(seed ^ (31 + side), i as f32 / 9.0, 0.5, 0, 2) * 0.5 + 0.5;
                let painted = *band == Band::Line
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
                let vertex = |node: &Node, p: V3, k: usize, v: f32| {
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
                    Vertex { p, n: node.normal(&path.section, l), uv, c }
                };
                // L'abscisse du nœud suivant est recalculée : continue au bouclage.
                let quad = [
                    vertex(a, rows[i][c], c, a.dist),
                    vertex(a, rows[i][c + 1], c + 1, a.dist),
                    vertex(b, rows[j][c + 1], c + 1, a.dist + step),
                    vertex(b, rows[j][c], c, a.dist + step),
                ];
                let family = if paved { "road" } else { "shoulder" };
                emit(bank, ground, family, material, surface, &quad);
            }
        }
        self.caps(path, &cols, &rows, bank, ground);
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
        let mut rows = grid(path, &cols);
        let mut buf = Buffers::default();
        for (row, _) in rows.iter_mut().zip(&path.nodes) {
            for p in row {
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
                        [0.92, 0.91, 0.9]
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
                emit(bank, ground, "side", material, a.surface, &quad);
            }
        }
    }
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

/// Deux triangles orientés vers le haut ; les triangles dégénérés sont écartés.
fn emit(
    bank: &mut MeshBank,
    ground: &mut Vec<GroundTriangle>,
    family: &'static str,
    material: MaterialId,
    surface: SurfaceType,
    q: &[Vertex; 4],
) {
    let mid = [(q[0].p[0] + q[2].p[0]) * 0.5, (q[0].p[2] + q[2].p[2]) * 0.5];
    let tris: Vec<[Vertex; 3]> = [[0, 1, 2], [0, 2, 3]]
        .into_iter()
        .map(|t| t.map(|k| q[k]))
        .filter(|v| cross(sub(v[1].p, v[0].p), sub(v[2].p, v[0].p))[1] > 1e-3)
        .collect();
    let mesh = bank.mesh(family, material, PhysicsClass::Ground(surface), chunk_of(mid[0], mid[1]));
    if tris.len() == 2 {
        mesh.push_fan(q);
    } else {
        tris.iter().for_each(|t| mesh.push_fan(t));
    }
    ground.extend(tris.iter().map(|v| GroundTriangle {
        p: v.map(|v| v.p),
        n: v.map(|v| v.n),
        surface,
    }));
}
