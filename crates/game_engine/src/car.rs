//! Voiture visible : compacte de rallye originale, entièrement modélisée ici.
//!
//! La coque est un lissage de sections transversales le long de la voiture ; la livrée,
//! les lignes de portes et de capot sont peintes dans une texture projetée de côté
//! (moitié haute) et de dessus (moitié basse). Roues, appendices et habitacle viennent
//! de modèles Sculta (`world_gen/assets/models/car_*.sculta`) dont seule la couleur sert.

use crate::Quality;
use crate::camera::CameraRig;
use crate::cockpit;
use crate::dents::{self, Panel};
use crate::exposure::Shade;
use crate::gloss::{self, Cabin, CabinMaterial, GlossMaterial};
use crate::mud::{MudCoat, MudMaterial};
use crate::shape::{Shape, sample};
use crate::stage::{Stage, Tick};
use crate::vehicle::{AXLE_FRONT, AXLE_REAR, WHEEL_RADIUS, wheel_mount};
use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, Face, TextureDimension, TextureFormat};
use track_core::SurfaceType;
use world_gen::MaterialId;

#[derive(Component)]
struct CarBody;

/// Moyeu : suit la suspension et le braquage.
#[derive(Component)]
struct Hub(usize);

/// Partie tournante d'une roue.
#[derive(Component)]
struct Spinner(usize);

/// Bras et amortisseur, étirés entre la caisse et le moyeu.
#[derive(Component)]
struct Strut {
    wheel: usize,
    /// Extrémité côté caisse.
    anchor: Vec3,
    /// Extrémité côté moyeu, par rapport au centre de la roue.
    tip: Vec3,
}

#[derive(Component)]
struct GroundShade;

#[derive(Component)]
struct Headlight;

/// Boue collée aux tôles, zone par zone, selon la distance parcourue hors bitume.
#[derive(Resource)]
struct Mud {
    coat: Handle<MudMaterial>,
    /// Angle de chaque roue déjà pris en compte.
    angles: [f32; 4],
    /// Encrassement de 0 à 1 : avant, arrière, flancs, hayon.
    levels: Vec4,
    shown: Vec4,
}

/// Projecteurs allumés en pleine forêt, même à midi (lumens).
const FOREST_BEAM: f32 = 900_000.0;

/// Ressort visuel de caisse : accentue le roulis en virage et le tangage au freinage/gaz
/// sans perturber la physique ni décoller les pneus du sol.
#[derive(Resource, Default)]
struct BodySpring {
    last_vel: Vec3,
    last_pos: Vec3,
    roll: f32,
    roll_vel: f32,
    pitch: f32,
    pitch_vel: f32,
}

/// Patine rallye discrète dès le départ (bas de caisse et arrière légèrement poussiéreux).
const BASE_MUD: Vec4 = Vec4::new(0.06, 0.12, 0.08, 0.06);

/// Distance de roulement (m) sur gravier/terre pour encrasser nettement la carrosserie.
const MUD_DISTANCE: f32 = 600.0;

#[derive(Resource)]
struct Lamps {
    /// Bandeau arrière, toujours allumé.
    tail: Handle<StandardMaterial>,
    brake: Handle<StandardMaterial>,
    reverse: Handle<StandardMaterial>,
    /// Anneaux de jour autour des projecteurs.
    day: Handle<StandardMaterial>,
    head: Handle<StandardMaterial>,
}

/// Lueur rouge des feux stop sur la route.
#[derive(Component)]
struct BrakeGlow;

/// Enveloppe de la voiture pour le fantôme du meilleur temps.
pub fn ghost_mesh() -> Mesh {
    hull(true)
}

/// Tôles qui cachent le ciel à l'habitacle, en triangles.
#[cfg(test)]
pub fn shell() -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for mesh in [hull(false), cabin().0, trim()] {
        let points = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
        let indices: Vec<usize> = mesh.indices().unwrap().iter().collect();
        out.extend(indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| Vec3::from(points[i]))));
    }
    out
}

macro_rules! parts {
    ($name:literal) => {
        kit(include_bytes!(concat!("../../world_gen/assets/models/", $name, ".glb")))
    };
}

/// Pièces d'un modèle embarqué, une par matière, teintées par sommet.
fn kit(bytes: &[u8]) -> Vec<(MaterialId, Mesh)> {
    let parts = world_gen::glb::load(bytes).expect("modèle de voiture invalide");
    parts.iter().map(|(m, data)| (*m, crate::assets::mesh(data, false).0)).collect()
}

/// Matières des pièces rapportées ; la couleur vient des sommets.
struct Finish<M: Asset> {
    paint: Handle<M>,
    metal: Handle<M>,
    matte: Handle<M>,
}

impl<M: Asset> Finish<M> {
    fn of(&self, id: MaterialId) -> Handle<M> {
        match id {
            MaterialId::Metal => self.metal.clone(),
            MaterialId::Rubber => self.matte.clone(),
            _ => self.paint.clone(),
        }
    }
}

pub struct CarPlugin;

impl Plugin for CarPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BodySpring>()
            .add_systems(Startup, spawn)
            .add_systems(Update, (animate, soil, lights).in_set(Tick::Show));
    }
}

/// Avant et arrière de la caisse.
const NOSE: f32 = -1.98;
const TAIL: f32 = 1.96;
const ARCH: f32 = 0.385;

/// Hauteur du capot, de la ceinture de caisse puis du hayon.
const DECK: [(f32, f32); 9] = [
    (NOSE, 0.05),
    (-1.93, 0.17),
    (-1.80, 0.245),
    (-1.40, 0.31),
    (-0.78, 0.40),
    (0.40, 0.43),
    (1.55, 0.47),
    (1.88, 0.44),
    (TAIL, 0.34),
];
const HALF_WIDTH: [(f32, f32); 9] = [
    (NOSE, 0.60),
    (-1.92, 0.74),
    (-1.75, 0.83),
    (-1.24, 0.885),
    (-0.60, 0.865),
    (0.50, 0.87),
    (1.30, 0.895),
    (1.80, 0.83),
    (TAIL, 0.72),
];
const FLOOR: [(f32, f32); 6] =
    [(NOSE, -0.19), (-1.80, -0.25), (-1.0, -0.27), (1.1, -0.27), (1.62, -0.18), (TAIL, -0.04)];
/// Galbe du flanc, du bas de caisse à l'épaule : (hauteur, largeur) relatives.
const FLANK: [(f32, f32); 6] =
    [(0.0, 0.93), (0.12, 0.975), (0.35, 0.995), (0.62, 1.0), (0.85, 0.972), (1.0, 0.90)];
