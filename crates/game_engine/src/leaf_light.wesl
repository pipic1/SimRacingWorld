// Lumière des feuillages modelés : PBR de Bevy, teinte propre à chaque plante et soleil
// transmis par les feuilles vues à contre-jour.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_functions,
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
    mesh_view_bindings::{lights, view},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    shadows,
};

@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

struct LeafParams {
    // Hauteur de plein vent, force du vent, teinte par plante, côté de la texture.
    wind: vec4<f32>,
    // Teinte et force de la lumière transmise.
    glow: vec4<f32>,
    // Teinte saisonnière issue de la photo satellite.
    season: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: LeafParams;

// Même calcul que `plant_tint` de `leaf.rs`.
fn plant_tint(root: vec2<f32>) -> vec3<f32> {
    let bits = bitcast<vec2<u32>>(root);
    var h = (bits.x * 0x9E3779B1u) ^ (bits.y * 0x85EBCA77u);
    h = (h ^ (h >> 15u)) * 0x2C1B3C6Du;
    let u = f32((h >> 8u) & 0xFFFFu) / 65535.0;
    h = (h ^ (h >> 13u)) * 0x297A2D39u;
    let v = f32((h >> 8u) & 0xFFFFu) / 65535.0;
    let light = 0.9 + 0.2 * u;
    let warm = 0.2 * (v - 0.5);
    return light * vec3(1.0 + warm, 1.0, 1.0 - warm);
}

@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);
    // Matière à deux faces, mais normales arrondies du houppier valables des deux côtés :
    // les retourner au dos des cartes en noircirait la moitié.
    var pbr = pbr_input_from_standard_material(in, true);
    var color = alpha_discard(pbr.material.flags, pbr.material.alpha_cutoff, pbr.material.base_color);

@if(VERTEX_OUTPUT_INSTANCE_INDEX) {
    let root = mesh_functions::get_world_from_local(in.instance_index)[3].xz;
    color = vec4(color.rgb * mix(vec3(1.0), plant_tint(root), params.wind.z), color.a);
}
    color = vec4(color.rgb * params.season.rgb, color.a);
    // Volume naturel du houppier même par ciel couvert : dessous plus frais/ombreux, cime ouverte.
    let crown_depth = mix(0.70, 1.04, smoothstep(-0.65, 0.75, pbr.world_normal.y));
    pbr.diffuse_occlusion *= crown_depth;
    // Ombre propre des houppiers au-delà des ombres portées : rameaux et trous, trop fins à cette
    // distance, renverraient sinon le plein soleil. Dans le dos du soleil on n'en voit que les
    // faces éclairées ; face à lui, surtout les faces à l'ombre.
    let eye = view.world_position.xyz - in.world_position.xyz;
    let far = smoothstep(55.0, 150.0, length(eye));
    var lobe = 0.5;
    if (lights.n_directional_lights > 0u) {
        let c = 0.5 + 0.5 * dot(pbr.V, lights.directional_lights[0].direction_to_light.xyz);
        lobe = mix(0.34, 0.72, c * c);
    }
    let trap = mix(1.0, lobe, far);
    // Même raison : sans ombre pour l'éteindre, le reflet rasant d'un soleil bas couvrait les
    // forêts lointaines de taches beiges.
    pbr.material.reflectance *= 1.0 - far;
    color = vec4(color.rgb * trap, color.a);
    pbr.material.base_color = color;

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);

    // À contre-jour, la feuille laisse passer le soleil, filtré en vert-jaune.
    if (lights.n_directional_lights > 0u) {
        let sun = &lights.directional_lights[0];
        let against = pow(max(dot(-pbr.V, (*sun).direction_to_light.xyz), 0.0), 3.0);
        if (against > 0.01) {
            // Au loin, le soleil ne perce que les lisières.
            var lit = 0.16;
            if ((pbr.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u) {
                let view_z = dot(vec4<f32>(
                    view.view_from_world[0].z,
                    view.view_from_world[1].z,
                    view.view_from_world[2].z,
                    view.view_from_world[3].z,
                ), in.world_position);
                // Au-delà de 75 m, évite un second lookup PCF de shadow map sur chaque feuille.
                if (view_z > -75.0) {
                    lit = shadows::fetch_directional_shadow(
                        0u, in.world_position, pbr.world_normal, view_z, in.position.xy);
                }
            }
            // La face vue est à l'ombre de son propre houppier : faible diffusion sans lueur jaune plate.
            let through = against * mix(0.04, 1.0, lit) * params.glow.w;
            let gain = (*sun).color.rgb * view.exposure * params.glow.rgb;
            out.color = vec4(out.color.rgb + color.rgb * gain * through, out.color.a);
        }
    }
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
