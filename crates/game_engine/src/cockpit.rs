//! Poste de pilotage détaillé, montré en vue pilote : planche de bord, volant tenu à deux
//! mains, afficheur vivant, diodes de passage de rapport, console et leviers.
//!
//! Les formes viennent de Sculta (`cockpit.sculta`, `cockpit_wheel.sculta`) ; l'ombre qui
//! règne dans la voiture est gravée aux sommets, faute d'occultation du ciel par la caisse.
//!
//! Tout est placé dans le repère de la caisse : +X à droite, −Z vers l'avant.

use crate::Quality;
use crate::camera::{CameraKind, CameraRig, GameCamera};
use crate::gloss::{Cabin, CabinMaterial};
use crate::shape::Shape;
use crate::stage::{Stage, Tick};
use crate::vehicle::MAX_RPM;
use bevy::asset::RenderAssetUsages;
use bevy::camera::{Exposure, Hdr, RenderTarget};
use bevy::core_pipeline::Skybox;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::NotShadowCaster;
use bevy::math::Affine2;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use world_gen::textures::PbrTextures;
use world_gen::{MaterialId, MeshData};

/// Yeux du pilote.
pub const EYE: Vec3 = Vec3::new(-0.34, 0.60, 0.16);
const HUB: Vec3 = Vec3::new(-0.34, 0.27, -0.257);
/// Inclinaison de la colonne.
const RAKE: f32 = 0.42;
/// Tours de volant par radian de braquage des roues.
const RATIO: f32 = 3.6;
const SCREEN: [usize; 2] = [256, 128];
const LEDS: usize = 10;

#[derive(Component)]
struct Interior;

/// Volant grossier, planche et pilote du modèle extérieur : cachés en vue pilote.
#[derive(Component)]
pub struct OutsideOnly;

#[derive(Component)]
struct Wheel;

/// Avant-bras, du coude au volant ; signe du côté.
#[derive(Component)]
struct Forearm(f32);

#[derive(Component)]
struct Diode(usize);

/// Caméra du rétroviseur, tournée vers l'arrière et rendue dans une image.
#[derive(Component)]
struct RearView;

/// Image du rétroviseur, aux proportions de la glace.
const REAR: [u32; 2] = [512, 128];

#[derive(Resource)]
struct Panel {
    image: Handle<Image>,
    material: Handle<StandardMaterial>,
    /// Éteinte, verte, rouge, bleue.
    diodes: [Handle<StandardMaterial>; 4],
    shown: Option<(i8, u32, u32)>,
}

pub struct CockpitPlugin;

impl Plugin for CockpitPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (animate, look_back).in_set(Tick::Show));
    }
}

/// Sépare d'une pièce de l'habitacle ce que la vue pilote remplace : `(reste, remplacé)`.
pub fn split(data: &MeshData, dark: bool) -> (MeshData, MeshData) {
    let (mut keep, mut replaced) = (data.clone(), data.clone());
    keep.indices.clear();
    replaced.indices.clear();
    for t in data.indices.as_chunks::<3>().0 {
        let c = t.iter().map(|i| Vec3::from(data.positions[*i as usize])).sum::<Vec3>() / 3.0;
        let dash = dark && c.z < -0.42 && c.y > 0.0;
        let wheel = dark && c.distance(vec3(-0.34, 0.31, -0.30)) < 0.22;
        let head = c.distance(vec3(-0.34, 0.58, 0.13)) < 0.24;
        // L'arceau clair laisse place à l'arceau gainé.
        let cage = data.colors.get(t[0] as usize).is_some_and(|c| c[2] > 0.72);
        let torso = !dark && (c.x + 0.34).abs() < 0.27 && (-0.38..0.33).contains(&c.z) && c.y > 0.0;
        let out = if dash || wheel || head || torso || cage { &mut replaced } else { &mut keep };
        out.indices.extend(t);
    }
    (keep, replaced)
}