/// Profil du pavillon : pare-brise, toit, lunette.
const ROOF: [(f32, f32); 9] = [
    (-0.92, 0.385),
    (-0.55, 0.62),
    (-0.18, 0.835),
    (0.05, 0.895),
    (0.45, 0.925),
    (0.95, 0.905),
    (1.28, 0.845),
    (1.60, 0.655),
    (1.86, 0.44),
];

fn axle_z(z: f32) -> f32 {
    if z < 0.0 { -AXLE_FRONT } else { AXLE_REAR }
}

/// Centre des roues au repos, dans le repère de la caisse.
const HUB_Y: f32 = -0.17;

fn solid(color: Color, roughness: f32, metallic: f32) -> StandardMaterial {
    StandardMaterial { base_color: color, perceptual_roughness: roughness, metallic, ..default() }
}

#[allow(clippy::type_complexity)]
fn spawn(
    mut commands: Commands,
    quality: Res<Quality>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    (mut muds, mut glosses, mut cabins): (
        ResMut<Assets<MudMaterial>>,
        ResMut<Assets<GlossMaterial>>,
        ResMut<Assets<CabinMaterial>>,
    ),
) {
    let around = gloss::spawn(&mut commands, &mut images);
    // Pas de `clearcoat` Bevy : il reflète le ciel nu même en sous-bois et blanchit les tôles
    // sombres. `gloss.wesl` assure le vernis net à partir du décor réel, contrastant avec la boue mate.
    let paint = StandardMaterial {
        base_color_texture: Some(images.add(livery())),
        perceptual_roughness: 0.19,
        reflectance: 0.55,
        ..default()
    };
    let paint = glosses.add(around.coat(paint, 0.13, 0.95));
    let plate = materials.add(StandardMaterial {
        base_color_texture: Some(images.add(plate_image())),
        perceptual_roughness: 0.5,
        ..default()
    });
    // Reflets mesurés : les pièces aéro noires/carbone ne doivent jamais blanchir au ciel.
    let tinted = |roughness: f32, metallic: f32, reflectance: f32| StandardMaterial {
        perceptual_roughness: roughness,
        metallic,
        reflectance,
        ..default()
    };
    let finish = Finish {
        paint: glosses.add(around.coat(tinted(0.46, 0.0, 0.22), 0.025, 5.0)),
        metal: glosses.add(around.coat(tinted(0.36, 0.85, 0.40), 0.12, 4.0)),
        matte: glosses.add(around.coat(tinted(0.92, 0.0, 0.08), 0.0, 6.0)),
    };
    // Vu à travers les vitres, l'habitacle reste dans la pénombre.
    let mut inner = |base| cabins.add(CabinMaterial { base, extension: Cabin::default() });
    let inner = Finish {
        paint: inner(tinted(0.5, 0.0, 0.2)),
        metal: inner(tinted(0.4, 0.8, 0.4)),
        matte: inner(tinted(0.9, 0.0, 0.1)),
    };
    // Roues poudrées de terre.
    let mut dusty = |roughness: f32, metallic: f32, tint: Color| {
        materials.add(StandardMaterial { reflectance: 0.2, ..solid(tint, roughness, metallic) })
    };
    let dusty = Finish {
        paint: dusty(0.7, 0.0, Color::srgb(0.76, 0.70, 0.62)),
        metal: dusty(0.6, 0.6, Color::srgb(0.72, 0.66, 0.58)),
        matte: dusty(0.95, 0.0, Color::srgb(1.0, 0.95, 0.88)),
    };
    let rubber = materials.add(solid(Color::srgb(0.06, 0.06, 0.062), 0.92, 0.0));
    // Bleuté et peu réfléchissant : l'herbe ensoleillée ne doit pas le faire virer au brun.
    let mut trim_paint = |cull| {
        materials.add(StandardMaterial {
            base_color: Color::srgb(0.045, 0.05, 0.062),
            perceptual_roughness: 0.6,
            reflectance: 0.2,
            cull_mode: Some(cull),
            ..default()
        })
    };
    let black = trim_paint(Face::Back);
    // Envers des tôles, vu à travers les vitres et les passages de roue.
    let lining = trim_paint(Face::Front);
    let glass = StandardMaterial {
        base_color: Color::srgba(0.035, 0.05, 0.06, 0.48),
        perceptual_roughness: 0.09,
        reflectance: 0.45,
        alpha_mode: AlphaMode::Blend,
        ..default()
    };
    let glass = glosses.add(around.coat(glass, 0.06, 1.2));
    let steel = materials.add(solid(Color::srgb(0.55, 0.55, 0.57), 0.35, 0.9));
    let accent = materials.add(solid(Color::srgb(0.93, 0.40, 0.07), 0.45, 0.0));
    let mut lamp = |color: Color| {
        materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.15,
            // Éclat réglé à l'écran : en plein jour, une lampe réelle disparaîtrait.
            emissive_exposure_weight: 0.0,
            ..default()
        })
    };
    let red = Color::srgb(0.40, 0.02, 0.02);
    let (tail, brake) = (lamp(red), lamp(red));
    let clear = Color::srgb(0.75, 0.77, 0.80);
    let (reverse, day, head) = (lamp(clear), lamp(clear), lamp(clear));
    commands.insert_resource(Lamps {
        tail: tail.clone(),
        brake: brake.clone(),
        reverse: reverse.clone(),
        day: day.clone(),
        head: head.clone(),
    });

    let body = commands.spawn((CarBody, Transform::default(), Visibility::Hidden)).id();
    let cabin = cabin();
    let parts = [
        (plates(), plate),
        (trim(), black.clone()),
        (accents(), accent),
        (sockets(), black.clone()),
        (headlights(), head.clone()),
        (day_rings(), day),
        (tail_band(), tail),
        (stop_lights(), brake),
        (reverse_lights(), reverse),
        (exhaust(), steel.clone()),
    ];
    for (mesh, material) in parts {
        let mesh = Mesh3d(meshes.add(mesh));
        commands.spawn((Panel, mesh, MeshMaterial3d(material), ChildOf(body)));
    }
    let coat = muds.add(MudMaterial {
        base: StandardMaterial {
            base_color_texture: Some(images.add(mud_image())),
            perceptual_roughness: 0.92,
            reflectance: 0.15,
            alpha_mode: AlphaMode::Blend,
            depth_bias: 4.0,
            ..default()
        },
        extension: MudCoat::default(),
    });
    commands.insert_resource(Mud {
        coat: coat.clone(),
        angles: [0.0; 4],
        // Une voiture en plein rallye porte déjà poussière et éclaboussures en bas de caisse.
        levels: BASE_MUD,
        shown: Vec4::ZERO,
    });
    for mesh in [hull(false), cabin.0] {
        let mesh = Mesh3d(meshes.add(dents::used(mesh)));
        commands.spawn((Panel, mesh.clone(), MeshMaterial3d(paint.clone()), ChildOf(body)));
        commands.spawn((Panel, mesh.clone(), MeshMaterial3d(lining.clone()), ChildOf(body)));
        commands.spawn((Panel, mesh, MeshMaterial3d(coat.clone()), ChildOf(body)));
    }
    let panes = meshes.add(cabin.1);
    let film = materials.add(StandardMaterial {
        base_color_texture: Some(images.add(dust_image())),
        perceptual_roughness: 1.0,
        reflectance: 0.0,
        alpha_mode: AlphaMode::Blend,
        depth_bias: 2.0,
        cull_mode: None,
        ..default()
    });
    commands.spawn((
        Panel,
        Mesh3d(panes.clone()),
        MeshMaterial3d(film),
        NotShadowCaster,
        ChildOf(body),
    ));
    commands.spawn((Panel, Mesh3d(panes), MeshMaterial3d(glass), NotShadowCaster, ChildOf(body)));
    let bytes = include_bytes!("../../world_gen/assets/models/car_cockpit.glb");
    for (id, data) in world_gen::glb::load(bytes).expect("modèle de voiture invalide") {
        let (keep, replaced) = cockpit::split(&data, id == MaterialId::Rubber);
        for (mut part, outside) in [(keep, false), (replaced, true)] {
            if part.indices.is_empty() {
                continue;
            }
            cockpit::dusk(&mut part);
            let mut piece = commands.spawn((
                Mesh3d(meshes.add(crate::assets::mesh(&part, false).0)),
                MeshMaterial3d(inner.of(id)),
                ChildOf(body),
            ));
            if outside {
                piece.insert(cockpit::OutsideOnly);
            }
        }
    }
    cockpit::spawn(
        &mut commands,
        body,
        *quality,
        &mut meshes,
        &mut images,
        &mut materials,
        &mut cabins,
    );
    for (id, mesh) in parts!("car_aero") {
        let mesh = Mesh3d(meshes.add(mesh));
        let mut piece = commands.spawn((Panel, mesh, ChildOf(body)));
        if id == MaterialId::Water {
            piece.insert(MeshMaterial3d(head.clone()));
        } else {
            piece.insert(MeshMaterial3d(finish.of(id)));
        }
    }
    commands.spawn((
        BrakeGlow,
        PointLight {
            color: Color::srgb(1.0, 0.05, 0.03),
            intensity: 0.0,
            range: 7.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(0.0, 0.25, 2.35),
        ChildOf(body),
    ));
    for side in [-1.0f32, 1.0] {
        commands.spawn((
            Headlight,
            SpotLight {
                color: Color::srgb(1.0, 0.96, 0.88),
                intensity: 0.0,
                range: 65.0,
                inner_angle: 0.28,
                outer_angle: 0.52,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_xyz(side * 0.56, 0.16, -1.96)
                .looking_to(vec3(0.0, -0.14, -1.0), Vec3::Y),
            ChildOf(body),
        ));
    }

    // Ombre de contact : les ombres portées sont trop diffuses sous la caisse, surtout
    // par temps couvert, et la voiture semblerait flotter.
    commands.spawn((
        GroundShade,
        Mesh3d(meshes.add(Plane3d::new(Vec3::Y, vec2(1.15, 2.35)))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::BLACK,
            base_color_texture: Some(images.add(shade())),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            depth_bias: 8.0,
            ..default()
        })),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
    ));

    let mut store = |kit: Vec<(MaterialId, Mesh)>| -> Vec<_> {
        kit.into_iter().map(|(id, mesh)| (meshes.add(mesh), dusty.of(id))).collect()
    };
    let turning: Vec<_> = [parts!("car_tyre"), parts!("car_rim"), parts!("car_disc")]
        .into_iter()
        .flat_map(&mut store)
        .collect();
    let caliper = store(parts!("car_caliper"));
    let mut unit = Shape::default();
    unit.rod(Vec3::ZERO, Vec3::X, 1.0);
    let unit = meshes.add(unit.build());
    for i in 0..4 {
        let side = if i % 2 == 0 { -1.0 } else { 1.0 };
        let hub = commands
            .spawn((Hub(i), Transform::default(), Visibility::default(), ChildOf(body)))
            .id();
        // Le voile de la jante regarde l'extérieur.
        let outward =
            Transform::from_scale(Vec3::ONE).with_rotation(Quat::from_rotation_y(if side < 0.0 {
                std::f32::consts::PI
            } else {
                0.0
            }));
        let spinner = commands
            .spawn((Spinner(i), Transform::default(), Visibility::default(), ChildOf(hub)))
            .id();
        let flip = commands.spawn((outward, Visibility::default(), ChildOf(spinner))).id();
        for (group, parent) in [(&turning, flip), (&caliper, hub)] {
            for (mesh, material) in group {
                commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    ChildOf(parent),
                ));
            }
        }
        let m = wheel_mount(i);
        let struts = [
            (vec3(m.x - side * 0.22, 0.32, m.z), vec3(-side * 0.17, 0.05, 0.0), 0.035, &rubber),
            (vec3(side * 0.34, -0.19, m.z - 0.12), vec3(-side * 0.10, -0.08, 0.0), 0.022, &black),
            (vec3(side * 0.34, -0.19, m.z + 0.14), vec3(-side * 0.10, -0.08, 0.0), 0.022, &black),
        ];
        for (anchor, tip, radius, material) in struts {
            commands.spawn((
                Strut { wheel: i, anchor, tip },
                Transform::from_scale(vec3(1.0, radius, radius)),
                Mesh3d(unit.clone()),
                MeshMaterial3d(material.clone()),
                ChildOf(body),
            ));
        }
    }
}

