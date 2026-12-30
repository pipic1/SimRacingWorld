// Pictogrammes et cadrans vectoriels : tout est tracé par distance signée, donc net à
// toute résolution. `kind` choisit la figure ; repère centré, demi-petit côté = 1.
import bevy_ui_render::ui_vertex_output::UiVertexOutput;

struct Glyph {
    p: vec4<f32>,
    q: vec4<f32>,
    ink: vec4<f32>,
    alt: vec4<f32>,
}

@group(1) @binding(0)
var<uniform> g: Glyph;

const TAU: f32 = 6.2831853;

fn segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = b - a;
    return length(p - a - d * clamp(dot(p - a, d) / max(dot(d, d), 1e-6), 0.0, 1.0));
}

fn cuboid(p: vec2<f32>, c: vec2<f32>, h: vec2<f32>, r: f32) -> f32 {
    let q = abs(p - c) - h + r;
    return length(max(q, vec2(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

// Demi-plan à gauche de a→b (y vers le bas).
fn edge(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let d = normalize(b - a);
    return dot(p - a, vec2(-d.y, d.x));
}

fn triangle(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>) -> f32 {
    let s = sign((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x));
    return -min(min(edge(p, a, b) * s, edge(p, b, c) * s), edge(p, c, a) * s);
}

fn quad(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>, c: vec2<f32>, d: vec2<f32>) -> f32 {
    return min(triangle(p, a, b, c), triangle(p, a, c, d));
}

fn turn(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2(c * p.x + s * p.y, -s * p.x + c * p.y);
}

struct Paint {
    // Prémultiplié.
    c: vec4<f32>,
    px: f32,
}

fn add(paint: Paint, d: f32, color: vec4<f32>) -> Paint {
    let a = clamp(0.5 - d / paint.px, 0.0, 1.0) * color.a;
    return Paint(vec4(color.rgb * a, a) + paint.c * (1.0 - a), paint.px);
}

fn arc(p: vec2<f32>, r: f32, half: f32, from_deg: f32, to_deg: f32) -> f32 {
    // Angle horaire depuis le haut ; bords francs.
    let a = atan2(p.x, -p.y) * 360.0 / TAU;
    let ring = abs(length(p) - r) - half;
    let mid = 0.5 * (from_deg + to_deg);
    let over = (abs(a - mid) - 0.5 * (to_deg - from_deg)) * TAU / 360.0 * r;
    return max(ring, over);
}

fn tick(p: vec2<f32>, deg: f32, r0: f32, r1: f32, half: f32) -> f32 {
    let q = turn(p, deg * TAU / 360.0);
    return cuboid(q, vec2(0.0, -0.5 * (r0 + r1)), vec2(half, 0.5 * (r1 - r0)), 0.0);
}

const WHITE: vec4<f32> = vec4(1.0, 1.0, 1.0, 1.0);
const RED: vec4<f32> = vec4(0.78, 0.035, 0.03, 1.0);

const DIAL_ZERO: f32 = -137.5;
const DIAL_STEP: f32 = 27.5;

// p.y régime/1000, p.z début de zone rouge, p.w carburant 0-1. Unité : 120 px de maquette.
fn tachometer(paint0: Paint, p: vec2<f32>) -> Paint {
    var paint = paint0;
    let red = DIAL_ZERO + DIAL_STEP * g.p.z;
    let needle = DIAL_ZERO + DIAL_STEP * g.p.y;
    let end = 109.0;
    paint = add(paint, length(p) - 0.775, vec4(0.006, 0.009, 0.016, 0.92 * g.ink.a));
    paint = add(paint, abs(length(p) - 0.775) - 0.006, vec4(1.0, 1.0, 1.0, 0.16));
    paint = add(paint, arc(p, 0.655, 0.075, red, end), vec4(0.75, 0.06, 0.05, 0.22));
    // Couronne : pleine jusqu'à l'aiguille, voilée au-delà.
    paint = add(paint, arc(p, 0.71, 0.032, DIAL_ZERO, min(needle, red)), WHITE);
    if needle < red {
        paint = add(paint, arc(p, 0.71, 0.032, needle, red), vec4(1.0, 1.0, 1.0, 0.55));
    }
    paint = add(paint, arc(p, 0.71, 0.032, red, end), RED);
    // Graduations : milliers, puis cinquièmes.
    for (var i = 0; i <= 44; i += 1) {
        let v = f32(i) * 0.2;
        let deg = DIAL_ZERO + DIAL_STEP * v;
        if i % 5 == 0 {
            paint = add(paint, tick(p, deg, 0.62, 0.745, 0.011), vec4(0.01, 0.014, 0.022, 1.0));
            paint = add(paint, tick(p, deg, 0.61, 0.685, 0.009), select(WHITE, RED, v >= g.p.z));
        } else {
            let c = select(vec4(1.0, 1.0, 1.0, 0.45), vec4(RED.rgb, 0.8), v >= g.p.z);
            paint = add(paint, tick(p, deg, 0.635, 0.668, 0.0045), c);
        }
    }
    // Aiguille et son halo.
    let q = turn(p, needle * TAU / 360.0);
    let shaft = segment(q, vec2(0.0, -0.36), vec2(0.0, -0.735));
    let halo = exp(-shaft * 17.0) * 0.55 * step(length(p), 0.76);
    paint = add(paint, -1.0, vec4(RED.rgb, halo));
    paint = add(paint, shaft - 0.013, vec4(1.0, 0.06, 0.05, 1.0));
    // Carburant : arc extérieur, de E (bas) à H (haut).
    let low = 124.0;
    let high = 56.0;
    let level = mix(low, high, g.p.w);
    let tint = select(WHITE, vec4(1.0, 0.25, 0.02, 1.0), g.p.w < 0.15);
    paint = add(paint, arc(p, 0.955, 0.022, high, low), vec4(1.0, 1.0, 1.0, 0.25));
    paint = add(paint, arc(p, 0.955, 0.022, level, low), tint);
    for (var i = 0; i <= 8; i += 1) {
        let deg = mix(high, low, f32(i) / 8.0);
        let long = select(0.90, 0.865, i % 4 == 0);
        paint = add(paint, tick(p, deg, long, 0.978, 0.006), vec4(1.0, 1.0, 1.0, 0.85));
    }
    return paint;
}

// Virage : p.y angle (rad), p.z côté (+1 droite), p.w rayon ; q décalage, échelle, longueur.
fn bend(paint: Paint, p0: vec2<f32>) -> Paint {
    let p = vec2(-p0.x * g.p.z, p0.y) / g.q.z + g.q.xy; // Tracé à gauche, miroir à droite.
    let half = 0.17;
    let r = g.p.w;
    let a = g.p.y;
    let c = vec2(-r, 0.0);
    let v = p - c;
    let around = atan2(-v.y, v.x);
    var d = cuboid(p, vec2(0.0, 0.5), vec2(half, 0.5), 0.0);
    let past = max(-around, around - a) * r;
    d = min(d, max(abs(length(v) - r) - half, past));
    let e = c + r * vec2(cos(a), -sin(a));
    let t = vec2(-sin(a), -cos(a));
    let n = vec2(-t.y, t.x);
    let head = e + t * g.q.w;
    // Recouvrement franc entre arc, hampe et pointe.
    let local = vec2(dot(p - e, n), dot(p - e, t));
    d = min(d, cuboid(local, vec2(0.0, 0.5 * g.q.w), vec2(half, 0.5 * g.q.w + 0.03), 0.0));
    d = min(d, triangle(p, head + n * 0.42, head - n * 0.42, head + t * 0.62) - 0.03);
    return add(paint, d * g.q.z, g.ink);
}

fn heat(t: f32) -> vec3<f32> {
    // °C : bleu froid, vert dans la plage, orange puis rouge.
    let cold = vec3(0.03, 0.22, 0.85);
    let good = vec3(0.05, 0.50, 0.08);
    let warm = vec3(0.95, 0.33, 0.02);
    let hot = vec3(0.80, 0.03, 0.02);
    var c = mix(cold, good, smoothstep(30.0, 55.0, t));
    c = mix(c, warm, smoothstep(92.0, 115.0, t));
    return mix(c, hot, smoothstep(120.0, 150.0, t));
}

fn car_plan(paint0: Paint, p: vec2<f32>) -> Paint {
    var paint = paint0;
    let line = vec4(1.0, 1.0, 1.0, 0.62);
    let w = 0.022;
    let taper = 0.60 - 0.05 * smoothstep(-1.2, -1.95, p.y) - 0.03 * smoothstep(1.2, 1.95, p.y);
    let body = cuboid(p, vec2(0.0, 0.0), vec2(taper, 1.98), 0.34);
    paint = add(paint, body, vec4(0.02, 0.025, 0.035, 0.75));
    paint = add(paint, abs(body) - w, line);
    // Pare-brise, toit, lunette.
    let glass = max(abs(length(p - vec2(0.0, 0.95)) - 1.62) - w, max(abs(p.x) - 0.50, p.y));
    paint = add(paint, glass, line);
    let scuttle = max(abs(length(p - vec2(0.0, 0.62)) - 0.98) - w, max(abs(p.x) - 0.40, p.y));
    paint = add(paint, scuttle, line);
    paint = add(paint, segment(vec2(abs(p.x), p.y), vec2(0.50, -0.58), vec2(0.40, -0.26)) - w, line);
    paint = add(paint, segment(vec2(abs(p.x), p.y), vec2(0.40, -0.26), vec2(0.40, 0.95)) - w, line);
    paint = add(paint, segment(vec2(abs(p.x), p.y), vec2(0.40, 0.95), vec2(0.48, 1.42)) - w, line);
    paint = add(paint, segment(p, vec2(-0.40, 0.95), vec2(0.40, 0.95)) - w, line);
    paint = add(paint, segment(p, vec2(-0.48, 1.42), vec2(0.48, 1.42)) - w, line);
    paint = add(paint, segment(vec2(abs(p.x), p.y), vec2(0.30, -1.92), vec2(0.36, -1.02)) - w, line);
    paint = add(paint, cuboid(vec2(abs(p.x), p.y), vec2(0.70, -0.42), vec2(0.10, 0.05), 0.04), line);
    // Pneus : dégradé léger vers le bas pour le volume.
    for (var i = 0; i < 4; i += 1) {
        let x = select(-0.80, 0.80, i % 2 == 1);
        let y = select(-1.18, 1.18, i >= 2);
        let c = heat(g.q[i]) * (1.0 + 0.45 * (p.y - y));
        paint = add(paint, cuboid(p, vec2(x, y), vec2(0.17, 0.36), 0.05), vec4(c, 1.0));
    }
    return paint;
}

fn wheel(paint0: Paint, p0: vec2<f32>, r: f32, angle: f32, ink: vec4<f32>) -> Paint {
    let p = turn(p0, angle) / r;
    let ring = abs(length(p) - 0.84) - 0.14;
    let bar = max(abs(p.y - 0.02) - 0.15, abs(p.x) - 0.80);
    let post = max(abs(p.x) - 0.15, max(-p.y, p.y - 0.80));
    let hub = length(p) - 0.30;
    return add(paint0, min(min(ring, hub), min(bar, post)) * r, ink);
}

fn car_side(p: vec2<f32>) -> f32 {
    // Compacte de profil, nez à droite ; roues et vitres évidées.
    var d = quad(p, vec2(-2.15, 0.0), vec2(2.0, 0.02), vec2(2.25, 0.62), vec2(-2.2, 0.62)) - 0.08;
    d = min(d, quad(p, vec2(-1.7, -0.72), vec2(0.15, -0.76), vec2(1.15, 0.02), vec2(-2.0, 0.02)) - 0.08);
    d = min(d, quad(p, vec2(-2.35, -0.72), vec2(-1.6, -0.80), vec2(-1.6, -0.68), vec2(-2.35, -0.58)));
    let glass = min(
        quad(p, vec2(-1.45, -0.56), vec2(-0.55, -0.60), vec2(-0.55, -0.08), vec2(-1.55, -0.08)),
        quad(p, vec2(-0.38, -0.60), vec2(0.10, -0.60), vec2(0.72, -0.08), vec2(-0.38, -0.08)),
    );
    d = max(d, -glass);
    let w = vec2(abs(p.x + 0.02) - 1.32, p.y - 0.62);
    d = max(d, 0.44 - length(w));
    return min(d, length(w) - 0.34);
}

fn flag(p: vec2<f32>) -> f32 {
    let pole = segment(p, vec2(-0.72, -0.9), vec2(-0.72, 0.9)) - 0.09;
    let wave = p.y + 0.10 * sin(p.x * 3.4);
    let cloth = cuboid(vec2(p.x, wave), vec2(0.18, -0.36), vec2(0.82, 0.50), 0.0);
    let cell = floor(vec2((p.x + 0.64) / 0.41, (wave + 0.86) / 0.333));
    let odd = abs(cell.x + cell.y) % 2.0;
    return min(pole, select(cloth, max(cloth, 0.02), odd > 0.5));
}

@fragment
fn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {
    let short = min(in.size.x, in.size.y);
    let p = (in.uv - 0.5) * in.size * 2.0 / short;
    let wide = in.size / short;
    var paint = Paint(vec4(0.0), 2.0 / short);
    let ink = g.ink;
    let alt = g.alt;
    let v = g.p.y;
    switch u32(g.p.x) {
        case 1u: { // Repère d'intermédiaire.
            let head = length(p - vec2(0.0, -0.34)) - 0.60;
            let tip = triangle(p, vec2(-0.54, -0.08), vec2(0.54, -0.08), vec2(0.0, 0.97));
            paint = add(paint, max(min(head, tip), 0.25 - length(p - vec2(0.0, -0.34))), ink);
        }
        case 2u: { paint = add(paint, car_side(p), ink); }
        case 3u: { paint = add(paint, flag(p), ink); }
        case 4u: { paint = bend(paint, p); }
        case 5u: { // Thermomètre.
            paint = add(paint, abs(segment(p, vec2(0.0, -0.65), vec2(0.0, 0.3)) - 0.26) - 0.07, ink);
            paint = add(paint, length(p - vec2(0.0, 0.52)) - 0.40, ink);
            paint = add(paint, segment(p, vec2(0.0, -0.2), vec2(0.0, 0.5)) - 0.10, ink);
        }
        case 6u: { // Pneu.
            let r = length(p);
            paint = add(paint, abs(r - 0.86) - 0.09, ink);
            paint = add(paint, abs(r - 0.56) - 0.07, ink);
            paint = add(paint, abs(r - 0.24) - 0.09, ink);
        }
        case 7u: { paint = car_plan(paint, p); }
        case 9u: { // Batterie.
            let box = cuboid(p, vec2(0.0, 0.12), vec2(0.95, 0.58), 0.12);
            let pole = cuboid(vec2(abs(p.x), p.y), vec2(0.52, -0.56), vec2(0.20, 0.14), 0.0);
            let minus = cuboid(p, vec2(-0.48, 0.12), vec2(0.24, 0.08), 0.0);
            let plus = min(
                cuboid(p, vec2(0.48, 0.12), vec2(0.24, 0.08), 0.0),
                cuboid(p, vec2(0.48, 0.12), vec2(0.08, 0.24), 0.0),
            );
            paint = add(paint, max(min(box, pole), -min(minus, plus)), ink);
        }
        case 10u: { // Pompe.
            let tank = cuboid(p, vec2(-0.25, 0.0), vec2(0.50, 0.88), 0.12);
            let view = cuboid(p, vec2(-0.25, -0.45), vec2(0.30, 0.24), 0.04);
            var d = max(tank, -view);
            d = min(d, cuboid(p, vec2(-0.25, 0.88), vec2(0.66, 0.09), 0.0));
            d = min(d, segment(p, vec2(0.42, -0.72), vec2(0.72, -0.42)) - 0.07);
            d = min(d, segment(p, vec2(0.72, -0.42), vec2(0.72, 0.45)) - 0.07);
            d = min(d, segment(p, vec2(0.52, 0.55), vec2(0.72, 0.45)) - 0.07);
            d = min(d, segment(p, vec2(0.42, 0.05), vec2(0.52, 0.55)) - 0.07);
            paint = add(paint, d, ink);
        }
        case 11u: { // Barre horizontale et son curseur.
            let x = in.uv.x * wide.x * 2.0 - wide.x;
            paint = add(paint, abs(p.y) - 0.36, alt);
            let at = -wide.x + 2.0 * wide.x * v;
            paint = add(paint, max(abs(p.y) - 0.36, x - at), ink);
            paint = add(paint, cuboid(p, vec2(clamp(at, 0.13 - wide.x, wide.x - 0.13), 0.0), vec2(0.13, 1.0), 0.0), ink);
        }
        case 12u: { // Jauge verticale.
            let frame = cuboid(p, vec2(0.0), wide - 0.04, 0.28);
            paint = add(paint, frame, vec4(0.0, 0.0, 0.0, 0.35));
            let inner = cuboid(p, vec2(0.0), wide - 0.20, 0.16);
            let top = wide.y - 0.20 - 2.0 * (wide.y - 0.20) * v;
            paint = add(paint, max(inner, top - p.y), ink);
            paint = add(paint, abs(frame + 0.05) - 0.05, alt);
        }
        case 13u: { // Direction : curseur en volant, p.y de −1 à 1.
            let frame = cuboid(p, vec2(0.0), vec2(0.86, wide.y - 0.04), 0.28);
            paint = add(paint, abs(frame + 0.05) - 0.05, alt);
            let reach = wide.y - 1.15;
            for (var i = -4; i <= 4; i += 1) {
                let y = f32(i) * reach / 4.0;
                let w = select(0.18, 0.34, i % 4 == 0);
                paint = add(paint, cuboid(p, vec2(0.0, y), vec2(w, 0.035), 0.0), vec4(alt.rgb, 0.6));
            }
            let c = vec2(0.0, reach * v);
            paint = add(paint, length(p - c) - 1.0, vec4(0.012, 0.017, 0.027, 1.0));
            paint = wheel(paint, p - c, 0.98, v * 2.4, ink);
        }
        case 14u: { // Cellules de batterie : p.y charge, p.z nombre.
            let frame = cuboid(p, vec2(0.0), wide - 0.05, 0.35);
            paint = add(paint, abs(frame + 0.06) - 0.06, alt);
            let x = (p.x + wide.x - 0.28) / (2.0 * wide.x - 0.56) * g.p.z;
            let i = floor(x);
            if i >= 0.0 && i < g.p.z {
                let cell = (2.0 * wide.x - 0.56) / g.p.z;
                let c = vec2(-wide.x + 0.28 + (i + 0.5) * cell, 0.0);
                let box = cuboid(p, c, vec2(0.5 * cell - 0.07, 0.68), 0.05);
                let fill = clamp(v * g.p.z - i, 0.0, 1.0);
                paint = add(paint, box, vec4(ink.rgb, mix(0.13, 1.0, fill)));
            }
        }
        case 15u: { // Réservoir.
            let frame = cuboid(p, vec2(0.0), wide - 0.05, 0.35);
            paint = add(paint, abs(frame + 0.06) - 0.06, alt);
            let half = wide.x - 0.30;
            let inner = cuboid(p, vec2(0.0), vec2(half, 0.68), 0.10);
            paint = add(paint, max(inner, p.x + half - 2.0 * half * v), ink);
            let gap = min(abs(p.x), abs(abs(p.x) - 0.5 * half)) - 0.05;
            paint = add(paint, max(gap, inner), vec4(0.02, 0.025, 0.035, 1.0));
        }
        case 16u: { paint = tachometer(paint, p); }
        case 18u: { // Bosse.
            let d = abs(length(p - vec2(0.0, 1.05)) - 1.0) - 0.14;
            paint = add(paint, max(d, p.y - 0.62), ink);
            paint = add(paint, segment(p, vec2(0.0, -0.25), vec2(0.0, -0.62)) - 0.10, ink);
            paint = add(paint, triangle(p, vec2(-0.30, -0.55), vec2(0.30, -0.55), vec2(0.0, -0.98)), ink);
        }
        case 19u: { // Changement de revêtement : lisse en bas, granuleux en haut.
            let half = 0.62 - 0.22 * (0.5 - 0.5 * p.y);
            let road = max(abs(p.x) - half, abs(p.y) - 0.92);
            paint = add(paint, max(abs(abs(p.x) - half) - 0.05, abs(p.y) - 0.92), ink);
            paint = add(paint, max(road, -p.y), vec4(ink.rgb, 0.85));
            let cell = floor(p * 5.0);
            let shift = 0.5 * fract(cell.y * 0.5);
            let dots = length(fract(p * 5.0 + vec2(shift, 0.0)) - 0.5) / 5.0 - 0.055;
            paint = add(paint, max(max(road + 0.10, p.y + 0.10), dots), ink);
        }
        case 20u: { // Flèche fine.
            var d = segment(p, vec2(-0.85, 0.0), vec2(0.80, 0.0));
            d = min(d, segment(vec2(p.x, abs(p.y)), vec2(0.80, 0.0), vec2(0.25, 0.55)));
            paint = add(paint, d - 0.07, ink);
        }
        case 21u: { // Chevron.
            paint = add(paint, segment(vec2(p.x, abs(p.y)), vec2(0.38, 0.0), vec2(-0.32, 0.72)) - 0.12, ink);
        }
        case 22u: { // Frein à main.
            paint = add(paint, abs(length(p) - 0.58) - 0.08, ink);
            let side = abs(length(p) - 0.90) - 0.07;
            paint = add(paint, max(side, 0.55 - abs(p.x)), ink);
            paint = add(paint, segment(p, vec2(-0.12, -0.30), vec2(-0.12, 0.34)) - 0.07, ink);
            let bowl = max(abs(length(p - vec2(-0.05, -0.12)) - 0.18) - 0.07, -0.12 - p.x);
            paint = add(paint, bowl, ink);
        }
        case 23u: { // Pause.
            paint = add(paint, cuboid(vec2(abs(p.x), p.y), vec2(0.48, 0.0), vec2(0.27, 1.0), 0.06), ink);
        }
        case 24u: { paint = wheel(paint, p, 0.98, v, ink); }
        default: {}
    }
    let a = max(paint.c.a, 1e-4);
    return vec4(paint.c.rgb / a, paint.c.a);
}
