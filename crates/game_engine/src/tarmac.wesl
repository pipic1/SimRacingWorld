// Asphalte de rallye. `uv.x` est l'écart à l'axe en tuiles de 1,5 m, `uv.y` l'abscisse.
// Alpha des sommets (`road.rs`) : [0, 1] = corde de virage, 20 - d = rue dont la bordure est à
// d mètres, 40 = bordure, 60 = trottoir (`uv.x` y suit le profil depuis le pied de bordure).

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::view,
    pbr_bindings::{base_color_texture, base_color_sampler, normal_map_texture, normal_map_sampler},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct TarmacParams {
    // x = demi-largeur (m), y = humidité, z = largeur accotement gravier (fraction), w = bruit de bord.
    road: vec4<f32>,
    // Emprise de la carte du ciel visible : coin, puis inverse de l'étendue.
    open: vec4<f32>,
    // x = usure des lignes blanches, y = rugosité gravier, z = netteté height-blend, w = cordes de virage.
    edge: vec4<f32>,
    // Vieil enrobé : x = demi-largeur des joints ouverts (m), y = part des tronçons fendus en
    // travers, z = part de la couleur d'origine gardée, w = éclaircissement.
    aged: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: TarmacParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var open_sky: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var open_sampler: sampler;

const TILE: f32 = 1.5;

fn hash(c: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(c.x) * 0x9E3779B1u) ^ (bitcast<u32>(c.y) * 0x85EBCA77u);
    h = (h ^ (h >> 15u)) * 0x2C1B3C6Du;
    h = (h ^ (h >> 12u)) * 0x297A2D39u;
    return f32((h ^ (h >> 15u)) >> 8u) / 16777215.0;
}

// Bruit de valeur dans [0, 1].
fn noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let c = vec2<i32>(cell);
    let top = mix(hash(c), hash(c + vec2(1, 0)), u.x);
    let bottom = mix(hash(c + vec2(0, 1)), hash(c + vec2(1, 1)), u.x);
    return mix(top, bottom, u.y);
}

// FBM 3 octaves dans [0, 1] pour les découpes naturelles de bord et l'usure de peinture.
fn fbm(p: vec2<f32>) -> f32 {
    return 0.55 * noise(p) + 0.30 * noise(p * 2.13 + vec2(17.3, 9.1)) + 0.15 * noise(p * 4.71 + vec2(5.7, 31.4));
}

// Height-blending serré : les reliefs (cailloux, terre, granulats) s'imbriquent au lieu d'un fondu flou.
fn height_lerp(h_a: f32, h_b: f32, mask: f32, sharpness: f32) -> f32 {
    let a = h_a + (1.0 - mask);
    let b = h_b + mask;
    let s = max(sharpness, 0.02);
    return clamp((b - a) / s + 0.5, 0.0, 1.0);
}

// Granulats enrobés : inclinaison de la facette, part de pierre visible, tirage par pierre.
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