/// La boue suit les roues : terre et gravier salissent vite, l'herbe et l'asphalte un peu ;
/// le patinage et la vitesse projettent davantage sur les bas de caisse et l'arrière.
fn soil(stage: Res<Stage>, mut mud: ResMut<Mud>, mut materials: ResMut<Assets<MudMaterial>>) {
    let car = &stage.car;
    // Retour à la patine rallye de départ après un redémarrage de spéciale.
    if stage.race.time < 0.05 && car.vel.length() < 0.5 && mud.levels != BASE_MUD {
        mud.levels = BASE_MUD;
        mud.shown = Vec4::ZERO;
        mud.angles = car.wheels.map(|w| w.angle);
        if let Some(mut m) = materials.get_mut(&mud.coat) {
            m.extension.params.levels = BASE_MUD;
        }
        return;
    }
    let mut gain = [0.0f32; 4];
    for (i, wheel) in car.wheels.iter().enumerate() {
        let run = (wheel.angle - mud.angles[i]).abs() * WHEEL_RADIUS;
        mud.angles[i] = wheel.angle;
        let rate = match wheel.surface {
            SurfaceType::Dirt => 1.5,
            SurfaceType::Gravel => 1.2,
            SurfaceType::Grass => 0.45,
            SurfaceType::Asphalt => 0.08,
        };
        // Une remise à zéro des roues n'est pas une distance parcourue.
        if run < 50.0 {
            gain[i] = run * rate * (1.0 + 0.18 * wheel.slip_speed.min(12.0)) / MUD_DISTANCE;
        }
    }
    let fast = (car.vel.length() / 30.0).min(1.0);
    let front = gain[0] + gain[1];
    let rear = gain[2] + gain[3];
    let step = vec4(front * 1.2, rear * 2.0, (front + rear) * 0.9, rear * (0.4 + 1.4 * fast));
    let levels = mud.levels;
    mud.levels = levels + (Vec4::ONE - levels) * step.min(Vec4::ONE);
    if mud.levels.distance(mud.shown) > 0.01
        && let Some(mut m) = materials.get_mut(&mud.coat)
    {
        mud.shown = mud.levels;
        m.extension.params.levels = mud.levels;
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn animate(
    time: Res<Time>,
    stage: Res<Stage>,
    rig: Res<CameraRig>,
    mut spring: ResMut<BodySpring>,
    body: Single<(&mut Transform, &mut Visibility), With<CarBody>>,
    shade: Single<
        (&mut Transform, &mut Visibility),
        (With<GroundShade>, Without<CarBody>, Without<Hub>, Without<Spinner>, Without<Strut>),
    >,
    mut wheels: ParamSet<(
        Query<(&Hub, &mut Transform), Without<CarBody>>,
        Query<(&Spinner, &mut Transform), Without<CarBody>>,
        Query<(&Strut, &mut Transform), Without<CarBody>>,
    )>,
) {
    let car = &stage.car;
    let dt = time.delta_secs().clamp(1e-4, 0.05);
    let pos = car.visual_pos();
    if pos.distance(spring.last_pos) > 10.0 {
        *spring = BodySpring { last_vel: car.vel, last_pos: pos, ..default() };
    } else {
        let world_acc = (car.vel - spring.last_vel) / dt;
        spring.last_vel = car.vel;
        spring.last_pos = pos;
        let local_acc = car.rot.inverse() * world_acc;
        // Freinage (acc +Z) → nez plonge (pitch < 0) ; virage à gauche (acc -X) → roulis à droite.
        let target_pitch = (-local_acc.z * 0.0022).clamp(-0.036, 0.032);
        let target_roll = (-local_acc.x * 0.0034).clamp(-0.052, 0.052);
        let k = 42.0;
        let c = 9.5;
        spring.pitch_vel += ((target_pitch - spring.pitch) * k - spring.pitch_vel * c) * dt;
        spring.roll_vel += ((target_roll - spring.roll) * k - spring.roll_vel * c) * dt;
        spring.pitch = (spring.pitch + spring.pitch_vel * dt).clamp(-0.045, 0.04);
        spring.roll = (spring.roll + spring.roll_vel * dt).clamp(-0.065, 0.065);
    }
    let sway = Quat::from_euler(EulerRot::YXZ, 0.0, spring.pitch, spring.roll);
    let (mut transform, mut visible) = body.into_inner();
    *transform = Transform { translation: pos, rotation: car.rot * sway, scale: Vec3::ONE };
    visible.set_if_neq(if rig.is_onboard() { Visibility::Hidden } else { Visibility::Inherited });

    let (mut at, mut shaded) = shade.into_inner();
    let contacts = car.wheels.map(|w| w.contact);
    let normal = (contacts[1] - contacts[2]).cross(contacts[0] - contacts[3]);
    let normal = normal.normalize_or(Vec3::Y);
    let grounded = car.wheels.iter().filter(|w| w.grounded).count() >= 3;
    let tilt = Quat::from_rotation_arc(car.rot * Vec3::Y, normal);
    let middle = contacts.iter().sum::<Vec3>() / 4.0 + (car.visual_pos() - car.pos);
    *at = Transform::from_translation(middle + normal * 0.03).with_rotation(tilt * car.rot);
    let show = grounded && !rig.is_onboard();
    shaded.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });

    // Compense le roulis/tangage visuel sur les moyeux pour garder les pneus plaqués au sol.
    let hub = |i: usize| {
        let m = wheel_mount(i);
        let lift = -m.x * spring.roll + m.z * spring.pitch;
        m - Vec3::Y * (car.wheels[i].length - lift)
    };
    for (Hub(i), mut t) in &mut wheels.p0() {
        t.translation = hub(*i);
        t.rotation = if *i < 2 { Quat::from_rotation_y(-car.steer_angle) } else { Quat::IDENTITY };
    }
    for (Spinner(i), mut t) in &mut wheels.p1() {
        t.rotation = Quat::from_rotation_x(-car.wheels[*i].angle);
    }
    for (strut, mut t) in &mut wheels.p2() {
        let d = hub(strut.wheel) + strut.tip - strut.anchor;
        t.translation = strut.anchor;
        t.rotation = Quat::from_rotation_arc(Vec3::X, d.normalize_or(Vec3::X));
        t.scale.x = d.length();
    }
}

