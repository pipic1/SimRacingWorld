// Prépasses et ombres des feuillages modelés : même vent que `leaf.wesl`, avec la pose de
// l'image précédente pour que l'anticrénelage temporel suive les rameaux.

import bevy_render::globals::Globals;
import bevy_pbr::{
    prepass::io::{Vertex, VertexOutput, decompress_vertex},
    render::{mesh_functions, view_transformations::position_world_to_clip},
};

// La prépasse range l'horloge ailleurs que la passe principale.
@group(0) @binding(1) var<uniform> globals: Globals;

struct LeafParams {
    // Hauteur de plein vent, force du vent, teinte par plante, côté de la texture.
    wind: vec4<f32>,
    // Teinte et force de la lumière transmise.
    glow: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: LeafParams;

// `root` : pied de la plante, pour que deux voisines ne se balancent pas ensemble.
fn sway(p: vec3<f32>, root: vec2<f32>, height: f32, t: f32) -> vec3<f32> {
    let bend = params.wind.y * smoothstep(0.08, 1.0, height / params.wind.x);
    let gust = 0.6 + 0.4 * sin(dot(root, vec2(0.05, 0.021)) - t * 0.8);
    // La cime suit la rafale d'un bloc, chaque rameau y ajoute son frémissement.
    let slow = gust * sin(t * 1.4 + dot(root, vec2(0.37, 0.53)));
    let quick = sin(t * 4.7 + dot(p, vec3(2.3, 1.7, 2.9)));
    let reach = min(0.05 * params.wind.x, 0.11);
    let push = bend * reach * (0.7 * slow + 0.3 * quick);
    return vec3(push, 0.0, 0.55 * push);
}

@vertex
fn vertex(packed: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(packed, packed.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(packed.instance_index);
    var world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    let root = world_from_local[3].xz;
    let rest = world.xyz;
    world = vec4<f32>(rest, world.w);
@if(!UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    world = vec4<f32>(rest + sway(rest, root, vertex.position.y, globals.time), world.w);
}
    out.world_position = world;
    out.position = position_world_to_clip(world.xyz);
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
}

@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;
@if(NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, packed.instance_index);
@if(NORMAL_PREPASS_OR_DEFERRED_PREPASS && VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(world_from_local, vertex.tangent, packed.instance_index);
@if(VERTEX_COLORS)
    out.color = vertex.color;
@if(MOTION_VECTOR_PREPASS) {
    let previous = mesh_functions::mesh_position_local_to_world(
        mesh_functions::get_previous_world_from_local(packed.instance_index),
        vec4<f32>(vertex.position, 1.0),
    );
    out.previous_world_position = vec4<f32>(
        previous.xyz + sway(previous.xyz, root, vertex.position.y, globals.time - globals.delta_time),
        previous.w,
    );
}
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = packed.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        packed.instance_index, world_from_local[3]);

    return out;
}
