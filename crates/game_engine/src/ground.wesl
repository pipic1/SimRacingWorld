// Sol naturel : sept textures mélangées au pixel selon les parts portées par les sommets,
// recouvertes par l'orthophoto quand le projet en contient une.
//
// Les UV se déduisent de la position monde ; `uv` et `uv_b` transportent les parts de
// culture, neige, roche et éboulis (ou le profil du bord de route), `color` la teinte de l'herbe et la clarté de la roche.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct GroundParams {
    // Coin nord-ouest de la photo, puis inverse de son étendue (m).
    photo: vec4<f32>,
    // Présence de la photo ; textures détaillées ; largeur du fondu de bordure (m).
    options: vec4<f32>,
    // Emprise de la carte du ciel visible : coin, puis inverse de l'étendue.
    open: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: GroundParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var colors: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var tiled: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var surfaces: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var photo: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var photo_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var open_sky: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var open_sampler: sampler;

const GRASS: i32 = 0;
const ROCK: i32 = 1;
const SCREE: i32 = 2;
const FIELD: i32 = 3;
const SNOW: i32 = 4;
const DIRT: i32 = 5;
// Terre des talus, mêlée de pierres.
const BANK: i32 = 6;

struct Layer {
    color: vec3<f32>,
    // Relief relatif, pour que les creux se remplissent d'abord.
    height: f32,
    // Inclinaison de la normale, en espace monde.
    tilt: vec3<f32>,
    rough: f32,
    occlusion: f32,
    // Part d'herbe : son relief s'adoucit en lumière rasante.
    turf: f32,
}

// Point observé et ses dérivées, partagés par toutes les lectures.
struct Spot {
    p: vec3<f32>,
    dx: vec3<f32>,
    dy: vec3<f32>,
    // 0 près de la caméra, 1 au loin.
    far: f32,
    // Bruit qui alterne deux échelles de la même texture.
    swap: f32,
    detailed: bool,
}

fn hash(c: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(c.x) * 0x9E3779B1u) ^ (bitcast<u32>(c.y) * 0x85EBCA77u);
    h = (h ^ (h >> 15u)) * 0x2C1B3C6Du;
    h = (h ^ (h >> 12u)) * 0x297A2D39u;
    return f32((h ^ (h >> 15u)) >> 8u) / 16777215.0;
}

// Bruit de valeur dans [-1, 1].
fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let c = vec2<i32>(cell);
    let top = mix(hash(c), hash(c + vec2(1, 0)), u.x);
    let bottom = mix(hash(c + vec2(0, 1)), hash(c + vec2(1, 1)), u.x);
    return mix(top, bottom, u.y) * 2.0 - 1.0;
}

fn tap(id: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, detailed: bool) -> Layer {
    var out: Layer;
    let c = textureSampleGrad(colors, tiled, uv, id, dx, dy);
    out.color = c.rgb;
    out.height = c.a;
    out.rough = 0.95;
    out.occlusion = 1.0;
    out.turf = select(0.0, 1.0, id == GRASS);
    if detailed {
        let s = textureSampleGrad(surfaces, tiled, uv, id, dx, dy);
        out.tilt = vec3(s.xy * 2.0 - 1.0, 0.0);
        out.rough = s.z;
        out.occlusion = s.w;
    }
    return out;
}

fn blend(a: Layer, b: Layer, t: f32) -> Layer {
    var out: Layer;
    out.color = mix(a.color, b.color, t);
    out.height = mix(a.height, b.height, t);
    out.tilt = mix(a.tilt, b.tilt, t);
    out.rough = mix(a.rough, b.rough, t);
    out.occlusion = mix(a.occlusion, b.occlusion, t);
    out.turf = mix(a.turf, b.turf, t);
    return out;
}

