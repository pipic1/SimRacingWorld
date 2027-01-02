//! Voiture visible : compacte de rallye originale, entièrement modélisée ici.
//!
//! La caisse vient de `bodywork.rs`, sa peinture de `livery.rs`, le pavillon et l'assemblage
//! d'ici. Roues, appendices et habitacle viennent de modèles Sculta
//! (`world_gen/assets/models/car_*.sculta`) dont seule la couleur sert.

use crate::Quality;
use crate::bodywork::{self as body_shape, ARCH, DECK, HALF_WIDTH, HUB_Y, skin, strip};
use crate::camera::CameraRig;
use crate::cockpit;
use crate::dents::{self, Panel};
use crate::exposure::Shade;
use crate::gloss::{self, Cabin, CabinMaterial, GlossMaterial};
use crate::livery::{self, Sticker};
use crate::mud::{MudCoat, MudMaterial};
use crate::shape::{Shape, sample};
use crate::stage::{Stage, Tick};
use crate::vehicle::{AXLE_FRONT, AXLE_REAR, WHEEL_RADIUS, wheel_mount};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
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

/// Au départ, la voiture sort du parc d'assistance : à peine un voile en bas de caisse.
const BASE_MUD: Vec4 = Vec4::new(0.015, 0.03, 0.02, 0.01);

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

/// Lueur rouge des feux arrière sur la route.
#[derive(Component)]
struct BrakeGlow;

/// Lumière des feux stop et des feux de position (lumens), en plein jour puis de nuit. De jour
/// elle est exagérée pour se deviner ; la nuit, l'œil ouvert à fond, quelques centaines suffisent.
const BRAKE: [f32; 2] = [90_000.0, 1_500.0];
const TAIL: [f32; 2] = [0.0, 160.0];

/// Éclairement de la route derrière la voiture ; `height` : sinus de la hauteur du soleil.
fn rear_glow(height: f32, stop: bool) -> f32 {
    let night = ((0.12 - height) / 0.24).clamp(0.0, 1.0);
    if stop {
        // L'exposition suit les puissances de deux : un mélange direct éblouirait au crépuscule.
        BRAKE[0] * (BRAKE[1] / BRAKE[0]).powf(night)
    } else {
        TAIL[0] + (TAIL[1] - TAIL[0]) * night * night
    }
}

/// Enveloppe de la voiture pour le fantôme du meilleur temps.
pub fn ghost_mesh() -> Mesh {
    hull(true, false)
}

