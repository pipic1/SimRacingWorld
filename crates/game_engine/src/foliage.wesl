// Vertex du feuillage : `mesh.wesl` de Bevy et un léger balancement au vent.
// Les ombres gardent la pose de repos, l'écart ne se voit pas à cette amplitude.

import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings::globals,
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    view_transformations::position_world_to_clip,
};

fn sway(p: vec3<f32>, tip: f32) -> vec3<f32> {
    let t = globals.time;
    // Les rafales traversent le paysage d'ouest en est.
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

@if(VERTEX_NORMALS)
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, packed.instance_index);

    var world = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
@if(VERTEX_UVS_A) {
    // Planches de deux rangées, base du rameau en bas de chacune.
    world = vec4<f32>(world.xyz + sway(world.xyz, 1.0 - fract(vertex.uv.y * 2.0)), world.w);
}
    out.world_position = world;
    out.position = position_world_to_clip(world.xyz);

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
