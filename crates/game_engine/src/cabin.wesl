// Habitacle : la lumière du ciel qui y entre est gravée dans l'alpha des sommets.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct CabinParams {
    // Part de lumière qui reste sous les arbres.
    light: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: CabinParams;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let open = pbr.material.base_color.a * params.light.x;
    pbr.material.base_color.a = 1.0;
    // Le jour tombe des vitres : le dessous des tubes et des casquettes reste sombre.
    let relief = 0.42 + 0.73 * smoothstep(-0.9, 0.9, pbr.N.y);
    pbr.diffuse_occlusion *= open * relief;
    pbr.specular_occlusion *= clamp(0.45 * open * relief, 0.0, 1.0);
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
