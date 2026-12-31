// Roche projetée selon les trois axes du monde : aucun étirement, et deux blocs qui se touchent
// partagent le même dessin. Mousse et neige sur le dessus.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct RockParams {
    // x = répétitions par mètre, y = part de mousse, z = altitude des neiges, w = force du relief.
    coat: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: RockParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var rock_albedo: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var rock_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var rock_matter: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var rock_normal: texture_2d<f32>;

const MOSS: vec3<f32> = vec3(0.060, 0.072, 0.022);
const SNOW: vec3<f32> = vec3(0.80, 0.84, 0.90);

struct Look {
    color: vec3<f32>,
    // Occlusion, rugosité.
    matter: vec2<f32>,
    // Pente de la surface, dans le plan de projection.
    slope: vec2<f32>,
}

fn look(uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> Look {
    var out: Look;
    out.color = textureSampleGrad(rock_albedo, rock_sampler, uv, dx, dy).rgb;
    out.matter = textureSampleGrad(rock_matter, rock_sampler, uv, dx, dy).rg;
    out.slope = textureSampleGrad(rock_normal, rock_sampler, uv, dx, dy).rg * 2.0 - 1.0;
    return out;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let n = normalize(in.world_normal);
    let p = in.world_position.xyz * params.coat.x;
    let dx = dpdx(p);
    let dy = dpdy(p);

    // Le plus souvent un seul plan compte : les autres ne sont pas lus.
    var w = pow(abs(n), vec3(6.0));
    w /= w.x + w.y + w.z;
    w = max(w - 0.06, vec3(0.0));
    w /= w.x + w.y + w.z;
    var color = vec3(0.0);
    var matter = vec2(0.0);
    var bump = vec3(0.0);
    if w.x > 0.0 {
        let s = look(vec2(p.z, -p.y), vec2(dx.z, -dx.y), vec2(dy.z, -dy.y));
        color += w.x * s.color;
        matter += w.x * s.matter;
        bump += w.x * vec3(0.0, s.slope.y, s.slope.x);
    }
    if w.y > 0.0 {
        let s = look(p.xz, dx.xz, dy.xz);
        color += w.y * s.color;
        matter += w.y * s.matter;
        bump += w.y * vec3(s.slope.x, 0.0, -s.slope.y);
    }
    if w.z > 0.0 {
        let s = look(vec2(p.x, -p.y), vec2(dx.x, -dx.y), vec2(dy.x, -dy.y));
        color += w.z * s.color;
        matter += w.z * s.matter;
        bump += w.z * vec3(s.slope.x, s.slope.y, 0.0);
    }

    // Même image, huit fois plus large : de grandes taches cassent la répétition.
    let wide = 0.13 * vec2(p.x + 0.7 * p.z, -p.y + 0.4 * p.z);
    let blotch = dot(textureSample(rock_albedo, rock_sampler, wide).rgb, vec3(2.0, 2.4, 1.6));
    color *= mix(0.72, 1.22, smoothstep(0.35, 1.5, blotch));
    color *= pbr.material.base_color.rgb;

    let normal = normalize(n + params.coat.w * bump);
    var rough = matter.y;

    // La mousse prend sur le dessus et descend par langues dans les creux de la roche.
    let grip = 0.5 * (1.0 - matter.x) + 0.35 * (smoothstep(1.3, 0.4, blotch) - 0.5);
    let moss = params.coat.y * smoothstep(0.42, 0.82, 0.55 * n.y + 0.45 * normal.y + grip);
    color = mix(color, MOSS * (0.7 + 3.0 * color.g), 0.85 * moss);
    rough = mix(rough, 0.95, moss);

    let cold = smoothstep(-60.0, 60.0, in.world_position.y - params.coat.z);
    let snow = cold * smoothstep(0.45, 0.75, normal.y + 0.15 * grip);
    color = mix(color, SNOW, snow);
    rough = mix(rough, 0.75, snow);

    // Les dessous et les creux reçoivent peu de ciel : ils soudent les blocs entre eux.
    let shelter = mix(0.55, 1.0, smoothstep(-0.55, 0.25, n.y));
    pbr.material.base_color = vec4(color * mix(0.6, 1.0, matter.x), 1.0);
    pbr.material.perceptual_roughness = rough;
    pbr.diffuse_occlusion *= shelter * matter.x;
    pbr.specular_occlusion *= shelter * matter.x;
    pbr.N = normal;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
