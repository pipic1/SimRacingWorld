//! Chargement et rechargement du projet sur un thread dédié.
//!
//! Le thread lit le fichier, génère le monde et prépare maillages et textures ; le
//! thread principal ne fait plus qu'enregistrer des ressources. En mode surveillance,
//! il compare ensuite date et taille du fichier.

use crate::Quality;
use crate::assets::{self, TextureSet};
use crate::bounce::{self, Bounce};
use crate::ground::{self, Arrays};
use crate::openness::Openness;
use crate::sky::{self, Air, Sky};
use crate::village::{self, Evening, Pane};
use crate::vegetation::{Category, Pack, Plant};
use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use half::f16;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use track_core::{SunPreset, TrackProject, demo_project};
use world_gen::{Backdrop, Instance, MaterialId, MeshData, PhysicsClass, World as RallyWorld};

const POLL: Duration = Duration::from_millis(300);

pub struct LoadingPlugin {
    pub project: Option<PathBuf>,
    pub watch: bool,
    /// Remplace la lumière du projet.
    pub clock: Option<SunPreset>,
    /// Plantes modelées, livrées une fois par `vegetation`.
    pub plants: Mutex<Option<Receiver<Arc<Pack>>>>,
}

/// Attente des plantes modelées ; au-delà, le monde se fait avec les procédurales.
const PATIENCE: Duration = Duration::from_secs(60);

/// Matière d'un morceau de décor répété.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Coat {
    World(MaterialId),
    /// Indice dans `vegetation::Skins`, et s'il s'agit de feuillage.
    Plant(usize, bool),
}

impl Coat {
    pub fn is_foliage(self) -> bool {
        match self {
            Self::World(id) => id.is_foliage(),
            Self::Plant(_, leafy) => leafy,
        }
    }
}

/// Nouvelles du thread de chargement.
pub enum News {
    /// Sources du projet en cours de génération.
    Credits(String),
    Working,
    Ready(Box<Built>),
    Failed(String),
}

#[derive(Resource)]
pub struct Loader {
    news: Mutex<Receiver<News>>,
    orders: Sender<Daylight>,
}

/// Lumière demandée pour le monde.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Daylight {
    /// Celle que prévoit la spéciale.
    #[default]
    Project,
    /// L'heure qu'il est vraiment là-bas.
    Now,
    Fixed(SunPreset),
}

impl Daylight {
    fn light(self, project: &mut TrackProject) {
        match self {
            Self::Project => {}
            Self::Now => {
                let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
                let (day, minute) =
                    track_core::sun::local(project.origin, since.map_or(0, |d| d.as_secs()));
                project.biome.sun = SunPreset::Clock { day, minute };
            }
            Self::Fixed(sun) => project.biome.sun = sun,
        }
    }
}

impl Loader {
    pub fn poll(&self) -> Option<News> {
        self.news.lock().ok()?.try_recv().ok()
    }

    /// Refait le monde sous une autre lumière ; la course en cours est conservée.
    pub fn relight(&self, light: Daylight) {
        if self.orders.send(light).is_err() {
            error!("le chargement est arrêté : lumière inchangée");
        }
    }
}

/// Monde généré et ses ressources, prêts à être affichés.
pub struct Built {
    /// Seule la lumière a changé.
    pub relit: bool,
    pub project: TrackProject,
    pub world: Arc<RallyWorld>,
    pub chunks: Vec<Chunk>,
    pub models: Vec<Model>,
    pub cells: Vec<Cell>,
    /// Derniers niveaux des modèles dont les cases se fusionnent en route.
    pub late: Late,
    /// Absentes si elles n'ont pas changé depuis le monde précédent.
    pub textures: Option<HashMap<MaterialId, TextureSet>>,
    pub ground_textures: Option<Arrays<Image>>,
    /// Sol naturel, accotements herbeux compris.
    pub ground: Vec<(Mesh, Aabb, Vec3)>,
    /// Relief simplifié qui ne sert qu'aux ombres ; vide sous la qualité haute.
    pub umbra: Vec<(Mesh, Aabb, Vec3)>,
    pub sky: Sky,
    pub openness: Openness,
    /// Lumière indirecte ; absente en qualité basse.
    pub bounce: Option<Bounce>,
    pub horizon: Option<Horizon>,
    pub aerial: Option<Aerial>,
}

/// Orthophoto géoréférencée, posée sur le sol naturel.
pub struct Aerial {
    pub min: [f32; 2],
    pub size: [f32; 2],
    pub albedo: Image,
}

/// Montagnes lointaines, perspective aérienne incluse.
pub struct Horizon {
    pub sectors: Vec<(Mesh, Aabb, Vec3)>,
    pub albedo: Image,
    pub normal: Option<Image>,
    /// Lumière diffusée par l'air devant chaque point (cd/m²).
    pub airlight: Image,
}

