//! Haies par modules de 2 m qui s'enchaînent : un volume plein couvert de feuillage serré,
//! d'où sortent de petits rameaux. Haie de jardin taillée au cordeau, ou haie de bocage, large
//! et bombée.

use crate::foliage::{BEECH, BIRCH, LOBED, Tile};
use crate::geom::{V2, V3, Vertex, add, dist2, lerp, normalize, scale, smoothstep};
use crate::models::Parts;
use crate::noise::Rng;
use crate::{MaterialId, MeshData};

/// Demi-longueur d'un module ; il mord un peu sur le suivant.
const HALF: f32 = 1.03;

/// Section : points de l'extérieur (`+z`) vers l'intérieur, en passant par le dessus.
type Section = Vec<V2>;

fn trimmed_section() -> Section {
    vec![
        [0.33, -0.22],
        [0.37, 0.42],
        [0.36, 1.20],
        [0.29, 1.32],
        [-0.29, 1.32],
        [-0.36, 1.20],
        [-0.37, 0.42],
        [-0.33, -0.22],
    ]
}

/// Haie champêtre de demi-largeur `w` et de hauteur `h`, un peu dissymétrique.
fn wild_section(w: f32, h: f32, lean: f32) -> Section {
    [
        [0.72, -0.25 / h],
        [0.98, 0.22],
        [1.06, 0.50],
        [0.86, 0.80],
        [0.34, 0.98],
        [-0.34, 0.98],
        [-0.86, 0.80],
        [-1.06, 0.50],
        [-0.98, 0.22],
        [-0.72, -0.25 / h],
    ]
    .map(|[z, y]| [z * w + lean * y.max(0.0), y * h])
    .to_vec()
}

/// Volume tendu entre des sections réparties sur la longueur, bouts fermés. La texture garde la
/// même échelle partout.
fn body(sections: &[Section], light: f32) -> MeshData {
    let mut mesh = MeshData::default();
    let n = sections.len() - 1;
    let shade = |y: f32| [light * lerp(0.42, 1.0, smoothstep(-0.1, 1.0, y)); 3];
    let x = |k: usize| lerp(-HALF, HALF, k as f32 / n as f32);
    // Longueur développée de la première section : elle vaut pour toutes, à peu de chose près.
    let mut along = vec![0.0];
    for w in sections[0].windows(2) {
        along.push(along[along.len() - 1] + dist2(w[0], w[1]));
    }
    let normal = |s: &Section, j: usize| {
        let (a, b) = (s[j.saturating_sub(1)], s[(j + 1).min(s.len() - 1)]);
        normalize([0.0, a[0] - b[0], b[1] - a[1]])
    };
    let at = |k: usize, j: usize| {
        let (s, p) = (&sections[k], sections[k][j]);
        Vertex { p: [x(k), p[1], p[0]], n: normal(s, j), uv: [x(k), along[j]], c: shade(p[1]) }
    };
    for k in 0..n {
        for j in 0..sections[0].len() - 1 {
            mesh.push_fan(&[at(k, j), at(k + 1, j), at(k + 1, j + 1), at(k, j + 1)]);
        }
    }
    for (k, side) in [(0, -1.0f32), (n, 1.0)] {
        let mut cap: Vec<Vertex> = sections[k]
            .iter()
            .map(|p| Vertex {
                p: [x(k), p[1], p[0]],
                n: [side, 0.0, 0.0],
                uv: [p[0], p[1]],
                c: shade(p[1]),
            })
            .collect();
        if side > 0.0 {
            cap.reverse();
        }
        mesh.push_fan(&cap);
    }
    mesh
}

struct Twigs {
    count: usize,
    size: V2,
    /// Écart à la surface : 0 plaqué, 1 dressé.
    lift: f32,
    tiles: &'static [Tile],
    tint: V3,
}

