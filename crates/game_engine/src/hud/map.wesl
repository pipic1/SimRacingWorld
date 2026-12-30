// Mini-carte orientée selon le cap : courbes de niveau et route tirées d'une petite
// texture (R altitude, G distance à la route), lue sans filtre matériel.
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

struct Map {
    // Voiture : position en texels, cosinus et sinus du cap.
    car: vec4<f32>,
    // Prochain intermédiaire et fantôme, en texels ; négatif = absent.
    points: vec4<f32>,
    // Mètres par texel, mètres visibles sur la largeur, équidistance, largeur de route.
    scale: vec4<f32>,
    // Opacité du fond.
    veil: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> m: Map;
@group(1) @binding(1)
var field: texture_2d<f32>;

fn at(i: vec2<i32>) -> vec2<f32> {
    let last = vec2<i32>(textureDimensions(field)) - 1;
    return textureLoad(field, clamp(i, vec2(0), last), 0).rg;
}

// B-spline cubique : des courbes lisses malgré une maille de quelques mètres.
fn smooth_field(t: vec2<f32>) -> vec2<f32> {
    let base = floor(t - 0.5);
    let f = t - 0.5 - base;
    let g = 1.0 - f;
    let w = array<vec2<f32>, 4>(
        g * g * g / 6.0,
        (4.0 + 3.0 * f * f * f - 6.0 * f * f) / 6.0,
        (4.0 + 3.0 * g * g * g - 6.0 * g * g) / 6.0,
        f * f * f / 6.0,
    );
    var sum = vec2(0.0);
    for (var y = 0; y < 4; y += 1) {
        for (var x = 0; x < 4; x += 1) {
            sum += w[x].x * w[y].y * at(vec2<i32>(base) + vec2(x - 1, y - 1));
        }
    }
    return sum;
}

fn over(dst: vec3<f32>, color: vec3<f32>, a: f32) -> vec3<f32> {
    return mix(dst, color, clamp(a, 0.0, 1.0));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    // Mètres par pixel, puis repère écran centré sur la voiture.
    let mpp = m.scale.y / in.size.x;
    let ui = in.size.x / 200.0;
    let anchor = vec2(0.5, 0.60) * in.size;
    let s = in.uv * in.size - anchor;
    let right = vec2(m.car.z, m.car.w);
    let ahead = vec2(m.car.w, -m.car.z);
    let texel = m.car.xy + (right * s.x - ahead * s.y) * mpp / m.scale.x;
    let v = smooth_field(texel);

    var c = mix(vec3(0.020, 0.026, 0.036), vec3(0.055, 0.064, 0.078), clamp(1.0 - in.uv.y - 0.4 * in.uv.x, 0.0, 1.0));
    let step = m.scale.z;
    let slope = max(length(vec2(dpdx(v.r), dpdy(v.r))), 1e-5);
    let h = v.r / step;
    let line = abs(fract(h - 0.5) - 0.5) * step / slope;
    let major = abs(fract(h / 5.0 - 0.5) - 0.5) * 5.0 * step / slope;
    // Là où les courbes se touchent, elles s'effacent au lieu de faire un aplat.
    let open = smoothstep(2.5, 7.0, step / slope / ui);
    c = over(c, vec3(0.42, 0.46, 0.52), (0.95 * ui - line + 0.5) * 0.26 * open);
    c = over(c, vec3(0.50, 0.54, 0.60), (1.35 * ui - major + 0.5) * 0.34);

    let ground = c;
    let road = v.g / mpp;
    let half = max(0.5 * m.scale.w / mpp, 2.3 * ui);
    c = over(c, vec3(0.012, 0.016, 0.024), half + 1.4 * ui - road + 0.5);
    c = over(c, vec3(0.74, 0.77, 0.82), half - road + 0.5);

    let edge = in.size * 0.5 - 11.0 * ui;
    if m.points.x >= 0.0 {
        let w = (m.points.xy - m.car.xy) * m.scale.x / mpp;
        var o = vec2(dot(w, right), -dot(w, ahead));
        let mid = in.size * 0.5 - anchor;
        o = clamp(o, mid - edge, mid + edge);
        let d = length(s - o);
        c = over(c, vec3(0.018, 0.022, 0.030), 9.0 * ui - d + 0.5);
        c = over(c, vec3(0.93, 0.36, 0.04), 0.9 * ui - abs(d - 8.0 * ui) + 0.5);
        // Petit fanion.
        let q = (s - o) / ui;
        let pole = max(abs(q.x + 2.6) - 0.7, abs(q.y) - 4.2);
        let cloth = max(abs(q.y + 1.7) - 2.4, max(-2.6 - q.x, q.x - 3.8));
        c = over(c, vec3(0.93, 0.36, 0.04), 0.5 - min(pole, cloth) * ui);
    }
    if m.points.z >= 0.0 {
        let w = (m.points.zw - m.car.xy) * m.scale.x / mpp;
        let o = vec2(dot(w, right), -dot(w, ahead));
        c = over(c, vec3(0.10, 0.68, 1.0), 3.0 * ui - length(s - o) + 0.5);
    }
    // Voiture : flèche à deux facettes.
    let q = vec2(abs(s.x), s.y) / ui;
    let flank = dot(q - vec2(0.0, -12.0), normalize(vec2(22.0, -8.5)));
    let notch = dot(q - vec2(0.0, 6.0), normalize(vec2(-4.5, 8.5)));
    let arrow = max(flank, notch) * ui;
    c = over(c, vec3(0.01, 0.013, 0.02), 1.4 * ui - arrow + 0.5);
    c = over(c, select(vec3(0.58, 0.60, 0.64), vec3(1.0), s.x < 0.0), 0.5 - arrow);
    // Route et repères restent pleins quand le fond s'éclaircit.
    let drawn = clamp(8.0 * length(c - ground) + 6.0 * max(ground.g - 0.07, 0.0), 0.0, 1.0);
    return vec4(c, 0.94 * max(m.veil.x, drawn));
}
