// Imposteur octaédrique hémisphérique billboardé pour arbres lointains (`TreeFar`).
// - 1 seul quad (2 triangles) par arbre dans un maillage fusionné par case.
// - `vertex.position` = pied de l'arbre, `vertex.color.rg` = (demi-largeur, hauteur).
// - Mélange bilinéaire entre 4 cellules octaédriques + atlas normales/AO.

import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings::{view, lights},
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    view_transformations::position_world_to_clip,
};

struct ImpostorParams {
    // x = grille octaédrique, y = seuil alpha, z = contre-jour solaire, w = réserve.
    grid_and_cutoff: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: ImpostorParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var atlas_color: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var atlas_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var atlas_normal: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var normal_sampler: sampler;

@vertex
fn vertex(packed: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(packed, packed.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(packed.instance_index);
    let base = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0)).xyz;

    // Axe droite horizontal de la caméra : jamais vu de tranche quel que soit le lacet.
    let cam_right = view.world_from_view[0].xyz;
    let right = normalize(vec3<f32>(cam_right.x, 0.0, cam_right.z));
    var uv = vec2<f32>(0.5, 0.0);
@if(VERTEX_UVS_A) {
    uv = vertex.uv;
}
    var hw = 3.5;
    var h = 18.0;
@if(VERTEX_COLORS) {
    hw = vertex.color.r;
    h = vertex.color.g;
}
    let world = base + right * ((uv.x - 0.5) * 2.0 * hw) + vec3<f32>(0.0, (1.0 - uv.y) * h, 0.0);
    out.world_position = vec4<f32>(world, 1.0);
    out.position = position_world_to_clip(world);
@if(VERTEX_NORMALS)
    out.world_normal = normalize(view.world_position.xyz - base);
@if(VERTEX_UVS_A)
    out.uv = uv;
@if(VERTEX_COLORS)
    out.color = vertex.color;
    return out;
}

/// Projection octaédrique hémisphère supérieur : direction monde -> UV [0, 1]².
fn oct_encode_hemi(dir: vec3<f32>) -> vec2<f32> {
    let d = normalize(vec3<f32>(dir.x, max(dir.y, 0.001), dir.z));
    let l1 = abs(d.x) + abs(d.y) + abs(d.z);
    let p = d.xz / l1;
    return vec2<f32>(p.x + p.y, p.x - p.y) * 0.5 + 0.5;
}

fn cell_uv(cell: vec2<f32>, local_uv: vec2<f32>, grid: f32) -> vec2<f32> {
    let pad = 0.01;
    let inner = clamp(local_uv, vec2<f32>(pad), vec2<f32>(1.0 - pad));
    return (clamp(cell, vec2<f32>(0.0), vec2<f32>(grid - 1.0)) + inner) / grid;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let grid = params.grid_and_cutoff.x;
    let view_dir = normalize(view.world_position.xyz - in.world_position.xyz);
    let oct = clamp(oct_encode_hemi(view_dir), vec2<f32>(0.0), vec2<f32>(0.999));

    // Mélange bilinéaire entre les 4 tuiles octaédriques voisines.
    let g = oct * (grid - 1.0);
    let c00 = floor(g);
    let f = fract(g);

    let uv00 = cell_uv(c00, in.uv, grid);
    let uv10 = cell_uv(c00 + vec2<f32>(1.0, 0.0), in.uv, grid);
    let uv01 = cell_uv(c00 + vec2<f32>(0.0, 1.0), in.uv, grid);
    let uv11 = cell_uv(c00 + vec2<f32>(1.0, 1.0), in.uv, grid);

    let col0 = mix(textureSample(atlas_color, atlas_sampler, uv00), textureSample(atlas_color, atlas_sampler, uv10), f.x);
    let col1 = mix(textureSample(atlas_color, atlas_sampler, uv01), textureSample(atlas_color, atlas_sampler, uv11), f.x);
    let color = mix(col0, col1, f.y);

    if (color.a < params.grid_and_cutoff.y) {
        discard;
    }

    let n0 = mix(textureSample(atlas_normal, normal_sampler, uv00), textureSample(atlas_normal, normal_sampler, uv10), f.x);
    let n1 = mix(textureSample(atlas_normal, normal_sampler, uv01), textureSample(atlas_normal, normal_sampler, uv11), f.x);
    let n_sample = mix(n0, n1, f.y);
    let normal = normalize(n_sample.xyz * 2.0 - 1.0);
    let ao = clamp(n_sample.w, 0.25, 1.0);

    // Éclairage solaire directionnel + occlusion verticale de sous-bois + contre-jour.
    var lit = color.rgb * (0.30 * ao);
    if (lights.n_directional_lights > 0u) {
        let sun = lights.directional_lights[0].direction_to_light.xyz;
        let sun_col = lights.directional_lights[0].color.rgb;
        let ndl = max(dot(normal, sun), 0.0);
        let back = pow(clamp(dot(-view_dir, sun), 0.0, 1.0), 3.0) * params.grid_and_cutoff.z;
        lit += color.rgb * sun_col * (ndl * ao + back);
    }
    return vec4<f32>(lit, 1.0);
}
