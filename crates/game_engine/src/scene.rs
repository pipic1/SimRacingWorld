//! Affichage du monde : entités du décor, matériaux, végétation, lumière.

use crate::Quality;
use crate::assets::TextureSet;
use crate::camera::GameCamera;
use crate::exposure::Daylight;
use crate::foliage::{self, FoliageMaterial, Skin};
use crate::ground::{self, Arrays, GroundMaterial};
use crate::leaf::LeafMaterial;
use crate::loading::{Built, Cell, Coat, Loader, News};
use crate::sky::{GLOW_EXPONENT, SKY_UNIT, Sky};
use crate::stage::{Frozen, Stage, Tick};
use crate::tape::{self, TapeMaterial};
use crate::rock::{self, RockMaterial};
use crate::tarmac::{self, Tarmac, TarmacMaterial};
use crate::town_sign;
use crate::vegetation::Skins;
use crate::village::{self, Evening, Glazing};
use crate::water::{WaterCoat, WaterMaterial};
use crate::{bounce, clouds, umbra};
use bevy::asset::RenderAssetUsages;
use bevy::camera::Exposure;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::VisibilityRange;
use bevy::light::{
    CascadeShadowConfig, CascadeShadowConfigBuilder, DirectionalLightShadowMap,
    DirectionalLightTexture, NotShadowCaster, NotShadowReceiver, Skybox, VolumetricLight,
};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::renderer::RenderDevice;
use world_gen::{Instance, MaterialId};

/// Message affiché au joueur pendant ou après un chargement.
#[derive(Resource, Default)]
pub struct Notice {
    pub text: Option<String>,
    /// Sources des données, sous le message.
    pub details: String,
}

/// Racine de tout ce qui appartient au monde chargé : la détruire libère entités,
/// maillages et images d'un coup.
#[derive(Component)]
struct WorldRoot;

#[derive(Component)]
pub struct Sun;

#[derive(Resource, Default)]
struct Materials(HashMap<MaterialId, (Skin, Skin)>);

/// Morceau d'un modèle répété : matière, place dans les ombres et maillage.
type Part = (Skin, Cast, (Mesh3d, Aabb, VisibilityRange));

#[derive(Clone, Copy, PartialEq)]
enum Cast {
    /// Visible, et projette son ombre.
    Shown,
    /// Visible seulement.
    Lit,
    /// Seulement dans les ombres, à partir de cette échelle d'instance.
    Shade(f32),
}

#[derive(Resource, Default)]
struct GroundTextures(Option<Arrays<Handle<Image>>>);

/// Végétation du monde courant.
#[derive(Resource, Default)]
struct Flora {
    /// Pièces à instancier, par archétype (maillages GPU partagés : empreinte VRAM constante).
    models: Vec<Vec<Part>>,
    cells: Vec<LiveCell>,
    root: Option<Entity>,
}

struct LiveCell {
    center: Vec3,
    near: f32,
    merged: Entity,
    instances: Vec<(usize, Instance)>,
    detail: Option<Entity>,
}

/// Images où la végétation proche est encore en cours de mise en place.
#[derive(Resource, Default)]
pub struct Settling(pub bool);

pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn build(&self, app: &mut App) {
        let quality = *app.world().resource::<Quality>();
        app.insert_resource(shadow_map(quality))
            .insert_resource(Notice {
                text: Some("Génération du monde…".into()),
                details: String::new(),
            })
            .init_resource::<Materials>()
            .init_resource::<GroundTextures>()
            .init_resource::<Flora>()
            .init_resource::<Settling>()
            .add_systems(Startup, spawn_sun)
            .add_systems(PreUpdate, receive)
            .add_systems(Update, refresh_flora.in_set(Tick::Show))
            // Après la caméra, avant que Bevy ne place les volumes.
            .add_systems(PostUpdate, bounce::pick.before(TransformSystems::Propagate));
    }
}

fn spawn_sun(mut commands: Commands, quality: Res<Quality>) {
    commands.spawn((
        Sun,
        DirectionalLight {
            shadow_maps_enabled: true,
            contact_shadows_enabled: *quality >= Quality::High,
            illuminance: 0.0,
            ..default()
        },
        VolumetricLight,
        umbra::sun_layers(),
        cascades(*quality),
    ));
}

