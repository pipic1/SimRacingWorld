// Lumière du feuillage : chaque feuille a son inclinaison et sa teinte, et le soleil la
// traverse quand elle passe devant lui.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::lights,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
};

@if(VISIBILITY_RANGE_DITHER)
import bevy_pbr::render::pbr_functions::visibility_range_dither;

struct LeafParams {
    // Feuilles par planche (largeur, hauteur), inclinaison, contre-jour.
    leaf: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: LeafParams;

fn hash(p: vec2<f32>) -> vec3<f32> {
    var q = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yxz + 33.33);
    return fract((q.xxy + q.yzz) * q.zyx);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(VISIBILITY_RANGE_DITHER)
    visibility_range_dither(in.position, in.visibility_range_dither);
    var pbr = pbr_input_from_standard_material(in, is_front);
    pbr.material.base_color =
        alpha_discard(pbr.material.flags, pbr.material.alpha_cutoff, pbr.material.base_color);
@if(VERTEX_UVS_A) {
    // De loin, plusieurs feuilles tiennent dans un pixel : le détail s'efface avant de vibrer.
    let at = in.uv * params.leaf.xy;
    let near = 1.0 - smoothstep(0.35, 1.1, max(length(dpdx(at)), length(dpdy(at))));
    // Cases en quinconce, pour ne pas dessiner de grille.
    let row = floor(at.y);
    let cell = vec2(floor(at.x + 0.5 * (row - 2.0 * floor(0.5 * row))), row);
    let h = hash(cell + floor(in.world_position.xz * 0.5) * 17.0);
    pbr.N = normalize(pbr.N + near * params.leaf.z * (h - 0.5));
    let tone = 1.0 + near * 0.34 * (h.x - 0.5);
    let warm = near * 0.22 * (h.y - 0.5);
    let tint = tone * vec3(1.0 + warm, 1.0, 1.0 - warm);
    pbr.material.base_color = vec4(pbr.material.base_color.rgb * tint, pbr.material.base_color.a);
}
    // Variation macro par arbre (~4,5 m) active à toutes distances : casse l'effet forêt uniforme.
    let tree_h = hash(floor(in.world_position.xz * 0.22));
    let tree_val = 0.84 + 0.34 * tree_h.x;
    let tree_shift = (tree_h.y - 0.5) * 0.24;
    let tree_tint = tree_val * vec3(1.0 + tree_shift, 1.0 + 0.35 * tree_shift, 1.0 - 0.9 * tree_shift);
    pbr.material.base_color = vec4(pbr.material.base_color.rgb * tree_tint, pbr.material.base_color.a);

    // À contre-jour, la feuille s'allume d'un vert plus jaune.
    if (lights.n_directional_lights > 0u) {
        let sun = lights.directional_lights[0].direction_to_light.xyz;
        let against = pow(clamp(dot(-pbr.V, sun), 0.0, 1.0), 3.0);
        pbr.material.diffuse_transmission *= 1.0 + params.leaf.w * against;
    }
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