// Distance à la frontière la plus proche d'un pavage irrégulier : le tracé des fissures.
fn seam(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    var first = 9.0;
    var second = 9.0;
    for (var j = -1; j <= 1; j++) {
        for (var i = -1; i <= 1; i++) {
            let c = vec2<i32>(cell) + vec2(i, j);
            let d = distance(p, vec2<f32>(c) + vec2(hash(c), hash(c + vec2(31, 71))));
            second = min(second, max(first, d));
            first = min(first, d);
        }
    }
    return second - first;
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

struct Stone {
    color: vec3<f32>,
    rough: f32,
    // Part du relief des granulats gardée.
    relief: f32,
    shade: f32,
}

// Bordure en éléments de béton de 1 m. `s` = (profil développé, abscisse) : face jusqu'à 0,11 m,
// arête abattue jusqu'à 0,14 m, puis dessus.
fn kerb(s: vec2<f32>, side: i32, step_along: f32, chips: vec4<f32>, see: f32) -> Stone {
    let id = vec2(i32(floor(s.y)), side);
    let draw = hash(id + vec2(0, 300));
    let blotch = fbm(vec2(s.x * 3.0, s.y) / 0.21 + vec2(7.0, 3.0));
    let broad = noise(s.yy / vec2(2.7, 1.0) + vec2(11.0, f32(side) * 9.0));
    // Chaque élément a sa teinte ; un sur huit, remplacé, est plus clair.
    var color = vec3(0.285, 0.275, 0.255) * (0.78 + 0.34 * draw + 0.22 * step(0.875, hash(id + vec2(0, 700))));
    color *= 0.74 + 0.52 * blotch;
    color *= mix(1.0, 0.80 + 0.34 * chips.w, 0.7 * chips.z * see);

    // Joint de mortier creux d'un centimètre, encrassé sur quelques centimètres autour.
    let to_joint = min(fract(s.y), 1.0 - fract(s.y));
    let joint = (1.0 - smoothstep(0.005, 0.009 + step_along, to_joint)) * min(1.0, 0.03 / max(step_along, 0.001));
    let halo = 1.0 - smoothstep(0.0, 0.05 + 0.05 * blotch + step_along, to_joint);
    color *= 1.0 - 0.30 * halo;
    color = mix(color, vec3(0.030, 0.029, 0.022), 0.92 * joint);

    // Saleté remontée du caniveau, traces noires de pneus sur la face, arête épaufrée.
    let splash = smoothstep(0.085, 0.005, s.x + 0.07 * (blotch - 0.5));
    color = mix(color, vec3(0.040, 0.034, 0.026), 0.82 * splash);
    let scuff = smoothstep(0.60, 0.78, broad) * smoothstep(0.03, 0.06, s.x) * smoothstep(0.17, 0.12, s.x)
              * smoothstep(0.30, 0.55, noise(vec2(s.x / 0.012, s.y / 0.35)));
    color *= 1.0 - 0.62 * scuff;
    let chip = smoothstep(0.70, 0.78, noise(vec2(s.y / 0.07, draw * 40.0))) * smoothstep(0.028, 0.012, abs(s.x - 0.125));
    color = mix(color, vec3(0.34, 0.31, 0.26), 0.55 * chip);
    // Le dos de la bordure retient terre et mousse contre le trottoir.
    let back = smoothstep(0.225, 0.262, s.x + 0.03 * (blotch - 0.5));
    color = mix(color, mix(vec3(0.050, 0.044, 0.032), vec3(0.045, 0.058, 0.022), broad), 0.75 * back);

    return Stone(color, mix(0.80, 0.93, blotch) - 0.12 * scuff, 0.55, 1.0 - 0.45 * max(joint, 0.6 * splash));
}

// Trottoir en enrobé clair vieilli : mêmes coordonnées que `kerb`, à partir de 0,27 m.
fn footway(s: vec2<f32>, q: vec2<f32>, paving: vec3<f32>, footprint: f32) -> Stone {
    let broad = fbm(q / 1.9 + vec2(3.0, 8.0));
    let blotch = fbm(q / 0.27 + vec2(21.0, 4.0));
    var color = paving * (0.95 + 0.75 * broad) * (0.84 + 0.32 * blotch);
    var rough = mix(0.76, 0.93, 0.5 * broad + 0.5 * blotch);
    // Tranchées rebouchées d'un enrobé plus noir, de loin en loin.
    let bay = floor(s.y / 9.0);
    let place = vec2(i32(bay), 17);
    let from_mid = abs(s.y - (bay + 0.3 + 0.4 * hash(place)) * 9.0) - (0.35 + 0.9 * hash(place + vec2(5, 80)));
    let mend = step(0.55, hash(vec2(i32(bay), 411))) * smoothstep(0.02 + footprint, 0.0, from_mid + 0.03 * (blotch - 0.5));
    color *= 1.0 - 0.36 * mend;
    // Fissures, chewing-gums et coulures.
    let crack = smoothstep(0.50, 0.66, broad) * smoothstep(0.020 + 0.8 * footprint, 0.006, seam(q / 0.9 + 0.2 * vec2(blotch, broad)));
    color *= 1.0 - 0.60 * crack;
    let gum = aggregate(q / 0.31);
    color *= 1.0 - 0.35 * step(0.80, gum.w) * (1.0 - smoothstep(0.05, 0.08 + footprint / 0.31, length(gum.xy)));
    // Terre et mousse contre la bordure, puis terre du jardin qui mange l'autre rive.
    let soil = max(
        smoothstep(0.36, 0.28, s.x + 0.12 * (blotch - 0.5)),
        smoothstep(0.86, 1.10, s.x + 0.42 * (blotch - 0.5) + 0.25 * (broad - 0.5)),
    );
    let earth = mix(vec3(0.105, 0.084, 0.060), vec3(0.060, 0.070, 0.030), smoothstep(0.45, 0.7, broad)) * (0.6 + 0.8 * blotch);
    color = mix(color, earth, 0.80 * soil);
    rough = mix(rough, 0.95, soil);
    return Stone(color, rough, 1.0, 1.0 - 0.3 * crack);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let p = in.world_position.xyz;
    let q = p.xz;
    let distance = length(view.world_position - p);
    let across = in.uv.x * TILE;
    let along = in.uv.y * TILE;
    let half = params.road.x;
    // Les parkings portent des coordonnées monde : ni gomme ni bords.
    let on_road = 1.0 - step(half + 1.5, abs(across));
    var mark = 1.0;
@if(VERTEX_COLORS) {
    mark = in.color.a;
}
    let is_stone = mark > 30.0;

    var color = pbr.material.base_color.rgb;
    var rough = pbr.material.perceptual_roughness;

    // Taille d'un pixel au sol : chaque détail s'efface avant de scintiller.
    let footprint = max(length(dpdx(q)), length(dpdy(q)));
    let step_along = max(fwidth(along), 0.0005);
    let macro_n = fbm(q / 3.4);
    let detail_n = fbm(q / 0.58 + vec2(11.0, 23.0));
    // Enrobé sec : de 0,74 (pierres affleurantes) à 0,90 (plages granuleuses).
    rough = mix(0.72, 0.92, clamp(0.55 * macro_n + 0.45 * detail_n, 0.0, 1.0));
    let mean_tone = max(dot(textureSampleBias(base_color_texture, base_color_sampler, in.uv, 12.0).rgb, vec3(0.333)), 0.004);

    // La même matière, réduite et tournée : grain moyen subtil d'enrobé routier (sans effet pavé).
    let turned = mat2x2<f32>(0.8, 0.6, -0.6, 0.8) * q / 0.62;
    let medium_tone = dot(textureSample(base_color_texture, base_color_sampler, turned).rgb, vec3(0.333)) / mean_tone;
    let closeup = 1.0 - smoothstep(22.0, 75.0, distance);
    color *= mix(1.0, clamp(medium_tone, 0.74, 1.30), 0.26 * closeup);

    // Granulats fins d'enrobé départemental (1,6 cm + sable 1 cm), contraste mesuré.
    // Sur la bordure, dont la face est verticale, le grain suit le profil et non le plan.
    let grain_at = select(q, vec2(across, along), is_stone && mark < 50.0);
    let see_chips = 1.0 - smoothstep(0.35, 1.5, footprint / 0.018);
    let see_sand = 1.0 - smoothstep(0.35, 1.5, footprint / 0.010);
    // Passé une dizaine de mètres, une pierre est plus petite qu'un pixel : sa moyenne suffit,
    // sans le prix du tirage ni son scintillement.
    var chips = vec4(0.0, 0.0, 0.55, 0.5);
    if see_chips > 0.0 {
        chips = aggregate(grain_at / 0.018);
    }
    var sand = vec4(0.0, 0.0, 0.55, 0.5);
    if see_sand > 0.0 {
        sand = aggregate(grain_at / 0.010);
    }
    let pale = mix(0.84, 1.18, chips.w) + 0.35 * step(0.85, chips.w);
    color *= mix(1.0, mix(0.72, pale, chips.z), 0.58 * see_chips);
    color *= mix(1.0, mix(0.78, 0.90 + 0.35 * sand.w, sand.z), 0.55 * see_sand);
    // Plages plus ou moins chargées en liant : la chaussée n'a jamais un gris uni.
    color *= 0.88 + 0.28 * macro_n + 0.16 * detail_n;
    var cavity_ao = mix(1.0, mix(0.78, 1.04, chips.z), 0.55 * see_chips)
                  * mix(1.0, mix(0.84, 1.03, sand.z), 0.45 * see_sand);

    // Enrobé nu, avant marquage et usure de chaussée : le trottoir repart de lui.
    let bare = color;
    // Le liant oxydé pâlit et perd sa teinte brune : un gris d'ardoise, strié dans le sens du passage.
    let streak = noise(vec2(across / 0.33, along / 7.0)) + 0.5 * noise(vec2(across / 0.12 + 9.0, along / 2.3));
    color = mix(vec3(dot(color, vec3(0.2126, 0.7152, 0.0722))) * vec3(0.97, 1.0, 1.035), color, params.aged.z)
          * params.aged.w * mix(1.0, 0.86 + 0.19 * streak, on_road);
    let apex_cut = clamp(1.0 - mark, 0.0, 1.0);
    let curb_side = smoothstep(3.0, 12.0, mark);
    // Distance à la bordure (m), grande hors des rues.
    let to_kerb = select(20.0 - mark, 9.0, mark < 3.0);
    let rural = 1.0 - curb_side;

    // Fissures par plages (réduites sur les trottoirs/parkings hors chaussée), et joints de bitume.
    let warp = vec2(noise(q / 0.23), noise(q / 0.23 + 40.0)) * 0.16;
    let cracked = smoothstep(0.55, 0.75, noise(q / 5.3 + 17.0));
    // Interrompues par endroits : un réseau fermé se lirait comme un dallage.
    let broken = smoothstep(0.40, 0.62, noise(q / 0.47 + vec2(9.0, 33.0)));
    let may_crack = cracked * broken * closeup * mix(0.14, 1.0, on_road);
    var crack = 0.0;
    if may_crack > 0.004 {
        crack = may_crack * smoothstep(0.014 + footprint, 0.004, seam(q / 0.75 + warp));
    }
    let wave = 0.09 * (noise(vec2(along / 0.8, 3.0)) - 0.5) + 0.25 * (noise(vec2(along / 9.0, 7.0)) - 0.5);
    let across_fw = clamp(fwidth(across), 0.004, 0.14);
    // Joint entre les deux bandes d'enrobé, puis fentes de retrait en travers : un centimètre
    // ouvert et empoussiéré, qui s'interrompt. Plus fin qu'un pixel, il s'éclaircit d'autant.
    let gap = params.aged.x * (0.6 + 0.8 * broken);
    let joint = smoothstep(gap + across_fw, 0.4 * gap, abs(across - wave)) * min(1.0, 2.0 * gap / across_fw)
              * smoothstep(0.42, 0.55, noise(vec2(along / 14.0, 21.0))) * smoothstep(0.22, 0.45, noise(vec2(along / 1.3, 55.0)));
    let block = floor(along / 13.0);
    let cut_id = vec2(i32(block), 5);
    let where_cut = (block + 0.2 + 0.6 * hash(cut_id)) * 13.0
        + 0.9 * (noise(vec2(across / 1.1, block)) - 0.5) + 0.14 * (noise(vec2(across / 0.16, block + 40.0)) - 0.5);
    // Rarement d'un bord à l'autre : elle part d'une rive et meurt en route.
    let cut_side = sign(hash(cut_id + vec2(0, 31)) - 0.5);
    let cut_dies = smoothstep(half * (1.5 * hash(cut_id + vec2(0, 77)) - 0.5) + 0.4, half * (1.5 * hash(cut_id + vec2(0, 77)) - 0.5), across * cut_side);
    let cut_fw = max(step_along, 0.004);
    let cut = smoothstep(gap + cut_fw, 0.4 * gap, abs(along - where_cut)) * min(1.0, 2.0 * gap / cut_fw)
            * cut_dies * step(hash(cut_id + vec2(0, 4)), params.aged.y);

    // Rustines : rectangles d'enrobé plus récent, plus noir et plus fermé, au pourtour scellé.
    let lot = vec2(i32(floor(along / 12.0)), i32(sign(across)));
    let mend_half = vec2(0.45 + 0.35 * hash(lot + vec2(3, 50)), 0.6 + 1.7 * hash(lot + vec2(9, 60)));
    let mend_at = vec2(
        sign(across) * mix(mend_half.x + 0.12, max(half - mend_half.x - 0.35, mend_half.x + 0.15), hash(lot + vec2(1, 70))),
        (floor(along / 12.0) + 0.25 + 0.5 * hash(lot + vec2(7, 90))) * 12.0,
    );
    let mend_gap = abs(vec2(across, along) - mend_at) - mend_half;
    let mend_edge = max(mend_gap.x, mend_gap.y) + 0.035 * (noise(q / 0.11) - 0.5);
    let mend_here = on_road * step(hash(lot + vec2(4, 20)), 0.12 + 0.30 * params.edge.x);
    let mended = mend_here * smoothstep(0.012 + footprint, -0.012, mend_edge);
    let mend_seal = mend_here * smoothstep(0.022 + footprint, 0.012, abs(mend_edge)) * min(1.0, 0.05 / max(footprint, 0.001));
    color *= mix(vec3(1.0), vec3(0.60, 0.61, 0.63) * (0.9 + 0.2 * detail_n), mended);
    rough = mix(rough, 0.74, 0.7 * mended);

    // Fissures pontées au bitume (« tar snakes ») : cordons sinueux noirs et brillants.
    let snaky = on_road * smoothstep(0.50, 0.66, noise(q / 9.0 + vec2(51.0, 6.0))) * (1.0 - mended);
    var snake = 0.0;
    if snaky > 0.01 {
        let bend = 0.30 * vec2(noise(q / 0.9 + 7.0), noise(q / 0.9 + 61.0)) + 0.05 * vec2(noise(q / 0.19), noise(q / 0.19 + 23.0));
        let off = 1.8 * seam(q / 3.6 + bend);
        let wide = 0.019 * snaky * (0.75 + 0.5 * detail_n);
        let kept = smoothstep(0.38, 0.52, noise(q / 1.9 + vec2(81.0, 2.0)));
        snake = kept * smoothstep(wide + 0.006 + 0.7 * footprint, wide - 0.004, off) * min(1.0, 0.07 / max(footprint, 0.001)) * smoothstep(0.0, 0.25, snaky);
    }
    // Faïençage : mailles de quelques centimètres, là où les roues fatiguent la chaussée.
    let tired = on_road * smoothstep(0.52, 0.70, noise(q / 2.9 + vec2(5.0, 77.0))) * (1.0 - mended)
              * exp(-pow((abs(across) - 0.48 * half) / 0.45, 2.0)) * (1.0 - smoothstep(0.004, 0.016, footprint));
    var craze = 0.0;
    if tired > 0.01 {
        craze = tired * smoothstep(0.075 + footprint / 0.13, 0.02, seam(q / 0.13 + 1.6 * warp));
    }
    let tar = max(snake, mend_seal);
    color *= 1.0 - 0.75 * max(max(crack, on_road * max(joint, cut)) * (1.0 - mended), craze);
    // Le bitume des pontages grisaille lui aussi sous la poussière.
    color = mix(color, vec3(0.019, 0.018, 0.017), 0.80 * tar);
    rough = mix(rough, 0.50, tar);
    cavity_ao *= 1.0 - 0.35 * max(crack, craze);

    // Bandes de roulement polies ; en village l'enrobé sec est légèrement plus clair et régulier.
    let wander = 0.3 * (noise(vec2(along / 17.0, 0.5)) - 0.5);
    let lane = abs(across - wander) - 0.48 * half;
    let rubber = on_road * exp(-pow(lane / 0.36, 2.0)) * (0.65 + 0.35 * noise(q / 2.3));
    color *= mix(1.0, mix(0.68, 0.86, curb_side), rubber);
    color *= mix(1.0, 1.24, on_road * curb_side);
    // Granulats lustrés par les pneus, par plages : le reflet se rompt le long de la trace.
    rough = mix(rough, 0.55, rubber * (1.0 - tar) * mix(0.55, 1.0, detail_n));

    // Logique en 3 zones : d = 0 au centre → 1 au bord du bitume.
    let d_norm = abs(across) / max(half, 0.5);
    let jitter = params.road.w * (0.65 * (macro_n - 0.5) + 0.35 * (detail_n - 0.5));

    // Zone 1 : ligne blanche centrale sur départementale (largeur >= 5,4 m) + lignes de rive
    // discrètes sur les petites routes étroites, absentes contre les trottoirs de village.
    let shoulder_w = params.road.z;
    let wear = params.edge.x;
    let long_fade = smoothstep(wear * 0.36, wear * 0.36 + 0.34, noise(q / 7.2 + vec2(3.1, 8.7)));
    // Les écailles plus fines qu'un pixel élargissent l'usure au lieu de la trancher.
    let blur = 0.17 * (1.0 - see_chips);
    let flake = smoothstep(0.16 + 0.34 * wear - blur, 0.54 + 0.22 * wear + blur, detail_n * 0.75 + chips.z * 0.35);
    let crack_cut = 1.0 - 0.85 * crack;
    let apex_erase = 1.0 - 0.80 * apex_cut;
    let wide_road = smoothstep(2.55, 2.85, half);
    // Ligne axiale départementale (continue/légèrement usée) : filtrée uniquement sur la
    // dérivée latérale `across_fw` pour ne jamais s'élargir au loin en angle rasant.
    let line_aa = across_fw * 1.15;
    let line_atten = min(1.0, 0.095 / max(across_fw, 0.01));
    let center_band = (1.0 - smoothstep(0.044, 0.056 + line_aa, abs(across))) * line_atten;
    let center_flake = smoothstep(0.10 + 0.22 * wear - blur, 0.42 + 0.18 * wear + blur, detail_n * 0.75 + chips.z * 0.35);
    let center_mask = on_road * rural * wide_road * center_band * center_flake * crack_cut;
    // Lignes de rive latérales : présentes surtout sur routes étroites, discrètes sur D-routes.
    let line_center = half * clamp(0.95 - shoulder_w, 0.74, 0.90);
    let line_band = (1.0 - smoothstep(0.042, 0.054 + line_aa, abs(abs(across) - line_center))) * line_atten;
    let edge_mask = on_road * rural * (1.0 - 0.72 * wide_road) * line_band * long_fade * flake * crack_cut * apex_erase;
    let paint_mask = max(center_mask, edge_mask);
    let paint_col = vec3(0.74, 0.73, 0.69) * (0.88 + 0.18 * chips.z);
    color = mix(color, paint_col, 0.90 * paint_mask);
    rough = mix(rough, 0.74, 0.72 * paint_mask);

    // Zone 2 (accotement gravier / terre battue) + débordement dans les cordes de virage.
    let apex_pull = apex_cut * params.edge.w * (0.55 + 0.45 * macro_n);
    let z2_start = 1.0 - shoulder_w - apex_pull;
    // Le bord avance et recule de quelques décimètres au fil de la route, jamais en bande égale.
    let meander = 0.16 * (noise(q / 1.9 + vec2(61.0, 5.0)) - 0.5);
    let gravel_raw = on_road * rural * smoothstep(z2_start - 0.06, 0.96 - 0.25 * apex_pull, d_norm + jitter + meander);
    // Gravillon épars : seule une partie des cases porte une pierre, sinon l'œil lit des pavés.
    let see_pebbles = 1.0 - smoothstep(0.35, 1.4, footprint / 0.034);
    var pebbles = vec4(0.0, 0.0, 0.28, 0.5);
    if see_pebbles > 0.0 && on_road * rural > 0.0 && d_norm > z2_start - 0.45 {
        pebbles = aggregate(q / 0.034 + 0.35 * vec2(detail_n, macro_n) + vec2(4.0, 9.0));
        pebbles.z *= smoothstep(0.42, 0.58, pebbles.w + 0.5 * (detail_n - 0.5));
    }
    // Pseudo-heights : granulats bitume vs terre/cailloux pour découpe crénelée (`height_lerp`).
    let h_asphalt = 0.52 * chips.z + 0.28 * (1.0 - crack) + 0.20 * (1.0 - detail_n);
    let h_gravel = 0.48 * detail_n + 0.37 * pebbles.z + 0.15 * macro_n;
    let dust = height_lerp(h_asphalt, h_gravel, gravel_raw, params.edge.z) * step(0.01, gravel_raw);

    // Zone 3 (0.80 → 1.0) : l'extrême bord finit sur la terre du bas-côté, à la teinte moyenne
    // de `roadside` dans `ground.wesl`. Supprimé côté trottoir (remplacé par un caniveau).
    let nibble = 0.30 * (macro_n - 0.5) + 0.22 * (detail_n - 0.5);
    let earth_raw = on_road * rural * smoothstep(0.80, 0.985, d_norm + nibble * smoothstep(1.06, 0.92, d_norm));
    let h_earth = 0.62 * detail_n + 0.38 * noise(q / 0.22);
    let verge = height_lerp(h_gravel, h_earth, earth_raw, params.edge.z * 1.6) * step(0.01, earth_raw);
    let grain = noise(q / 0.085 + 5.0) + 0.6 * noise(q / 0.031 + 9.0) * see_pebbles;
    let bare_earth = max(dust, verge);
    var soil = Rim(vec3(0.0), 0.0, vec2(0.0));
    if bare_earth > 0.0 {
        soil = rim_soil(q, footprint);
    }
    // Gravillons projetés sur le bitume, de plus en plus rares vers l'axe.
    let strewn = on_road * rural * pebbles.z * see_pebbles
               * step(fract(pebbles.w * 23.0), 0.42 * smoothstep(0.35, 0.75, macro_n) * smoothstep(z2_start - 0.20, z2_start + 0.06, d_norm + jitter + meander));
    color = mix(color, vec3(0.150, 0.140, 0.120) * (0.55 + 0.75 * fract(pebbles.w * 9.7)), 0.85 * strewn);
    // Voile de poussière avant la terre franche.
    let haze = on_road * rural * smoothstep(z2_start - 0.20, z2_start + 0.10, d_norm + 1.4 * (jitter + meander));
    color = mix(color, vec3(0.105, 0.088, 0.068), 0.38 * haze * (0.5 + 0.5 * detail_n));
    color = mix(color, soil.color, 0.98 * bare_earth);
    rough = mix(rough, 0.95, max(bare_earth, 0.6 * haze));

    // Caniveau : poussière tassée sur une trentaine de centimètres, film noir au pied de la
    // bordure et feuilles mortes poussées là par le vent et les voitures.
    let drift = noise(vec2(along / 2.6, sign(across) * 13.0));
    let silt = on_road * smoothstep(0.26 + 0.26 * drift, 0.03, to_kerb + 0.20 * (detail_n - 0.5));
    let film = on_road * smoothstep(0.11, 0.015, to_kerb + 0.07 * (detail_n - 0.5));
    let silt_col = mix(vec3(0.058, 0.048, 0.036), vec3(0.090, 0.075, 0.055), detail_n) * (0.75 + 0.5 * grain * 0.6);
    color = mix(color, silt_col, 0.80 * silt);
    color *= 1.0 - 0.62 * film;
    rough = mix(rough, 0.92, silt);
    cavity_ao *= 1.0 - 0.45 * film;
    var leaves = 0.0;
    if on_road > 0.5 && to_kerb < 0.8 {
        let leaf = aggregate(q / 0.055 + vec2(3.0, 71.0));
        let spin = leaf.w * 43.0;
        let axis = vec2(cos(spin), sin(spin));
        let shape = length(vec2(dot(leaf.xy, axis), 2.1 * dot(leaf.xy, vec2(-axis.y, axis.x))));
        let density = 0.62 * smoothstep(0.55, 0.02, to_kerb) * smoothstep(0.25, 0.70, drift);
        let blade = smoothstep(0.50 + footprint / 0.055, 0.40, shape) * step(fract(leaf.w * 17.0), density);
        // Plus petites qu'un pixel, les feuilles se fondent dans leur teinte moyenne.
        leaves = mix(blade, 0.35 * density, smoothstep(0.5, 1.6, footprint / 0.055));
        let dead = mix(vec3(0.150, 0.074, 0.026), vec3(0.205, 0.140, 0.045), fract(leaf.w * 29.0)) * (0.35 + 0.55 * fract(leaf.w * 53.0));
        color = mix(color, dead, 0.92 * leaves);
        rough = mix(rough, 0.72, leaves);
    }

    // Bordure et trottoir : leur propre matière, avec le même éclairage.
    var relief = 1.0;
    if is_stone {
        let at = vec2(abs(across), along);
        var stone = Stone(color, rough, 1.0, 1.0);
        if mark < 50.0 {
            stone = kerb(at, i32(sign(across)), step_along, chips, see_chips);
        } else {
            stone = footway(at, q, bare, footprint);
        }
        color = stone.color;
        rough = stone.rough;
        relief = stone.relief;
        cavity_ao = mix(1.0, cavity_ao, relief) * stone.shade;
    }

    // Humidité : d'abord les traces creusées, puis des flaques.
    let hollow = 0.6 * noise(q / 3.7) + 0.4 * noise(q / 1.3);
    let level = 0.82 - 0.45 * params.road.y - 0.06 * rubber;
    let wet = smoothstep(level, level + 0.1, hollow) * smoothstep(0.18, 0.40, params.road.y) * (1.0 - dust)
            * select(1.0, 0.25, is_stone);
    color *= mix(1.0, 0.55, wet);
    rough = mix(rough, 0.22, wet);

    // Relief : la normale réduite, la facette des granulats, puis les cailloux d'accotement.
    let fine_map = textureSample(normal_map_texture, normal_map_sampler, turned).xy * 2.0 - 1.0;
    let back = vec2(0.8 * fine_map.x - 0.6 * fine_map.y, 0.6 * fine_map.x + 0.8 * fine_map.y);
    let dry = (1.0 - wet) * (1.0 - 0.6 * rubber) * (1.0 - 0.8 * tar);
    // La carte réduite seule donne un aspect de cuir : elle reste derrière le grain minéral.
    var tilt = 0.09 * closeup * vec2(back.x, -back.y);
    tilt += 0.40 * see_chips * chips.z * chips.xy + 0.30 * see_sand * sand.xy;
    // Bosselé de quelques centimètres, seul relief encore lisible à dix mètres.
    let see_bumps = 1.0 - smoothstep(0.4, 1.6, footprint / 0.06);
    tilt += 0.16 * see_bumps * (vec2(noise(q / 0.06 + 3.0), noise(q / 0.06 + 47.0)) - 0.5);
    tilt += 0.07 * (vec2(noise(q / 0.34 + 13.0), noise(q / 0.34 + 87.0)) - 0.5);
    tilt *= relief * (1.0 - 0.5 * mended);
    // Relief accentué des graviers/terre sur la zone 2 pour accrocher la lumière rasante.
    tilt = dry * (tilt + 0.7 * strewn * pebbles.xy);
    tilt = mix(tilt, soil.tilt * (1.0 - 0.5 * smoothstep(15.0, 110.0, distance)), bare_earth);
    var n = pbr.N + vec3(tilt.x, 0.0, tilt.y);
    n = mix(n, normalize(in.world_normal), 0.85 * wet);
    pbr.N = normalize(n);

    pbr.material.base_color = vec4(color, 1.0);
    // Sec : 0,55 dans les traces de roues, 0,90 ailleurs ; seul le bitume pur brille davantage.
    let min_rough = mix(mix(0.55, 0.48, tar * (1.0 - f32(is_stone))), 0.09, wet);
    pbr.material.perceptual_roughness = clamp(rough, min_rough, 1.0);

    let sky = textureSampleLevel(open_sky, open_sampler, (q - params.open.xy) * params.open.zw, 0.0).r;
    // La terre reçoit exactement l'éclairage de `ground.wesl` : litière des sous-bois, rebonds
    // chauds, presque aucun reflet.
    cavity_ao = mix(cavity_ao, 1.0, bare_earth);
    let duff = mix(vec3(0.56, 0.52, 0.44), vec3(1.0), smoothstep(0.16, 0.54, sky));
    pbr.material.base_color = vec4(color * mix(vec3(1.0), duff, bare_earth), 1.0);
    pbr.material.reflectance = mix(pbr.material.reflectance, vec3(0.08), bare_earth);
    pbr.diffuse_occlusion *= sky * cavity_ao * mix(vec3(1.0), mix(vec3(1.06, 1.0, 0.86), vec3(1.0), sky), bare_earth);
    // Le ciel rasant blanchirait le bitume pur et donnerait au sec un air mouillé : sa part est
    // contenue, le soleil garde la sienne et c'est lui qui fait briller traces et goudron.
    let sheen = mix(mix(0.85, 0.22, tar * (1.0 - f32(is_stone))), 1.0, wet);
    pbr.specular_occlusion *= mix(sky * cavity_ao * sheen, 1.0, bare_earth);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr);
    out.color = main_pass_post_lighting_processing(pbr, out.color);
    return out;
}