/// Pièces Sculta du poste de pilotage, prêtes à éclairer.
fn load(bytes: &[u8]) -> Vec<(MaterialId, MeshData)> {
    let parts = world_gen::glb::load(bytes).expect("modèle d'habitacle invalide");
    parts.into_iter().map(|(id, data)| (id, refine(id, data))).collect()
}

fn interior() -> [Vec<(MaterialId, MeshData)>; 2] {
    [
        load(include_bytes!("../../world_gen/assets/models/cockpit.glb")),
        load(include_bytes!("../../world_gen/assets/models/cockpit_wheel.glb")),
    ]
}

/// Coupe les grandes arêtes, pour que l'ombre gravée aux sommets ait de quoi se poser, et
/// ramène les coordonnées de texture en mètres.
fn refine(id: MaterialId, mut data: MeshData) -> MeshData {
    const EDGE: f32 = 0.045;
    for uv in &mut data.uvs {
        *uv = uv.map(|v| v * id.tile_size());
    }
    if data.colors.is_empty() {
        data.colors = vec![[1.0; 4]; data.positions.len()];
    }
    for _ in 0..5 {
        let mut middles: HashMap<(u32, u32), u32> = HashMap::default();
        let old = std::mem::take(&mut data.indices);
        for &[a, b, c] in old.as_chunks::<3>().0 {
            let mut cut = |i: u32, j: u32| {
                let p = |k: u32| Vec3::from(data.positions[k as usize]);
                if p(i).distance(p(j)) <= EDGE {
                    return None;
                }
                Some(*middles.entry((i.min(j), i.max(j))).or_insert_with(|| {
                    let (i, j) = (i as usize, j as usize);
                    let half = |a: f32, b: f32| 0.5 * (a + b);
                    data.positions.push(std::array::from_fn(|k| {
                        half(data.positions[i][k], data.positions[j][k])
                    }));
                    let n = Vec3::from(data.normals[i]) + Vec3::from(data.normals[j]);
                    data.normals.push(n.normalize_or(Vec3::Y).to_array());
                    data.uvs.push(std::array::from_fn(|k| half(data.uvs[i][k], data.uvs[j][k])));
                    data.colors.push(data.colors[i]);
                    data.positions.len() as u32 - 1
                }))
            };
            let new = match (cut(a, b), cut(b, c), cut(c, a)) {
                (None, None, None) => vec![[a, b, c]],
                (Some(m), None, None) => vec![[a, m, c], [m, b, c]],
                (None, Some(m), None) => vec![[a, b, m], [a, m, c]],
                (None, None, Some(m)) => vec![[a, b, m], [m, b, c]],
                (Some(m), Some(n), None) => vec![[m, b, n], [a, m, n], [a, n, c]],
                (None, Some(m), Some(n)) => vec![[n, m, c], [a, b, m], [a, m, n]],
                (Some(m), None, Some(n)) => vec![[a, m, n], [m, b, c], [m, c, n]],
                (Some(m), Some(n), Some(o)) => vec![[a, m, o], [m, b, n], [o, n, c], [m, n, o]],
            };
            data.indices.extend(new.into_iter().flatten());
        }
        if data.indices.len() == old.len() {
            break;
        }
    }
    data
}

/// Lumière du ciel reçue par chaque sommet, gravée hors ligne par le test `bake_light`.
const LIGHT: &[u8] = include_bytes!("../../world_gen/assets/models/cockpit_light.bin");

/// Habitacle rendu plus clair que nature, comme l'œil adapté le verrait.
const GAIN: f32 = 19.0;

/// La gravure a un plancher : sans ce creux, tous les recoins seraient du même gris.
fn deepen(light: f32) -> f32 {
    let t = ((light - 0.13) / 0.32).clamp(0.0, 1.0);
    GAIN * light * (0.55 + 0.45 * t * t * (3.0 - 2.0 * t))
}

/// Pose la lumière gravée dans l'alpha, que lit `cabin.wesl` ; `at` avance dans [`LIGHT`].
fn shade(data: &mut MeshData, at: &mut usize) {
    for (k, c) in data.colors.iter_mut().enumerate() {
        let light = LIGHT.get(*at + k).map_or(1.0, |v| *v as f32 / 255.0);
        c[3] = deepen(light);
    }
    *at += data.positions.len();
}

