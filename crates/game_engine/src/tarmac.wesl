// Asphalte de rallye. `uv.x` est l'écart à l'axe en tuiles de 1,5 m, `uv.y` l'abscisse.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_bindings::{base_color_texture, base_color_sampler, normal_map_texture, normal_map_sampler},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TarmacParams {
    road: vec4<f32>,
    // Emprise de la carte du ciel visible : coin, puis inverse de l'étendue.
    open: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: TarmacParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var open_sky: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var open_sampler: sampler;

const TILE: f32 = 1.5;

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

// Granulats enrobés : inclinaison de la facette, part de pierre visible, tirage par pierre.
fn aggregate(p: vec2<f32>) -> vec4<f32> {
    let cell = floor(p);
    var best = 9.0;
    var towards = vec2(0.0);
    var draw = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let c = vec2<i32>(cell) + vec2(i, j);
            let r = hash(c);
            let at = vec2<f32>(c) + 0.5 + 0.8 * (vec2(r, hash(c + vec2(57, 113))) - 0.5);
            let d = p - at;
            if dot(d, d) < best {
                best = dot(d, d);
                towards = d;
                draw = fract(r * 7.31);
            }
        }
    }
    return vec4(towards, smoothstep(0.62, 0.3, sqrt(best)), draw);
}

