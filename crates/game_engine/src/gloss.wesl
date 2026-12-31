// Vernis et vitres : reflet du décor filmé autour de la voiture (voir `gloss.rs`).

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct GlossParams {
    // Reflet de face, étalement (texels), force, 1 si la matière est transparente.
    coat: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: GlossParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var around: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var around_sampler: sampler;

const FACES: f32 = 5.0;

// Même ordre que `FACES` dans `gloss.rs` : +X, −X, +Z, −Z, +Y, côte à côte dans l'image.
fn seen(way: vec3<f32>) -> vec3<f32> {
    let flat = max(abs(way.x), abs(way.z));
    // Le sol sous la voiture n'est pas filmé : la route juste à côté le remplace.
    let d = vec3(way.x, max(way.y, -0.6 * flat), way.z);
    var face = 4.0;
    var p = vec2(-d.x, d.z);
    var depth = d.y;
    if (d.y <= flat) {
        if (abs(d.x) >= abs(d.z)) {
            face = select(1.0, 0.0, d.x > 0.0);
            p = vec2(select(-d.z, d.z, d.x > 0.0), -d.y);
        } else {
            face = select(3.0, 2.0, d.z > 0.0);
            p = vec2(select(d.x, -d.x, d.z > 0.0), -d.y);
        }
        depth = flat;
    }
    let size = vec2<f32>(textureDimensions(around));
    let edge = 0.5 / size.y;
    let uv = clamp(0.5 + 0.5 * p / max(depth, 1e-4), vec2(edge), vec2(1.0 - edge));
    let at = vec2((face + uv.x) / FACES, uv.y);
    return min(textureSampleLevel(around, around_sampler, at, 0.0).rgb, vec3(2.0));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let force = params.coat.z;
    // Conserve une partie de l'occlusion ambiante naturelle pour éviter l'effet chrome plat.
    pbr.specular_occlusion *= 1.0 - 0.65 * force;
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    if (force > 0.0) {
        let facing = clamp(dot(pbr.N, pbr.V), 0.0, 1.0);
        let way = reflect(-pbr.V, pbr.N);
        let side = normalize(cross(way, vec3(0.0, 1.0, 0.02)));
        let up = cross(side, way);
        let r = params.coat.y / 128.0;
        var image = seen(way) * 0.28;
        image += 0.18 * (seen(way + r * side) + seen(way - r * side));
        image += 0.18 * (seen(way + r * up) + seen(way - r * up));
        // Vers le bas, la voiture se cache la lumière à elle-même.
        image *= mix(0.28, 0.85, smoothstep(-0.7, 0.15, way.y));
        let base = params.coat.x;
        // Fresnel vernis borné : les pièces sombres (aileron, carbone) ne virent pas au blanc.
        // La laque reflète peu de face, pour garder sa couleur, et franchement en rasant.
        let fresnel = base + (1.0 - base) * pow(1.0 - facing, 5.0);
        let max_share = select(min(0.34, base * 7.0), 0.45, params.coat.w > 0.5);
        // Ni les grilles mates ni les recoins ne sont vernis.
        let bare = smoothstep(0.35, 0.70, pbr.material.perceptual_roughness);
        let polish = (1.0 - bare) * min(pbr.diffuse_occlusion.r, 1.0);
        let share = clamp(force * fresnel, 0.0, max_share) * polish;
        if (params.coat.w > 0.5) {
            let alpha = out.color.a + share * (1.0 - out.color.a);
            let mixed = out.color.rgb * out.color.a * (1.0 - share) + image * share;
            out.color = vec4(mixed / max(alpha, 1e-3), alpha);
        } else {
            out.color = vec4(out.color.rgb * (1.0 - share) + image * share, out.color.a);
        }
    }
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