/// Tôles qui cachent le ciel à l'habitacle, en triangles.
#[cfg(test)]
pub fn shell() -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for mesh in [hull(false, false), cabin(false).0, trim()] {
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
            .add_systems(PostStartup, set_apart)
            .add_systems(Update, (animate, soil, lights).in_set(Tick::Show));
    }
}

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
    let [color, orm] = livery::paint().map(|image| images.add(image));
    let paint = StandardMaterial {
        base_color_texture: Some(color),
        // La rugosité vient de la texture : laque, plastique mat et fond des grilles.
        metallic_roughness_texture: Some(orm.clone()),
        occlusion_texture: Some(orm),
        perceptual_roughness: 1.0,
        reflectance: 0.30,
        ..default()
    };
    // Reflet de face mesuré : au-delà, le ciel voile la couleur et la voiture vire au gris.
    let paint = glosses.add(around.coat(paint, 0.045, 0.95));
    let plate = StandardMaterial {
        base_color_texture: Some(images.add(livery::stickers())),
        perceptual_roughness: 0.28,
        reflectance: 0.30,
        ..default()
    };
    let plate = glosses.add(around.coat(plate, 0.040, 1.2));
    // Reflets mesurés : les pièces aéro noires/carbone ne doivent jamais blanchir au ciel.
    let tinted = |roughness: f32, metallic: f32, reflectance: f32| StandardMaterial {
        perceptual_roughness: roughness,
        metallic,
        reflectance,
        ..default()
    };
    let finish = Finish {
        paint: glosses.add(around.coat(tinted(0.42, 0.0, 0.22), 0.018, 5.0)),
        metal: glosses.add(around.coat(tinted(0.36, 0.85, 0.40), 0.12, 4.0)),
        matte: glosses.add(around.coat(tinted(0.92, 0.0, 0.08), 0.0, 6.0)),
    };
    // Pièces laquées comme la caisse : aileron, joues, rétroviseurs.
    let lacquer = glosses.add(around.coat(tinted(0.18, 0.0, 0.30), 0.045, 1.0));
    // Vu à travers les vitres, l'habitacle reste dans la pénombre.
    let mut inner = |base| cabins.add(CabinMaterial { base, extension: Cabin::default() });
    let inner = Finish {
        paint: inner(tinted(0.5, 0.0, 0.2)),
        metal: inner(tinted(0.4, 0.8, 0.4)),
        matte: inner(tinted(0.9, 0.0, 0.1)),
    };
    // Roues à peine poudrées de terre : jantes blanches et pneus noirs doivent trancher.
    let mut dusty = |roughness: f32, metallic: f32, tint: Color| {
        materials.add(StandardMaterial { reflectance: 0.2, ..solid(tint, roughness, metallic) })
    };
    let dusty = Finish {
        paint: dusty(0.42, 0.0, Color::srgb(0.95, 0.93, 0.89)),
        metal: dusty(0.6, 0.6, Color::srgb(0.86, 0.83, 0.78)),
        matte: dusty(0.95, 0.0, Color::srgb(0.60, 0.58, 0.55)),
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
    // Glace des optiques, presque invisible hors de ses reflets.
    let cover = StandardMaterial {
        base_color: Color::srgba(0.05, 0.05, 0.06, 0.10),
        perceptual_roughness: 0.08,
        reflectance: 0.45,
        alpha_mode: AlphaMode::Blend,
        ..default()
    };
    let cover = glosses.add(around.coat(cover, 0.03, 1.0));
    let steel = materials.add(solid(Color::srgb(0.55, 0.55, 0.57), 0.35, 0.9));
    let mut lamp = |color: Color| {
        materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.15,
            // Éclat réglé à l'écran : en plein jour, une lampe réelle disparaîtrait.
            emissive_exposure_weight: 0.0,
            ..default()
        })
    };
    let (tail, brake) =
        (lamp(Color::srgb(0.40, 0.02, 0.02)), lamp(Color::srgb(0.20, 0.008, 0.010)));
    let clear = Color::srgb(0.75, 0.77, 0.80);
    let (reverse, day, head) = (lamp(Color::srgb(0.30, 0.31, 0.33)), lamp(clear), lamp(clear));
    commands.insert_resource(Lamps {
        tail: tail.clone(),
        brake: brake.clone(),
        reverse: reverse.clone(),
        day: day.clone(),
        head: head.clone(),
    });

    let body = commands.spawn((CarBody, Transform::default(), Visibility::Hidden)).id();
    let cabin = cabin(false);
    let parts = [
        (trim(), black.clone()),
        (headlights(), head.clone()),
        (day_strips(), day),
        (tail_band(), tail),
        (stop_lights(), brake),
        (reverse_lights(), reverse),
        (exhaust(), steel.clone()),
    ];
    for (mesh, material) in parts {
        let mesh = Mesh3d(meshes.add(mesh));
        commands.spawn((Panel, mesh, MeshMaterial3d(material), ChildOf(body)));
    }
    for (mesh, material) in [(stickers(), plate), (covers(), cover)] {
        let mesh = Mesh3d(meshes.add(mesh));
        commands.spawn((Panel, mesh, MeshMaterial3d(material), NotShadowCaster, ChildOf(body)));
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
        levels: BASE_MUD,
        shown: Vec4::ZERO,
    });
    let shadow = materials.add(StandardMaterial { cull_mode: None, ..default() });
    // La boue garde son propre dépliage, celui que lit `mud.wesl`.
    let soiled = [hull(false, true), self::cabin(true).0];
    for (mesh, soiled) in [hull(false, false), cabin.0].into_iter().zip(soiled) {
        let mesh = Mesh3d(meshes.add(dents::used(mesh)));
        let soiled = Mesh3d(meshes.add(dents::used(soiled)));
        // La tôle est dessinée deux fois, dehors et dedans, mais n'a besoin que d'une ombre : un
        // maillage à deux faces que seul le soleil voit. Sans les faces intérieures, un soleil
        // bas traverserait la caisse par le dessous.
        commands.spawn((
            mesh.clone(),
            MeshMaterial3d(shadow.clone()),
            crate::umbra::caster_layer(),
            ChildOf(body),
        ));
        commands.spawn((
            Panel,
            mesh.clone(),
            MeshMaterial3d(paint.clone()),
            NotShadowCaster,
            ChildOf(body),
        ));
        commands.spawn((
            Panel,
            mesh,
            MeshMaterial3d(lining.clone()),
            NotShadowCaster,
            ChildOf(body),
        ));
        commands.spawn((
            Panel,
            soiled,
            MeshMaterial3d(coat.clone()),
            NotShadowCaster,
            ChildOf(body),
        ));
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
                // Derrière les vitres, l'ombre du pilote se perd dans celle de la caisse.
                piece.insert((cockpit::OutsideOnly, NotShadowCaster));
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
        if id == MaterialId::RedPaint {
            piece.insert(MeshMaterial3d(lacquer.clone()));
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
                // Plein feu au centre, puis un long dégradé : un vrai faisceau n'a pas de bord.
                inner_angle: 0.08,
                outer_angle: 0.74,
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

/// Met toutes les pièces sur le calque de la voiture : Bevy ne le transmet pas aux enfants.
fn set_apart(
    mut commands: Commands,
    body: Single<Entity, With<CarBody>>,
    children: Query<&Children>,
    pieces: Query<(), (With<Mesh3d>, Without<RenderLayers>)>,
) {
    for piece in children.iter_descendants(*body).filter(|e| pieces.contains(*e)) {
        commands.entity(piece).insert(crate::umbra::car_layer());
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
            SurfaceType::Dirt => 1.35,
            SurfaceType::Gravel => 0.45,
            SurfaceType::Grass => 0.40,
            SurfaceType::Asphalt => 0.08,
        };
        // Une remise à zéro des roues n'est pas une distance parcourue.
        if run < 50.0 {
            gain[i] = run * rate * (1.0 + 0.08 * wheel.slip_speed.min(10.0)) / MUD_DISTANCE;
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
    mut beams: Query<(&mut SpotLight, &mut Transform), With<Headlight>>,
    mut glow: Single<&mut PointLight, With<BrakeGlow>>,
    mut shown: Local<Option<(bool, bool, u32, u32)>>,
) {
    let gear = stage.car.gear;
    let (stop, back) = (stage.controls.brake > 0.05 && gear > 0, gear < 0);
    // De nuit, portée et puissance ne dépendent plus des arbres.
    let night = stage.sun_height < 0.0;
    let forest = if night { 0.0 } else { FOREST_BEAM * shade.0 };
    let power = stage.headlight_lumens.max(forest);
    // Par crans : inutile de retoucher les matières à chaque image.
    let behind = rear_glow(stage.sun_height, stop);
    let now = (stop, back, (power / 20_000.0).round() as u32, behind.round() as u32);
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
    let red = |v: f32| LinearRgba::rgb(v, 0.004 * v, 0.002 * v);
    let white = |v: f32| LinearRgba::rgb(v, 0.98 * v, 0.95 * v);
    set(&lamps.tail, red(if stop { 3.4 } else { 1.3 + 0.5 * lit }));
    set(&lamps.brake, red(if stop { 5.5 } else { 0.12 }));
    set(&lamps.reverse, white(if back { 9.0 } else { 0.0 }));
    set(&lamps.day, LinearRgba::rgb(6.0, 6.6, 7.4));
    set(&lamps.head, white(0.15 + 13.0 * lit));
    for (mut light, mut aim) in &mut beams {
        light.intensity = power;
        light.range = if night { 190.0 } else { 65.0 };
        // Pleins phares la nuit : visés presque à l'horizon, ils portent au virage suivant au
        // lieu de blanchir le bitume devant le capot.
        aim.look_to(vec3(0.0, if night { -0.035 } else { -0.14 }, -1.0), Vec3::Y);
    }
    glow.intensity = behind;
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

/// Coque inférieure ; `soiled` : dépliage de la boue au lieu de celui de la livrée.
fn hull(closed: bool, soiled: bool) -> Mesh {
    use crate::bodywork::Face::Top;
    if !soiled {
        return body_shape::hull(closed, &livery::hull_uv);
    }
    body_shape::hull(closed, &|face, _, p, _| {
        if face == Top {
            return top_uv(p);
        }
        // Aux deux bouts, tiré vers le milieu : une face plate lirait une seule colonne.
        let inward = -0.55 * p.z.signum() * (0.72 - p.x).max(0.0);
        side_uv(p + Vec3::Z * inward * ((p.z.abs() - 1.7) / 0.2).clamp(0.0, 1.0))
    })
}

/// Numéro sur les portières, plaque du hayon et nom sur la tranche de l'aileron.
fn stickers() -> Mesh {
    let mut s = Shape::default();
    let mut lay = |kind: Sticker, place: &dyn Fn(Vec2) -> Vec3| {
        let points: Vec<Vec<Vec3>> = (0..=32)
            .map(|i| {
                // De droite à gauche : la face regarde l'extérieur.
                let u = 1.0 - i as f32 / 32.0;
                (0..=14)
                    .map(|j| place(vec2(u - 0.5, j as f32 / 14.0 - 0.5) * kind.size()))
                    .collect()
            })
            .collect();
        let uv = |i: usize, j: usize| kind.uv(vec2(1.0 - i as f32 / 32.0, 1.0 - j as f32 / 14.0));
        s.sheet(&points, uv, |_, _| true);
    };
    for side in [-1.0f32, 1.0] {
        // De gauche à droite pour qui regarde ce flanc.
        lay(Sticker::Door, &|p| {
            let at = skin(body_shape::along(-0.11 - side * p.x), 0.062 + p.y, 0.004);
            vec3(side * at.x, at.y, at.z)
        });
    }
    lay(Sticker::Tag, &|p| {
        let at = skin(body_shape::across(p.x.abs(), true), p.y, 0.004);
        vec3(p.x, p.y, at.z)
    });
    lay(Sticker::Banner, &|p| vec3(p.x, 1.150 + p.y, 2.0385));
    s.build()
}

/// Pavillon : `(tôle, vitrages)`.
fn cabin(soiled: bool) -> (Mesh, Mesh) {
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
        // Les vitres poussiéreuses suivent le même dépliage que la boue.
        let old = soiled || glass;
        let side = |p: Vec3| if old { side_uv(p) } else { livery::cabin_uv(p) };
        let top = |p: Vec3| if old { top_uv(p) } else { livery::top_uv(p) };
        shape.grid(&section, side, |i, j| j < last && is_glass(i, j) == glass);
        shape.grid(&section, top, |i, j| j >= last && is_glass(i, j) == glass);
        shape.mirror();
        shape.build()
    };
    (make(false), make(true))
}

/// Pièces noires : passages de roue et plancher.
fn trim() -> Mesh {
    let mut s = Shape::default();
    s.block(Transform::from_xyz(0.0, -0.23, 0.0), vec3(0.62, 0.03, 1.70));
    for side in [-1.0f32, 1.0] {
        for z in [-AXLE_FRONT, AXLE_REAR] {
            // Puits de roue.
            let rotation = if side < 0.0 {
                Quat::from_rotation_y(std::f32::consts::PI)
            } else {
                Quat::IDENTITY
            };
            let well =
                Transform { translation: vec3(side * 0.505, HUB_Y, z), rotation, scale: Vec3::ONE };
            let profile = [(0.40, ARCH + 0.01), (0.0, ARCH + 0.01), (0.0, 0.0)];
            s.arc(well, &profile, 24, -1.75..1.75);
        }
    }
    s.build()
}

/// Repère posé sur la tôle : X vers l'avant, Y vers le haut, Z vers l'extérieur.
fn mount(s: f32, y: f32, lift: f32) -> Transform {
    let at = skin(s, y, lift);
    let e = 0.012;
    let along = (skin(s + e, y, 0.0) - skin(s - e, y, 0.0)).normalize();
    let out = Vec3::Y.cross(along).normalize();
    let up = out.cross(along) * -1.0;
    Transform::from_translation(at)
        .with_rotation(Quat::from_mat3(&Mat3::from_cols(-along, up, out)))
}

/// Les deux côtés d'une pièce modelée à droite.
fn pair(build: impl Fn(&mut Shape)) -> Mesh {
    let mut s = Shape::default();
    build(&mut s);
    s.mirror();
    s.build()
}

/// Bas et haut de l'optique avant à l'abscisse `s`, en retrait de `inset`.
fn lamp_edges(s: f32, inset: f32) -> (f32, f32) {
    let low = if s < 0.64 { 0.062 + 0.017 * (s - 0.40) } else { 0.066 + 0.2245 * (s - 0.64) };
    (low + inset, 0.126 + 0.1212 * (s - 0.40) - inset)
}

/// Trois blocs à LED par optique.
fn headlights() -> Mesh {
    pair(|m| {
        for (s, wide) in [(0.475, 0.040), (0.585, 0.040), (0.690, 0.034), (0.785, 0.026)] {
            let (low, high) = lamp_edges(s, 0.018);
            let place = mount(s, 0.5 * (low + high) + 0.004, 0.004);
            m.block(place, vec3(wide, 0.40 * (high - low), 0.008));
        }
    })
}

/// Feux de jour : un trait sous l'optique, qui remonte vers la calandre.
fn day_strips() -> Mesh {
    pair(|m| {
        strip(m, 40, -0.004, |t| {
            let s = 0.408 + 0.66 * t;
            let low = lamp_edges(s, 0.008).0;
            [(s, low), (s, low + 0.011)]
        });
        strip(m, 4, -0.004, |t| {
            let s = 0.408 + 0.011 * t;
            [(s, 0.074), (s, 0.118)]
        });
    })
}

/// Glaces lisses par-dessus les quatre optiques.
fn covers() -> Mesh {
    let total = body_shape::length();
    pair(|m| {
        strip(m, 40, 0.003, |t| {
            let s = 0.40 + 0.67 * t;
            let (low, high) = lamp_edges(s, 0.0);
            [(s, low), (s, high)]
        });
        strip(m, 40, 0.003, |t| {
            let back = 1.03 - 0.61 * t;
            let (low, high) = tail_edges(back, 0.0);
            [(total - back, low), (total - back, high)]
        });
    })
}

/// Bas et haut du feu arrière à la distance `back` du milieu du hayon.
fn tail_edges(back: f32, inset: f32) -> (f32, f32) {
    let low =
        if back < 0.70 { 0.232 - 0.1286 * (back - 0.42) } else { 0.196 + 0.1833 * (back - 0.70) };
    (low + inset, 0.334 - 0.0207 * (back - 0.42) - inset)
}

/// Signature arrière : un contour en C dans chaque aile, reliés par un trait sur le hayon.
fn tail_band() -> Mesh {
    let total = body_shape::length();
    pair(|m| {
        for top in [false, true] {
            strip(m, 36, -0.004, |t| {
                let back = 0.985 - 0.545 * t;
                let (low, high) = tail_edges(back, 0.010);
                let (a, b) = if top { (high - 0.018, high) } else { (low, low + 0.018) };
                [(total - back, a), (total - back, b)]
            });
        }
        strip(m, 4, -0.004, |t| {
            let back = 0.460 - 0.020 * t;
            let (low, high) = tail_edges(back, 0.010);
            [(total - back, low), (total - back, high)]
        });
        strip(m, 24, 0.004, |t| {
            let back = 0.42 * (1.0 - t);
            [(total - back, 0.316), (total - back, 0.328)]
        });
    })
}

/// Feux stop : une grille de diodes dans chaque aile, et le troisième feu en haut du hayon.
fn stop_lights() -> Mesh {
    let total = body_shape::length();
    let mut s = Shape::default();
    for i in 0..9 {
        let back = 0.575 + 0.036 * i as f32;
        let (low, high) = tail_edges(back, 0.038);
        for j in 0..2 {
            let y = low + (high - low) * (0.25 + 0.5 * j as f32);
            s.block(mount(total - back, y, 0.006), vec3(0.0145, 0.0115, 0.006));
        }
    }
    s.mirror();
    s.block(Transform::from_xyz(0.0, 0.885, 1.30), vec3(0.17, 0.009, 0.014));
    s.build()
}

fn reverse_lights() -> Mesh {
    let total = body_shape::length();
    pair(|m| m.block(mount(total - 0.505, 0.277, 0.006), vec3(0.026, 0.024, 0.006)))
}

fn exhaust() -> Mesh {
    let mut s = Shape::default();
    let at = Transform::from_xyz(0.30, -0.125, 1.845)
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
        let mut veil = 0.02 + 0.06 * cloud;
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
