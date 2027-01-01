
// Ajouté par `shadow.rs` à la fin de `bevy_pbr::render::shadows`.

// Rayon de la pénombre par mètre entre l'obstacle et le sol. Le disque solaire donne 0,0047 ;
// un peu plus, parce que la brume qui l'entoure éclaire aussi.
const SUN_RADIUS: f32 = 0.0075;
// Pénombre la plus large (m) : au-delà, la recherche d'obstacles en manquerait.
const WIDEST: f32 = 0.45;
const SEEKERS: i32 = 7;
const TAPS: i32 = 9;

@if(SHADOW_FILTER_METHOD_TEMPORAL && !NO_ARRAY_TEXTURES_SUPPORT)
fn soft_sun_shadow(
    light_id: u32,
    cascade_index: u32,
    uv: vec2<f32>,
    depth: f32,
    array_index: i32,
    surface_normal: vec3<f32>,
    frag_coord_xy: vec2<f32>,
) -> f32 {
    let light = &view_bindings::lights.directional_lights[light_id];
    let cascade = &(*light).cascades[cascade_index];
    let clip = (*cascade).clip_from_world;
    let size = vec2<f32>(textureDimensions(view_bindings::directional_shadow_textures));
    let texel = (*cascade).texel_size;
    // Mètres vers coordonnées de texture, et mètres vers profondeur.
    let to_uv = 1.0 / (texel * size);
    let to_depth = length(vec3(clip[0].z, clip[1].z, clip[2].z));
    let across = normalize(vec3(clip[0].x, clip[1].x, clip[2].x));
    let along = -normalize(vec3(clip[0].y, clip[1].y, clip[2].y));

    // Pente du sol vu du soleil : sans elle, un sol rasant se prendrait lui-même pour obstacle.
    let facing = max(dot(surface_normal, (*light).direction_to_light.xyz), 0.12);
    let slope = clamp(
        -vec2(dot(surface_normal, across), dot(surface_normal, along)) / facing,
        vec2(-6.0), vec2(6.0),
    );

    let turn = 6.2831853
        * interleaved_gradient_noise(frag_coord_xy, view_bindings::globals.frame_count);

    // Distance moyenne des obstacles.
    let search = max(WIDEST, 2.0 * texel);
    var gap = 0.0;
    var found = 0.0;
    for (var i = 0; i < SEEKERS; i++) {
        let angle = turn + 2.3999632 * f32(i);
        let at = search * sqrt((f32(i) + 0.3) / f32(SEEKERS)) * vec2(cos(angle), sin(angle));
        let texel_at = clamp(vec2<i32>((uv + at * to_uv) * size), vec2(0), vec2<i32>(size) - 1);
        let seen = textureLoad(
            view_bindings::directional_shadow_textures, texel_at, array_index, 0);
        let above = (seen - depth) / to_depth - dot(at, slope);
        if (above > 0.03 + 0.25 * length(at)) {
            gap += above;
            found += 1.0;
        }
    }
    // Pas d'obstacle alentour : reste l'ombre de contact, trop fine pour la recherche.
    var radius = 1.3 * texel;
    if (found > 0.0) {
        radius = clamp(SUN_RADIUS * gap / found, radius, search);
    }

    var lit = 0.0;
    for (var i = 0; i < TAPS; i++) {
        let angle = turn + 2.3999632 * f32(i);
        let at = radius * sqrt((f32(i) + 0.5) / f32(TAPS)) * vec2(cos(angle), sin(angle));
        lit += textureSampleCompareLevel(
            view_bindings::directional_shadow_textures,
            view_bindings::directional_shadow_textures_comparison_sampler,
            uv + at * to_uv,
            array_index,
            depth + dot(at, slope) * to_depth,
        );
    }
    return lit / f32(TAPS);
}