// Texture à deux échelles et deux orientations : aucune répétition ne s'aligne.
// Au loin (`spot.far > 0.75`), un seul échantillon suffit : bande passante divisée par 2.
fn varied(id: i32, tile: f32, p: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, spot: Spot) -> Layer {
    let k = 1.0 / tile;
    if !spot.detailed || spot.far > 0.75 {
        return tap(id, p * k, dx * k, dy * k, spot.detailed);
    }
    let near = tap(id, p * k, dx * k, dy * k, true);
    let r = mat2x2<f32>(0.754, 0.657, -0.657, 0.754) * (k * 0.43);
    var wide = tap(id, r * p + 0.37, r * dx, r * dy, true);
    // Retour de la normale dans le repère non tourné ; relief plus doux, car étiré.
    let t = wide.tilt.xy * vec2(1.0, -1.0);
    wide.tilt = vec3(vec2(0.754 * t.x + 0.657 * t.y, 0.657 * t.x - 0.754 * t.y), 0.0) * 0.8;
    return blend(near, wide, mix(0.1 + 0.55 * smoothstep(-0.35, 0.35, spot.swap), 0.6, spot.far));
}

// Vue de dessus ; l'axe vertical de la texture suit le sud.
fn flat_layer(id: i32, tile: f32, spot: Spot) -> Layer {
    var out = varied(id, tile, spot.p.xz, spot.dx.xz, spot.dy.xz, spot);
    out.tilt = vec3(out.tilt.x, 0.0, -out.tilt.y);
    return out;
}

// Projection selon la pente : une paroi n'étire pas sa texture.
fn cliff_layer(id: i32, tile: f32, spot: Spot, normal: vec3<f32>) -> Layer {
    var out = flat_layer(id, tile, spot);
    let w = pow(abs(normal), vec3(4.0));
    let side = smoothstep(0.12, 0.4, (w.x + w.z) / (w.x + w.y + w.z));
    if !spot.detailed || side <= 0.0 || spot.far > 0.7 {
        return out;
    }
    var wall: Layer;
    if w.x > w.z {
        let flip = vec2(1.0, -1.0);
        wall = varied(id, tile, spot.p.zy * flip, spot.dx.zy * flip, spot.dy.zy * flip, spot);
        wall.tilt = vec3(0.0, wall.tilt.y, wall.tilt.x);
    } else {
        let flip = vec2(1.0, -1.0);
        wall = varied(id, tile, spot.p.xy * flip, spot.dx.xy * flip, spot.dy.xy * flip, spot);
        wall.tilt = vec3(wall.tilt.x, wall.tilt.y, 0.0);
    }
    let pick = clamp(0.5 + 3.0 * (side - 0.5) + 1.6 * (wall.height - out.height), 0.0, 1.0);
    return blend(out, wall, pick);
}

// Part effective d'un sol : la frontière à 0,5 devient irrégulière et suit le relief.
fn presence(weight: f32, ragged: f32, height: f32, softness: f32) -> f32 {
    let free = 4.0 * weight * (1.0 - weight);
    let w = weight + free * (0.34 * ragged + 0.3 * (height - 0.5));
    return smoothstep(0.5 - softness, 0.5 + softness, w);
}

// Bosselé de l'accotement, en mètres : 3 à 6 cm de creux et de mottes.
fn lumps(q: vec2<f32>) -> f32 {
    return 0.030 * noise(q / 1.15 + 4.0) + 0.011 * noise(q / 0.47 + 19.0);
}

// Profil des ornières : 1 au fond.
fn ruts(q: vec2<f32>, l: f32, half: f32) -> f32 {
    let wander = 0.22 * noise(q / 23.0 + 9.0);
    let a = abs(l - wander);
    let main_rut = exp(-pow((a - 0.8) / 0.3, 2.0));
    let second = 0.55 * exp(-pow((a - 1.95) / 0.38, 2.0)) * smoothstep(2.2, 2.8, half);
    return max(main_rut, second);
}

// Cailloux : inclinaison de la facette, part de pierre visible, tirage par pierre.
fn aggregate(p: vec2<f32>) -> vec4<f32> {
    let cell = floor(p);
    var best = 9.0;
    var towards = vec2(0.0);
    var draw = 0.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let c = vec2<i32>(cell) + vec2(i, j);
            let r = hash(c);
            let at = vec2<f32>(c) + 0.5 + 0.8 * (vec2(r, hash(c + vec2(57, 113))) - 0.5);
            let d = p - at;
            if dot(d, d) < best {
                best = dot(d, d);
                towards = d;
                draw = fract(r * 7.31);
            }
        }
    }
    return vec4(towards, smoothstep(0.62, 0.3, sqrt(best)), draw);
}

