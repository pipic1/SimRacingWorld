//! Passage d'un niveau de détail à l'autre : une trame qui change à chaque image.
//!
//! Bevy éteint un pixel sur deux selon une trame fixe de 4 × 4 : le TAA, qui moyenne des images
//! successives, n'a rien à moyenner et les arbres se couvrent de points. Ici la trame tourne sur
//! les huit images de sa gigue, et la moyenne devient un vrai fondu.
//!
//! L'image en cours se lit dans la gigue même de la projection : la passe de profondeur et celle
//! de couleur tombent d'accord, et les caméras sans TAA (reflets, rétroviseur, qualité basse)
//! gardent leur trame fixe, qui ne scintille pas.

pub const TARGET: &str = "render/pbr_functions.wesl";

const THRESHOLD: &str =
    "    let threshold = i32((DITHER_THRESHOLD_MAP[coords.y] >> (coords.x * 8)) & 0xff);\n";
const DITHER: &str = "@if(VISIBILITY_RANGE_DITHER)\nfn visibility_range_dither(";

/// Les abscisses de la gigue de Bevy vont par huitièmes de pixel ; deux images la partagent, que
/// leur ordonnée distingue. Sans gigue, le rang est nul.
const TURN: &str = "@if(VISIBILITY_RANGE_DITHER)
fn fade_turn() -> i32 {
    let jitter = view_bindings::view.clip_from_view[2].xy * view_bindings::view.viewport.zw * 0.5;
    let eighths = i32(round(jitter.x * 8.0));
    return select((eighths + 8) % 8, 4, eighths == 0 && abs(jitter.y) > 0.1);
}

";

/// Shader complété, ou `None` si une mise à jour de Bevy a déplacé le code visé.
pub fn animated(source: &str) -> Option<String> {
    let source = source.replace("\r\n", "\n");
    let ready = source.contains("fn fade_turn(");
    if ready || source.matches(THRESHOLD).count() != 1 || source.matches(DITHER).count() != 1 {
        return None;
    }
    let turned = THRESHOLD
        .replace("let threshold = ", "let threshold = (")
        .replace(";\n", " + 2 * fade_turn()) % 16;\n");
    Some(source.replacen(THRESHOLD, &turned, 1).replacen(DITHER, &format!("{TURN}{DITHER}"), 1))
}

#[cfg(test)]
mod tests {
    /// Chaque image du cycle a son rang, et la trame d'un pixel couvre tous les niveaux.
    #[test]
    fn every_jittered_frame_turns_the_pattern() {
        // Suite de `prepare_taa_jitter`.
        let jitter = [
            [0.0, 0.0],
            [0.0, -0.166],
            [-0.25, 0.166],
            [0.25, -0.388],
            [-0.375, -0.055],
            [0.125, 0.277],
            [-0.125, -0.277],
            [0.375, 0.055],
        ];
        let turn = |[x, y]: [f32; 2]| {
            let step = (x * 8.0).round() as i32;
            if step == 0 && y.abs() > 0.1 { 4 } else { (step + 8) % 8 }
        };
        let mut ranks = jitter.map(turn);
        ranks.sort_unstable();
        assert_eq!(ranks, [0, 1, 2, 3, 4, 5, 6, 7]);
    }
}
