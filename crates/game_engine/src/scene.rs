//! Affichage du monde : entités du décor, matériaux, végétation, lumière.

use crate::Quality;
use crate::assets::TextureSet;
use crate::camera::GameCamera;
use crate::foliage::{self, FoliageMaterial, Skin};
use crate::ground::{self, Arrays, GroundMaterial};
use crate::loading::{Built, Cell, Loader, News};
use crate::sky::{GLOW_EXPONENT, Sky};
use crate::stage::{Frozen, Stage, Tick};
use crate::tarmac::{self, Tarmac, TarmacMaterial};
use crate::{bounce, clouds};
use bevy::camera::Exposure;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::VisibilityRange;
use bevy::light::{
    CascadeShadowConfig, CascadeShadowConfigBuilder, DirectionalLightShadowMap,
    DirectionalLightTexture, NotShadowCaster, NotShadowReceiver, Skybox, VolumetricLight,
};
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
struct Materials(HashMap<MaterialId, Skin>);

type Part = (Skin, (Mesh3d, Aabb, VisibilityRange));
#[derive(Resource, Default)]
struct GroundTextures(Option<Arrays<Handle<Image>>>);

/// Végétation du monde courant.
#[derive(Resource, Default)]
struct Flora {
    /// Pièces à instancier, par archétype.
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
            .add_systems(Update, refresh_flora.in_set(Tick::Show));
    }
}

fn spawn_sun(mut commands: Commands, quality: Res<Quality>) {
    commands.spawn((
        Sun,
        DirectionalLight {
            shadow_maps_enabled: true,
            contact_shadows_enabled: true,
            illuminance: 0.0,
            ..default()
        },
        VolumetricLight,
        cascades(*quality),
    ));
}

fn cascades(quality: Quality) -> CascadeShadowConfig {
    let (cascades, reach) = match quality {
        Quality::Low => (2, 60.0),
        Quality::Medium => (3, 130.0),
        Quality::High => (4, 260.0),
    };
    CascadeShadowConfigBuilder {
        num_cascades: cascades,
        minimum_distance: 0.2,
        maximum_distance: reach,
        first_cascade_far_bound: 11.0,
        overlap_proportion: 0.15,
    }
    .build()
}

fn shadow_map(quality: Quality) -> DirectionalLightShadowMap {
    DirectionalLightShadowMap { size: if quality == Quality::High { 2048 } else { 1024 } }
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
    stage: Option<Res<Stage>>,
    roots: Query<Entity, With<WorldRoot>>,
    mut sun: Single<(&mut DirectionalLight, &mut Transform, Entity), With<Sun>>,
    camera: Single<Entity, With<GameCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut windy: ResMut<Assets<FoliageMaterial>>,
    (mut soils, mut soil_textures, quality, mut roads, device): (
        ResMut<Assets<GroundMaterial>>,
        ResMut<GroundTextures>,
        Res<Quality>,
        ResMut<Assets<TarmacMaterial>>,
        Res<RenderDevice>,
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
                let base = material(id, set, &mut images);
                if id == MaterialId::Asphalt && *quality > Quality::Low {
                    let tarmac = TarmacMaterial { base, extension: Tarmac::default() };
                    return (id, Skin::Tarmac(roads.add(tarmac)));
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
    if let Some(Skin::Tarmac(handle)) = materials.0.get(&MaterialId::Asphalt)
        && let Some(mut road) = roads.get_mut(handle)
    {
        let widths = world.line.samples.iter().map(|s| s.width);
        road.extension.params = tarmac::params(&project, widths, open_sky.1);
        road.extension.open_sky = Some(open_sky.0.clone());
    }
    if let Some(arrays) = &soil_textures.0 {
        let photo = aerial.map(|a| (images.add(a.albedo), a.min, a.size));
        let material =
            soils.add(ground::material(arrays, photo, open_sky, *quality > Quality::Low));
        for (mesh, aabb, origin) in ground {
            // Le relief est lisse à l'échelle des ombres portées : l'y inscrire doublerait
            // le coût des cascades pour de l'acné sur les pentes rasantes.
            let mut ground_entity = commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(origin),
                aabb,
                ChildOf(root),
            ));
            // En qualité haute, les talus portent leurs ombres par soleil rasant.
            if *quality < Quality::High {
                ground_entity.insert(NotShadowCaster);
            }
        }
    }
    for chunk in chunks {
        let mut entity = commands.spawn((
            Mesh3d(meshes.add(chunk.mesh)),
            Transform::from_translation(chunk.origin),
            chunk.aabb,
            ChildOf(root),
        ));
        materials.0[&chunk.material].dress(&mut entity);
        if chunk.ground {
            entity.insert(NotShadowCaster);
        }
    }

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
            commands.spawn((
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(origin),
                aabb,
                NotShadowCaster,
                NotShadowReceiver,
                ChildOf(root),
            ));
        }
    }

    flora.root = Some(root);
    flora.models = models
        .into_iter()
        .map(|model| {
            let count = model.lods.len();
            let mut parts = Vec::new();
            for (k, lod) in model.lods.into_iter().enumerate() {
                // Fondu croisé sur 8 % ; le dernier niveau est relayé par la fusion.
                let fade = |d: f32| if d > 0.0 { d * 0.96..d * 1.04 } else { 0.0..0.0 };
                let end = if k + 1 == count { 1e6..1e6 } else { fade(lod.end) };
                let range =
                    VisibilityRange { start_margin: fade(lod.start), end_margin: end, ..default() };
                for (id, mesh, aabb) in lod.parts {
                    parts.push((
                        materials.0[&id].clone(),
                        (Mesh3d(meshes.add(mesh)), aabb, range.clone()),
                    ));
                }
            }
            parts
        })
        .collect();
    flora.cells = cells
        .into_iter()
        .map(|Cell { center, near, far, merged, instances }| {
            let at = Transform::from_translation(center);
            let parent = commands.spawn((at, Visibility::default(), ChildOf(root))).id();
            for (id, mesh, aabb) in merged {
                let mut entity = commands.spawn((
                    Mesh3d(meshes.add(mesh)),
                    aabb,
                    VisibilityRange {
                        start_margin: 0.0..0.0,
                        end_margin: far * 0.92..far,
                        use_aabb: false,
                    },
                    ChildOf(parent),
                ));
                materials.0[&id].dress(&mut entity);
                if id == MaterialId::GrassBlades {
                    entity.insert(NotShadowCaster);
                }
            }
            LiveCell { center, near, merged: parent, instances, detail: None }
        })
        .collect();

    light(&sky, &mut sun);
    // L'ambiance renforcée bouchait les ombres ; sans occlusion ni TAA, elle reste.
    let ambient = if *quality == Quality::Low { 2.25 } else { 1.5 };
    dress_camera(&mut commands, *camera, sky, ambient, &mut images);
    if let Some(bounce) = bounce.filter(|_| bounce::usable(&device)) {
        bounce::spawn(&mut commands, root, bounce, 1.2 * ambient, &mut images);
    }
    let start = world.line.samples.first().map_or(Vec3::ZERO, |s| s.pos.into());
    let shade = clouds::cast(project.biome.sun, project.seed, start, &mut sun.1, &mut images);
    match shade {
        Some(shade) => commands.entity(sun.2).insert(shade),
        None => commands.entity(sun.2).remove::<DirectionalLightTexture>(),
    };

    let mut next = Stage::new(world, &project);
    if let Some(old) = &stage {
        next.resume(old);
    }
    commands.insert_resource(next);
}

