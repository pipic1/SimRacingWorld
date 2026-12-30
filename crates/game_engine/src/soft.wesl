// Poussière : éclairée comme le décor, fondue là où elle rencontre une surface.

import bevy_pbr::{
    render::{
        forward_io::{VertexOutput, FragmentOutput},
        mesh_view_bindings::lights,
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
// Anisotropie de diffusion avant (Henyey-Greenstein) pour le panache doré à contre-jour.
const SCATTER_G: f32 = 0.58;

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
    // Forward scattering solaire : la poussière s'illumine d'un voile doré face au soleil rasant.
    if (lights.n_directional_lights > 0u) {
        let sun = lights.directional_lights[0].direction_to_light.xyz;
        let sun_col = lights.directional_lights[0].color.rgb;
        let cos_t = clamp(dot(-pbr.V, sun), -1.0, 1.0);
        let g2 = SCATTER_G * SCATTER_G;
        let phase = (1.0 - g2) / pow(max(1.0 + g2 - 2.0 * SCATTER_G * cos_t, 0.05), 1.5);
        // Voile doré en contre-jour solaire, borné pour ne pas brûler l'exposition.
        let glow = pbr.material.base_color.rgb * normalize(max(sun_col, vec3(0.001))) * clamp(phase * 0.068, 0.0, 0.45);
        out.color = vec4<f32>(out.color.rgb + glow * pbr.material.base_color.a, out.color.a);
    }
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