/// Même chose pour les pièces vues de l'extérieur, à travers les vitres : la lumière baisse de
/// la ceinture de caisse au plancher.
pub fn dusk(data: &mut MeshData) {
    if data.colors.len() != data.positions.len() {
        data.colors = vec![[1.0; 4]; data.positions.len()];
    }
    for (c, p) in data.colors.iter_mut().zip(&data.positions) {
        let t = ((p[1] - 0.05) / 0.75).clamp(0.0, 1.0);
        c[3] = 0.14 + 0.56 * t * t;
    }
}

/// Textures raccordables calculées ici : `f(x, y)` rend (clarté, hauteur en texels, rugosité).
fn fabric(size: u32, f: impl Fn(f32, f32) -> (f32, f32, f32)) -> PbrTextures {
    let at = |i: u32| ((i % size) as f32, (i / size) as f32);
    let n = size as f32;
    let mut out = PbrTextures { size, albedo: vec![], normal: vec![], orm: vec![] };
    for i in 0..size * size {
        let (x, y) = at(i);
        let (tone, _, rough) = f(x, y);
        let h = |dx: f32, dy: f32| f((x + dx).rem_euclid(n), (y + dy).rem_euclid(n)).1;
        let slope = vec3(h(-1.0, 0.0) - h(1.0, 0.0), h(0.0, 1.0) - h(0.0, -1.0), 2.0).normalize();
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        out.albedo.extend([byte(tone), byte(tone), byte(tone), 255]);
        out.normal.extend([slope.x, slope.y, slope.z].map(|v| byte(0.5 + 0.5 * v)));
        out.normal.push(255);
        out.orm.extend([255, byte(rough), 0, 255]);
    }
    out
}

/// Sergé 2 × 2 : huit mèches de quatre millimètres par motif.
fn carbon(x: f32, y: f32) -> (f32, f32, f32) {
    let (i, j) = ((x / 16.0) as i32, (y / 16.0) as i32);
    let (u, v) = (x / 16.0 - i as f32 - 0.5, y / 16.0 - j as f32 - 0.5);
    let warp = (i + j).rem_euclid(4) < 2;
    // Bombé en travers de la mèche, et fibres dans sa longueur.
    let across = if warp { u } else { v };
    let fibre = (across * 16.0 * 2.4).sin();
    let round = (1.0 - 4.0 * across * across).max(0.0);
    let tone = if warp { 0.98 } else { 0.66 };
    (tone * (0.62 + 0.38 * round) + 0.03 * fibre, 2.6 * round + 0.12 * fibre, 0.40)
}

/// Suédine : fibres couchées au hasard, légers passages de main.
fn suede(x: f32, y: f32) -> (f32, f32, f32) {
    let hash = |x: i32, y: i32, wrap: i32| {
        let (x, y) = (x.rem_euclid(wrap) as u32, y.rem_euclid(wrap) as u32);
        let h = x.wrapping_mul(374_761_393).wrapping_add(y.wrapping_mul(668_265_263));
        let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
    };
    let soft = |cell: f32| {
        let (p, q) = (x / cell, y / cell);
        let (i, j) = (p.floor(), q.floor());
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (u, v) = (s(p - i), s(q - j));
        let n = |a, b| hash(i as i32 + a, j as i32 + b, (256.0 / cell) as i32);
        n(0, 0).lerp(n(1, 0), u).lerp(n(0, 1).lerp(n(1, 1), u), v)
    };
    let (grain, nap, wear) = (hash(x as i32, y as i32, 256), soft(4.0), soft(64.0));
    (0.64 + 0.14 * grain + 0.10 * nap + 0.12 * wear, 0.9 * grain + 1.6 * nap, 0.92)
}

/// Ampoule de la rampe : petite sphère aplatie.
fn bulb() -> Mesh {
    Sphere::new(1.0).mesh().uv(16, 10)
}