fn light(sky: &Sky, sun: &mut (Mut<DirectionalLight>, Mut<Transform>, Entity)) {
    sun.0.illuminance = sky.sun_lux;
    sun.0.color = sky.sun_color.into();
    *sun.1 = Transform::IDENTITY.looking_to(-sky.sun_dir, Vec3::Y);
}

fn dress_camera(
    commands: &mut Commands,
    camera: Entity,
    sky: Sky,
    ambient: f32,
    images: &mut Assets<Image>,
) {
    commands.entity(camera).insert((
        Skybox { image: Some(images.add(sky.background)), brightness: 1.0, ..default() },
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
            directional_light_color: Color::linear_rgba(1.0, 1.0, 1.0, sky.fog_glow),
            directional_light_exponent: GLOW_EXPONENT,
            falloff: FogFalloff::Exponential { density: sky.fog_density },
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

/// Remplace le maillage fusionné des cases proches par des instances détaillées.
fn refresh_flora(
    mut commands: Commands,
    camera: Single<&Transform, With<GameCamera>>,
    mut flora: ResMut<Flora>,
    mut settling: ResMut<Settling>,
    frozen: Res<Frozen>,
    mut shown: Query<&mut Visibility>,
) {
    // Une case par image suffit en roulant et évite les à-coups.
    let mut budget = if frozen.0 { usize::MAX } else { 2 };
    let eye = camera.translation;
    let Flora { models, cells, root } = flora.as_mut();
    let Some(root) = *root else { return };
    settling.0 = false;
    for cell in cells.iter_mut().filter(|c| !c.instances.is_empty()) {
        let gap = eye.distance(cell.center);
        // Hystérésis : une voiture à l'arrêt sur la limite ne fait pas clignoter la case.
        let wanted = gap < cell.near + if cell.detail.is_some() { 12.0 } else { 0.0 };
        if wanted == cell.detail.is_some() {
            continue;
        }
        if budget == 0 {
            settling.0 = true;
            break;
        }
        budget -= 1;
        // Le passage au maillage fusionné se fait dans la même image que l'inverse.
        let Ok(mut merged) = shown.get_mut(cell.merged) else { continue };
        if let Some(old) = cell.detail.take() {
            commands.entity(old).despawn();
            *merged = Visibility::Inherited;
            continue;
        }
        *merged = Visibility::Hidden;
        let group =
            commands.spawn((Transform::default(), Visibility::default(), ChildOf(root))).id();
        for (model, i) in &cell.instances {
            let at = Transform {
                translation: i.pos.into(),
                rotation: Quat::from_rotation_y(i.yaw),
                scale: Vec3::splat(i.scale),
            };
            for (skin, part) in &models[*model] {
                skin.dress(&mut commands.spawn((part.clone(), at, ChildOf(group))));
            }
        }
        cell.detail = Some(group);
    }
}
