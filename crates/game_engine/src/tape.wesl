// Rubalise de rallye rouge/blanche animée au vent en vertex shader (coût GPU quasi nul).
// `uv.y` contrôle la tension : 0 = attachée au piquet (fixe), 1 = milieu de portée (libre).

import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings::globals,
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    view_transformations::position_world_to_clip,
};

@vertex
fn vertex(packed: Vertex) -> VertexOutput {
    var out: VertexOutput;
    let vertex = decompress_vertex(packed, packed.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(packed.instance_index);
    var world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));

    let t = globals.time;
    var slack = 0.5;
@if(VERTEX_UVS_A) {
    // `sin(pi * u)` = 0 aux piquets, 1 au centre du ruban.
    slack = sin(fract(vertex.uv.x) * 3.14159265);
}
    let wave = sin(t * 4.8 + world.x * 1.7 + world.z * 1.3) * 0.65
             + sin(t * 11.3 + world.x * 3.9 - world.z * 2.4) * 0.35;
    let flutter = 0.045 * slack * wave;
    world = vec4<f32>(world.x + flutter * 0.7, world.y + flutter * 0.25, world.z + flutter * 0.7, world.w);

    out.world_position = world;
    out.position = position_world_to_clip(world.xyz);
@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, packed.instance_index);
@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(world_from_local, vertex.tangent, packed.instance_index);
@if(VERTEX_COLORS)
    out.color = vertex.color;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = packed.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        packed.instance_index, world_from_local[3]);
    return out;
}