// <bas-cote> Copie identique dans `tarmac.wesl` et `ground.wesl` (testée dans `ground.rs`) : la
// même terre, en coordonnées monde, des deux côtés du bord du bitume, sinon la couture se voit.
struct Rim {
    color: vec3<f32>,
    height: f32,
    tilt: vec2<f32>,
}

fn rim_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let c = vec2<i32>(cell);
    let top = mix(hash(c), hash(c + vec2(1, 0)), u.x);
    let bottom = mix(hash(c + vec2(0, 1)), hash(c + vec2(1, 1)), u.x);
    return mix(top, bottom, u.y);
}

fn rim_soil(q: vec2<f32>, footprint: f32) -> Rim {
    let broad = 0.65 * rim_noise(q / 2.7 + 3.0) + 0.35 * rim_noise(q / 1.1 + 27.0);
    let clods = 0.6 * rim_noise(q / 0.31 + 8.0) + 0.4 * rim_noise(q / 0.13 + 41.0);
    let see_grit = 1.0 - smoothstep(0.35, 1.4, footprint / 0.030);
    let grit = mix(0.5, 0.6 * rim_noise(q / 0.050 + 5.0) + 0.4 * rim_noise(q / 0.022 + 9.0), see_grit);
    // Terre claire et sèche par plaques, plus sombre et humide ailleurs.
    var color = mix(vec3(0.092, 0.073, 0.052), vec3(0.168, 0.137, 0.101), smoothstep(0.22, 0.78, 0.6 * broad + 0.4 * clods));
    color *= 0.50 + 0.30 * clods + 0.74 * grit;
    // Cailloux de deux tailles, serrés par endroits.
    let see = 1.0 - smoothstep(0.35, 1.4, footprint / 0.034);
    var small = vec4(0.0);
    if see > 0.0 {
        small = aggregate(q / 0.034 + 0.3 * vec2(clods, broad));
        small.z *= see * smoothstep(0.50, 0.62, small.w + 0.5 * (broad - 0.5));
    }
    let see_big = 1.0 - smoothstep(0.35, 1.4, footprint / 0.085);
    var big = vec4(0.0);
    if see_big > 0.0 {
        big = aggregate(q / 0.085 + 0.4 * vec2(broad, clods) + 13.0);
        big.z *= see_big * smoothstep(0.80, 0.86, big.w + 0.3 * (broad - 0.5));
    }
    color = mix(color, vec3(0.165, 0.152, 0.130) * (0.55 + 0.75 * fract(small.w * 9.7)), 0.75 * small.z);
    color = mix(color, vec3(0.175, 0.162, 0.140) * (0.60 + 0.60 * fract(big.w * 13.7)), 0.85 * big.z);
    let tilt = 0.6 * small.z * small.xy + 0.8 * big.z * big.xy
        + 0.30 * vec2(rim_noise(q / 0.16 + 2.0) - 0.5, rim_noise(q / 0.16 + 37.0) - 0.5);
    return Rim(color, clamp(0.55 * clods + 0.20 * grit + 0.30 * max(small.z, big.z), 0.0, 1.0), tilt);
}
// </bas-cote>

// Herbe jaunie et clairsemée, à la lisière d'une terre nue.
fn parched(meadow: Layer, t: f32) -> Layer {
    var out = meadow;
    out.color = mix(out.color, vec3(1.42, 1.10, 0.62) * luminance(out.color), 0.75 * t);
    return out;
}

