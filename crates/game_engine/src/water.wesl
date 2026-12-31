// Eau vivante : deux octaves d'ondes en espace monde, Fresnel ciel/soleil et filets d'écume.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct WaterParams {
    deep: vec4<f32>,
    sky: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: WaterParams;

fn hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2(123.34, 456.21));
    return fract(dot(q, q + vec2(45.32)));
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec2(3.0) - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2(1.0, 0.0));
    let c = hash21(i + vec2(0.0, 1.0));
    let d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn wave_height(pos: vec2<f32>, t: f32) -> f32 {
    let w1 = vnoise(pos * 1.15 + vec2(t * 0.55, t * 0.35));
    let w2 = vnoise(pos * 2.70 + vec2(-t * 0.42, t * 0.78));
    let w3 = vnoise(pos * 5.80 + vec2(t * 0.85, -t * 0.60));
    return w1 * 0.52 + w2 * 0.32 + w3 * 0.16;
}

@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, true);
    let t = globals.time * params.sky.w;
    let wp = in.world_position.xz;

    let eps = 0.08;
    let h0 = wave_height(wp, t);
    let hx = wave_height(wp + vec2(eps, 0.0), t);
    let hz = wave_height(wp + vec2(0.0, eps), t);
    let bump = vec3((h0 - hx) * 1.65, 1.0, (h0 - hz) * 1.65);
    let n = normalize(bump);

    pbr.N = n;
    pbr.world_normal = n;
    let ndotv = clamp(dot(n, pbr.V), 0.0, 1.0);
    let fresnel = pow(1.0 - ndotv, 4.0);

    // Légers filets d'écume sur les crêtes d'ondes.
    let crest = smoothstep(0.68, 0.86, h0);
    let base_rgb = mix(params.deep.rgb, params.sky.rgb * 0.55, fresnel * 0.65);
    let water_rgb = mix(base_rgb, vec3(0.76, 0.82, 0.85), crest * 0.28);

    pbr.material.base_color = vec4(water_rgb, 1.0);
    pbr.material.perceptual_roughness = mix(params.deep.w, 0.06, fresnel);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