pub fn spawn(
    commands: &mut Commands,
    body: Entity,
    quality: Quality,
    meshes: &mut Assets<Mesh>,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
    cabins: &mut Assets<CabinMaterial>,
) {
    let inner = |base| CabinMaterial { base, extension: Cabin::default() };
    let fine = quality > Quality::Low;
    // Le ciel n'éclaire que par la lumière gravée ; les reflets restent donc mesurés.
    let mut woven = |source: PbrTextures, size: f32, reflectance: f32| {
        let set = crate::assets::textures(source, 0, fine, 8);
        StandardMaterial {
            base_color_texture: Some(images.add(set.albedo)),
            metallic_roughness_texture: Some(images.add(set.orm)),
            normal_map_texture: set.normal.map(|n| images.add(n)),
            perceptual_roughness: 1.0,
            metallic: 0.0,
            reflectance,
            uv_transform: Affine2::from_scale(Vec2::splat(1.0 / size)),
            ..default()
        }
    };
    let weave = woven(fabric(128, carbon), 0.032, 0.16);
    let weave = cabins.add(inner(weave));
    let nap = woven(fabric(256, suede), 0.11, 0.08);
    let nap = cabins.add(inner(nap));
    let mut plain = |roughness: f32, metallic: f32, reflectance: f32| {
        cabins.add(inner(StandardMaterial {
            perceptual_roughness: roughness,
            metallic,
            reflectance,
            ..default()
        }))
    };
    let (plastic, metal) = (plain(0.55, 0.0, 0.16), plain(0.34, 0.85, 0.5));
    let suit = cabins.add(inner(StandardMaterial {
        base_color: Color::srgb(0.05, 0.075, 0.095),
        perceptual_roughness: 0.92,
        reflectance: 0.12,
        ..default()
    }));
    let mirror = if fine {
        // Lumière linéaire, avant développement : la caméra principale s'en charge.
        let format = TextureFormat::Rgba16Float;
        let rear = images.add(Image::new_target_texture(REAR[0], REAR[1], format, None));
        commands.spawn((
            RearView,
            crate::shadow::ShadowReach(3),
            Camera3d::default(),
            Camera { order: -1, is_active: false, ..default() },
            RenderTarget::Image(rear.clone().into()),
            Hdr,
            Msaa::Off,
            Tonemapping::None,
            Projection::Perspective(PerspectiveProjection {
                fov: 0.24,
                near: 0.1,
                far: 150_000.0,
                ..default()
            }),
            // Derrière le hayon, pour que la caisse ne bouche pas la vue.
            Transform::from_xyz(0.0, 0.62, 2.12).looking_to(vec3(0.0, -0.05, 1.0), Vec3::Y),
            ChildOf(body),
        ));
        StandardMaterial {
            base_color: Color::srgb(0.88, 0.90, 0.92),
            base_color_texture: Some(rear),
            // Une glace inverse la gauche et la droite de ce que voit la caméra.
            uv_transform: Affine2::from_scale_angle_translation(vec2(-1.0, 1.0), 0.0, Vec2::X),
            unlit: true,
            fog_enabled: false,
            ..default()
        }
    } else {
        StandardMaterial {
            base_color: Color::srgb(0.42, 0.45, 0.48),
            perceptual_roughness: 0.08,
            metallic: 1.0,
            ..default()
        }
    };
    let mirror = materials.add(mirror);
    let mut lamp = |r: f32, g: f32, b: f32| {
        materials.add(StandardMaterial {
            base_color: Color::srgb(0.03 + 0.2 * r.min(1.0), 0.03 + 0.2 * g.min(1.0), 0.03),
            emissive: LinearRgba::rgb(r, g, b),
            emissive_exposure_weight: 0.0,
            perceptual_roughness: 0.4,
            ..default()
        })
    };
    let diodes =
        [lamp(0.01, 0.01, 0.01), lamp(0.04, 1.3, 0.10), lamp(2.0, 0.06, 0.04), lamp(0.1, 0.4, 3.0)];
    let image = images.add(Image::new(
        Extent3d { width: SCREEN[0] as u32, height: SCREEN[1] as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        vec![0; 4 * SCREEN[0] * SCREEN[1]],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ));
    let display = materials.add(StandardMaterial {
        base_color: Color::BLACK,
        emissive: LinearRgba::rgb(0.55, 0.55, 0.55),
        emissive_texture: Some(image.clone()),
        emissive_exposure_weight: 0.0,
        perceptual_roughness: 0.3,
        reflectance: 0.2,
        ..default()
    });

    let inside =
        commands.spawn((Interior, Transform::default(), Visibility::Hidden, ChildOf(body))).id();
    let column = commands
        .spawn((
            Wheel,
            Transform::from_translation(HUB).with_rotation(Quat::from_rotation_x(-RAKE)),
            Visibility::default(),
            ChildOf(inside),
        ))
        .id();
    let mut at = 0;
    for (group, parent) in interior().into_iter().zip([inside, column]) {
        for (id, mut data) in group {
            shade(&mut data, &mut at);
            let (material, tangents) = match id {
                MaterialId::Straw => (&weave, fine),
                MaterialId::Rubber => (&nap, fine),
                MaterialId::Metal => (&metal, false),
                _ => (&plastic, false),
            };
            commands.spawn((
                Mesh3d(meshes.add(crate::assets::mesh(&data, tangents).0)),
                MeshMaterial3d(material.clone()),
                ChildOf(parent),
            ));
        }
    }

    // Écran dans son boîtier, rampe de diodes au-dessus.
    let tilt = Quat::from_rotation_x(-0.244);
    let screen = Transform::from_xyz(EYE.x, 0.283, -0.480).with_rotation(tilt);
    commands.spawn((
        Mesh3d(meshes.add(Rectangle::new(0.230, 0.064))),
        MeshMaterial3d(display.clone()),
        screen * Transform::from_xyz(0.0, 0.0, 0.0075),
        NotShadowCaster,
        ChildOf(inside),
    ));
    let bulb = meshes.add(bulb());
    for k in 0..LEDS {
        let x = (k as f32 - 0.5 * (LEDS as f32 - 1.0)) * 0.0135;
        commands.spawn((
            Diode(k),
            Mesh3d(bulb.clone()),
            MeshMaterial3d(diodes[0].clone()),
            screen
                * Transform::from_xyz(x, 0.0405, 0.0125).with_scale(vec3(0.0036, 0.0036, 0.0025)),
            NotShadowCaster,
            ChildOf(inside),
        ));
    }
    commands.spawn((
        Mesh3d(meshes.add(Rectangle::new(0.226, 0.056))),
        MeshMaterial3d(mirror),
        Transform::from_xyz(-0.045, 0.738, -0.2935),
        NotShadowCaster,
        ChildOf(inside),
    ));

    // Manches, étirées du coude au poignet.
    let mut s = Shape::default();
    let profile = [(0.0, 0.0), (0.0, 0.055), (0.45, 0.050), (0.80, 0.040), (1.0, 0.031)];
    s.lathe(Transform::IDENTITY, &profile, 20);
    let sleeve = meshes.add(s.build());
    for side in [-1.0f32, 1.0] {
        commands.spawn((
            Forearm(side),
            Mesh3d(sleeve.clone()),
            MeshMaterial3d(suit.clone()),
            Transform::default(),
            ChildOf(inside),
        ));
    }
    commands.insert_resource(Panel { image, material: display, diodes, shown: None });
}

/// Segments allumés d'un afficheur à sept segments : haut, haut droit, bas droit, bas,
/// bas gauche, haut gauche, milieu.
fn segments(glyph: char) -> u8 {
    match glyph {
        '0' => 0b0111111,
        '1' => 0b0000110,
        '2' => 0b1011011,
        '3' => 0b1001111,
        '4' => 0b1100110,
        '5' => 0b1101101,
        '6' => 0b1111101,
        '7' => 0b0000111,
        '8' => 0b1111111,
        '9' => 0b1101111,
        'n' => 0b1010100,
        'r' => 0b1010000,
        _ => 0,
    }
}

fn draw(data: &mut [u8], gear: i8, speed: u32, bar: u32) {
    let [w, h] = SCREEN;
    for (i, p) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let y = (i / w) as f32 / h as f32;
        *p = [6, 9 + (6.0 * y) as u8, 14 + (10.0 * y) as u8, 255];
    }
    let mut fill = |x: usize, y: usize, dx: usize, dy: usize, c: [u8; 3]| {
        for j in y..(y + dy).min(h) {
            for i in x..(x + dx).min(w) {
                data[4 * (j * w + i)..][..3].copy_from_slice(&c);
            }
        }
    };
    // Compte-tours en barres, rouge dans le dernier cinquième.
    for k in 0..24u32 {
        let lit = k < bar;
        let c = match (lit, k) {
            (false, _) => [26, 32, 40],
            (true, 19..) => [255, 50, 30],
            (true, _) => [240, 244, 248],
        };
        fill(10 + 10 * k as usize, 10, 7, 16, c);
    }
    let mut glyph = |c: char, x: usize, y: usize, size: usize, ink: [u8; 3]| {
        let (t, l) = (size / 7, size / 2);
        let on = segments(c);
        let bars = [
            (x, y, l, t),
            (x + l - t, y, t, l),
            (x + l - t, y + l - t, t, l),
            (x, y + 2 * l - 2 * t, l, t),
            (x, y + l - t, t, l),
            (x, y, t, l),
            (x, y + l - t, l, t),
        ];
        for (k, (x, y, dx, dy)) in bars.into_iter().enumerate() {
            if on & (1 << k) != 0 {
                fill(x, y, dx, dy, ink);
            }
        }
    };
    let name = match gear {
        ..0 => 'r',
        0 => 'n',
        g => char::from_digit(g as u32, 10).unwrap_or('9'),
    };
    glyph(name, 104, 38, 84, [255, 150, 30]);
    for (k, c) in format!("{speed:>3}").chars().enumerate() {
        glyph(c, 166 + 28 * k, 62, 40, [235, 240, 245]);
    }
    // Témoins à gauche.
    for (k, c) in [[40, 200, 90], [40, 200, 90], [60, 140, 255]].into_iter().enumerate() {
        fill(14, 46 + 26 * k, 60, 12, [22, 28, 36]);
        fill(14, 46 + 26 * k, 34 + 9 * k, 12, c);
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn animate(
    stage: Res<Stage>,
    rig: Res<CameraRig>,
    panel: Option<ResMut<Panel>>,
    mut inside: Query<&mut Visibility, (With<Interior>, Without<OutsideOnly>)>,
    mut outside: Query<&mut Visibility, (With<OutsideOnly>, Without<Interior>)>,
    mut wheel: Query<&mut Transform, (With<Wheel>, Without<Forearm>)>,
    mut arms: Query<(&Forearm, &mut Transform), Without<Wheel>>,
    mut diodes: Query<(&Diode, &mut MeshMaterial3d<StandardMaterial>)>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(mut panel) = panel else { return };
    let driving = rig.kind() == CameraKind::Cockpit;
    let show = |on: bool| if on { Visibility::Inherited } else { Visibility::Hidden };
    for mut v in &mut inside {
        v.set_if_neq(show(driving));
    }
    for mut v in &mut outside {
        v.set_if_neq(show(!driving));
    }
    if !driving {
        return;
    }
    let car = &stage.car;
    let turn = Quat::from_rotation_x(-RAKE) * Quat::from_rotation_z(-RATIO * car.steer_angle);
    for mut t in &mut wheel {
        t.rotation = turn;
    }
    for (Forearm(side), mut t) in &mut arms {
        let wrist = HUB + turn * vec3(side * 0.186, -0.116, 0.031);
        let elbow = vec3(HUB.x + side * 0.27, 0.02, 0.05);
        let d = wrist - elbow;
        t.translation = elbow;
        t.rotation = Quat::from_rotation_arc(Vec3::X, d.normalize_or(Vec3::X));
        t.scale.x = d.length();
    }
    let share = (car.rpm / MAX_RPM).clamp(0.0, 1.0);
    // Vert, rouge, puis bleu au moment de passer.
    let lit = ((share - 0.62) / 0.33 * LEDS as f32).max(0.0) as usize;
    for (Diode(k), mut m) in &mut diodes {
        let tone = match k {
            _ if *k >= lit => 0,
            0..4 => 1,
            4..8 => 2,
            _ => 3,
        };
        if m.0 != panel.diodes[tone] {
            m.0 = panel.diodes[tone].clone();
        }
    }
    let speed = (car.forward_speed().abs() * 3.6).round() as u32;
    let now = (car.gear, speed.min(999), (share * 24.0).round() as u32);
    if panel.shown != Some(now) {
        panel.shown = Some(now);
        if let Some(mut image) = images.get_mut(&panel.image)
            && let Some(data) = image.data.as_mut()
        {
            draw(data, now.0, now.1, now.2);
        }
        // La matière relie la nouvelle version de l'image.
        let _ = materials.get_mut(&panel.material);
    }
}

/// Le rétroviseur reprend le ciel et l'exposition de la vue principale. Il n'est rendu
/// qu'en vue pilote, une image sur deux : l'œil n'y voit rien et le coût est divisé.
#[allow(clippy::type_complexity)]
fn look_back(
    mut commands: Commands,
    rig: Res<CameraRig>,
    rear: Option<Single<(Entity, &mut Camera), With<RearView>>>,
    main: Single<
        (&Skybox, &EnvironmentMapLight, &Exposure, &DistanceFog),
        (With<GameCamera>, Without<RearView>),
    >,
    dressed: Query<(), (With<GameCamera>, Changed<Skybox>)>,
    mut odd: Local<bool>,
) {
    let Some(rear) = rear else { return };
    let (entity, mut camera) = rear.into_inner();
    if !dressed.is_empty() {
        let (sky, ambient, exposure, fog) = main.into_inner();
        commands.entity(entity).insert((sky.clone(), ambient.clone(), *exposure, fog.clone()));
    }
    *odd = !*odd;
    camera.is_active = *odd && rig.kind() == CameraKind::Cockpit;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_shows_every_gear_in_bounds() {
        let blank = vec![0u8; 4 * SCREEN[0] * SCREEN[1]];
        let mut seen = Vec::new();
        for gear in -1..=6 {
            let mut data = blank.clone();
            draw(&mut data, gear, 188, 24);
            assert!(!seen.contains(&data), "rapport {gear} illisible");
            seen.push(data);
        }
    }

    #[test]
    fn split_keeps_every_triangle_once() {
        let bytes = include_bytes!("../../world_gen/assets/models/car_cockpit.glb");
        for (id, data) in world_gen::glb::load(bytes).unwrap() {
            let (keep, gone) = split(&data, id == world_gen::MaterialId::Rubber);
            assert_eq!(keep.indices.len() + gone.indices.len(), data.indices.len());
        }
    }

    /// Triangles qui cachent le ciel, rangés par cases de `CELL` m.
    struct Shell {
        cells: HashMap<IVec3, Vec<[Vec3; 3]>>,
        reach: f32,
    }

    const CELL: f32 = 0.06;

    impl Shell {
        fn new(faces: impl Iterator<Item = [Vec3; 3]>, reach: f32) -> Self {
            let mut cells: HashMap<IVec3, Vec<[Vec3; 3]>> = HashMap::default();
            for t in faces {
                let low = (t[0].min(t[1]).min(t[2]) / CELL).floor().as_ivec3();
                let high = (t[0].max(t[1]).max(t[2]) / CELL).floor().as_ivec3();
                for x in low.x..=high.x {
                    for y in low.y..=high.y {
                        for z in low.z..=high.z {
                            cells.entry(ivec3(x, y, z)).or_default().push(t);
                        }
                    }
                }
            }
            Self { cells, reach }
        }

        fn hides(&self, from: Vec3, dir: Vec3) -> bool {
            let mut last = IVec3::MAX;
            (0..(self.reach / (0.4 * CELL)) as i32).any(|k| {
                let cell = ((from + dir * (k as f32 * 0.4 * CELL)) / CELL).floor().as_ivec3();
                if cell == last {
                    return false;
                }
                last = cell;
                self.cells.get(&cell).is_some_and(|faces| {
                    faces.iter().any(|[a, b, c]| {
                        let (e, f) = (b - a, c - a);
                        let p = dir.cross(f);
                        let det = e.dot(p);
                        if det.abs() < 1e-10 {
                            return false;
                        }
                        let s = from - a;
                        let u = s.dot(p) / det;
                        let q = s.cross(e);
                        let v = dir.dot(q) / det;
                        let t = f.dot(q) / det;
                        u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 1e-4 && t < self.reach
                    })
                })
            })
        }
    }

    fn faces(data: &MeshData, place: Transform) -> Vec<[Vec3; 3]> {
        let at = |i: u32| place * Vec3::from(data.positions[i as usize]);
        data.indices.as_chunks::<3>().0.iter().map(|t| t.map(at)).collect()
    }

    /// À relancer après toute retouche des modèles de l'habitacle ou de la caisse :
    /// `cargo test -p game_engine bake_light -- --ignored`.
    #[test]
    #[ignore = "écrit cockpit_light.bin"]
    fn bake_light() {
        let wheel = Transform::from_translation(HUB).with_rotation(Quat::from_rotation_x(-RAKE));
        let groups = interior().into_iter().zip([Transform::IDENTITY, wheel]);
        let groups: Vec<_> = groups.collect();
        let mut hiding = crate::car::shell();
        for (group, place) in &groups {
            hiding.extend(group.iter().flat_map(|(_, data)| faces(data, *place)));
        }
        let shell = Shell::new(hiding.into_iter(), 1.6);
        let light = |p: Vec3, n: Vec3| -> u8 {
            let (x, y) = n.any_orthonormal_pair();
            let (mut got, mut all) = (0.0f32, 0.0f32);
            const RAYS: usize = 96;
            for k in 0..RAYS {
                let r = ((k as f32 + 0.5) / RAYS as f32).sqrt();
                let (s, c) = (k as f32 * 2.399_963).sin_cos();
                let dir = x * (r * c) + y * (r * s) + n * (1.0 - r * r).max(0.0).sqrt();
                all += 1.0;
                // Le bas ne reçoit que le renvoi de la route ; les parois en renvoient un peu.
                let open = if dir.y > 0.0 { 1.0 } else { 0.45 };
                got += if shell.hides(p + n * 0.0015, dir) { 0.10 } else { open };
            }
            ((got / all).powf(0.85).min(1.0) * 255.0) as u8
        };
        let points: Vec<(Vec3, Vec3)> = groups
            .iter()
            .flat_map(|(group, place)| {
                group.iter().flat_map(move |(_, data)| {
                    data.positions.iter().zip(&data.normals).map(move |(p, n)| {
                        (*place * Vec3::from(*p), place.rotation * Vec3::from(*n))
                    })
                })
            })
            .collect();
        let size = points.len().div_ceil(4);
        let baked: Vec<u8> = std::thread::scope(|scope| {
            let jobs: Vec<_> = points
                .chunks(size)
                .map(|part| {
                    let light = &light;
                    scope.spawn(move || part.iter().map(|(p, n)| light(*p, *n)).collect::<Vec<_>>())
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().unwrap()).collect()
        });
        let path =
            concat!(env!("CARGO_MANIFEST_DIR"), "/../world_gen/assets/models/cockpit_light.bin");
        std::fs::write(path, &baked).unwrap();
        println!("{} sommets", baked.len());
    }

    #[test]
    fn light_matches_the_models() {
        let count: usize = interior().iter().flatten().map(|(_, d)| d.positions.len()).sum();
        assert_eq!(count, LIGHT.len(), "relancer bake_light");
    }
}