// Bord de route et chaussées meubles, de l'axe vers la prairie : gravier tassé en ornières
// plus claires, pierres libres au milieu et sur les bords, terre, puis herbe.
fn roadside(meadow: Layer, spot: Spot, l: f32, half: f32, kind: f32, gravel: f32, ragged: f32) -> Layer {
    let q = spot.p.xz;
    let jitter = 0.3 * ragged + 0.16 * noise(q / 0.45);
    let edge = abs(l) - half + jitter;
    // L'herbe a tout repris au rebord de l'accotement : le raccord au terrain ne se voit pas.
    let bare = max(gravel - 0.95, 0.1);
    var earth = flat_layer(DIRT, 3.0, spot);
    earth.color *= vec3(1.35, 1.25, 1.15);
    // Terre poussiéreuse de bas-côté, sans orange ; `tarmac.wesl` finit sur la même teinte.
    earth.color = mix(vec3(luminance(earth.color)) * vec3(1.14, 0.99, 0.80), earth.color, 0.35);
    var stones = flat_layer(SCREE, 3.0, spot);
    stones.color *= vec3(1.08, 0.96, 0.78);

    // Lisière de terre et gravier en height-blending serré : l'herbe mord par touffes irrégulières.
    let soil_mask = smoothstep(0.28, -0.10, edge - bare);
    // Le long du bitume, le gravillon arraché par les roues recouvre la terre par plaques.
    let spill = step(kind, 0.5) * smoothstep(0.34, -0.02, abs(l) - half + 0.32 * ragged);
    let soil_h = clamp((stones.height - earth.height + 2.0 * soil_mask - 1.0) / 0.22 + 0.5, 0.0, 1.0);
    var soil = blend(earth, stones, max(soil_h * step(0.01, soil_mask), 0.75 * spill));
    // Contre le bitume, la terre de `tarmac.wesl` continue, puis cède par plaques.
    if kind < 0.5 {
        let out_by = abs(l) - half;
        let keep = 1.0 - smoothstep(0.25, 1.0, out_by + 0.55 * ragged * smoothstep(0.02, 0.35, out_by));
        if keep > 0.0 {
            let rim = rim_soil(q, max(length(spot.dx.xz), length(spot.dy.xz)));
            let lead = clamp(keep + 0.9 * (rim.height - soil.height) * 4.0 * keep * (1.0 - keep), 0.0, 1.0);
            var same: Layer;
            same.color = rim.color;
            same.height = 0.5;
            same.tilt = vec3(rim.tilt.x, 0.0, rim.tilt.y);
            same.rough = 0.95;
            same.occlusion = 1.0;
            soil = blend(soil, same, lead);
        }
    }
    // Touffes isolées dans la terre, mottes nues dans l'herbe : la lisière n'est jamais une ligne.
    let tufts = 0.34 * noise(q / 0.24 + 6.0) + 0.24 * noise(q / 0.095 + 15.0);
    // Langues d'herbe qui montent vers le bitume, terre qui descend dans le fossé.
    let wander = 0.42 * noise(q / 1.7 + 12.0) + 0.22 * noise(q / 0.7 + 33.0);
    // Tout s'éteint au bord du ruban : au-delà, c'est le sol du talus qui reprend.
    let within = smoothstep(max(gravel, 1.2), max(gravel, 1.2) - 0.45, abs(l) - half);
    let verge_mask = within * smoothstep(1.15, 0.0, edge - bare + (tufts + wander) * smoothstep(0.0, 0.25, abs(l) - half));
    let verge_h = clamp((soil.height - meadow.height + 2.0 * verge_mask - 1.0) / 0.50 + 0.5, 0.0, 1.0);
    let dry = smoothstep(1.9, 0.5, edge - bare + 0.3 * ragged) * within;
    var out = blend(parched(meadow, dry), soil, verge_h * step(0.01, verge_mask));
    if kind < 0.5 {
        return out;
    }
    let rut = ruts(q, l, half);
    if kind > 2.5 {
        // Chemin d'herbe : seules les ornières sont à nu.
        return blend(out, blend(meadow, earth, smoothstep(0.35, 0.75, rut + 0.3 * ragged)), smoothstep(0.2, -0.2, edge));
    }
    let loose = smoothstep(0.5, 0.0, rut) * smoothstep(-1.1, 0.0, abs(l) - half);
    let packed = clamp(0.3 + 0.6 * rut - 0.35 * loose + 0.35 * ragged + 0.2 * (kind - 1.0), 0.0, 1.0);
    var track = blend(stones, earth, smoothstep(0.25, 0.8, packed + 0.35 * (0.5 - stones.height)));
    track.color *= mix(vec3(1.0), vec3(1.28, 1.22, 1.15), rut) * (1.0 - 0.2 * loose);
    // Terre de montagne : grise plutôt qu'orange.
    track.color = mix(vec3(luminance(track.color)) * vec3(1.06, 1.0, 0.90), track.color, 0.50);
    // Cailloux roulés : gros au milieu et sur les bords, gravillon jusque dans les ornières.
    if spot.detailed {
        let footprint = max(length(spot.dx.xz), length(spot.dy.xz));
        let big = aggregate(q / 0.085 + 0.3 * ragged);
        let small = aggregate(q / 0.026);
        let keep = smoothstep(0.62 - 0.45 * loose, 0.72 - 0.45 * loose, big.w);
        let see_big = (1.0 - smoothstep(0.35, 1.3, footprint / 0.085)) * keep;
        let see_small = (1.0 - smoothstep(0.35, 1.3, footprint / 0.026)) * (1.0 - 0.45 * rut);
        track.color *= mix(1.0, mix(0.62, 0.85 + 0.6 * small.w, small.z), 0.75 * see_small);
        let stone = luminance(track.color) * vec3(1.02, 1.0, 0.95) * (0.75 + 0.9 * fract(big.w * 13.7));
        track.color = mix(track.color, stone, 0.85 * big.z * see_big);
        track.color *= 1.0 - 0.45 * see_big * smoothstep(0.05, 0.5, big.z) * (1.0 - big.z);
        track.tilt += 0.9 * see_big * big.z * vec3(big.x, 0.0, big.y) + 0.45 * see_small * vec3(small.x, 0.0, small.y);
    }
    track.tilt *= mix(1.0, 0.45, rut);
    track.occlusion *= 1.0 - 0.12 * loose;
    return blend(out, track, smoothstep(0.3, -0.2, edge));
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let normal = normalize(in.world_normal);
    var spot: Spot;
    spot.p = in.world_position.xyz;
    spot.dx = dpdx(spot.p);
    spot.dy = dpdy(spot.p);
    let distance = length(view.world_position - spot.p);
    spot.far = smoothstep(15.0, 110.0, distance);
    spot.detailed = params.options.y > 0.5;
    let q = spot.p.xz;
    let fine = noise(q / 1.7);
    let medium = noise(q / 7.3 + 11.0);
    let broad = noise(q / 31.0 + 5.0);
    let wide = noise(q / 143.0 + 3.0);
    spot.swap = 0.7 * medium + 0.4 * fine;

    let along_road = in.uv.x < -1.0;
    let parts = select(vec4(in.uv, in.uv_b), vec4(0.0), along_road);
    let field = parts.x;
    let snow = parts.y;
    let rock = parts.z;
    let scree = parts.w;
    let stone = in.color.a;
    let ragged = 0.45 * fine + 0.4 * medium + 0.3 * broad;
    let softness = mix(0.13, 0.3, spot.far);

    // L'herbe brute sert deux fois : ici et, plus bas, comme grain de la photo aérienne.
    let blades = flat_layer(GRASS, 3.0, spot);
    var ground = blades;
    // Le creux entre les brins compte autant que leur couleur : sans lui, un vert vif fait plastique.
    let nap = clamp(luminance(ground.color) / 0.071, 0.25, 2.4);
    ground.color *= mix(1.0, nap, 0.75);
    // Prairie : plaques plus sèches, plus rases ou plus grasses, en gardant une herbe verte.
    let patchy = 0.5 * broad + 0.3 * medium + 0.35 * wide;
    ground.color *= in.color.rgb * mix(vec3(0.76, 0.98, 0.66), vec3(1.10, 1.18, 0.80), 0.5 + 0.5 * patchy);
    let grey = luminance(ground.color);
    // Vert vif en plaine, olive en altitude.
    let lush = smoothstep(1700.0, 1000.0, spot.p.y);
    let straw = smoothstep(0.30, 0.88, 0.8 * broad + 0.5 * medium + 0.4 * wide);
    // Vert d'alpage et prés d'Auvergne : tirant sur l'olive et le foin doré par grandes plaques.
    ground.color = mix(ground.color, vec3(1.22, 1.08, 0.58) * grey, (0.34 + 0.42 * straw) * mix(1.0, 0.88, lush));
    // En plaine, une herbe de bord de route : terne et mûre, jamais fluorescente.
    ground.color *= mix(vec3(1.0), vec3(0.88, 0.80, 0.90), lush);
    // Dans un pré, brins secs et tiges se mêlent partout au vert : moins de couleur pure.
    ground.color = mix(ground.color, vec3(1.16, 1.02, 0.66) * luminance(ground.color), 0.42);
    // Herbe grasse légèrement satinée, herbe sèche tout à fait mate.
    let moist = (1.0 - straw) * smoothstep(-0.25, 0.45, 0.6 * medium - 0.5 * broad);
    ground.rough = mix(0.98, 0.84, moist);
    // Touffes et creux d'ombre : gardent du grain là où les brins dessinés s'arrêtent.
    let slant = 1.0 - normal.y;
    let clump = 0.6 * noise(q / 0.62 + 2.0) + 0.55 * fine + 0.25 * noise(q / 3.4 + 21.0);
    let veil = 1.0 - smoothstep(140.0, 420.0, distance);
    ground.color *= 1.0 + (0.42 * clump - 0.10) * veil;
    ground.color = mix(ground.color, vec3(1.36, 1.14, 0.62) * grey, 0.34 * smoothstep(0.30, 0.92, clump) * veil * mix(1.0, 0.55, lush));
    // Sentes de bétail, à flanc de pente, qui suivent les courbes de niveau.
    let level = spot.p.y / 1.15 + 0.9 * medium + 0.35 * fine;
    let trod = smoothstep(0.72, 0.98, abs(2.0 * fract(level) - 1.0)) * smoothstep(0.05, 0.16, slant) * smoothstep(-0.2, 0.4, broad + 0.4 * medium);
    let bald = smoothstep(0.62, 0.95, 0.55 * noise(q / 4.6 + 31.0) + 0.45 * fine + 0.45 * wide);
    let worn = max(0.55 * trod * veil, 0.8 * bald) * mix(1.0, 0.55, lush) * smoothstep(0.35, 0.05, max(rock, field));
    if worn > 0.02 && distance < 350.0 {
        var soil = flat_layer(DIRT, 3.0, spot);
        soil.color *= vec3(1.25, 1.16, 1.02);
        ground = blend(ground, soil, clamp(worn + 0.4 * (soil.height - ground.height), 0.0, 1.0) * smoothstep(0.02, 0.2, worn));
    }
    if scree > 0.02 {
        var layer = cliff_layer(SCREE, 3.0, spot, normal);
        layer.color *= 0.55 * stone * (1.0 + 0.16 * patchy);
        ground = blend(ground, layer, presence(scree, ragged, layer.height, softness));
    }
    if rock > 0.02 {
        var layer = cliff_layer(ROCK, 4.0, spot, normal);
        layer.color *= stone * (1.0 + 0.2 * patchy);
        // Talus de basse altitude : terre à nu entre les blocs.
        // Les blocs eux-mêmes sont des modèles posés dessus.
        let earthy = smoothstep(1.7, 1.1, stone) * smoothstep(-1.25, -0.8, medium + 0.5 * fine - 0.6 * (layer.height - 0.5));
        if earthy > 0.01 {
            var earth = cliff_layer(BANK, 2.4, spot, normal);
            // Ravines : la terre fraîche, plus sombre, alterne avec la terre sèche.
            earth.color *= 1.0 + 0.22 * fine + 0.16 * medium;
            layer = blend(layer, earth, 0.92 * earthy);
        }
        // Entre l'herbe et la terre du talus : herbe sèche, puis mélange par touffes.
        let fringe = smoothstep(0.08, 0.50, rock + 0.10 * ragged);
        ground = parched(ground, fringe);
        let tufts = 0.45 * noise(q / 0.33 + 6.0) + 0.30 * noise(q / 0.12 + 15.0);
        let loose = softness + 0.12 * (1.0 - spot.far);
        ground = blend(ground, layer, presence(rock, ragged + tufts * (1.0 - spot.far), layer.height, loose));
    }
    if field > 0.02 {
        var layer = flat_layer(FIELD, 5.0, spot);
        // Culture : chaume doré, blé vert ou terre labourée.
        layer.color *= in.color.rgb;
        ground = blend(ground, layer, presence(field, 0.6 * ragged, layer.height, softness));
    }
    if snow > 0.02 {
        // La neige comble les creux : elle tient d'abord là où le sol est bas.
        let layer = flat_layer(SNOW, 5.0, spot);
        let below = ground.height;
        ground = blend(ground, layer, presence(snow, ragged, 1.0 - below, softness));
    }

    if along_road {
        ground = roadside(ground, spot, in.uv.x + 40.0, in.uv.y, in.uv_b.x, in.uv_b.y, ragged);
    }

    if params.options.x > 0.5 {
        let place = (q - params.photo.xy) * params.photo.zw;
        let margin = min(place, 1.0 - place) / params.photo.zw;
        let inside = min(margin.x, margin.y) + params.options.z * 0.3 * (medium + broad);
        var cover = smoothstep(0.0, params.options.z, inside);
        if cover > 0.01 {
            let uv = clamp(place, vec2(0.0), vec2(1.0));
            let seen = textureSample(photo, photo_sampler, uv).rgb;
            // Le grain procédural module la photo, trop grossière de près. Sous l'herbe de la
            // photo, celui de l'herbe ; ailleurs, celui des cailloux.
            let light = luminance(seen);
            let green = smoothstep(0.0, 0.12, (seen.g - max(seen.r * 0.85, seen.b * 0.95)) / max(light, 0.01));
            let coarse = 1.0 - smoothstep(0.35, 0.65, green + 0.25 * ragged);
            var grain = blades;
            grain.color /= vec3(0.058, 0.08, 0.021);
            if coarse > 0.0 {
                var gravel = flat_layer(SCREE, 3.0, spot);
                gravel.color /= 0.163;
                grain = blend(grain, gravel, coarse);
            }
            if field > 0.02 {
                var stubble = flat_layer(FIELD, 5.0, spot);
                stubble.color /= vec3(0.135, 0.088, 0.048);
                grain = blend(grain, stubble, smoothstep(0.35, 0.65, field));
            }
            let tone = clamp(luminance(grain.color), 0.25, 2.4);
            let close = 1.0 - smoothstep(25.0, 260.0, distance);
            // Tout près, un peu de la couleur propre de la texture évite l'aplat.
            let hue = clamp(grain.color / max(luminance(grain.color), 0.05), vec3(0.6), vec3(1.6));
            var painted = seen * mix(1.0, tone, mix(0.35, 0.95, close)) * mix(vec3(1.0), hue, 0.35 * close);
            painted *= 1.0 + 0.1 * patchy;
            // Chaume : blond pâle, que la correction de la photo pousserait vers l'orange.
            let blond = smoothstep(0.35, 0.65, field) * smoothstep(-0.02, 0.06, (seen.r - seen.g) / max(light, 0.01));
            painted = mix(painted, vec3(1.24, 1.0, 0.60) * 1.45 * luminance(painted), 0.8 * blond);
            // Bord de route : la photo y montre souvent la chaussée réelle, seul le vert compte.
            if along_road {
                cover *= (1.0 - coarse) * smoothstep(0.4, 1.4, abs(in.uv.x + 40.0) - in.uv.y);
            }
            // Sur une pente, la photo vue du dessus s'étire : la pierre reste visible.
            let stony = smoothstep(0.35, 0.65, max(rock, scree) + 0.2 * ragged);
            let steep = 1.0 - smoothstep(0.74, 0.86, normal.y);
            cover *= 1.0 - max(stony * (1.0 - smoothstep(80.0, 250.0, distance)), 0.9 * steep);
            // Une photo d'été ne montre pas la neige que le projet demande.
            cover *= 1.0 - 0.85 * smoothstep(0.4, 0.7, snow);
            // Une photo aérienne est voilée : assombrie et ravivée, elle cesse de paraître blanche.
            painted = max(mix(vec3(luminance(painted)), painted, 1.18) * 0.78, vec3(0.0));
            // Les prés y gardent leur équilibre naturel sans virer au vert uniforme.
            painted = mix(painted, max(mix(vec3(luminance(painted)), painted, 1.14), vec3(0.0)) * vec3(1.02, 1.01, 0.88), green * lush * (1.0 - blond));
            var shown = grain;
            shown.color = painted;
            ground = blend(ground, shown, cover);
        }
    }

    pbr.material.base_color = vec4(ground.color, 1.0);
    pbr.material.perceptual_roughness = clamp(ground.rough, 0.84, 1.0);
    // Terre, sable et herbe secs ne renvoient presque aucun reflet.
    pbr.material.reflectance = vec3(0.08);
    pbr.material.metallic = 0.0;
    // L'occlusion d'écran est déjà dans `pbr` : la matière la complète.
    let sky = textureSampleLevel(open_sky, open_sampler, (q - params.open.xy) * params.open.zw, 0.0).r;
    // Sous-bois dense : sol plus sombre et brunâtre (litière d'aiguilles / humus).
    let duff = mix(vec3(0.56, 0.52, 0.44), vec3(1.0), smoothstep(0.16, 0.54, sky));
    pbr.material.base_color = vec4(ground.color * duff, 1.0);
    // Le peu qui reste vient des alentours : plus chaud que le bleu du ciel.
    pbr.diffuse_occlusion *= ground.occlusion * mix(vec3(1.06, 1.0, 0.86), vec3(1.0), sky) * sky;
    if spot.detailed {
        // Sous les phares ou un soleil bas, des brins trop creusés font un papier froissé : la
        // moitié du relief de l'herbe suffit de face, le quart en vue rasante.
        let facing = clamp(dot(normal, pbr.V), 0.0, 1.0);
        let nap_relief = mix(1.0, mix(0.22, 0.50, smoothstep(0.10, 0.55, facing)), ground.turf);
        var tilt = ground.tilt * nap_relief * (1.0 - 0.5 * spot.far);
        if along_road && in.color.a > 0.01 {
            // Pente exacte du bosselé : les dérivées d'écran y mettraient des facettes.
            let e = 0.06;
            let here = lumps(q);
            let rise = vec2(lumps(q + vec2(e, 0.0)) - here, lumps(q + vec2(0.0, e)) - here) / e;
            tilt -= in.color.a * (1.0 - spot.far) * vec3(rise.x, 0.0, rise.y);
        }
        pbr.N = normalize(normal + tilt);
    }
    // Ornières et cordon central en relief + micro-parallaxe bornée (< 25 m) pour accrocher la lumière rasante.
    let lateral = in.uv.x + 40.0;
    let dug = ruts(q, lateral, in.uv.y) * (1.0 - smoothstep(in.uv.y - 0.4, in.uv.y, abs(lateral)));
    let loose_road = along_road && in.uv_b.x > 0.5;
    let pom_fade = 1.0 - smoothstep(14.0, 25.0, distance);
    let pom_relief = select(0.0, (ground.height - 0.5) * 0.045 * pom_fade * (1.0 - ground.turf), spot.detailed && pom_fade > 0.0);
    let depth = select(pom_relief, -0.085 * dug + 0.02 * dug * fine + pom_relief, loose_road);
    let r1 = cross(spot.dy, pbr.N);
    let r2 = cross(pbr.N, spot.dx);
    let det = dot(spot.dx, r1);
    let slope = sign(det) * (dpdx(depth) * r1 + dpdy(depth) * r2);
    if (loose_road || pom_fade > 0.0) && abs(det) > 1e-9 {
        pbr.N = normalize(abs(det) * pbr.N - slope);
    }
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
