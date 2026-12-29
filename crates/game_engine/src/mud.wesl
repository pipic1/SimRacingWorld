// Boue par zones. Le dépliage de la caisse donne la position : `u` suit l'axe de la
// voiture ; la moitié haute de l'image est le flanc, la moitié basse le dessus.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct MudParams {
    levels: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: MudParams;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    // Position le long de la voiture : négative vers l'avant.
    let z = in.uv.x * 4.2 - 2.1;
    let side = 1.0 - step(0.5, in.uv.y);
    let y = (1.0 - 2.0 * in.uv.y) * 1.4 - 0.35;
    let low = mix(0.45, 1.0 - smoothstep(-0.05, 0.55, y), side);

    let front = params.levels.x * (1.0 - smoothstep(-1.5, -0.7, z));
    let rear = params.levels.y * smoothstep(0.3, 1.1, z) * mix(0.6, 1.0, low);
    let flank = params.levels.z * low;
    let tail = params.levels.w * smoothstep(1.45, 1.9, z);
    let level = max(max(front, rear), max(flank, tail));

    // La texture donne le motif des gerbes ; le niveau l'étend puis le couvre.
    let splash = pbr.material.base_color.a;
    let cover = clamp(splash * (0.35 + 1.25 * level) + 0.7 * max(level - 0.55, 0.0), 0.0, 0.97);
    let alpha = cover * smoothstep(0.0, 0.2, level);
    pbr.material.base_color.a = alpha;
    pbr.material.perceptual_roughness = mix(0.55, 0.92, alpha);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