/// Morceau fixe du décor.
pub struct Chunk {
    pub mesh: Mesh,
    pub aabb: Aabb,
    pub material: MaterialId,
    pub origin: Vec3,
    pub ground: bool,
    pub is_tape: bool,
    /// Vitres d'une façade, et leur éclairage.
    pub pane: Option<Pane>,
}

/// Archétype de végétation ou d'accessoire, niveaux de détail compris.
pub struct Model {
    pub lods: Vec<Lod>,
    /// `false` sur les petits cailloux/graviers décoratifs pour ne pas encombrer les cascades d'ombres.
    pub cast_shadow: bool,
}

pub struct Lod {
    pub start: f32,
    pub end: f32,
    pub parts: Vec<(Coat, Mesh, Aabb)>,
}

/// Groupe d'instances voisines. De loin, un seul maillage fusionné par matériau ; en deçà
/// de `near`, des instances individuelles partageant les maillages d'archétypes (mémoire GPU constante).
pub struct Cell {
    pub center: Vec3,
    pub near: f32,
    pub far: f32,
    pub merged: Vec<(Coat, Mesh, Aabb)>,
    /// Vide si l'archétype n'a qu'un niveau de détail, sauf si `late`.
    pub instances: Vec<(usize, Instance)>,
    /// `merged` est vide : à fabriquer par [`Late::fuse`] quand la caméra approche.
    pub late: bool,
    pub cast_shadow: bool,
}

/// De quoi fusionner les cases de rochers à l'approche de la caméra. Recopiées d'avance sur tout le
/// tracé, les pierres prennent plus de 600 Mo : Android arrête l'application au chargement.
#[derive(Default)]
pub struct Late {
    models: HashMap<usize, Vec<(Coat, MeshData)>>,
    tangents: bool,
}

impl Late {
    fn new(shapes: &[Shape], streamed: bool, tangents: bool) -> Self {
        let of = |s: &Shape| {
            let last = s.lods.last()?;
            let own = |p: &(Coat, &MeshData)| (p.0, p.1.clone());
            is_stone(last).then(|| last.parts.iter().map(own).collect())
        };
        let all = shapes.iter().enumerate().filter(|_| streamed);
        Self { models: all.filter_map(|(k, s)| Some((k, of(s)?))).collect(), tangents }
    }

    pub fn fuse(&self, instances: &[(usize, Instance)], center: Vec3) -> Vec<(Coat, Mesh, Aabb)> {
        let parts = |model: usize| self.models.get(&model).into_iter().flatten();
        let parts = |model: usize| parts(model).map(|(coat, data)| (*coat, data));
        fuse(parts, instances, center, self.tangents)
    }
}

fn is_stone(tier: &Tier) -> bool {
    !tier.parts.is_empty() && tier.parts.iter().all(|p| p.0 == Coat::World(MaterialId::Rock))
}

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        let quality = *app.world().resource::<Quality>();
        let (tx, rx) = channel();
        let (orders, asked) = channel();
        let (path, watch, clock) = (self.project.clone(), self.watch, self.clock);
        let plants = self.plants.lock().ok().and_then(|mut p| p.take());
        std::thread::Builder::new()
            .name("chargement".into())
            .spawn(move || work(path, watch, clock, quality, plants, tx, asked))
            .expect("création du thread de chargement");
        app.insert_resource(Loader { news: Mutex::new(rx), orders });
    }
}