/// Éclat des lampes : feux de jour et bandeau arrière toujours allumés, stop au freinage,
/// recul en marche arrière, projecteurs à la tombée du jour et sous les arbres.
#[allow(clippy::too_many_arguments)]
fn lights(
    stage: Res<Stage>,
    shade: Res<Shade>,
    lamps: Res<Lamps>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut beams: Query<&mut SpotLight, With<Headlight>>,
    mut glow: Single<&mut PointLight, With<BrakeGlow>>,
    mut shown: Local<Option<(bool, bool, u32)>>,
) {
    let gear = stage.car.gear;
    let (stop, back) = (stage.controls.brake > 0.05 && gear > 0, gear < 0);
    let power = stage.headlight_lumens.max(FOREST_BEAM * shade.0);
    // Par crans : inutile de retoucher les matières à chaque image.
    let now = (stop, back, (power / 20_000.0).round() as u32);
    if *shown == Some(now) {
        return;
    }
    *shown = Some(now);
    let lit = (power / 300_000.0).min(1.0);
    let mut set = |lamp: &Handle<StandardMaterial>, light: LinearRgba| {
        if let Some(mut m) = materials.get_mut(lamp) {
            m.emissive = light;
        }
    };
    let red = |v: f32| LinearRgba::rgb(v, 0.012 * v, 0.006 * v);
    let white = |v: f32| LinearRgba::rgb(v, 0.98 * v, 0.95 * v);
    set(&lamps.tail, red(if stop { 3.4 } else { 0.9 + 0.5 * lit }));
    set(&lamps.brake, red(if stop { 5.5 } else { 0.12 }));
    set(&lamps.reverse, white(if back { 9.0 } else { 0.0 }));
    set(&lamps.day, LinearRgba::rgb(6.0, 6.6, 7.4));
    set(&lamps.head, white(0.15 + 13.0 * lit));
    for mut light in &mut beams {
        light.intensity = power;
    }
    glow.intensity = if stop { 90_000.0 } else { 0.0 };
}