/// Rameaux semés sur le volume, à peu près couchés sur sa surface.
fn twigs(rng: &mut Rng, sections: &[Section], t: &Twigs) -> MeshData {
    let mut leaf = MeshData::default();
    let n = sections.len() - 1;
    for i in 0..t.count {
        let u = (i as f32 + rng.unit()) / t.count as f32;
        let s = &sections[((u * n as f32) as usize).min(n)];
        // Point au hasard du pourtour, tiré selon la longueur.
        let total: f32 = s.windows(2).map(|w| dist2(w[0], w[1])).sum();
        let mut left = rng.range(0.04, 0.96) * total;
        let mut j = 0;
        while j + 2 < s.len() && left > dist2(s[j], s[j + 1]) {
            left -= dist2(s[j], s[j + 1]);
            j += 1;
        }
        let (a, b) = (s[j], s[j + 1]);
        let f = (left / dist2(a, b).max(1e-3)).min(1.0);
        let (z, y) = (lerp(a[0], b[0], f), lerp(a[1], b[1], f));
        if y < 0.05 {
            continue;
        }
        let out = normalize([0.0, a[0] - b[0], b[1] - a[1]]);
        let climb = normalize([0.0, out[2].abs() + 0.05, -out[1] * out[2].signum()]);
        let turn = rng.range(-1.3, 1.3);
        let up = normalize(add(
            add(scale([1.0, 0.0, 0.0], turn.sin()), scale(climb, turn.cos())),
            scale(out, t.lift * rng.range(0.4, 1.5)),
        ));
        let right = normalize(crate::geom::cross(up, out));
        let size = rng.range(t.size[0], t.size[1]);
        let center = add([lerp(-HALF, HALF, u), y, z], scale(out, 0.03));
        let base = add(center, scale(up, -0.45 * size));
        let light = rng.range(0.78, 1.22) * lerp(0.5, 1.0, smoothstep(0.0, 0.9, y));
        let warm = rng.range(-0.08, 0.10);
        let c = [t.tint[0] * light * (1.0 + warm), t.tint[1] * light, t.tint[2] * light];
        let normal = normalize(add(out, [0.0, 0.35, 0.0]));
        let tile = t.tiles[i % t.tiles.len()];
        let v = |s: f32, h: f32, k: f32| Vertex {
            p: add(base, add(scale(right, (s - 0.5) * size), scale(up, h * size))),
            n: normal,
            uv: tile.uv(s, h),
            c: scale(c, k),
        };
        leaf.push_fan(&[v(0.0, 0.0, 0.72), v(1.0, 0.0, 0.72), v(1.0, 1.0, 1.1), v(0.0, 1.0, 1.1)]);
    }
    leaf
}

fn join(body: MeshData, leaf: MeshData) -> Parts {
    let mut out = vec![(MaterialId::Hedge, body)];
    if !leaf.indices.is_empty() {
        out.push((MaterialId::Leaves, leaf));
    }
    out
}

/// Haie de jardin fraîchement taillée : feuillage sombre et dense (laurier/charme).
pub fn trimmed(seed: u64, count: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let sections = [trimmed_section(), trimmed_section()];
    let sprigs = Twigs {
        count,
        size: [0.13, 0.22],
        lift: 0.12,
        tiles: &[BEECH, LOBED],
        tint: [0.30, 0.37, 0.22],
    };
    let leaf = twigs(&mut rng, &sections, &sprigs);
    join(body(&sections, 0.72), leaf)
}

/// Haie de bocage : bombée, irrégulière, hauteur champêtre (~1,0 à 1,35 m) ; les bouts ont
/// tous la même coupe.
pub fn wild(seed: u64, slices: usize, count: usize) -> Parts {
    let mut rng = Rng::new(seed);
    let end = wild_section(0.50, 1.12, 0.0);
    let mut inner = Vec::new();
    for _ in 0..5 {
        inner.push(wild_section(
            rng.range(0.44, 0.64),
            rng.range(0.96, 1.36),
            rng.range(-0.10, 0.10),
        ));
    }
    if count == 0 {
        // De loin, les bosses de chaque module se liraient comme des créneaux.
        inner.fill(wild_section(0.53, 1.19, 0.0));
    }
    let mut sections = vec![end.clone()];
    sections
        .extend((1..slices).map(|k| inner[(k - 1) * inner.len() / (slices - 1).max(1)].clone()));
    sections.push(end);
    let sprigs = Twigs {
        count,
        size: if count > 60 { [0.26, 0.46] } else { [0.42, 0.70] },
        lift: 0.44,
        tiles: &[BEECH, LOBED, BIRCH, BEECH],
        tint: [1.0, 1.16, 0.76],
    };
    let leaf = twigs(&mut rng, &sections, &sprigs);
    // Sous les rameaux, le cœur reste dans l'ombre ; sans eux, il porte seul la lumière.
    join(body(&sections, if count > 60 { 0.72 } else { 0.9 }), leaf)
}
