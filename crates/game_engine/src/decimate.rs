//! Allège le terrain lointain : garde la forme à quelques centimètres près, pas les mailles.
//!
//! Le sol est maillé au mètre le long de toute la spéciale. À trois cents mètres, ces triangles
//! sont plus petits qu'un pixel et la carte graphique ombre quatre pixels pour en garder un. Ici
//! un sommet disparaît dans son voisin tant que la surface, les sols et la teinte restent à
//! moins de `tolerance`. Les sommets du bord ne bougent jamais : deux cases voisines se joignent
//! au même endroit quel que soit leur niveau.

use world_gen::GroundPatch;

/// Écart équivalent (m) d'une part de sol, d'une teinte ou d'une normale tout à fait fausse.
const SOIL: f32 = 0.45;
const TILT: f32 = 0.55;
/// Passes au plus ; chacune retire des sommets sans voisin commun.
const PASSES: usize = 14;
/// Aire minimale d'un triangle rapportée au carré de son plus long côté.
const SLIVER: f32 = 0.035;

/// Version allégée, ou `None` s'il n'y a pas grand-chose à gagner.
pub fn decimate(patch: &GroundPatch, tolerance: f32) -> Option<GroundPatch> {
    let n = patch.positions.len();
    let mut tris: Vec<[u32; 3]> =
        patch.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let before = tris.len();
    let fixed = border(&tris, n);
    // Écart déjà consenti autour de chaque sommet : les retraits successifs s'additionnent.
    let mut debt = vec![0.0f32; n];
    for _ in 0..PASSES {
        let count = tris.len();
        pass(patch, &mut tris, &fixed, &mut debt, tolerance);
        if tris.len() * 50 > count * 49 {
            break;
        }
    }
    (tris.len() * 10 < before * 7).then(|| gather(patch, &tris))
}

/// Sommets d'une arête que ne partage aucun autre triangle.
fn border(tris: &[[u32; 3]], n: usize) -> Vec<bool> {
    let mut edges: Vec<(u32, u32)> = tris
        .iter()
        .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect();
    edges.sort_unstable();
    let mut fixed = vec![false; n];
    for same in edges.chunk_by(|a, b| a == b) {
        if same.len() != 2 {
            fixed[same[0].0 as usize] = true;
            fixed[same[0].1 as usize] = true;
        }
    }
    fixed
}

/// Double de l'aire signée, vue du dessus.
fn area(p: [[f32; 3]; 3]) -> f32 {
    (p[1][0] - p[0][0]) * (p[2][2] - p[0][2]) - (p[1][2] - p[0][2]) * (p[2][0] - p[0][0])
}

fn pass(
    patch: &GroundPatch,
    tris: &mut Vec<[u32; 3]>,
    fixed: &[bool],
    debt: &mut [f32],
    tolerance: f32,
) {
    let n = fixed.len();
    // Triangles autour de chaque sommet, à la suite dans une seule liste.
    let mut first = vec![0u32; n + 1];
    tris.iter().flatten().for_each(|v| first[*v as usize + 1] += 1);
    for k in 0..n {
        first[k + 1] += first[k];
    }
    let mut next = first.clone();
    let mut around = vec![0u32; tris.len() * 3];
    for (k, t) in tris.iter().enumerate() {
        for v in t {
            around[next[*v as usize] as usize] = k as u32;
            next[*v as usize] += 1;
        }
    }
    let at = |v: u32| patch.positions[v as usize];
    let corners = |t: [u32; 3]| t.map(at);
    let mut busy = vec![false; n];
    for v in 0..n as u32 {
        let ring = &around[first[v as usize] as usize..first[v as usize + 1] as usize];
        if fixed[v as usize] || busy[v as usize] || ring.is_empty() {
            continue;
        }
        let mut best: Option<(u32, f32)> = None;
        let near = ring.iter().flat_map(|k| tris[*k as usize]).filter(|u| *u != v);
        for u in near {
            let mut error = f32::MAX;
            let sound = ring.iter().all(|k| {
                let old = tris[*k as usize];
                if old.contains(&u) {
                    return true;
                }
                let new = old.map(|w| if w == v { u } else { w });
                let (p, sign) = (corners(new), area(corners(old)).signum());
                let twice = area(p) * sign;
                let side = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).powi(2) + (a[2] - b[2]).powi(2);
                let long = side(p[0], p[1]).max(side(p[1], p[2])).max(side(p[2], p[0]));
                if twice < SLIVER * long {
                    return false;
                }
                let w = weights(p, at(v), twice * sign);
                if w.iter().all(|w| *w >= -1e-3) {
                    error = error.min(drift(patch, v, new, w));
                }
                true
            });
            if sound && best.is_none_or(|(_, e)| error < e) {
                best = Some((u, error));
            }
        }
        let Some((u, error)) = best else { continue };
        let total = error + debt[v as usize];
        if total > tolerance {
            continue;
        }
        for k in ring {
            for w in &mut tris[*k as usize] {
                busy[*w as usize] = true;
                debt[*w as usize] = debt[*w as usize].max(total);
                if *w == v {
                    *w = u;
                }
            }
        }
        busy[u as usize] = true;
    }
    tris.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
}