fn cascades(quality: Quality) -> CascadeShadowConfig {
    let (cascades, reach, first_bound) = match quality {
        Quality::Low => (2, 55.0, 10.0),
        Quality::Medium => (3, 120.0, 9.5),
        Quality::High => (4, 185.0, 8.5),
        Quality::Ultra => (4, 240.0, 8.0),
    };
    CascadeShadowConfigBuilder {
        num_cascades: cascades,
        minimum_distance: 0.2,
        maximum_distance: reach,
        first_cascade_far_bound: first_bound,
        overlap_proportion: 0.18,
    }
    .build()
}

fn shadow_map(quality: Quality) -> DirectionalLightShadowMap {
    let size = match quality {
        Quality::Low | Quality::Medium => 1024,
        Quality::High => 2048,
        Quality::Ultra => 4096,
    };
    DirectionalLightShadowMap { size }
}

/// Change la finesse des ombres en cours de jeu.
pub fn set_shadows(commands: &mut Commands, quality: Quality, suns: impl Iterator<Item = Entity>) {
    commands.insert_resource(shadow_map(quality));
    suns.for_each(|sun| {
        commands.entity(sun).insert(cascades(quality));
    });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn receive(
    mut commands: Commands,
    loader: Res<Loader>,
    mut notice: ResMut<Notice>,
    mut materials: ResMut<Materials>,
    mut flora: ResMut<Flora>,
    mut intro: ResMut<crate::intro::Intro>,
    stage: Option<Res<Stage>>,
    roots: Query<Entity, With<WorldRoot>>,
    mut sun: Single<(&mut DirectionalLight, &mut Transform, Entity), With<Sun>>,
    camera: Single<Entity, With<GameCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut windy: ResMut<Assets<FoliageMaterial>>,
    (
        mut soils,
        mut soil_textures,
        quality,
        (mut roads, mut rocks, mut waters, mut leaf_mats),
        mut tapes,
        device,
        skins,
        mut labels,
    ): (
        ResMut<Assets<GroundMaterial>>,
        ResMut<GroundTextures>,
        Res<Quality>,
        (
            ResMut<Assets<TarmacMaterial>>,
            ResMut<Assets<RockMaterial>>,
            ResMut<Assets<WaterMaterial>>,
            ResMut<Assets<LeafMaterial>>,
        ),
        ResMut<Assets<TapeMaterial>>,
        Res<RenderDevice>,
        Res<Skins>,
        Option<ResMut<crate::audit::Labels>>,
    ),
) {
    let mut built = match loader.poll() {
        None => return,
        Some(News::Credits(credits)) => {
            notice.details = credits;
            return;
        }
        Some(News::Working) => {
            notice.text = Some("Régénération du monde…".into());
            return;
        }
        Some(News::Failed(why)) => {
            error!("chargement refusé : {why}");
            notice.text = Some(format!("Projet refusé : {why}"));
            return;
        }
        Some(News::Ready(built)) => built,
    };
    *notice = Notice::default();

    for root in &roots {
        commands.entity(root).despawn();
    }
    if let Some(sets) = built.textures.take() {
        materials.0 = sets
            .into_iter()
            .map(|(id, set)| {
                if id == MaterialId::Rock && *quality > Quality::Low {
                    let s = Skin::Rock(rocks.add(rock::material(set, &mut images)));
                    return (id, (s.clone(), s));
                }
                let base = material(id, set, &mut images);
                if id == MaterialId::Asphalt && *quality > Quality::Low {
                    let tarmac = TarmacMaterial { base, extension: Tarmac::default() };
                    let s = Skin::Tarmac(roads.add(tarmac));
                    return (id, (s.clone(), s));
                }
                if id == MaterialId::Water && *quality > Quality::Low {
                    let water = WaterMaterial { base, extension: WaterCoat::default() };
                    let s = Skin::Water(waters.add(water));
                    return (id, (s.clone(), s));
                }
                (id, foliage::skin(id, base, *quality, &mut standard, &mut windy))
            })
            .collect();
    }

    if let Some(t) = built.ground_textures.take() {
        soil_textures.0 =
            Some(Arrays { colors: images.add(t.colors), surfaces: images.add(t.surfaces) });
    }

    let root = commands.spawn((WorldRoot, Transform::default(), Visibility::default())).id();
    let Built {
        project,
        world,
        chunks,
        ground,
        umbra: shadow_relief,
        models,
        cells,
        sky,
        openness,
        bounce,
        horizon,
        aerial,
        ..
    } = *built;
    let open_sky = (images.add(openness.image), openness.place);
    commands.insert_resource(openness.field);
    if let Some((Skin::Tarmac(handle), _)) = materials.0.get(&MaterialId::Asphalt)
        && let Some(mut road) = roads.get_mut(handle)
    {
        let widths = world.line.samples.iter().map(|s| s.width);
        road.extension.params = tarmac::params(&project, widths, open_sky.1);
        road.extension.open_sky = Some(open_sky.0.clone());
    }
    if let Some((Skin::Rock(handle), _)) = materials.0.get(&MaterialId::Rock)
        && let Some(mut stone) = rocks.get_mut(handle)
    {
        stone.extension.params = rock::params(&project.biome);
    }
    // Harmonie saisonnière satellite -> feuillages 3D (.glb et procéduraux).
    let ft = world.foliage_tint;
    let season = Vec4::new(ft[0], ft[1], ft[2], 1.0);
    for (_, mat) in leaf_mats.iter_mut() {
        mat.extension.params.season = season;
    }
    for id in [MaterialId::Leaves, MaterialId::TreeFar, MaterialId::Hedge] {
        if let Some((near, far)) = materials.0.get(&id) {
            let k = if id == MaterialId::TreeFar { 1.12 } else if id == MaterialId::Leaves { 1.22 } else { 1.0 };
            let c = Color::linear_rgb(k * ft[0], k * ft[1], k * ft[2]);
            for skin in [near, far] {
                match skin {
                    Skin::Plain(h) => {
                        if let Some(mut m) = standard.get_mut(h) {
                            m.base_color = c;
                        }
                    }
                    Skin::Windy(h) => {
                        if let Some(mut m) = windy.get_mut(h) {
                            m.base.base_color = c;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    // Panneaux français d'entrée/sortie d'agglomération (EB10 / EB20) nommés d'après OSM.
    town_sign::spawn_all(
        &mut commands,
        root,
        &world.town_signs,
        &mut meshes,
        &mut standard,
        &mut images,
    );
    let has_satellite = aerial.is_some();
    if let Some(arrays) = &soil_textures.0 {
        let photo = aerial.map(|a| (images.add(a.albedo), a.min, a.size));
        let material =
            soils.add(ground::material(arrays, photo, open_sky, *quality > Quality::Low));
        for ground::Piece { mesh, aabb, origin, range } in ground {
            // Le relief est lisse à l'échelle des ombres portées : l'y inscrire doublerait
            // le coût des cascades pour de l'acné sur les pentes rasantes (réservé à Ultra).
            let mut ground_entity = commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(origin),
                aabb,
                ChildOf(root),
            ));
            if *quality < Quality::Ultra {
                ground_entity.insert(NotShadowCaster);
            }
            if let Some((near, far)) = range {
                ground_entity.insert(VisibilityRange {
                    start_margin: near..near,
                    end_margin: far..far,
                    use_aabb: true,
                });
            }
        }
    }
    // Le relief, lointain compris, arrête le soleil sans apparaître deux fois à l'image.
    let shade_mat = standard.add(umbra::material());
    // Horizon compris, mais en qualité haute seulement.
    let relief_mat = (*quality >= Quality::High).then(|| shade_mat.clone());
    let casts = *quality == Quality::Ultra || !shadow_relief.is_empty();
    let caster = |mesh: Handle<Mesh>, aabb: Aabb, origin: Vec3| {
        relief_mat.clone().map(|mat| {
            (
                Mesh3d(mesh),
                MeshMaterial3d(mat),
                Transform::from_translation(origin),
                aabb,
                umbra::caster_layer(),
                ChildOf(root),
            )
        })
    };
    for (mesh, aabb, origin) in shadow_relief {
        if let Some(shape) = caster(meshes.add(mesh), aabb, origin) {
            commands.spawn(shape);
        }
    }
    let evening = Evening::new(project.biome.sun, sky.sun_height);
    let glazing = Glazing::new(evening, sky.ev100, &mut standard, &mut images);
    village::light_up(
        &mut commands, root, &world, evening, sky.ev100, &mut meshes, &mut standard,
    );
    let tape_mat = (*quality > Quality::Low).then(|| tapes.add(tape::material()));
    for chunk in chunks {
        let mesh = meshes.add(chunk.mesh);
        if let Some(labels) = &mut labels {
            labels.0.insert(mesh.id(), format!("décor fixe {:?}", chunk.material));
        }
        let mut entity = commands.spawn((
            Mesh3d(mesh),
            Transform::from_translation(chunk.origin),
            chunk.aabb,
            ChildOf(root),
        ));
        if chunk.is_tape
            && let Some(mat) = &tape_mat
        {
            entity.insert((MeshMaterial3d(mat.clone()), NotShadowCaster));
        } else if let Some(pane) = chunk.pane {
            entity.insert((MeshMaterial3d(glazing.of(pane)), NotShadowCaster));
        } else {
            materials.0[&chunk.material].0.dress(&mut entity);
        }
        if chunk.ground {
            entity.insert(NotShadowCaster);
        }
    }

    let has_horizon = horizon.is_some();
    if let Some(horizon) = horizon {
        let material = standard.add(StandardMaterial {
            base_color_texture: Some(images.add(horizon.albedo)),
            normal_map_texture: horizon.normal.map(|n| images.add(n)),
            emissive: LinearRgba::WHITE,
            emissive_exposure_weight: 1.0,
            emissive_texture: Some(images.add(horizon.airlight)),
            perceptual_roughness: 0.95,
            reflectance: 0.2,
            // Déjà comprise dans les données du fond.
            fog_enabled: false,
            ..default()
        });
        for (mesh, aabb, origin) in horizon.sectors {
            let mesh = meshes.add(mesh);
            if let Some(shape) = caster(mesh.clone(), aabb, origin) {
                commands.spawn(shape);
            }
            commands.spawn((
                Mesh3d(mesh),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(origin),
                aabb,
                NotShadowCaster,
                NotShadowReceiver,
                ChildOf(root),
            ));
        }
    } else {
        // Arrière-plan montagneux procédural pour fermer l'horizon et capter la brume alpine.
        let center = if world.line.samples.is_empty() {
            Vec3::ZERO
        } else {
            let n = world.line.samples.len() as f32;
            world.line.samples.iter().map(|s| Vec3::from(s.pos)).sum::<Vec3>() / n
        };
        let vista_mat = standard.add(StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: 0.96,
            metallic: 0.0,
            reflectance: 0.10,
            fog_enabled: true,
            ..default()
        });
        for (layer, radius, base_h, peak_h) in [
            (0u32, 1_550.0f32, -80.0f32, 340.0f32),
            (1u32, 3_600.0f32, -160.0f32, 820.0f32),
        ] {
            let mesh = vista_ring(radius, base_h, peak_h, project.seed.wrapping_add(layer as u64 * 97));
            commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(vista_mat.clone()),
                Transform::from_translation(vec3(center.x, center.y, center.z)),
                NotShadowCaster,
                NotShadowReceiver,
                ChildOf(root),
            ));
        }
    }

    let skin_of = |coat: Coat| match coat {
        Coat::World(id) => &materials.0[&id],
        Coat::Plant(k, _) => &skins.0[k],
    };
    // Trop fins ou trop loin pour que leur ombre se lise.
    let shadowless =
        |coat: Coat| matches!(coat, Coat::World(MaterialId::GrassBlades | MaterialId::TreeFar));
    flora.root = Some(root);
    flora.models = models
        .into_iter()
        .map(|model| {
            let count = model.lods.len();
            let mut parts = Vec::new();
            for (k, lod) in model.lods.into_iter().enumerate() {
                // Fondu croisé sur 8 % : évite les sauts visibles en roulant.
                let fade = |d: f32| if d > 0.0 { d * 0.96..d * 1.04 } else { 0.0..0.0 };
                let end = if k + 1 == count { 1e6..1e6 } else { fade(lod.end) };
                // Sans forme d'ombre à part, les houppiers de mi-distance portent la leur jusqu'à
                // la fusion des cases ; celle des petites plantes ne se lirait pas.
                let shade = k == 0 || (k == 1 && model.tall && *quality >= Quality::High);
                let range =
                    VisibilityRange { start_margin: fade(lod.start), end_margin: end, ..default() };
                for (id, mesh, aabb) in lod.parts {
                    let (near_skin, far_skin) = skin_of(id);
                    // LOD ≥ 1 : shader simple (sans vent ni bruit par feuille).
                    // Les plantes modelées gardent vent et teinte propre jusqu'à la fusion.
                    let own = matches!(id, Coat::Plant(..));
                    let skin = if k == 0 || own { near_skin.clone() } else { far_skin.clone() };
                    let no_shadow = !model.cast_shadow
                        || shadowless(id)
                        || (!shade && id.is_foliage());
                    let cast = if no_shadow { Cast::Lit } else { Cast::Shown };
                    let mesh = meshes.add(mesh);
                    if let Some(labels) = &mut labels {
                        labels.0.insert(mesh.id(), format!("{} niveau {k}", model.name));
                    }
                    parts.push((skin, cast, (Mesh3d(mesh), aabb, range.clone())));
                }
            }
            if let Some(shade) = model.shade {
                let range = VisibilityRange {
                    start_margin: 0.0..0.0,
                    end_margin: shade.reach * 0.96..shade.reach * 1.04,
                    ..default()
                };
                for (coat, mesh, aabb) in shade.parts {
                    let skin = match coat {
                        Some(id @ Coat::Plant(..)) => skin_of(id).0.clone(),
                        Some(id) => skin_of(id).1.clone(),
                        None => Skin::Plain(shade_mat.clone()),
                    };
                    let mesh = meshes.add(mesh);
                    if let Some(labels) = &mut labels {
                        labels.0.insert(mesh.id(), format!("{} ombre", model.name));
                    }
                    let shape = (Mesh3d(mesh), aabb, range.clone());
                    parts.push((skin, Cast::Shade(shade.least), shape));
                }
            }
            parts
        })
        .collect();
    flora.cells = cells
        .into_iter()
        .map(|Cell { center, near, far, merged, instances, cast_shadow, solid }| {
            let at = Transform::from_translation(center);
            let parent = commands.spawn((at, Visibility::default(), ChildOf(root))).id();
            for (id, mesh, aabb) in merged {
                let mesh = meshes.add(mesh);
                if let Some(labels) = &mut labels {
                    labels.0.insert(mesh.id(), format!("case fusionnée {id:?}"));
                }
                let until = |d: f32| VisibilityRange {
                    start_margin: 0.0..0.0,
                    end_margin: d * 0.92..d,
                    use_aabb: false,
                };
                // Un seul objet par case dans les ombres, au lieu de chaque bloc ou module de
                // haie. Seules ses faces dans le dos du soleil sont gravées : le volume simplifié
                // ne tache pas la surface détaillée qu'il recouvre.
                if solid {
                    // L'ombre d'une haie à plus de 120 m ferait un pixel.
                    let hedge = id == Coat::World(MaterialId::Hedge);
                    commands.spawn((
                        Mesh3d(mesh.clone()),
                        MeshMaterial3d(shade_mat.clone()),
                        at,
                        aabb,
                        until(if hedge { far.min(130.0) } else { far }),
                        umbra::caster_layer(),
                        ChildOf(root),
                    ));
                }
                let mut entity =
                    commands.spawn((Mesh3d(mesh), aabb, until(far), ChildOf(parent)));
                skin_of(id).1.dress(&mut entity);
                if solid || !cast_shadow || shadowless(id) || matches!(id, Coat::Plant(..)) {
                    entity.insert(NotShadowCaster);
                }
            }
            LiveCell { center, near, merged: parent, instances, detail: None }
        })
        .collect();

    light(&sky, &mut sun);
    commands.insert_resource(Daylight {
        way: sky.sun_dir,
        share: sky.sun_share,
        tint: vec3(sky.sun_color.red, sky.sun_color.green, sky.sun_color.blue),
        glare: sky.glare,
        mist: sky.mist,
        night: sky.night,
        relief: casts,
    });
    // Ratio soleil / IBL calibré : évite l'effet ciel laiteux tout en gardant les sous-bois lisibles.
    let ambient = if *quality == Quality::Low { 1.85 } else { 1.18 };
    let eye_y = if world.line.samples.is_empty() {
        0.0
    } else {
        world.line.samples.iter().map(|s| s.pos[1]).sum::<f32>() / world.line.samples.len() as f32
    };
    dress_camera(&mut commands, *camera, sky, ambient, eye_y, has_horizon, &mut images);
    if let Some(bounce) = bounce.filter(|_| bounce::usable(&device)) {
        bounce::spawn(&mut commands, root, bounce, 1.05 * ambient, &mut images);
    }
    let start = world.line.samples.first().map_or(Vec3::ZERO, |s| s.pos.into());
    let shade = clouds::cast(project.biome.sun, project.seed, start, &mut sun.1, &mut images);
    match shade {
        Some((texture, mask)) => {
            commands.entity(sun.2).insert(texture);
            commands.insert_resource(mask);
        }
        None => {
            commands.entity(sun.2).remove::<DirectionalLightTexture>();
            commands.remove_resource::<clouds::CloudMask>();
        }
    }

    let mut next = Stage::new(world, &project);
    if let Some(old) = &stage {
        if built.relit { next.keep(old) } else { next.resume(old) }
        // Changer l'heure ne recommence pas la tournée de survols.
        if intro.is_overview() && !built.relit {
            intro.frame(&next.world, &next.pacenotes, has_satellite);
        }
    } else {
        intro.start_overview(&next.world, &next.pacenotes, has_satellite);
    }
    commands.insert_resource(next);
}

fn light(sky: &Sky, sun: &mut (Mut<DirectionalLight>, Mut<Transform>, Entity)) {
    sun.0.illuminance = sky.sun_lux * 1.15;
    sun.0.color = sky.sun_color.into();
    *sun.1 = Transform::IDENTITY.looking_to(-sky.sun_dir, Vec3::Y);
}

fn dress_camera(
    commands: &mut Commands,
    camera: Entity,
    sky: Sky,
    ambient: f32,
    eye_y: f32,
    has_horizon: bool,
    images: &mut Assets<Image>,
) {
    // Par temps clair, `ExponentialSquared` laisse l'asphalte du premier plan parfaitement net
    // (< 0,05 % à 30 m). Lorsqu'un panorama DEM (`horizon`) prolonge le terrain détaillé,
    // on cale la densité sur la brume physique `sky.air.haze()` au raccord (~1,8 km) afin
    // qu'aucun mur de brouillard ne coupe les reliefs entre terrain proche et sommets lointains.
    let falloff = if sky.fog_density >= 0.0015 {
        FogFalloff::Exponential { density: sky.fog_density }
    } else if has_horizon {
        let altitude_thin = (-eye_y.max(0.0) / 1_200.0).exp();
        let effective = sky.fog_density * altitude_thin + 0.000018;
        FogFalloff::ExponentialSquared { density: (effective / 1_800.0).sqrt() }
    } else {
        FogFalloff::ExponentialSquared { density: sky.fog_density.max(0.00038) }
    };
    commands.entity(camera).insert((
        Skybox { image: Some(images.add(sky.background)), brightness: SKY_UNIT, ..default() },
        EnvironmentMapLight {
            diffuse_map: images.add(sky.diffuse),
            specular_map: images.add(sky.specular),
            // Supérieur à 1 : tient lieu des rebonds entre surfaces, absents du rendu.
            intensity: ambient,
            ..default()
        },
        Exposure { ev100: sky.ev100 },
        DistanceFog {
            color: sky.fog_color.into(),
            directional_light_color: Color::linear_rgba(0.92, 0.94, 1.0, sky.fog_glow * 0.65),
            directional_light_exponent: GLOW_EXPONENT,
            falloff,
        },
    ));
}

fn material(id: MaterialId, set: TextureSet, images: &mut Assets<Image>) -> StandardMaterial {
    let orm = images.add(set.orm);
    let mut m = StandardMaterial {
        base_color_texture: Some(images.add(set.albedo)),
        metallic_roughness_texture: Some(orm.clone()),
        occlusion_texture: Some(orm),
        normal_map_texture: set.normal.map(|n| images.add(n)),
        perceptual_roughness: 1.0,
        metallic: 1.0,
        ..default()
    };
    match id {
        MaterialId::Water => m.reflectance = 0.6,
        MaterialId::Rock
        | MaterialId::Gravel
        | MaterialId::Dirt
        | MaterialId::DryStone
        | MaterialId::Plaster
        | MaterialId::Bark => m.reflectance = 0.08,
        _ => {}
    }
    m
}

/// Remplace le maillage fusionné des cases proches par des instances partageant les
/// maillages d'archétypes (mémoire GPU bornée), en un seul passage de recherche.
#[allow(clippy::too_many_arguments)]
fn refresh_flora(
    mut commands: Commands,
    camera: Single<&Transform, With<GameCamera>>,
    mut flora: ResMut<Flora>,
    mut settling: ResMut<Settling>,
    frozen: Res<Frozen>,
    intro: Res<crate::intro::Intro>,
    mut shown: Query<&mut Visibility>,
    mut last_eye: Local<Option<Vec3>>,
) {
    let eye = camera.translation;
    if !frozen.0 && !settling.0 && last_eye.is_some_and(|p| eye.distance_squared(p) < 4.0) {
        return;
    }
    *last_eye = Some(eye);
    let mut budget = if frozen.0 {
        usize::MAX
    } else if intro.is_blocking() {
        3
    } else {
        1
    };
    let Flora { models, cells, root } = flora.as_mut();
    let Some(root) = *root else { return };
    settling.0 = false;
    while budget > 0 {
        let mut best: Option<(usize, f32)> = None;
        let mut pending = 0usize;
        for (idx, c) in cells.iter().enumerate() {
            if c.instances.is_empty() {
                continue;
            }
            let gap_sq = eye.distance_squared(c.center);
            // Hystérésis : une voiture à l'arrêt sur la limite ne fait pas clignoter la case.
            let limit = c.near + if c.detail.is_some() { 12.0 } else { 0.0 };
            let wanted = gap_sq < limit * limit;
            if wanted != c.detail.is_some() {
                pending += 1;
                if best.is_none_or(|(_, d)| gap_sq < d) {
                    best = Some((idx, gap_sq));
                }
            }
        }
        let Some((idx, _)) = best else { break };
        budget -= 1;
        let cell = &mut cells[idx];
        let Ok(mut merged) = shown.get_mut(cell.merged) else { continue };
        if let Some(old) = cell.detail.take() {
            commands.entity(old).despawn();
            *merged = Visibility::Inherited;
        } else {
            *merged = Visibility::Hidden;
            let group =
                commands.spawn((Transform::default(), Visibility::default(), ChildOf(root))).id();
            for (model, i) in &cell.instances {
                let at = crate::assets::pose(i);
                for (skin, cast, part) in &models[*model] {
                    if matches!(cast, Cast::Shade(least) if i.scale < *least) {
                        continue;
                    }
                    let mut entity = commands.spawn((part.clone(), at, ChildOf(group)));
                    skin.dress(&mut entity);
                    match cast {
                        Cast::Shown => {}
                        Cast::Lit => {
                            entity.insert(NotShadowCaster);
                        }
                        Cast::Shade(_) => {
                            entity.insert(umbra::caster_layer());
                        }
                    }
                }
            }
            cell.detail = Some(group);
        }
        if budget == 0 && pending > 1 {
            settling.0 = true;
            break;
        }
    }
}

/// Anneau montagneux procédural (crêtes alpines en fond de vallée) quand le projet ne fournit
/// pas de panorama DEM. Les normales sont tournées vers l'intérieur pour accrocher le soleil.
fn vista_ring(radius: f32, base_h: f32, peak_h: f32, seed: u64) -> Mesh {
    let segs: usize = 192;
    let rings: usize = 8;
    let ridge = |theta: f32, oct: u32| -> f32 {
        let mut sum = 0.0f32;
        let mut amp = 0.52f32;
        let mut freq = 5.0f32;
        for o in 0..oct {
            let phase = ((seed.wrapping_mul(6364136223846793005).wrapping_add(o as u64 * 1013904223)
                >> 32) as f32)
                / (u32::MAX as f32)
                * std::f32::consts::TAU;
            let wave = (theta * freq + phase).sin();
            sum += amp * (1.0 - wave.abs()).powf(1.85);
            amp *= 0.54;
            freq *= 2.15;
        }
        sum
    };

    let mut positions: Vec<[f32; 3]> = Vec::with_capacity((segs + 1) * rings);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity((segs + 1) * rings);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity((segs + 1) * rings);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity((segs + 1) * rings);

    let heights: Vec<f32> = (0..=segs)
        .map(|s| {
            let theta = (s % segs) as f32 / segs as f32 * std::f32::consts::TAU;
            0.25 + 0.75 * ridge(theta, 5)
        })
        .collect();

    for r in 0..rings {
        let v = r as f32 / (rings - 1) as f32;
        // Profil légèrement convexe : versant doux en bas, arête plus raide vers la crête.
        let profile = v.powf(0.85);
        let ring_r = radius * (1.0 + 0.28 * (1.0 - v));
        for s in 0..=segs {
            let theta = (s % segs) as f32 / segs as f32 * std::f32::consts::TAU;
            let (sin_t, cos_t) = theta.sin_cos();
            let h = base_h + (peak_h * heights[s] - base_h) * profile;
            // Léger relief intermédiaire sur les flancs pour capter la lumière rasante.
            let flank_rib = (1.0 - (v - 0.55).abs() * 2.0).max(0.0)
                * (theta * 18.0 + seed as f32).sin()
                * 0.04
                * radius;
            let rr = ring_r + flank_rib;
            positions.push([rr * sin_t, h, -rr * cos_t]);
            uvs.push([s as f32 / segs as f32 * 8.0, v]);

            let h_prev = heights[(s + segs - 1) % segs];
            let h_next = heights[(s + 1) % segs];
            let d_az = (h_next - h_prev) * peak_h * profile / (2.0 * radius * std::f32::consts::TAU / segs as f32);
            let inward = vec3(-sin_t, 0.42 + 0.25 * (1.0 - v), cos_t);
            let tangent = vec3(cos_t, 0.0, sin_t);
            let n = (inward - tangent * d_az * 1.4).normalize();
            normals.push(n.to_array());

            // Dégradé alpin bleuté/désaturé pour la perspective aérienne des reliefs lointains.
            let pine = Vec3::new(0.055, 0.082, 0.075);
            let slate = Vec3::new(0.115, 0.145, 0.185);
            let ridge_col = Vec3::new(0.22, 0.26, 0.32);
            let snow = Vec3::new(0.50, 0.56, 0.65);
            let c = if v < 0.48 {
                pine.lerp(slate, (v / 0.48).powf(1.2))
            } else if v < 0.84 {
                slate.lerp(ridge_col, (v - 0.48) / 0.36)
            } else {
                let cap = ((heights[s] - 0.68) * 3.0).clamp(0.0, 1.0) * ((v - 0.84) / 0.16);
                ridge_col.lerp(snow, cap)
            };
            colors.push([c.x, c.y, c.z, 1.0]);
        }
    }

    let stride = (segs + 1) as u32;
    let mut indices: Vec<u32> = Vec::with_capacity(segs * (rings - 1) * 6);
    for r in 0..(rings - 1) as u32 {
        for s in 0..segs as u32 {
            let a = r * stride + s;
            let b = a + 1;
            let c = (r + 1) * stride + s;
            let d = c + 1;
            // Enroulement face vers le centre de la vallée.
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }

    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices))
}
