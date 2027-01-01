// Vignette, grain et éblouissement du soleil.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

struct Film {
    look: vec4<f32>,
    // Place du soleil, rayon du disque en hauteurs d'image, force.
    sun: vec4<f32>,
    glare: vec4<f32>,
}

@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var texture_sampler: sampler;
@group(0) @binding(2) var<uniform> film: Film;

// Part du disque que rien ne cache : il est le seul à atteindre le blanc pur. Neuf points, pour
// que le soleil clignote entre les branches sans s'allumer d'un coup.
fn sun_seen(flat: f32) -> f32 {
    var seen = 0.0;
    for (var i = 0; i < 9; i++) {
        let turn = 2.4 * f32(i);
        let reach = 0.8 * film.sun.z * sqrt(f32(i) / 8.0);
        let at = film.sun.xy + reach * vec2(cos(turn) * flat, sin(turn));
        let c = textureSampleLevel(screen_texture, texture_sampler, at, 0.0).rgb;
        seen += smoothstep(0.90, 0.985, min(c.r, min(c.g, c.b)));
    }
    return seen / 9.0;
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    var color = textureSample(screen_texture, texture_sampler, in.uv);
    let centre = in.uv - vec2(0.5);
    let edge = smoothstep(0.25, 0.75, length(centre));
    let p = vec2<u32>(in.position.xy);
    var h = (p.x * 0x9E3779B1u) ^ (p.y * 0x85EBCA77u) ^ (u32(film.look.z * 1000.0) * 0x2C1B3C6Du);
    h = (h ^ (h >> 15u)) * 0x297A2D39u;
    let grain = f32(h >> 8u) / 16777215.0 - 0.5;
    if (film.sun.w > 0.0) {
        let size = vec2<f32>(textureDimensions(screen_texture));
        let flat = size.y / size.x;
        let away = (in.uv - film.sun.xy) * vec2(1.0 / flat, 1.0);
        let d = length(away);
        // Cœur blanc, couronne à la teinte du soleil, puis voile dans tout l'objectif.
        let core = 0.85 * exp(-d / 0.022);
        let ring = 0.42 * exp(-d / 0.085);
        let veil = 0.16 * exp(-d / 0.38);
        let warm = mix(vec3(1.0), film.glare.rgb, 0.75);
        let light = film.sun.w * sun_seen(flat) * (vec3(core) + (ring + veil) * warm);
        // Fondu d'écran : n'écrête jamais.
        color = vec4(1.0 - (1.0 - color.rgb) * (1.0 - min(light, vec3(1.0))), color.a);
    }
    let shade = (1.0 - film.look.x * edge) * (1.0 + film.look.y * grain);
    return vec4(color.rgb * shade, color.a);
}