fn work(
    path: Option<PathBuf>,
    watch: bool,
    clock: Option<SunPreset>,
    quality: Quality,
    plants: Option<Receiver<Arc<Pack>>>,
    tx: Sender<News>,
    asked: Receiver<Daylight>,
) {
    let mut light = clock.map_or(Daylight::Project, Daylight::Fixed);
    // Dernier projet valable, sous sa propre lumière.
    let current = std::cell::RefCell::new(None);
    let mut seed = None;
    let mut greenhouse = Greenhouse { plants, pack: None };
    // Empreinte lue avant le contenu : une écriture concurrente sera revue au tour suivant.
    let mut seen = path.as_deref().and_then(stamp);
    let first = match &path {
        Some(p) if seen.is_some() => TrackProject::load(p).map_err(|e| e.to_string()),
        Some(p) => {
            warn!("{} absent : spéciale de démonstration", p.display());
            Ok(demo_project())
        }
        None => Ok(demo_project()),
    };
    let mut deliver = |mut project: Result<TrackProject, String>, light: Daylight, relit: bool| {
        let source = project.as_ref().ok().cloned();
        if let Ok(p) = &mut project {
            light.light(p);
        }
        if let Ok(p) = &project {
            // Un échec d'envoi sera constaté par le message suivant.
            let _ = tx.send(News::Credits(p.attributions.join("\n")));
        }
        let built = project.and_then(|p| build(p, quality, &mut seed, &mut greenhouse));
        if built.is_ok() {
            *current.borrow_mut() = source;
        }
        tx.send(match built {
            Ok(b) => News::Ready(Box::new(Built { relit, ..b })),
            Err(e) => News::Failed(e),
        })
        .is_ok()
    };
    // Projet initial illisible : la démo reste conduisible en attendant mieux.
    if let Err(e) = &first {
        error!("projet illisible : {e}");
        let demo_ok = deliver(Ok(demo_project()), light, false);
        if !demo_ok || !deliver(first, light, false) {
            return;
        }
    } else if !deliver(first, light, false) {
        return;
    }
    let path = path.filter(|_| watch);
    loop {
        let order = match asked.recv_timeout(POLL) {
            // Plusieurs demandes d'affilée : seule la dernière compte.
            Ok(first) => Some(asked.try_iter().last().unwrap_or(first)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if let Some(wanted) = order {
            light = wanted;
            let Some(project) = current.borrow().clone() else { continue };
            if tx.send(News::Working).is_err() || !deliver(Ok(project), light, true) {
                return;
            }
            continue;
        }
        let Some(path) = &path else { continue };
        let now = stamp(path);
        if now.is_none() || now == seen {
            continue;
        }
        seen = now;
        info!("{} modifié : régénération", path.display());
        if tx.send(News::Working).is_err()
            || !deliver(TrackProject::load(path).map_err(|e| e.to_string()), light, false)
        {
            return;
        }
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// Lot de plantes, attendu à la première génération seulement.
struct Greenhouse {
    plants: Option<Receiver<Arc<Pack>>>,
    pack: Option<Arc<Pack>>,
}

impl Greenhouse {
    fn open(&mut self) -> Arc<Pack> {
        if let Some(plants) = self.plants.take() {
            match plants.recv_timeout(PATIENCE) {
                Ok(mut pack) => {
                    // Seul détenteur du lot à cet instant : rien n'est recopié.
                    if let Some(Pack { plants, leafy }) = Arc::get_mut(&mut pack) {
                        plants.iter_mut().for_each(|p| crate::crown::shade(p, leafy));
                    }
                    self.pack = Some(pack);
                }
                Err(e) => warn!("modèles de végétation absents ({e}) : plantes procédurales"),
            }
        }
        self.pack.clone().unwrap_or_default()
    }
}

/// Un modèle répété, procédural ou lu d'un `.glb`.
struct Shape<'a> {
    lods: Vec<Tier<'a>>,
    /// Famille aux mêmes portées et aux mêmes matières lointaines, dont les sujets partagent
    /// leurs cases : arbres à trois niveaux, blocs, pierres.
    club: Option<u8>,
    cast_shadow: bool,
}

struct Tier<'a> {
    reach: f32,
    parts: Vec<(Coat, &'a MeshData)>,
}

impl<'a> Shape<'a> {
    fn world(a: &'a world_gen::Archetype) -> Self {
        let stage = |l: &'a world_gen::ArchetypeLod| Tier {
            reach: l.max_distance,
            parts: l.parts.iter().map(|(id, m)| (Coat::World(*id), m)).collect(),
        };
        let far = a.lods.last();
        let name = a.name.as_str();
        let cast_shadow = name != "stone"
            && !name.starts_with("flower")
            && !name.starts_with("grass");
        Self {
            lods: a.lods.iter().map(stage).collect(),
            club: far
                .is_some_and(|l| l.parts.iter().all(|p| p.0 == MaterialId::TreeFar))
                .then_some(0),
            cast_shadow,
        }
    }

    fn plant(p: &'a Plant, leafy: &[bool]) -> Self {
        let ranges = p.category.ranges();
        let count = p.lods.len();
        let lods = p.lods.iter().enumerate().map(|(k, parts)| Tier {
            reach: if k + 1 == count { ranges[2] } else { ranges[k.min(1)] },
            parts: parts.iter().map(|(m, d)| (Coat::Plant(*m, leafy[*m]), d)).collect(),
        });
        Self {
            lods: lods.collect(),
            // Un fichier aux niveaux incomplets fait case à part.
            club: (p.category == Category::Trees && count == 3).then_some(0),
            cast_shadow: true,
        }
    }

    /// Sommets du dernier niveau : trop lourd, il n'est jamais recopié dans une case.
    fn heavy(&self) -> bool {
        let last = self.lods.last();
        last.map_or(0, |l| l.parts.iter().map(|p| p.1.positions.len()).sum()) > MERGEABLE
    }
}

const MERGEABLE: usize = 2_000;
/// Portée d'un modèle sans niveau lointain (m).
const HEAVY_REACH: f32 = 130.0;

/// Remplace les plantes procédurales par celles du lot, au même endroit et à la même taille. Les
/// sujets d'un lot portent des indices à la suite de ceux de `world`.
fn replant(world: &RallyWorld, pack: &Pack) -> (Vec<bool>, Vec<world_gen::InstanceBatch>) {
    let first = world.archetypes.len();
    let choices: Vec<Vec<(usize, f32)>> = world
        .archetypes
        .iter()
        .map(|a| {
            let points = || {
                let parts = a.lods.first().into_iter().flat_map(|l| &l.parts);
                parts.flat_map(|(_, m)| &m.positions)
            };
            let height = points().map(|p| p[1]).fold(0.0, f32::max);
            let radius = points().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
            pack.stand_ins(&a.name, height, radius)
        })
        .collect();
    let mut out = Vec::new();
    for batch in &world.batches {
        let pool = &choices[batch.archetype];
        if pool.is_empty() {
            out.push(batch.clone());
            continue;
        }
        let mut split: Vec<Vec<Instance>> = vec![Vec::new(); pool.len()];
        for i in &batch.instances {
            // Sujet tiré de la position : le même d'un chargement à l'autre.
            let draw = (i.pos[0].to_bits().wrapping_mul(0x9E37_79B1)
                ^ i.pos[2].to_bits().wrapping_mul(0xC2B2_AE3D))
            .wrapping_mul(0x297A_2D39)
                >> 12;
            let k = draw as usize % pool.len();
            split[k].push(Instance { scale: i.scale * pool[k].1, ..*i });
        }
        for ((plant, _), instances) in pool.iter().zip(split) {
            if !instances.is_empty() {
                let archetype = first + plant;
                out.push(world_gen::InstanceBatch { archetype, center: batch.center, instances });
            }
        }
    }
    (choices.iter().map(|c| !c.is_empty()).collect(), out)
}

fn build(
    project: TrackProject,
    quality: Quality,
    texture_seed: &mut Option<u64>,
    greenhouse: &mut Greenhouse,
) -> Result<Built, String> {
    let begin = Instant::now();
    let options = world_gen::Options {
        backdrop_texture: match quality {
            Quality::Low => [2048, 512],
            Quality::Medium => [4096, 1024],
            Quality::High | Quality::Ultra => world_gen::Options::default().backdrop_texture,
        },
        aerial_max_size: match quality {
            Quality::Low => 1024,
            _ => 2048,
        },
        blended_ground: true,
    };
    // La génération traite des données externes : une panique ne doit pas tuer la
    // surveillance du fichier.
    let mut world = std::panic::catch_unwind(|| world_gen::generate_with(&project, &options))
        .map_err(|_| "échec interne de la génération".to_owned())?
        .map_err(|e| e.to_string())?;
    let generated = begin.elapsed();
    let detailed = quality > Quality::Low;

    let ground =
        std::mem::take(&mut world.ground_patches).into_par_iter().map(ground::mesh).collect();
    let height = project.biome.sun.sun_angles_deg(project.origin).1;
    let evening = Evening::new(project.biome.sun, height);
    let chunks: Vec<Chunk> = world
        .meshes
        .par_iter()
        .filter(|m| !m.mesh.indices.is_empty())
        .flat_map_iter(|m| {
            let glazed = m.material == MaterialId::Water && village::is_glazing(&m.name);
            let parts = if glazed {
                village::panes(&m.mesh, m.origin.into(), evening.homes)
                    .into_iter()
                    .map(|(pane, data)| (Some(pane), assets::mesh(&data, false)))
                    .collect()
            } else {
                vec![(None, assets::mesh(&m.mesh, detailed))]
            };
            parts.into_iter().map(move |(pane, (mesh, aabb))| Chunk {
                pane,
                mesh,
                aabb,
                material: m.material,
                origin: m.origin.into(),
                ground: matches!(m.physics, PhysicsClass::Ground(_)),
                is_tape: m.name == "tape",
            })
        })
        .collect();

    // Sur mobile, le niveau le plus fin est sauté et les distances sont réduites ; en ultra,
    // les arbres et les herbes gardent leur détail bien plus loin.
    let (skip, reach) = match quality {
        Quality::Low => (1, 0.6),
        Quality::Medium => (0, 0.85),
        Quality::High => (0, 1.0),
        Quality::Ultra => (0, 1.6),
    };
    let pack = greenhouse.open();
    let (replaced, batches) = replant(&world, &pack);
    let mut shapes: Vec<Shape> = world.archetypes.iter().map(Shape::world).collect();
    shapes.extend(pack.plants.iter().map(|p| Shape::plant(p, &pack.leafy)));
    for shape in &mut shapes {
        shape.lods.drain(..skip.min(shape.lods.len().saturating_sub(1)));
        let heavy = shape.heavy();
        if let ([only], true) = (shape.lods.as_mut_slice(), heavy) {
            only.reach = only.reach.min(HEAVY_REACH);
        }
    }
    let shapes = &shapes[..];
    let models = (0..shapes.len())
        .into_par_iter()
        .map(|i| {
            if replaced.get(i) == Some(&true) {
                return Model { lods: Vec::new(), cast_shadow: false };
            }
            let mut start = 0.0;
            let lods = shapes[i]
                .lods
                .iter()
                .map(|lod| {
                    let end = lod.reach * reach;
                    let parts = lod.parts.iter().map(|(coat, data)| {
                        let (mesh, aabb) = assets::mesh(data, detailed && !coat.is_foliage());
                        (*coat, mesh, aabb)
                    });
                    let lod = Lod { start, end, parts: parts.collect() };
                    start = end;
                    lod
                })
                .collect();
            Model { lods, cast_shadow: shapes[i].cast_shadow }
        })
        .collect();

    // Mêmes portées pour tous les arbres : une case fusionne toutes les essences. De même pour
    // les blocs et les pierres modelés.
    let mut groups: Vec<Vec<(usize, Instance)>> = Vec::new();
    let mut grass: Vec<(usize, Instance)> = Vec::new();
    let mut clubs: HashMap<(u8, [i32; 2]), usize> = HashMap::default();
    for batch in &batches {
        let list = batch.instances.iter().map(|i| (batch.archetype, *i));
        if let Some(club) = shapes[batch.archetype].club {
            let at = [batch.center[0] as i32, batch.center[2] as i32];
            let slot = *clubs.entry((club, at)).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[slot].extend(list);
        } else if world.archetypes.get(batch.archetype).is_some_and(|a| is_grass(&a.lods)) {
            grass.extend(list);
        } else {
            groups.push(list.collect());
        }
    }
    let late = Late::new(shapes, quality == Quality::Low || cfg!(target_os = "android"), detailed);
    let mut cells: Vec<Cell> = groups
        .par_iter()
        .flat_map_iter(|instances| split_cells(shapes, reach, instances, &late))
        .collect();
    cells.extend(grass_cells(&world.archetypes, reach, &grass));

    let mut ground_textures = None;
    let textures = (*texture_seed != Some(project.seed)).then(|| {
        let size = match quality {
            Quality::Low => 256,
            Quality::Medium => 512,
            Quality::High | Quality::Ultra => 1024,
        };
        let anisotropy = if detailed { 8 } else { 1 };
        *texture_seed = Some(project.seed);
        let synthesize = |id: &MaterialId| {
            // Sol minéral scanné, sauf en qualité basse.
            let scan = detailed.then(|| world_gen::scanned(*id, size, project.seed)).flatten();
            scan.unwrap_or_else(|| world_gen::textures::synthesize(*id, size, project.seed))
        };
        let mut soils: Vec<_> = ground::LAYERS.par_iter().map(synthesize).collect();
        // Dernière couche, propre au sol : la terre des talus, à défaut la terre ordinaire.
        let bank = detailed.then(|| world_gen::bank_soil(size)).flatten();
        soils.extend(bank.or_else(|| soils.last().cloned()));
        ground_textures = Some(Arrays::new(&soils, detailed));
        let face = detailed.then(|| world_gen::rock_face(size)).flatten();
        MaterialId::ALL
            .par_iter()
            .map(|&id| {
                // La planche des arbres lointains montre une soixantaine de vues.
                let source = match ground::LAYERS.iter().position(|l| *l == id) {
                    // Les blocs ont leur propre roche, fracturée ; le sol garde sa patine.
                    _ if id == MaterialId::Rock && face.is_some() => face.clone().unwrap(),
                    Some(k) => soils[k].clone(),
                    None if id == MaterialId::TreeFar => {
                        world_gen::textures::synthesize(id, 2 * size, project.seed)
                    }
                    None => synthesize(&id),
                };
                let tiles = match id {
                    MaterialId::TreeFar => 8,
                    id if id.is_foliage() => 2,
                    _ => 0,
                };
                (id, assets::textures(source, tiles, detailed, anisotropy))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .collect()
    });
    // En ultra, le terrain détaillé projette lui-même son ombre.
    let umbra =
        if quality == Quality::High { crate::umbra::tiles(&world) } else { Vec::new() };
    let openness = crate::openness::bake(&world, detailed);
    let sky = sky::bake(&project.biome, project.origin, project.seed, quality);
    let baking = Instant::now();
    let bounce = detailed.then(|| bounce::bake(&world, &sky, quality));
    info!("rebonds de lumière calculés en {:.1} s", baking.elapsed().as_secs_f32());
    let horizon = world.backdrop.take().map(|b| {
        let n = world.line.samples.len() as f32;
        let eye = world.line.samples.iter().map(|s| Vec3::from(s.pos)).sum::<Vec3>() / n;
        horizon(&b, eye + Vec3::Y * 1.5, &sky.air, quality)
    });
    let aerial = world.aerial.take().map(|src| {
        let anisotropy = if detailed { 8 } else { 1 };
        Aerial { min: src.min, size: src.size, albedo: assets::aerial(&src, anisotropy) }
    });
    info!(
        "monde prêt en {:.1} s (génération {:.1} s) : {} maillages, {} instances",
        begin.elapsed().as_secs_f32(),
        generated.as_secs_f32(),
        world.meshes.len(),
        world.batches.iter().map(|b| b.instances.len()).sum::<usize>(),
    );
    Ok(Built {
        relit: false,
        project,
        world: Arc::new(world),
        chunks,
        models,
        cells,
        late,
        textures,
        ground_textures,
        ground,
        umbra,
        sky,
        openness,
        bounce,
        horizon,
        aerial,
    })
}

/// Prépare le fond. La brume y est cuite pour une vue depuis le milieu de la route
/// plutôt que calculée par le shader : le brouillard de Bevy est uniforme et effacerait
/// les sommets. Atténuation dans la couleur des sommets, lumière ajoutée dans une texture
/// émissive.
fn horizon(source: &Backdrop, eye: Vec3, air: &Air, quality: Quality) -> Horizon {
    let detailed = quality > Quality::Low;
    let sectors = source
        .sectors
        .par_iter()
        .map(|s| {
            let origin = Vec3::from(s.origin);
            let mut data = s.mesh.clone();
            let base = std::mem::take(&mut data.colors);
            data.colors = data
                .positions
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let (seen, _) = air.haze(eye, origin + Vec3::from(*p));
                    let tint = base.get(i).map_or(Vec3::ONE, |c| Vec3::new(c[0], c[1], c[2]));
                    (seen * tint).extend(1.0).to_array()
                })
                .collect();
            let (mesh, aabb) = assets::mesh(&data, detailed);
            (mesh, aabb, origin)
        })
        .collect();
    let (albedo, normal) = assets::backdrop(source, detailed);
    Horizon { sectors, albedo, normal, airlight: airlight(source, eye, air) }
}

fn airlight(source: &Backdrop, eye: Vec3, air: &Air) -> Image {
    const W: usize = 512;
    const H: usize = 256;
    // Position monde de chaque texel, en dessinant les triangles dans l'espace des UV.
    let mut points = vec![None; W * H];
    let size = vec2(W as f32, H as f32);
    for s in &source.sectors {
        let origin = Vec3::from(s.origin);
        for t in s.mesh.indices.as_chunks::<3>().0 {
            let at = t.map(|k| Vec3::from(s.mesh.positions[k as usize]) + origin);
            let uv = t.map(|k| Vec2::from(s.mesh.uvs[k as usize]) * size - 0.5);
            let (e1, e2) = (uv[1] - uv[0], uv[2] - uv[0]);
            let area = e1.perp_dot(e2);
            if area.abs() < 1e-9 {
                continue;
            }
            let low = uv[0].min(uv[1]).min(uv[2]).floor().max(Vec2::ZERO);
            let high = uv[0].max(uv[1]).max(uv[2]).ceil().min(size - 1.0);
            for y in low.y as usize..=high.y as usize {
                for x in low.x as usize..=high.x as usize {
                    let d = vec2(x as f32, y as f32) - uv[0];
                    let (b, c) = (d.perp_dot(e2) / area, e1.perp_dot(d) / area);
                    if b >= -1e-3 && c >= -1e-3 && b + c <= 1.002 {
                        points[y * W + x] = Some(at[0] + (at[1] - at[0]) * b + (at[2] - at[0]) * c);
                    }
                }
            }
        }
    }
    let mut colors: Vec<Option<Vec3>> =
        points.par_iter().map(|p| p.map(|p| air.haze(eye, p).1)).collect();
    // Vers le centre, sous le terrain détaillé, il n'y a pas de triangle : prolonger
    // la colonne évite un liseré sombre au raccord.
    for x in 0..W {
        for y in 1..H {
            colors[y * W + x] = colors[y * W + x].or(colors[(y - 1) * W + x]);
        }
        for y in (0..H - 1).rev() {
            colors[y * W + x] = colors[y * W + x].or(colors[(y + 1) * W + x]);
        }
    }
    let data = colors
        .iter()
        .map(|c| c.unwrap_or(Vec3::ZERO))
        .flat_map(|c| [c.x, c.y, c.z, 1.0])
        .flat_map(|v| f16::from_f32(v.min(65_000.0)).to_le_bytes())
        .collect();
    let mut image = Image::new(
        Extent3d { width: W as u32, height: H as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

fn is_grass(lods: &[world_gen::ArchetypeLod]) -> bool {
    lods.first().is_some_and(|l| l.parts.iter().all(|p| p.0 == MaterialId::GrassBlades))
}

/// Paliers de l'herbe : distance d'effacement et maille des cases (m).
const GRASS: [(f32, f32); 3] = [(42.0, 32.0), (75.0, 32.0), (130.0, 64.0)];

/// Palier d'une touffe. La prairie s'éclaircit avec la distance au lieu de s'arrêter net : une
/// touffe basse sur deux s'efface la première, les nappes portent plus loin.
fn grass_tier(low: bool, draw: f32) -> usize {
    let [first, second] = if low { [0.52, 0.86] } else { [0.20, 0.55] };
    usize::from(draw > first) + usize::from(draw > second)
}

/// Herbes fusionnées par case et par palier, toutes espèces ensemble. Leur niveau fin ne coûte
/// que quelques triangles : il sert à toute distance.
fn grass_cells(
    archetypes: &[world_gen::Archetype],
    reach: f32,
    instances: &[(usize, Instance)],
) -> Vec<Cell> {
    let mut groups: HashMap<(usize, i32, i32), Vec<(usize, Instance)>> = HashMap::default();
    for (model, i) in instances {
        let low = archetypes[*model].lods.last().is_some_and(|l| l.max_distance < 100.0);
        // Tirage propre à chaque touffe, stable d'un chargement à l'autre.
        let tier = grass_tier(low, (i.yaw * 97.31).fract().abs());
        let size = GRASS[tier].1;
        let key = (tier, (i.pos[0] / size).floor() as i32, (i.pos[2] / size).floor() as i32);
        // Celles qui restent seules au loin s'étoffent un peu.
        let scale = i.scale * [1.0, 1.05, 1.2][tier];
        groups.entry(key).or_default().push((*model, Instance { scale, ..*i }));
    }
    let groups: Vec<_> = groups.into_iter().collect();
    groups
        .into_par_iter()
        .map(|((tier, ..), instances)| {
            let sum: Vec3 = instances.iter().map(|(_, i)| Vec3::from(i.pos)).sum();
            let center = sum / instances.len() as f32;
            let from = |i: &Instance| Vec3::from(i.pos).distance(center);
            let spread = instances.iter().map(|(_, i)| from(i)).fold(0.0, f32::max);
            let mut data = MeshData::default();
            for (model, i) in &instances {
                for (_, part) in archetypes[*model].lods.iter().take(1).flat_map(|l| &l.parts) {
                    assets::merge_instance_tinted(&mut data, part, i, center);
                }
            }
            let (mesh, aabb) = assets::mesh(&data, false);
            Cell {
                center,
                near: 0.0,
                far: GRASS[tier].0 * reach + 0.5 * spread,
                merged: vec![(Coat::World(MaterialId::GrassBlades), mesh, aabb)],
                instances: Vec::new(),
                late: false,
                cast_shadow: false,
            }
        })
        .collect()
}

/// Découpe les instances en cases d'autant plus petites qu'elles s'effacent près de la
/// caméra : une touffe d'herbe visible à 60 m ne doit pas entraîner 128 m de prairie.
///
/// Les archétypes d'un même groupe ont les mêmes portées et un dernier niveau de même
/// matériau.
fn split_cells(
    shapes: &[Shape],
    reach: f32,
    instances: &[(usize, Instance)],
    late: &Late,
) -> Vec<Cell> {
    let Some(lods) = instances.first().map(|i| &shapes[i.0].lods[..]) else {
        return Vec::new();
    };
    let heavy = instances.first().is_some_and(|i| shapes[i.0].heavy());
    let delayed = !heavy && instances.iter().all(|i| late.models.contains_key(&i.0));
    let Some(last) = lods.last() else { return Vec::new() };
    let far = last.reach * reach;
    let size = if far < 200.0 { 32.0 } else { 64.0 };
    let mut groups: HashMap<(i32, i32), Vec<(usize, Instance)>> = HashMap::default();
    for (model, i) in instances {
        let key = ((i.pos[0] / size).floor() as i32, (i.pos[2] / size).floor() as i32);
        groups.entry(key).or_default().push((*model, *i));
    }
    groups
        .into_values()
        .map(|instances| {
            let sum: Vec3 = instances.iter().map(|(_, i)| Vec3::from(i.pos)).sum();
            let center = sum / instances.len() as f32;
            let spread = instances
                .iter()
                .map(|(_, i)| Vec3::from(i.pos).distance(center))
                .fold(0.0, f32::max);
            // Au-delà, chaque instance montrerait de toute façon son dernier niveau : le
            // passage au maillage fusionné est invisible.
            let near = match lods {
                _ if heavy => far + spread,
                [.., previous, _] => previous.reach * reach * 1.06 + spread + 4.0,
                _ => 0.0,
            };
            let last = |model: usize| {
                shapes[model].lods.last().into_iter().flat_map(|l| l.parts.iter().copied())
            };
            let merged = if heavy || delayed {
                Vec::new()
            } else {
                fuse(last, &instances, center, late.tangents)
            };
            let cast_shadow = instances.iter().any(|(model, _)| shapes[*model].cast_shadow);
            let instances = if near > 0.0 || delayed { instances } else { Vec::new() };
            let far = far + 0.5 * spread;
            Cell { center, near, far, merged, instances, late: delayed, cast_shadow }
        })
        .collect()
}

/// Fusionne des instances en un maillage par matière, relatif à `center`.
fn fuse<'a, I: Iterator<Item = (Coat, &'a MeshData)>>(
    parts_of: impl Fn(usize) -> I,
    instances: &[(usize, Instance)],
    center: Vec3,
    tangents: bool,
) -> Vec<(Coat, Mesh, Aabb)> {
    let mut parts: Vec<(Coat, MeshData)> = Vec::new();
    for (model, i) in instances {
        for (id, data) in parts_of(*model) {
            let slot = parts.iter().position(|p| p.0 == id).unwrap_or_else(|| {
                parts.push((id, MeshData::default()));
                parts.len() - 1
            });
            if matches!(id, Coat::Plant(..)) {
                assets::merge_plant(&mut parts[slot].1, data, i, center);
            } else if id.is_foliage() || id == Coat::World(MaterialId::Hedge) {
                assets::merge_instance_tinted(&mut parts[slot].1, data, i, center);
            } else {
                assets::merge_instance(&mut parts[slot].1, data, i, center);
            }
        }
    }
    parts
        .into_iter()
        .map(|(id, data)| {
            let (mesh, aabb) = assets::mesh(&data, tangents && !id.is_foliage());
            (id, mesh, aabb)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sur téléphone, les rochers ne sont plus recopiés d'avance, et aucun ne manque en route.
    #[test]
    fn stones_wait_for_the_camera() {
        let world = world_gen::generate(&demo_project()).unwrap();
        let shapes: Vec<Shape> = world.archetypes.iter().map(Shape::world).collect();
        let (now, late) = (Late::new(&shapes, false, false), Late::new(&shapes, true, false));
        let corners = |parts: &[(Coat, Mesh, Aabb)]| {
            parts.iter().map(|p| p.1.count_vertices()).sum::<usize>()
        };
        let mut stones = 0;
        for b in &world.batches {
            let list: Vec<_> = b.instances.iter().map(|i| (b.archetype, *i)).collect();
            let stone = is_stone(shapes[b.archetype].lods.last().unwrap());
            let whole: usize =
                split_cells(&shapes, 1.0, &list, &now).iter().map(|c| corners(&c.merged)).sum();
            let cells = split_cells(&shapes, 1.0, &list, &late);
            assert!(cells.iter().all(|c| c.late == stone && (!stone || c.merged.is_empty())));
            if stone {
                let fused = |c: &Cell| corners(&late.fuse(&c.instances, c.center));
                assert_eq!(cells.iter().map(fused).sum::<usize>(), whole);
                stones += list.len();
            }
        }
        assert!(stones > 1_000);
    }

    #[test]
    fn light_can_be_changed_without_losing_the_world() {
        let (tx, news) = channel();
        let (orders, asked) = channel();
        let worker = std::thread::spawn(move || {
            work(None, false, None, Quality::Low, None, tx, asked);
        });
        let ready = || loop {
            match news.recv_timeout(Duration::from_secs(300)).expect("chargement muet") {
                News::Ready(built) => return built,
                News::Failed(why) => panic!("{why}"),
                _ => {}
            }
        };
        let first = ready();
        let night = SunPreset::Clock { day: 171, minute: 23 * 60 + 50 };
        orders.send(Daylight::Fixed(night)).unwrap();
        let second = ready();
        assert!(!first.relit && second.relit);
        assert_eq!(second.project.biome.sun, night);
        assert!(second.sky.sun_height < 0.0);
        assert_eq!(first.world.line.samples.len(), second.world.line.samples.len());
        // La lumière de la spéciale n'est pas perdue.
        orders.send(Daylight::Project).unwrap();
        assert_eq!(ready().project.biome.sun, first.project.biome.sun);
        drop(orders);
        worker.join().unwrap();
    }
}
