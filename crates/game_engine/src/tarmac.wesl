// Asphalte de rallye. `uv.x` est l'écart à l'axe en tuiles de 4 m, `uv.y` l'abscisse.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TarmacParams {
    road: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: TarmacParams;

const TILE: f32 = 4.0;

fn hash(c: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(c.x) * 0x9E3779B1u) ^ (bitcast<u32>(c.y) * 0x85EBCA77u);
    h = (h ^ (h >> 15u)) * 0x2C1B3C6Du;
    h = (h ^ (h >> 12u)) * 0x297A2D39u;
    return f32((h ^ (h >> 15u)) >> 8u) / 16777215.0;
}

// Bruit de valeur dans [0, 1].
fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let c = vec2<i32>(cell);
    let top = mix(hash(c), hash(c + vec2(1, 0)), u.x);
    let bottom = mix(hash(c + vec2(0, 1)), hash(c + vec2(1, 1)), u.x);
    return mix(top, bottom, u.y);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let p = in.world_position.xyz;
    let q = p.xz;
    let distance = length(view.world_position - p);
    let across = in.uv.x * TILE;
    let along = in.uv.y * TILE;
    let half = params.road.x;
    // Les parkings portent des coordonnées monde : ni gomme ni bords.
    let on_road = 1.0 - step(half + 1.5, abs(across));

    var color = pbr.material.base_color.rgb;
    var rough = pbr.material.perceptual_roughness;

    // Bandes de roulement polies, ondulantes.
    let wander = 0.3 * (noise(vec2(along / 17.0, 0.5)) - 0.5);
    let lane = abs(across - wander) - 0.48 * half;
    let rubber = on_road * exp(-pow(lane / 0.34, 2.0)) * (0.65 + 0.35 * noise(q / 2.3));
    color *= mix(1.0, 0.72, rubber);
    rough = mix(rough, 0.52, 0.75 * rubber);

    // Poussière et gravillons poussés vers les bords.
    let ragged = noise(q / 0.9) - 0.5 + 0.6 * (noise(q / 6.0) - 0.5);
    let dust = on_road * smoothstep(half - 0.55, half + 0.05, abs(across) + ragged);
    let grit = step(0.72, hash(vec2<i32>(floor(q / 0.035)))) * (1.0 - smoothstep(10.0, 40.0, distance));
    color = mix(color, vec3(0.12, 0.105, 0.085), 0.45 * dust);
    color *= 1.0 + 0.9 * grit * dust;
    rough = mix(rough, 0.95, dust);

    // Humidité : d'abord les traces creusées, puis des flaques.
    let hollow = 0.6 * noise(q / 3.7) + 0.4 * noise(q / 1.3);
    let level = 0.82 - 0.45 * params.road.y - 0.06 * rubber;
    let wet = smoothstep(level, level + 0.1, hollow) * smoothstep(0.0, 0.15, params.road.y) * (1.0 - dust);
    color *= mix(1.0, 0.55, wet);
    rough = mix(rough, 0.09, wet);

    // Grain proche : la normale frémit à l'échelle des granulats.
    let near = 1.0 - smoothstep(8.0, 25.0, distance);
    let s = q / 0.045;
    let tilt = vec2(noise(s + vec2(0.5, 0.0)) - noise(s - vec2(0.5, 0.0)), noise(s + vec2(0.0, 0.5)) - noise(s - vec2(0.0, 0.5)));
    var n = pbr.N + 0.45 * near * (1.0 - wet) * vec3(tilt.x, 0.0, tilt.y);
    n = mix(n, normalize(in.world_normal), 0.85 * wet);
    pbr.N = normalize(n);

    pbr.material.base_color = vec4(color, 1.0);
    pbr.material.perceptual_roughness = clamp(rough, 0.089, 1.0);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