/// Projection latérale (moitié haute) ou zénithale (moitié basse) de la livrée.
fn side_uv(p: Vec3) -> Vec2 {
    vec2((p.z + 2.1) / 4.2, 0.5 * (1.0 - (p.y + 0.35) / 1.4))
}

fn top_uv(p: Vec3) -> Vec2 {
    vec2((p.z + 2.1) / 4.2, 0.5 + 0.5 * (p.x + 1.0) / 2.0)
}

fn stations(from: f32, to: f32, n: usize) -> Vec<f32> {
    (0..=n).map(|i| from + (to - from) * i as f32 / n as f32).collect()
}

/// Coque inférieure : flancs avec passages de roue, capot, faces avant et arrière.
/// Sans `closed`, le dessus est ouvert sous l'habitacle vitré.
fn hull(closed: bool) -> Mesh {
    let zs = stations(NOSE, TAIL, 110);
    let rows = 26;
    let side: Vec<Vec<Vec3>> = zs
        .iter()
        .map(|&z| {
            let (w, low, top) =
                (sample(&HALF_WIDTH, z), sample(&FLOOR, z), sample(&DECK, z) - 0.035);
            (0..=rows)
                .map(|j| {
                    let v = j as f32 / rows as f32;
                    let mut p = vec3(w * sample(&FLANK, v), low + (top - low) * v, z);
                    // Élargisseur au-dessus des roues, puis bord calé sur l'arche.
                    let center = vec2(axle_z(z), HUB_Y);
                    let d = vec2(p.z, p.y) - center;
                    let r = d.length();
                    let bulge = 1.0 - ((r - ARCH - 0.05) / 0.17).clamp(0.0, 1.0);
                    p.x += 0.085 * bulge * bulge * (3.0 - 2.0 * bulge);
                    if r < ARCH {
                        let e = center + d.normalize_or(Vec2::Y) * ARCH;
                        (p.z, p.y) = (e.x, e.y);
                    }
                    p
                })
                .collect()
        })
        .collect();
    let inside = |i: usize, j: usize| {
        let z = 0.5 * (zs[i] + zs[i + 1]);
        let (low, top) = (sample(&FLOOR, z), sample(&DECK, z) - 0.035);
        let y = low + (top - low) * (j as f32 + 0.5) / rows as f32;
        vec2(z - axle_z(z), y - HUB_Y).length() < ARCH - 0.012
    };
    let mut shape = Shape::default();
    shape.grid(&side, side_uv, |i, j| !inside(i, j));

    // Capot et haut de caisse, raccordés à l'épaule.
    let deck: Vec<Vec<Vec3>> = zs
        .iter()
        .zip(&side)
        .map(|(&z, flank)| {
            let edge = flank[rows];
            let top = sample(&DECK, z);
            (0..=10)
                .map(|j| {
                    let v = j as f32 / 10.0;
                    let x = edge.x * (1.0 - v);
                    let rise = (1.0 - (1.0 - v).powi(4)).max(0.0);
                    // Léger bombé, et arêtes de capot vers les ailes.
                    let crease = 0.012 * (1.0 - ((x - 0.55) / 0.10).abs()).max(0.0);
                    vec3(x, edge.y + (top - edge.y) * rise + 0.018 * v + crease, z)
                })
                .collect()
        })
        .collect();
    shape.grid(&deck, top_uv, |i, j| {
        closed || j < 1 || !(-0.72..1.72).contains(&(0.5 * (zs[i] + zs[i + 1])))
    });

    // Faces avant et arrière, bombées.
    for (end, bulge) in [(0, -0.05), (zs.len() - 1, 0.04)] {
        let mut outline = side[end].clone();
        outline.extend(deck[end].iter().skip(1));
        let mut cap: Vec<Vec<Vec3>> = (0..=5)
            .map(|k| {
                let t = k as f32 / 5.0;
                outline
                    .iter()
                    .map(|p| vec3(p.x * (1.0 - t), p.y, p.z + bulge * (1.0 - (1.0 - t).powi(2))))
                    .collect()
            })
            .collect();
        if end == 0 {
            cap.reverse();
        }
        // Dépliage tiré vers le milieu de la voiture : sans lui, une face plate lirait une
        // seule colonne de la texture et se couvrirait de rayures.
        let inward = if end == 0 { 0.55 } else { -0.55 };
        let uv = |p: Vec3| side_uv(p + Vec3::Z * inward * (0.72 - p.x.abs()).max(0.0));
        shape.grid(&cap, uv, |_, _| true);
    }
    shape.mirror();
    shape.build()
}

/// Plaques de portière : une par côté, pour que le numéro se lise des deux.
fn plates() -> Mesh {
    let mut s = Shape::default();
    for side in [-1.0f32, 1.0] {
        let points: Vec<Vec<Vec3>> = (0..=32)
            .map(|i| {
                (0..=20)
                    .map(|j| {
                        let along = side * (i as f32 / 32.0 - 0.5) * 0.52;
                        let (z, y) = (-0.10 + along, -0.02 + j as f32 / 20.0 * 0.30);
                        let (low, top) = (sample(&FLOOR, z), sample(&DECK, z) - 0.035);
                        let x = sample(&HALF_WIDTH, z) * sample(&FLANK, (y - low) / (top - low));
                        vec3(side * (x + 0.010), y, z)
                    })
                    .collect()
            })
            .collect();
        let uv = |p: Vec3| vec2(0.5 - side * (p.z + 0.10) / 0.52, 1.0 - (p.y + 0.02) / 0.30);
        s.grid(&points, uv, |_, _| true);
    }
    s.build()
}

