// Poussière : éclairée comme le décor, fondue là où elle rencontre une surface.

import bevy_pbr::{
    render::{
        forward_io::{VertexOutput, FragmentOutput},
        pbr_fragment::pbr_input_from_standard_material,
        pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    },
};
@if(DEPTH_PREPASS)
import bevy_pbr::{
    prepass::utils::prepass_depth,
    render::view_transformations::depth_ndc_to_view_z,
};

// Épaisseur sur laquelle la nappe s'efface (m).
const SOFTNESS: f32 = 0.6;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
@if(DEPTH_PREPASS) {
    // Profondeurs de vue négatives : l'écart est la distance derrière la facette.
    let behind = depth_ndc_to_view_z(in.position.z) - depth_ndc_to_view_z(max(prepass_depth(in.position, 0u), 1e-7));
    pbr.material.base_color.a *= clamp(behind / SOFTNESS, 0.0, 1.0);
}

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
