//! Le bloc de pierre du décor : un seul modèle scanné, de l'éboulis à la falaise.
//!
//! Chaque pierre en est une instance tournée sur l'une de ses vingt-quatre assises et étirée
//! sur trois axes ([`lay`]). Le moteur y projette la roche à l'échelle du monde (`rock.wesl`) :
//! rien ne s'étire, et deux blocs qui se touchent se lisent comme une même masse.
//!
//! Origine et allègement : `examples/bake_rock.rs` (`namaqualand_boulder_03`, Poly Haven, CC0).

use crate::banks::Set;
use crate::flora::Placement;
use crate::geom::{V2, V3, add, normalize, scale};
use crate::models::{Model, embedded, model};

/// Demi-côtés du bloc, centré sur l'origine, à l'échelle 1 (rayon horizontal d'un mètre).
pub const HALF: V3 = [0.820, 0.473, 0.705];
/// Bloc, avec collision.
pub const ROCK: &str = "rock";
/// Le même en pierre : seulement ses niveaux les plus légers, sans collision.
pub const STONE: &str = "stone";

pub fn library() -> [Model; 2] {
    let level = |k: usize| {
        embedded(match k {
            0 => include_bytes!("../assets/models/rock_0.glb").as_slice(),
            1 => include_bytes!("../assets/models/rock_1.glb"),
            2 => include_bytes!("../assets/models/rock_2.glb"),
            _ => include_bytes!("../assets/models/rock_3.glb"),
        })
    };
    let near = vec![(26.0, level(0)), (75.0, level(1)), (450.0, level(2))];
    let small = vec![(20.0, level(2)), (80.0, level(3))];
    [model(ROCK, near, Some((0.75, 0.6)), 0.0), model(STONE, small, None, 0.0)]
}

/// Bloc centré en `at`, de côtés `size` le long des axes orthonormés directs `frame`.
/// `turn` (0 à 23) choisit l'assise : autant de faces différentes pour un même modèle.
pub fn lay(name: &'static str, at: V3, frame: [V3; 3], size: V3, turn: u32) -> Set {
    // Axe du repère que suit chaque axe du modèle, et son sens.
    let axes: [usize; 3] = std::array::from_fn(|k| {
        let shift = turn as usize % 3;
        if (turn / 3).is_multiple_of(2) { (k + shift) % 3 } else { (3 + shift - k) % 3 }
    });
    let (a, b) = ((turn / 6).is_multiple_of(2), (turn / 12).is_multiple_of(2));
    let odd = turn / 3 % 2 == 1;
    let signs = [a, b, (a == b) != odd].map(|s| if s { 1.0f32 } else { -1.0 });
    // Colonnes de la rotation.
    let m: [V3; 3] = std::array::from_fn(|k| scale(frame[axes[k]], signs[k]));
    let sides: V3 = std::array::from_fn(|k| 0.5 * size[axes[k]] / HALF[k]);
    let whole = sides[0].max(sides[1]).max(sides[2]);
    // Décomposition X, Z puis cap, dans l'ordre d'[`crate::Instance`].
    let tilt = [m[1][2].atan2(m[1][1]), (-m[1][0]).clamp(-1.0, 1.0).asin()];
    let yaw = m[2][0].atan2(m[0][0]);
    let item = Placement { model: name, pos: at, yaw, scale: whole };
    Set { item, tilt, stretch: Some(sides.map(|s| s / whole)) }
}

/// Point du modèle, ou normale, tel que le moteur pose l'instance `s`.
fn posed(s: &Set, p: V3, point: bool) -> V3 {
    let stretch = s.stretch.unwrap_or([1.0; 3]);
    let ([a, b], c, size) = (s.tilt, s.item.yaw, s.item.scale);
    // Une normale s'étire à l'inverse de la surface.
    let p: V3 =
        std::array::from_fn(|k| if point { p[k] * stretch[k] * size } else { p[k] / stretch[k] });
    let p = [c.cos() * p[0] + c.sin() * p[2], p[1], c.cos() * p[2] - c.sin() * p[0]];
    let p = [b.cos() * p[0] - b.sin() * p[1], b.sin() * p[0] + b.cos() * p[1], p[2]];
    let p = [p[0], a.cos() * p[1] - a.sin() * p[2], a.sin() * p[1] + a.cos() * p[2]];
    if point { add(s.item.pos, p) } else { normalize(p) }
}

/// Un replat du bloc `s`, où une touffe tient ; `draw` (0 à 1) choisit lequel.
pub fn ledge(s: &Set, draw: f32) -> Option<V3> {
    static FORM: std::sync::OnceLock<crate::MeshData> = std::sync::OnceLock::new();
    let form = FORM.get_or_init(|| {
        let bytes = include_bytes!("../assets/models/rock_1.glb");
        embedded(bytes).swap_remove(0).1
    });
    let flat: Vec<V3> = (form.positions.iter().zip(&form.normals))
        .filter(|(_, n)| posed(s, **n, false)[1] > 0.80)
        .map(|(p, _)| posed(s, *p, true))
        .collect();
    flat.get((draw * flat.len() as f32) as usize).copied()
}

/// Repère direct dont le deuxième axe est `up` (unitaire) et le troisième au plus près de `out`.
pub fn frame(up: V3, out: V3) -> [V3; 3] {
    use crate::geom::cross;
    let along = normalize(cross(up, out));
    [along, up, cross(along, up)]
}

/// Direction horizontale du cap `a`.
pub fn heading(a: f32) -> V3 {
    let [x, z]: V2 = [a.sin(), a.cos()];
    [x, 0.0, z]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{cross, dot, sub};

    #[test]
    fn half_extents_match_the_model() {
        for m in library() {
            for lod in &m.archetype.lods {
                for k in 0..3 {
                    let points = lod.parts.iter().flat_map(|p| &p.1.positions);
                    let far = points.map(|p| p[k].abs()).fold(0.0, f32::max);
                    assert!((far - HALF[k]).abs() < 0.03, "{} axe {k} : {far}", m.archetype.name);
                }
            }
        }
    }

    /// Rejoue la pose du moteur et retrouve la boîte demandée, pour chaque assise.
    #[test]
    fn every_seat_fills_the_asked_box() {
        let up = normalize([0.3, 0.9, -0.2]);
        let frame = frame(up, normalize([0.8, 0.1, 0.5]));
        assert!(dot(cross(frame[0], frame[1]), frame[2]) > 0.999);
        let (at, size) = ([3.0, 1.0, -2.0], [4.0, 2.0, 1.5]);
        let mut seen = std::collections::HashSet::new();
        for turn in 0..24 {
            let s = lay(ROCK, at, frame, size, turn);
            let pose = |p: V3| posed(&s, p, true);
            // Le coin du modèle tombe sur un coin de la boîte.
            let d = sub(pose(HALF), at);
            let key: V3 = std::array::from_fn(|k| dot(d, frame[k]) / (0.5 * size[k]));
            assert!(key.iter().all(|v| (v.abs() - 1.0).abs() < 1e-3), "{turn} : {key:?}");
            let tip = sub(pose([HALF[0], 0.0, 0.0]), at);
            let tip: V3 = std::array::from_fn(|k| dot(tip, frame[k]) / size[k]);
            let mark =
                [key, tip].concat().iter().map(|v| (v * 4.0).round() as i32).collect::<Vec<_>>();
            assert!(seen.insert(mark), "assise {turn} en double");
        }
    }
}