/// Pavillon : `(tôle, vitrages)`.
fn cabin() -> (Mesh, Mesh) {
    // Stations calées sur les montants pour que les vitres aient des bords francs.
    let marks: [f32; 12] =
        [-0.92, -0.86, -0.24, -0.16, 0.36, 0.46, 1.05, 1.16, 1.36, 1.44, 1.78, 1.86];
    let mut zs = vec![marks[0]];
    let mut zone = Vec::new();
    for (k, w) in marks.windows(2).enumerate() {
        let n = ((w[1] - w[0]) / 0.045).ceil() as usize;
        zs.extend(stations(w[0], w[1], n).into_iter().skip(1));
        zone.extend(std::iter::repeat_n(k, n));
    }
    // Hauteurs relatives du flanc ; les bornes 2 et 6 cernent les vitres latérales.
    let heights: [f32; 9] = [0.0, 0.06, 0.14, 0.35, 0.56, 0.74, 0.86, 0.95, 1.0];
    let section: Vec<Vec<Vec3>> = zs
        .iter()
        .map(|&z| {
            let base = sample(&DECK, z) - 0.03;
            let top = sample(&ROOF, z).max(base + 0.01);
            let full = ((top - base) / 0.50).clamp(0.0, 1.0);
            let belt = sample(&HALF_WIDTH, z) * 0.885;
            let roof = belt - 0.17 * full;
            let mut ring: Vec<Vec3> = heights
                .iter()
                .map(|&v| {
                    let inset = (belt - roof) * v.powf(1.25) + 0.05 * full * v.powi(8);
                    vec3(belt - inset, base + (top - 0.02 - base) * v, z)
                })
                .collect();
            let edge = ring[heights.len() - 1];
            for v in [0.10, 0.22, 0.45, 0.7, 1.0f32] {
                let rise = 0.02 + 0.022 * full;
                ring.push(vec3(edge.x * (1.0 - v), edge.y + rise * (1.0 - (1.0 - v).powi(3)), z));
            }
            ring
        })
        .collect();
    let is_glass = |i: usize, j: usize| {
        let side_window = matches!(zone[i], 3 | 5) && (2..6).contains(&j);
        // Déflecteur devant la portière, là où le pare-brise laisse assez de hauteur.
        let side_window = side_window || zone[i] == 1 && zs[i] > -0.60 && (2..6).contains(&j);
        let quarter = zone[i] == 7 && (2..5).contains(&j);
        let screen = matches!(zone[i], 1 | 9) && j >= 9;
        side_window || quarter || screen
    };
    let make = |glass: bool| {
        let mut shape = Shape::default();
        let last = heights.len() - 1;
        shape.grid(&section, side_uv, |i, j| j < last && is_glass(i, j) == glass);
        shape.grid(&section, top_uv, |i, j| j >= last && is_glass(i, j) == glass);
        shape.mirror();
        shape.build()
    };
    (make(false), make(true))
}

/// Pièces noires : calandre, bouclier, passages de roue, bas de caisse, plancher.
fn trim() -> Mesh {
    let mut s = Shape::default();
    let at = Transform::from_xyz;
    s.block(at(0.0, -0.075, -1.985), vec3(0.46, 0.055, 0.05));
    s.block(at(0.0, 0.055, -1.985), vec3(0.30, 0.028, 0.05));
    s.block(at(0.0, -0.20, -1.90), vec3(0.72, 0.018, 0.14));
    s.block(at(0.0, -0.02, 1.95), vec3(0.60, 0.045, 0.045));
    s.block(at(0.0, -0.23, 0.0), vec3(0.62, 0.03, 1.70));
    for side in [-1.0f32, 1.0] {
        s.block(at(side * 0.845, -0.255, 0.03), vec3(0.035, 0.03, 0.80));
        for z in [-AXLE_FRONT, AXLE_REAR] {
            // Puits de roue.
            let rotation = if side < 0.0 {
                Quat::from_rotation_y(std::f32::consts::PI)
            } else {
                Quat::IDENTITY
            };
            let well =
                Transform { translation: vec3(side * 0.48, HUB_Y, z), rotation, scale: Vec3::ONE };
            let profile = [(0.40, ARCH + 0.01), (0.0, ARCH + 0.01), (0.0, 0.0)];
            s.arc(well, &profile, 24, -1.75..1.75);
        }
    }
    s.build()
}

fn accents() -> Mesh {
    let mut s = Shape::default();
    for side in [-1.0f32, 1.0] {
        // Crochets de remorquage.
        s.block(Transform::from_xyz(side * 0.50, -0.17, -2.03), vec3(0.018, 0.03, 0.03));
    }
    s.build()
}

/// Deux projecteurs ronds par côté : centre, axe et rayon.
fn projectors() -> impl Iterator<Item = (Vec3, Vec3, f32)> {
    [-1.0f32, 1.0].into_iter().flat_map(|side| {
        [(0.50, 0.150, -1.945, 0.058), (0.645, 0.160, -1.905, 0.052)].map(|(x, y, z, r)| {
            (vec3(side * x, y, z), vec3(side * 0.16, 0.30, -1.0).normalize(), r)
        })
    })
}

fn headlights() -> Mesh {
    let mut s = Shape::default();
    for (at, toward, r) in projectors() {
        s.rod(at - toward * 0.05, at + toward * 0.018, 0.80 * r);
    }
    s.build()
}

/// Anneaux de jour à LED autour des projecteurs.
fn day_rings() -> Mesh {
    let mut s = Shape::default();
    for (at, toward, r) in projectors() {
        let turn = Quat::from_rotation_arc(Vec3::X, toward);
        let at = Transform::from_translation(at).with_rotation(turn);
        let ring = [(-0.02, 0.88 * r), (0.020, 0.88 * r), (0.020, 1.08 * r), (-0.02, 1.08 * r)];
        s.lathe(at, &ring, 28);
    }
    s.build()
}

/// Logement des optiques, découpé dans la surface de la coque.
fn sockets() -> Mesh {
    patch(-1.965, -1.80, 0.41, 0.73, 0.006)
}

fn patch(from: f32, to: f32, inner: f32, outer: f32, lift: f32) -> Mesh {
    let mut shape = Shape::default();
    let points: Vec<Vec<Vec3>> = stations(from, to, 10)
        .into_iter()
        .map(|z| {
            let w = sample(&HALF_WIDTH, z) * 0.90;
            let (edge, top) = (sample(&DECK, z) - 0.035, sample(&DECK, z));
            (0..=8)
                .map(|j| {
                    let t = j as f32 / 8.0;
                    let x = (outer + (inner - outer) * t).min(w);
                    let v = 1.0 - x / w;
                    vec3(
                        x,
                        edge + (top - edge) * (1.0 - (1.0 - v).powi(4)) + 0.018 * v + lift,
                        z - lift,
                    )
                })
                .collect()
        })
        .collect();
    shape.grid(&points, |_| Vec2::ZERO, |_, _| true);
    shape.mirror();
    shape.build()
}

/// Bandeau à LED d'une aile à l'autre.
fn tail_band() -> Mesh {
    let mut s = Shape::default();
    for side in [-1.0f32, 1.0] {
        s.block(tail_place(side, 0.44, 0.215, 1.985, 0.10), vec3(0.13, 0.013, 0.018));
        s.block(tail_place(side, 0.635, 0.262, 1.945, 0.42), vec3(0.085, 0.008, 0.022));
    }
    s.block(Transform::from_xyz(0.0, 0.200, 2.000), vec3(0.32, 0.007, 0.012));
    s.build()
}

fn tail_place(side: f32, x: f32, y: f32, z: f32, turn: f32) -> Transform {
    let rotation = Quat::from_rotation_y(side * turn) * Quat::from_rotation_z(side * 0.10);
    Transform::from_xyz(side * x, y, z).with_rotation(rotation)
}

