// Boue et poussière par zones : bas de caisse, passages de roue et arrière plus sales,
// rugosité mate sans reflet de vernis.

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
    // Position le long de la voiture : négative vers l'avant, positive vers le hayon.
    let z = in.uv.x * 4.2 - 2.1;
    let side = 1.0 - step(0.5, in.uv.y);
    let y = (1.0 - 2.0 * in.uv.y) * 1.4 - 0.35;
    let low = mix(0.35, 1.0 - smoothstep(-0.10, 0.48, y), side);

    let front = params.levels.x * (1.0 - smoothstep(-1.55, -0.70, z));
    let rear = params.levels.y * smoothstep(0.30, 1.15, z) * mix(0.55, 1.0, low);
    let flank = params.levels.z * low;
    let tail = params.levels.w * smoothstep(1.42, 1.92, z);
    let level = max(max(front, rear), max(flank, tail));

    // La texture `mud_image` porte les gerbes organiques ; le niveau étend puis épaissit la croûte.
    let splash = pbr.material.base_color.a;
    // Loin du bas de caisse, un simple voile : la livrée reste lisible en fin de spéciale.
    let crust = clamp(splash * (0.35 + 1.25 * level) + 0.65 * max(level - 0.55, 0.0), 0.0, 0.96);
    let cover = min(crust, mix(0.16, 0.90, low * low) + 0.45 * smoothstep(0.45, 0.80, splash));
    let alpha = cover * smoothstep(0.0, 0.22, level);

    // Teinte terreuse naturelle (plus sombre en bas de caisse, plus sèche en montant).
    let darken = mix(0.95, 0.58, low * smoothstep(0.2, 0.85, alpha));
    pbr.material.base_color = vec4(pbr.material.base_color.rgb * darken, alpha);
    pbr.material.perceptual_roughness = mix(0.75, 0.97, alpha);
    pbr.material.reflectance = vec3(0.05);
    pbr.material.metallic = 0.0;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
