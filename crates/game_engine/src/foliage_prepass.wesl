// Prépasses et ombres du feuillage : même balancement que `foliage.wesl`, avec la pose
// de l'image précédente pour que l'anticrénelage temporel suive les rameaux.

import bevy_render::globals::Globals;
import bevy_pbr::{
    prepass::io::{Vertex, VertexOutput, decompress_vertex},
    render::{mesh_functions, view_transformations::position_world_to_clip},
};

// La prépasse range l'horloge ailleurs que la passe principale.
@group(0) @binding(1) var<uniform> globals: Globals;

// Copie de `sway` de `foliage.wesl`, à un instant donné.
fn sway(p: vec3<f32>, tip: f32, t: f32) -> vec3<f32> {
    let gust = 0.5 + 0.5 * sin(dot(p.xz, vec2(0.05, 0.021)) - t * 0.8);
    let slow = sin(t * 1.7 + dot(p, vec3(0.55, 0.3, 0.47)));
    let quick = sin(t * 6.3 + dot(p, vec3(7.1, 5.3, 6.7)));
    let push = tip * ((0.025 + 0.06 * gust) * slow + 0.03 * gust);
    return vec3(push, -0.25 * abs(push), 0.45 * push) + vec3(0.3, 1.0, 0.5) * (0.012 * tip * quick);
}

@vertex
fn vertex(packed: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(packed, packed.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(packed.instance_index);
    var world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    var tip = 0.0;
@if(VERTEX_UVS_A) {
    tip = 1.0 - fract(vertex.uv.y * 2.0);
}
    let rest = world.xyz;
    world = vec4<f32>(rest, world.w);
@if(!UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    world = vec4<f32>(rest + sway(rest, tip, globals.time), world.w);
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
        previous.xyz + sway(previous.xyz, tip, globals.time - globals.delta_time),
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