/// Feux stop : une grille de diodes dans chaque aile, et le troisième feu en haut du hayon.
fn stop_lights() -> Mesh {
    let mut s = Shape::default();
    for side in [-1.0f32, 1.0] {
        let place = tail_place(side, 0.635, 0.222, 1.945, 0.42);
        for k in 0..14 {
            let (i, j) = (k % 7, k / 7);
            let at = vec3((i as f32 - 3.0) * 0.0235, 0.012 - 0.024 * j as f32, 0.0);
            s.block(place * Transform::from_translation(at), vec3(0.0095, 0.0095, 0.024));
        }
    }
    s.block(Transform::from_xyz(0.0, 0.885, 1.30), vec3(0.17, 0.009, 0.014));
    s.build()
}

fn reverse_lights() -> Mesh {
    let mut s = Shape::default();
    for side in [-1.0f32, 1.0] {
        s.block(tail_place(side, 0.44, 0.176, 1.982, 0.10), vec3(0.055, 0.012, 0.018));
    }
    s.build()
}

fn exhaust() -> Mesh {
    let mut s = Shape::default();
    let at = Transform::from_xyz(0.34, -0.12, 1.82)
        .with_rotation(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));
    s.lathe(at, &[(0.0, 0.0), (0.0, 0.05), (0.19, 0.05), (0.19, 0.040), (0.05, 0.040)], 18);
    s.build()
}