// Distance à la frontière la plus proche d'un pavage irrégulier : le tracé des fissures.
fn seam(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    var first = 9.0;
    var second = 9.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let c = vec2<i32>(cell) + vec2(i, j);
            let d = distance(p, vec2<f32>(c) + vec2(hash(c), hash(c + vec2(31, 71))));
            second = min(second, max(first, d));
            first = min(first, d);
        }
    }
    return second - first;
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

    // Taille d'un pixel au sol : chaque détail s'efface avant de scintiller.
    let footprint = max(length(dpdx(q)), length(dpdy(q)));
    let mean_tone = max(dot(textureSampleBias(base_color_texture, base_color_sampler, in.uv, 12.0).rgb, vec3(0.333)), 0.004);

    // La même matière, réduite et tournée : le grain moyen que la grande échelle n'a pas.
    let turned = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * q / 0.62;
    let medium_tone = dot(textureSample(base_color_texture, base_color_sampler, turned).rgb, vec3(0.333)) / mean_tone;
    let closeup = 1.0 - smoothstep(22.0, 75.0, distance);
    color *= mix(1.0, clamp(medium_tone, 0.32, 2.35), 0.88 * closeup);

    // Granulats : gros éclats visibles depuis la caméra, puis sable au ras du sol.
    let chips = aggregate(q / 0.032);
    let sand = aggregate(q / 0.012);
    let see_chips = 1.0 - smoothstep(0.35, 1.5, footprint / 0.032);
    let see_sand = 1.0 - smoothstep(0.35, 1.5, footprint / 0.012);
    // Contraste minéral renforcé (visible aussi à l'ombre, où la lumière directe manque).
    let pale = mix(0.75, 1.32, chips.w) + 1.25 * step(0.82, chips.w);
    color *= mix(1.0, mix(0.42, pale, chips.z), 0.92 * see_chips);
    color *= mix(1.0, mix(0.62, 0.82 + 0.68 * sand.w, sand.z), 0.82 * see_sand);
    let cavity_ao = mix(1.0, mix(0.58, 1.08, chips.z), 0.85 * see_chips)
                  * mix(1.0, mix(0.72, 1.05, sand.z), 0.65 * see_sand);

    // Fissures par plages, et joints rebouchés au bitume : noirs et lisses.
    let warp = vec2(noise(q / 0.23), noise(q / 0.23 + 40.0)) * 0.16;
    let cracked = smoothstep(0.55, 0.75, noise(q / 5.3 + 17.0));
    let crack = cracked * smoothstep(0.022 + footprint, 0.006, seam(q / 0.75 + warp)) * closeup;
    let wave = 0.09 * (noise(vec2(along / 0.8, 3.0)) - 0.5) + 0.25 * (noise(vec2(along / 9.0, 7.0)) - 0.5);
    let joint = smoothstep(0.045 + footprint, 0.03, abs(across - wave)) * step(0.35, noise(vec2(along / 14.0, 21.0)));
    let block = floor(along / 13.0);
    let where_cut = (block + 0.2 + 0.6 * hash(vec2(i32(block), 5))) * 13.0 + 0.12 * (noise(vec2(across / 0.5, block)) - 0.5);
    let cut = smoothstep(0.04 + footprint, 0.025, abs(along - where_cut)) * step(0.5, hash(vec2(i32(block), 9)));
    let tar = on_road * max(joint, cut);
    color *= 1.0 - 0.75 * crack;
    color = mix(color, vec3(0.012), 0.85 * tar);
    rough = mix(rough, 0.8, tar);

    // Bandes de roulement polies et ornières centrales légèrement plus sombres.
    let wander = 0.3 * (noise(vec2(along / 17.0, 0.5)) - 0.5);
    let lane = abs(across - wander) - 0.48 * half;
    let rubber = on_road * exp(-pow(lane / 0.36, 2.0)) * (0.65 + 0.35 * noise(q / 2.3));
    color *= mix(1.0, 0.68, rubber);
    rough = mix(rough, 0.64, 0.72 * rubber);

    // Transition organique route → terre battue → gravier → herbe/mousse sur les bords.
    let ragged = 0.45 * (noise(q / 0.55) - 0.5)
        + 0.55 * (noise(q / 2.2) - 0.5)
        + 0.45 * (noise(q / 8.0) - 0.5);
    let dust = on_road * smoothstep(half - 0.90, half - 0.04, abs(across) + ragged);
    let verge = on_road * smoothstep(half - 0.24, half + 0.14, abs(across) + 0.75 * ragged);
    let grit = step(0.68, hash(vec2<i32>(floor(q / 0.032)))) * (1.0 - smoothstep(10.0, 42.0, distance));
    let dirt_col = mix(vec3(0.135, 0.118, 0.095), vec3(0.105, 0.090, 0.068), noise(q / 1.4));
    let moss_col = vec3(0.065, 0.088, 0.032);
    color = mix(color, dirt_col, 0.82 * dust);
    color = mix(color, moss_col, 0.55 * verge);
    color *= 1.0 + 0.85 * grit * dust;
    rough = mix(rough, 0.96, max(dust, verge));

    // Humidité : d'abord les traces creusées, puis des flaques.
    let hollow = 0.6 * noise(q / 3.7) + 0.4 * noise(q / 1.3);
    let level = 0.82 - 0.45 * params.road.y - 0.06 * rubber;
    let wet = smoothstep(level, level + 0.1, hollow) * smoothstep(0.18, 0.40, params.road.y) * (1.0 - dust);
    color *= mix(1.0, 0.55, wet);
    rough = mix(rough, 0.22, wet);

    // Relief : la normale réduite, puis la facette de chaque granulat.
    let fine_map = textureSample(normal_map_texture, normal_map_sampler, turned).xy * 2.0 - 1.0;
    let back = vec2(0.8 * fine_map.x - 0.6 * fine_map.y, 0.6 * fine_map.x + 0.8 * fine_map.y);
    let dry = (1.0 - wet) * (1.0 - 0.6 * rubber) * (1.0 - 0.8 * tar);
    var tilt = 0.95 * closeup * vec2(back.x, -back.y);
    tilt += 0.65 * see_chips * chips.xy + 0.45 * see_sand * sand.xy;
    var n = pbr.N + dry * vec3(tilt.x, 0.0, tilt.y);
    n = mix(n, normalize(in.world_normal), 0.85 * wet);
    pbr.N = normalize(n);

    pbr.material.base_color = vec4(color, 1.0);
    // L'asphalte sec reste mat et granuleux même dans les zones ombragées.
    let min_rough = mix(0.78, 0.09, wet);
    pbr.material.perceptual_roughness = clamp(rough, min_rough, 1.0);

    let sky = textureSampleLevel(open_sky, open_sampler, (q - params.open.xy) * params.open.zw, 0.0).r;
    pbr.diffuse_occlusion *= sky * cavity_ao;
    pbr.specular_occlusion *= sky * cavity_ao;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