/// Coordonnées barycentriques vues du dessus.
fn weights(p: [[f32; 3]; 3], at: [f32; 3], twice: f32) -> [f32; 3] {
    let a = area([at, p[1], p[2]]) / twice;
    let b = area([p[0], at, p[2]]) / twice;
    [a, b, 1.0 - a - b]
}

/// Écart entre le sommet retiré et la surface qui le remplace, en mètres équivalents.
fn drift(patch: &GroundPatch, v: u32, tri: [u32; 3], w: [f32; 3]) -> f32 {
    fn off<const N: usize>(from: &[[f32; N]], v: u32, tri: [u32; 3], w: [f32; 3]) -> [f32; N] {
        std::array::from_fn(|a| {
            let mixed: f32 = (0..3).map(|k| from[tri[k] as usize][a] * w[k]).sum();
            (mixed - from[v as usize][a]).abs()
        })
    }
    let worst = |e: &[f32]| e.iter().copied().fold(0.0, f32::max);
    let height = off(&patch.positions, v, tri, w)[1];
    let soil = worst(&off(&patch.weights, v, tri, w)).max(worst(&off(&patch.tints, v, tri, w)));
    height.max(SOIL * soil).max(TILT * worst(&off(&patch.normals, v, tri, w)))
}

/// Ne garde que les sommets encore utilisés.
fn gather(patch: &GroundPatch, tris: &[[u32; 3]]) -> GroundPatch {
    let mut out = GroundPatch { origin: patch.origin, ..Default::default() };
    let mut rank = vec![u32::MAX; patch.positions.len()];
    for v in tris.iter().flatten() {
        let k = *v as usize;
        if rank[k] == u32::MAX {
            rank[k] = out.positions.len() as u32;
            out.positions.push(patch.positions[k]);
            out.normals.push(patch.normals[k]);
            out.tints.push(patch.tints[k]);
            out.weights.push(patch.weights[k]);
        }
        out.indices.push(rank[k]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: u32 = 64;

    fn field(height: impl Fn(f32, f32) -> f32) -> GroundPatch {
        let mut out = GroundPatch::default();
        for j in 0..=N {
            for i in 0..=N {
                let (x, z) = (i as f32, j as f32);
                out.positions.push([x, height(x, z), z]);
                out.normals.push([0.0, 1.0, 0.0]);
                out.tints.push([1.0; 4]);
                out.weights.push([0.0; 4]);
                if i < N && j < N {
                    let a = j * (N + 1) + i;
                    let (b, c, d) = (a + 1, a + N + 2, a + N + 1);
                    out.indices.extend([a, d, c, a, c, b]);
                }
            }
        }
        out
    }

    #[test]
    fn far_ground_keeps_its_shape_and_its_edges() {
        let height = |x: f32, z: f32| 3.0 * (x / 17.0).sin() + 2.0 * (z / 23.0).cos();
        let full = field(height);
        let light = decimate(&full, 0.15).expect("doit s'alléger");
        assert!(light.indices.len() * 4 < full.indices.len(), "{}", light.indices.len() / 3);
        // Le pourtour est intact : aucune fente entre deux cases.
        let rim = |p: &[f32; 3]| p[0] == 0.0 || p[2] == 0.0 || p[0] == N as f32 || p[2] == N as f32;
        assert_eq!(light.positions.iter().filter(|p| rim(p)).count(), 4 * N as usize);
        // Même étendue, sans trou ni triangle retourné, et chaque point reste à sa hauteur.
        let mut covered = 0.0;
        for t in light.indices.chunks_exact(3) {
            let p = [t[0], t[1], t[2]].map(|k| light.positions[k as usize]);
            assert!(area(p) < 0.0);
            covered -= 0.5 * area(p);
            let mid = |a: usize| (p[0][a] + p[1][a] + p[2][a]) / 3.0;
            assert!((mid(1) - height(mid(0), mid(2))).abs() < 0.3);
        }
        assert!((covered - (N * N) as f32).abs() < 0.5, "{covered}");
    }

    #[test]
    fn a_soil_boundary_is_not_erased() {
        let mut full = field(|_, _| 0.0);
        for (w, p) in full.weights.iter_mut().zip(&full.positions) {
            w[2] = f32::from(p[0] > 30.0);
        }
        let light = decimate(&full, 0.15).expect("doit s'alléger");
        let of = |rock: bool| {
            light.positions.iter().zip(&light.weights).filter(move |(_, w)| (w[2] > 0.5) == rock)
        };
        assert!(of(false).all(|(p, _)| p[0] <= 30.0) && of(true).all(|(p, _)| p[0] >= 31.0));
        assert!(of(false).any(|(p, _)| p[0] == 30.0 && p[2] > 0.0 && p[2] < N as f32));
    }
}