fn shade() -> Image {
    let n = 64;
    let data = (0..n * n)
        .flat_map(|i| {
            let p = vec2((i % n) as f32 + 0.5, (i / n) as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let world = p * vec2(1.15, 2.35);
            // Noyau d'AO dense directement sous le châssis + pénombre douce autour.
            let core_d = (world.abs() - vec2(0.76, 1.76)).max(Vec2::ZERO).length();
            let core = (1.0 - core_d / 0.28).clamp(0.0, 1.0);
            let skirt_d = (world.abs() - vec2(0.62, 1.68)).max(Vec2::ZERO).length();
            let skirt = (1.0 - skirt_d / 0.58).clamp(0.0, 1.0);
            // Ancrage renforcé sous les 4 pneus pour coller visuellement les roues à la route.
            let mut wheels = 0.0f32;
            for sx in [-0.78f32, 0.78] {
                for sz in [-AXLE_FRONT, AXLE_REAR] {
                    let wd = ((world - vec2(sx, sz)) / vec2(0.24, 0.38)).length();
                    wheels = wheels.max((1.0 - wd).clamp(0.0, 1.0));
                }
            }
            let smooth = |v: f32| v * v * (3.0 - 2.0 * v);
            let a = (0.76 * smooth(core) + 0.22 * smooth(skirt) + 0.35 * smooth(wheels)).min(0.92);
            [255, 255, 255, (a * 255.0) as u8]
        })
        .collect();
    Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Projections de terre, plus denses en bas et derrière les roues ; même dépliage que
/// la livrée.
fn mud_image() -> Image {
    let n = 512u32;
    let value = |x: f32, y: f32| {
        let (i, j) = (x.floor(), y.floor());
        let (u, v) = (x - i, y - j);
        let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
        let at = |a: f32, b: f32| ((a * 127.1 + b * 311.7).sin() * 43_758.547).rem_euclid(1.0);
        let row = |b: f32| at(i, b) * (1.0 - u) + at(i + 1.0, b) * u;
        row(j) * (1.0 - v) + row(j + 1.0) * v
    };
    let noise = |x: f32, y: f32| {
        (0..4).map(|o| value(x * 2f32.powi(o), y * 2f32.powi(o)) * 0.5f32.powi(o + 1)).sum::<f32>()
    };
    let mut data = Vec::with_capacity((n * n * 4) as usize);
    for i in 0..n * n {
        let (u, v) = (((i % n) as f32 + 0.5) / n as f32, ((i / n) as f32 + 0.5) / n as f32);
        let z = u * 4.2 - 2.1;
        let (y, film) = if v < 0.5 {
            ((1.0 - v * 2.0) * 1.4 - 0.35, 0.16)
        } else {
            // Dessus : voile de poussière, plus épais à l'arrière.
            (0.55, 0.14 + 0.08 * (z / 2.0).max(0.0))
        };
        // Gerbes soulevées par chaque roue, étirées vers l'arrière.
        let spray = [-AXLE_FRONT, AXLE_REAR]
            .map(|a| (1.0 - ((z - a - 0.35) / 0.75).abs()).max(0.0))
            .into_iter()
            .fold(0.0, f32::max);
        let splash = noise(z * 9.0, y * 16.0);
        let level = 0.10 + 0.38 * spray + 0.75 * (splash - 0.45);
        let low = ((level - y) / 0.16).clamp(0.0, 1.0);
        let drops =
            ((noise(z * 26.0 + 40.0, y * 30.0) - 0.60 + 0.12 * (0.6 - y)) / 0.05).clamp(0.0, 1.0);
        let grain = noise(z * 60.0, y * 60.0 + v * 9.0);
        let a = (film * (0.6 + grain)).max(low * (0.72 + 0.3 * grain)).max(drops * 0.75).min(0.95);
        let tone = 0.75 + 0.5 * grain;
        data.extend([100.0, 83.0, 64.0].map(|c: f32| (c * tone).min(255.0) as u8));
        data.push((a * 255.0) as u8);
    }
    Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Poussière des vitres, même dépliage que la livrée ; les balais dégagent deux arcs.
fn dust_image() -> Image {
    let n = 1024u32;
    let hash = |x: i32, y: i32| {
        let h = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
        let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        ((h ^ (h >> 16)) & 0xffff) as f32 / 65535.0
    };
    let soft = |x: f32, y: f32| {
        let (i, j) = (x.floor(), y.floor());
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (u, v) = (s(x - i), s(y - j));
        let at = |a: i32, b: i32| hash(i as i32 + a, j as i32 + b);
        at(0, 0).lerp(at(1, 0), u).lerp(at(0, 1).lerp(at(1, 1), u), v)
    };
    let ramp = |a: f32, b: f32, x: f32| {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let mut data = Vec::with_capacity((n * n * 4) as usize);
    for i in 0..n * n {
        let (px, py) = ((i % n) as f32, (i / n) as f32);
        let cloud = 0.6 * soft(px / 46.0, py / 46.0) + 0.4 * soft(px / 13.0, py / 13.0);
        let mut veil = 0.05 + 0.11 * cloud;
        let z = (px + 0.5) / n as f32 * 4.2 - 2.1;
        if py >= 512.0 && z < 0.0 {
            let x = (py + 0.5 - 512.0) / 512.0 * 2.0 - 1.0;
            let mut clean = 0.0f32;
            for pivot in [0.0, 0.59] {
                // Le verre est incliné : sa longueur vaut 1,35 fois sa projection.
                let p = vec2(x - pivot, (z + 0.97) * 1.35);
                let (r, a) = (p.length(), p.y.atan2(p.x));
                let wiped = ramp(0.07, 0.10, r) * ramp(0.575, 0.555, r) * ramp(0.10, 0.16, a);
                clean = clean.max(wiped * (0.90 - 0.10 * soft(r * 260.0, a * 3.0)));
            }
            veil = (veil + 0.03) * (1.0 - clean);
        }
        // Éclaboussures sèches et impacts d'insectes.
        let cell = vec2(px / 17.0, py / 17.0);
        let (ci, cj) = (cell.x.floor() as i32, cell.y.floor() as i32);
        if hash(ci + 911, cj + 77) > 0.86 {
            let centre = vec2(hash(ci, cj + 400), hash(ci + 400, cj)) * 0.6 + 0.2;
            let size = 0.03 + 0.09 * hash(ci + 5, cj + 9);
            let d = (cell - cell.floor()).distance(centre);
            veil = veil.max(0.34 * ramp(size, 0.5 * size, d));
        }
        data.extend([164, 146, 120, (veil * 255.0) as u8]);
    }
    let mut image = Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

const LIVERY_W: u32 = 1024;
const LIVERY_H: u32 = 1024;

/// Livrée fictive : gris argent, bas et poupe noirs, filets orange et bleu pétrole.
fn livery() -> Image {
    let silver = Vec3::new(0.50, 0.515, 0.535);
    let black = Vec3::new(0.055, 0.058, 0.066);
    let petrol = Vec3::new(0.035, 0.19, 0.26);
    let orange = Vec3::new(0.93, 0.40, 0.07);
    let seam = Vec3::new(0.02, 0.02, 0.025);
    let mut data = Vec::with_capacity((LIVERY_W * LIVERY_H * 4) as usize);
    // Trait d'épaisseur `w` (m), adouci sur un texel.
    let line = |d: f32, w: f32| (1.0 - (d.abs() - w) / 0.004).clamp(0.0, 1.0);
    let step = |d: f32| (d / 0.004 + 0.5).clamp(0.0, 1.0);
    for py in 0..LIVERY_H {
        let v = (py as f32 + 0.5) / LIVERY_H as f32;
        for px in 0..LIVERY_W {
            let z = (px as f32 + 0.5) / LIVERY_W as f32 * 4.2 - 2.1;
            let mut c;
            if v < 0.5 {
                let y = (1.0 - v * 2.0) * 1.4 - 0.35;
                // La vague de couleur monte vers l'arrière.
                let wave = -0.08 + 0.52 * ((z + 0.4) / 2.2).clamp(0.0, 1.0).powi(2);
                c = silver.lerp(petrol, step(wave + 0.075 - y));
                c = c.lerp(black, step(wave - y));
                c = c.lerp(orange, line(y - wave - 0.012, 0.010));
                let door = (-0.27..0.42).contains(&y);
                if door {
                    for s in [-0.60, 0.42, 1.02] {
                        let bow = 0.03 * (y - 0.1);
                        c = c.lerp(seam, line(z - s + bow, 0.0035));
                    }
                }
                if (-0.60..1.02).contains(&z) {
                    c = c.lerp(seam, line(y + 0.235, 0.0035));
                }
                c = c.lerp(seam, line(z - 0.33, 0.055) * line(y - 0.33, 0.012));
            } else {
                let x = (v * 2.0 - 1.0) * 2.0 - 1.0;
                c = silver;
                let bands = (x.abs() - 0.17).abs();
                c = c.lerp(black, line(bands, 0.075));
                c = c.lerp(orange, line(bands - 0.095, 0.010));
                // Contour du capot et du hayon.
                if z < -0.82 {
                    let hood = (x.abs() - 0.66).max(-1.76 - z);
                    c = c.lerp(seam, line(hood, 0.0035));
                    for side in [-1.0f32, 1.0] {
                        let vent = ((x - side * 0.36).abs() - 0.07).max((z + 1.18).abs() - 0.10);
                        let slat = ((z + 1.18) * 90.0).sin();
                        c = c.lerp(seam, step(-vent) * if slat > -0.3 { 1.0 } else { 0.35 });
                    }
                }
            }
            let srgb = (c * 255.0).round();
            data.extend([srgb.x as u8, srgb.y as u8, srgb.z as u8, 255]);
        }
    }
    let mut image = Image::new(
        Extent3d { width: LIVERY_W, height: LIVERY_H, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = bevy::image::ImageSampler::linear();
    image
}

fn plate_image() -> Image {
    let (w, h) = (260u32, 150u32);
    let data = (0..w * h)
        .flat_map(|i| {
            // Repère centré, 0,26 × 0,15 m de demi-taille.
            let x = ((i % w) as f32 + 0.5) / w as f32 * 2.0 - 1.0;
            let y = 1.0 - ((i / w) as f32 + 0.5) / h as f32 * 2.0;
            let edge = ((1.0 - x.abs()) * 0.26).min((1.0 - y.abs()) * 0.15) - 0.007;
            let ink = (number((x, y)).max(-edge) / 0.002 + 0.5).clamp(0.0, 1.0);
            let c = ((0.86 - 0.80 * ink) * 255.0) as u8;
            [c, c, c, 255]
        })
        .collect();
    Image::new(
        Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Distance signée (positive à l'intérieur) au nombre 28, repère de −1 à 1.
fn number((x, y): (f32, f32)) -> f32 {
    const SEGMENTS: [[(f32, f32); 2]; 7] = [
        [(-1.0, 1.0), (1.0, 1.0)],
        [(1.0, 1.0), (1.0, 0.0)],
        [(1.0, 0.0), (1.0, -1.0)],
        [(-1.0, -1.0), (1.0, -1.0)],
        [(-1.0, -1.0), (-1.0, 0.0)],
        [(-1.0, 0.0), (-1.0, 1.0)],
        [(-1.0, 0.0), (1.0, 0.0)],
    ];
    let digit = |x: f32, on: &[usize]| {
        // Chiffres légèrement inclinés, dans un gabarit de 0,16 × 0,11 m.
        let p = vec2((x - 0.12 * y) * 0.25, y * 0.15);
        on.iter()
            .map(|&k| {
                let [a, b] = SEGMENTS[k].map(|(u, v)| vec2(u * 0.05, v * 0.09));
                let t = ((p - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                0.017 - p.distance(a + (b - a) * t)
            })
            .fold(f32::MIN, f32::max)
    };
    digit(x + 0.38, &[0, 1, 6, 4, 3]).max(digit(x - 0.38, &[0, 1, 2, 3, 4, 5, 6]))
}
