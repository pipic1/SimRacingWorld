// Rochers modulaires kitbashés : projection triplanaire espace-monde (zéro étirement
// d'échelle ×0.3 à ×10) + mousse/neige automatique sur le dessus + poussière/AO de contact.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TriplanarRockParams {
    // x = inverse de l'échelle de répétition (m⁻¹), y = part de mousse, z = part de neige, w = AO de base.
    scale_and_weather: vec4<f32>,
    // Couleur linéaire de la mousse (rgb), rugosité (a).
    moss_color: vec4<f32>,
    // Couleur linéaire de la neige (rgb), rugosité (a).
    snow_color: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: TriplanarRockParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var rock_albedo: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var rock_sampler: sampler;

fn sample_triplanar(world_pos: vec3<f32>, world_normal: vec3<f32>, inv_tile: f32) -> vec3<f32> {
    let blend = pow(abs(world_normal), vec3<f32>(4.0));
    let w = blend / max(blend.x + blend.y + blend.z, 1e-4);
    let p = world_pos * inv_tile;
    let cx = textureSample(rock_albedo, rock_sampler, p.zy).rgb;
    let cy = textureSample(rock_albedo, rock_sampler, p.xz).rgb;
    let cz = textureSample(rock_albedo, rock_sampler, p.xy).rgb;
    return cx * w.x + cy * w.y + cz * w.z;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let n = normalize(in.world_normal);
    let inv_tile = params.scale_and_weather.x;

    // Projection triplanaire : la roche garde un grain net quelle que soit la taille du bloc.
    var albedo = sample_triplanar(in.world_position.xyz, n, inv_tile);

    // Teinte / poids portés par la couleur des sommets (vertex painting / kitbashing).
    let tint = pbr.material.base_color.rgb;
    albedo *= tint;

    // Mousse sur les faces tournées vers le ciel (sauf si neige dominante).
    let up = smoothstep(0.55, 0.85, n.y);
    let moss = up * params.scale_and_weather.y;
    albedo = mix(albedo, params.moss_color.rgb, moss);
    pbr.material.perceptual_roughness = mix(pbr.material.perceptual_roughness, params.moss_color.a, moss);

    // Neige alpine sur les replats d'altitude.
    let snow = smoothstep(0.45, 0.80, n.y) * params.scale_and_weather.z;
    albedo = mix(albedo, params.snow_color.rgb, snow);
    pbr.material.perceptual_roughness = mix(pbr.material.perceptual_roughness, params.snow_color.a, snow);

    // Léger assombrissement des dessous pour souder visuellement le bloc au talus.
    let base_ao = mix(1.0 - params.scale_and_weather.w, 1.0, smoothstep(-0.35, 0.35, n.y));
    pbr.material.base_color = vec4<f32>(albedo * base_ao, 1.0);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
