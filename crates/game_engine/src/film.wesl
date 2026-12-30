// Vignette et grain.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct Film {
    look: vec4<f32>,
}

@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var texture_sampler: sampler;
@group(0) @binding(2) var<uniform> film: Film;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(screen_texture, texture_sampler, in.uv);
    let centre = in.uv - vec2(0.5);
    let edge = smoothstep(0.25, 0.75, length(centre));
    let p = vec2<u32>(in.position.xy);
    var h = (p.x * 0x9E3779B1u) ^ (p.y * 0x85EBCA77u) ^ (u32(film.look.z * 1000.0) * 0x2C1B3C6Du);
    h = (h ^ (h >> 15u)) * 0x297A2D39u;
    let grain = f32(h >> 8u) / 16777215.0 - 0.5;
    let shade = (1.0 - film.look.x * edge) * (1.0 + film.look.y * grain);
    return vec4(color.rgb * shade, color.a);
}
