// Asphalte de rallye. `uv.x` est l'écart à l'axe en tuiles de 1,5 m, `uv.y` l'abscisse.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_bindings::{base_color_texture, base_color_sampler, normal_map_texture, normal_map_sampler},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TarmacParams {
    // x = demi-largeur (m), y = humidité, z = largeur accotement gravier (fraction), w = bruit de bord.
    road: vec4<f32>,
    // Emprise de la carte du ciel visible : coin, puis inverse de l'étendue.
    open: vec4<f32>,
    // x = usure des lignes blanches, y = rugosité gravier, z = netteté height-blend, w = cordes de virage.
    edge: vec4<f32>,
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

// FBM 3 octaves dans [0, 1] pour les découpes naturelles de bord et l'usure de peinture.
fn fbm(p: vec2<f32>) -> f32 {
    return 0.55 * noise(p) + 0.30 * noise(p * 2.13 + vec2(17.3, 9.1)) + 0.15 * noise(p * 4.71 + vec2(5.7, 31.4));
}

// Height-blending serré : les reliefs (cailloux, terre, granulats) s'imbriquent au lieu d'un fondu flou.
fn height_lerp(h_a: f32, h_b: f32, mask: f32, sharpness: f32) -> f32 {
    let a = h_a + (1.0 - mask);
    let b = h_b + mask;
    let s = max(sharpness, 0.02);
    return clamp((b - a) / s + 0.5, 0.0, 1.0);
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

    // Logique en 3 zones : d = 0 au centre → 1 au bord du bitume.
    let d_norm = abs(across) / max(half, 0.5);
    // Canal alpha des sommets : 1.0 par défaut, < 1.0 à l'intérieur des virages serrés (cordes).
    var apex_cut = 0.0;
@if(VERTEX_COLORS) {
    apex_cut = clamp(1.0 - in.color.a, 0.0, 1.0);
}
    let macro_n = fbm(q / 3.4);
    let detail_n = fbm(q / 0.58 + vec2(11.0, 23.0));
    let jitter = params.road.w * (0.65 * (macro_n - 0.5) + 0.35 * (detail_n - 0.5));

    // Zone 1 (0.0 → ~0.76) : lignes blanches latérales usées, craquelées et partiellement effacées.
    let shoulder_w = params.road.z;
    let line_center = half * clamp(0.95 - shoulder_w, 0.68, 0.88);
    let line_band = 1.0 - smoothstep(0.048, 0.068 + footprint, abs(abs(across) - line_center));
    let wear = params.edge.x;
    let long_fade = smoothstep(wear * 0.36, wear * 0.36 + 0.34, noise(q / 7.2 + vec2(3.1, 8.7)));
    let flake = smoothstep(0.16 + 0.34 * wear, 0.54 + 0.22 * wear, detail_n * 0.75 + chips.z * 0.35);
    let crack_cut = 1.0 - 0.85 * crack;
    let apex_erase = 1.0 - 0.80 * apex_cut;
    let paint_mask = on_road * line_band * long_fade * flake * crack_cut * apex_erase;
    let paint_col = vec3(0.68, 0.67, 0.62) * (0.85 + 0.25 * chips.z);
    color = mix(color, paint_col, 0.90 * paint_mask);
    rough = mix(rough, 0.74, 0.72 * paint_mask);

    // Zone 2 (accotement gravier / terre battue) + débordement dans les cordes de virage.
    let apex_pull = apex_cut * params.edge.w * (0.55 + 0.45 * macro_n);
    let z2_start = 1.0 - shoulder_w - apex_pull;
    let gravel_raw = on_road * smoothstep(z2_start - 0.06, 0.96 - 0.25 * apex_pull, d_norm + jitter);
    // Gravillon épars : seule une partie des cases porte une pierre, sinon l'œil lit des pavés.
    var pebbles = aggregate(q / 0.034 + 0.35 * vec2(detail_n, macro_n) + vec2(4.0, 9.0));
    pebbles.z *= smoothstep(0.42, 0.58, pebbles.w + 0.5 * (detail_n - 0.5));
    let see_pebbles = 1.0 - smoothstep(0.35, 1.4, footprint / 0.034);
    // Pseudo-heights : granulats bitume vs terre/cailloux pour découpe crénelée (`height_lerp`).
    let h_asphalt = 0.52 * chips.z + 0.28 * (1.0 - crack) + 0.20 * (1.0 - detail_n);
    let h_gravel = 0.48 * detail_n + 0.37 * pebbles.z + 0.15 * macro_n;
    let dust = height_lerp(h_asphalt, h_gravel, gravel_raw, params.edge.z) * step(0.01, gravel_raw);

    let dirt_base = mix(vec3(0.145, 0.125, 0.098), vec3(0.098, 0.084, 0.064), macro_n);
    let stone_tone = vec3(0.16, 0.15, 0.13) * (0.68 + 0.72 * pebbles.w);
    var gravel_col = mix(dirt_base, stone_tone, 0.55 * pebbles.z * see_pebbles);
    gravel_col *= 0.84 + 0.32 * detail_n;
    color = mix(color, gravel_col, 0.92 * dust);
    rough = mix(rough, params.edge.y, 0.92 * dust);

    // Zone 3 (0.80 → 1.0) : l'extrême bord finit sur la terre du bas-côté, à la teinte moyenne
    // de `roadside` dans `ground.wesl`. La limite ondule par plaques au lieu de suivre le bord.
    let nibble = 0.30 * (macro_n - 0.5) + 0.22 * (detail_n - 0.5);
    let earth_raw = on_road * smoothstep(0.80, 0.985, d_norm + nibble * smoothstep(1.06, 0.92, d_norm));
    let h_earth = 0.62 * detail_n + 0.38 * noise(q / 0.22);
    let verge = height_lerp(h_gravel, h_earth, earth_raw, params.edge.z * 1.6) * step(0.01, earth_raw);
    let grain = noise(q / 0.085 + 5.0) + 0.6 * noise(q / 0.031 + 9.0) * see_pebbles;
    var earth_col = vec3(0.172, 0.137, 0.100) * (0.62 + 0.42 * detail_n + 0.34 * grain);
    earth_col *= mix(1.0, 0.72 + 0.62 * pebbles.w, 0.7 * pebbles.z * see_pebbles);
    color = mix(color, earth_col, 0.94 * verge);
    rough = mix(rough, 0.96, verge);

    // Humidité : d'abord les traces creusées, puis des flaques.
    let hollow = 0.6 * noise(q / 3.7) + 0.4 * noise(q / 1.3);
    let level = 0.82 - 0.45 * params.road.y - 0.06 * rubber;
    let wet = smoothstep(level, level + 0.1, hollow) * smoothstep(0.18, 0.40, params.road.y) * (1.0 - dust);
    color *= mix(1.0, 0.55, wet);
    rough = mix(rough, 0.22, wet);

    // Relief : la normale réduite, la facette des granulats, puis les cailloux d'accotement.
    let fine_map = textureSample(normal_map_texture, normal_map_sampler, turned).xy * 2.0 - 1.0;
    let back = vec2(0.8 * fine_map.x - 0.6 * fine_map.y, 0.6 * fine_map.x + 0.8 * fine_map.y);
    let dry = (1.0 - wet) * (1.0 - 0.6 * rubber) * (1.0 - 0.8 * tar);
    var tilt = 0.95 * closeup * vec2(back.x, -back.y);
    tilt += 0.65 * see_chips * chips.xy + 0.45 * see_sand * sand.xy;
    // Relief accentué des graviers/terre sur la zone 2 pour accrocher la lumière rasante.
    let gravel_tilt = 0.8 * see_pebbles * pebbles.z * pebbles.xy + 0.35 * vec2(noise(q / 0.18) - 0.5, noise(q / 0.18 + vec2(37.0, 13.0)) - 0.5);
    tilt = mix(tilt, gravel_tilt, 0.85 * dust);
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
