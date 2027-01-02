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
use std::borrow::Cow;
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
    /// Absentes si elles n'ont pas changé depuis le monde précédent.
    pub textures: Option<HashMap<MaterialId, TextureSet>>,
    pub ground_textures: Option<Arrays<Image>>,
    /// Sol naturel, accotements herbeux compris.
    pub ground: Vec<ground::Piece>,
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
    /// Nom du modèle, pour le relevé de `audit.rs`.
    pub name: String,
    pub lods: Vec<Lod>,
    /// Les niveaux visibles projettent eux-mêmes leur ombre. `false` sur les petits
    /// cailloux et l'herbe, et quand `shade` ou la case s'en charge.
    pub cast_shadow: bool,
    /// Assez haut pour que l'ombre de son deuxième niveau se lise encore.
    pub tall: bool,
    pub shade: Option<Shade>,
}

/// Forme allégée qui n'existe que dans les ombres, à la place des niveaux visibles.
pub struct Shade {
    /// Sans matière : du plein.
    pub parts: Vec<(Option<Coat>, Mesh, Aabb)>,
    /// Distance à la caméra où l'ombre s'arrête (m).
    pub reach: f32,
    /// Échelle d'instance sous laquelle la plante est trop petite pour que son ombre se lise.
    pub least: f32,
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
    /// Vide si l'archétype n'a qu'un niveau de détail.
    pub instances: Vec<(usize, Instance)>,
    pub cast_shadow: bool,
    /// Volumes pleins (haies, rochers) : le maillage fusionné porte l'ombre de toute la case, même
    /// quand ses instances sont affichées.
    pub solid: bool,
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
    name: &'a str,
    lods: Vec<Tier<'a>>,
    /// Famille aux mêmes portées et aux mêmes matières lointaines, dont les sujets partagent
    /// leurs cases : arbres, buissons, fougères, haies.
    club: Option<u8>,
    cast_shadow: bool,
    tall: bool,
    solid: bool,
    shade: Option<Stand<'a>>,
}

/// Source d'un [`Shade`].
struct Stand<'a> {
    parts: Vec<(Option<Coat>, Cow<'a, MeshData>)>,
    reach: f32,
    least: f32,
}

const TREES: u8 = 0;
const BUSHES: u8 = 1;
const FERNS: u8 = 2;
const HEDGES: u8 = 3;
const TRIMMED: u8 = 4;

/// Portée de l'ombre des buissons et des rameaux de haie (m).
const BUSH_SHADE: f32 = 50.0;
const TWIG_SHADE: f32 = 26.0;
/// Hauteur sous laquelle un buisson ne projette rien (m) : l'occlusion suffit à l'asseoir.
const LOW_BUSH: f32 = 1.2;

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
            && !name.starts_with("grass")
            && name != "fern";
        let all = |ids: &[MaterialId]| {
            far.is_some_and(|l| l.parts.iter().all(|p| ids.contains(&p.0)))
        };
        let tall = all(&[MaterialId::TreeFar]);
        let solid = cast_shadow && all(&[MaterialId::Hedge, MaterialId::Rock]);
        let club = match name {
            _ if tall => Some(TREES),
            n if n.starts_with("hedge") => Some(HEDGES),
            n if n.starts_with("trim") => Some(TRIMMED),
            _ => None,
        };
        // Le volume d'une haie suffit à son ombre, sauf tout près, où ses rameaux la découpent.
        let twigs = a.lods.get(1).filter(|_| solid).map(|l| {
            let leaves = l.parts.iter().filter(|p| p.0.is_foliage());
            leaves.map(|(id, m)| (Some(Coat::World(*id)), Cow::Borrowed(m))).collect::<Vec<_>>()
        });
        let shade = twigs
            .filter(|parts| !parts.is_empty())
            .map(|parts| Stand { parts, reach: TWIG_SHADE, least: 0.0 });
        let lods = a.lods.iter().map(stage).collect();
        Self { name, lods, club, cast_shadow: cast_shadow && !solid, tall, solid, shade }
    }

    fn plant(p: &'a Plant, leafy: &[bool], quality: Quality) -> Self {
        let ranges = p.category.ranges();
        let count = p.lods.len();
        let lods = p.lods.iter().enumerate().map(|(k, parts)| Tier {
            reach: if k + 1 == count { ranges[2] } else { ranges[k.min(1)] },
            parts: parts.iter().map(|(m, d)| (Coat::Plant(*m, leafy[*m]), d)).collect(),
        });
        Self {
            name: &p.file,
            lods: lods.collect(),
            // Un fichier aux niveaux incomplets fait case à part.
            club: match p.category {
                Category::Trees => (count == 3).then_some(TREES),
                Category::Bushes => (count > 1).then_some(BUSHES),
                Category::Ferns => (count > 1).then_some(FERNS),
            },
            cast_shadow: false,
            tall: p.category == Category::Trees,
            solid: false,
            shade: Stand::plant(p, leafy, quality),
        }
    }

    /// Sommets du dernier niveau : trop lourd, il n'est jamais recopié dans une case.
    fn heavy(&self) -> bool {
        let last = self.lods.last();
        last.map_or(0, |l| l.parts.iter().map(|p| p.1.positions.len()).sum()) > MERGEABLE
    }
}

impl<'a> Stand<'a> {
    /// Ombre d'une plante modelée : celle de son niveau intermédiaire, cinq fois plus léger que le
    /// premier. Le tout dernier n'est fait que de plans croisés, dont l'ombre serait une croix.
    fn plant(p: &'a Plant, leafy: &[bool], quality: Quality) -> Option<Self> {
        let (reach, least) = match p.category {
            // Jusqu'à la fusion des cases ; en qualité moyenne, sous les arbres détaillés
            // seulement. En basse, les portées sont déjà raccourcies.
            Category::Trees if quality == Quality::Medium => (world_gen::trees::RANGES[0], 0.0),
            Category::Trees => (world_gen::trees::RANGES[1], 0.0),
            Category::Bushes => (BUSH_SHADE, LOW_BUSH / p.height),
            Category::Ferns => return None,
        };
        let level = match (p.category, p.lods.len()) {
            (_, 3..) => 1,
            (Category::Trees, _) | (_, 1) => 0,
            _ => return None,
        };
        let (leaves, wood): (Vec<_>, Vec<_>) =
            p.lods.get(level)?.iter().partition(|(m, _)| leafy[*m]);
        let mut parts: Vec<_> = leaves
            .into_iter()
            .map(|(m, d)| (Some(Coat::Plant(*m, true)), Cow::Borrowed(d)))
            .collect();
        // Tronc et branches ne font qu'un objet : leur matière ne compte pas dans une ombre.
        if let Some(((_, first), rest)) = wood.split_first() {
            let mut all = first.clone();
            rest.iter().for_each(|(_, d)| append(&mut all, d));
            parts.push((None, Cow::Owned(all)));
        }
        Some(Self { parts, reach, least })
    }
}

fn append(out: &mut MeshData, more: &MeshData) {
    let base = out.positions.len() as u32;
    out.positions.extend_from_slice(&more.positions);
    out.normals.extend_from_slice(&more.normals);
    out.uvs.extend_from_slice(&more.uvs);
    out.colors.extend_from_slice(&more.colors);
    out.indices.extend(more.indices.iter().map(|i| base + i));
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

    let ground = std::mem::take(&mut world.ground_patches)
        .into_par_iter()
        .flat_map_iter(ground::pieces)
        .collect();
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
    shapes.extend(pack.plants.iter().map(|p| Shape::plant(p, &pack.leafy, quality)));
    for shape in &mut shapes {
        shape.lods.drain(..skip.min(shape.lods.len().saturating_sub(1)));
        let heavy = shape.heavy();
        if let ([only], true) = (shape.lods.as_mut_slice(), heavy) {
            only.reach = only.reach.min(HEAVY_REACH);
        }
        if heavy {
            shape.club = None;
        }
    }
    let shapes = &shapes[..];
    let models = (0..shapes.len())
        .into_par_iter()
        .map(|i| {
            if replaced.get(i) == Some(&true) {
                return Model {
                    name: String::new(),
                    lods: Vec::new(),
                    cast_shadow: false,
                    tall: false,
                    shade: None,
                };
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
            let Shape { cast_shadow, tall, .. } = shapes[i];
            let shade = shapes[i].shade.as_ref().map(|s| Shade {
                parts: (s.parts.iter())
                    .map(|(coat, data)| {
                        let (mesh, aabb) = assets::mesh(data, false);
                        (*coat, mesh, aabb)
                    })
                    .collect(),
                reach: s.reach * reach,
                least: s.least,
            });
            Model { name: shapes[i].name.into(), lods, cast_shadow, tall, shade }
        })
        .collect();

    // Mêmes portées pour tous les arbres : une case fusionne toutes les essences. De même pour
    // les buissons, les fougères et les haies.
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
    let mut cells: Vec<Cell> = groups
        .par_iter()
        .flat_map_iter(|instances| split_cells(shapes, reach, instances, detailed))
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
                cast_shadow: false,
                solid: false,
            }
        })
        .collect()
}

/// Découpe les instances en cases d'autant plus petites qu'elles s'effacent près de la
/// caméra : une touffe d'herbe visible à 60 m ne doit pas entraîner 128 m de prairie.
///
/// Les archétypes d'un même groupe s'effacent à la même distance.
fn split_cells(
    shapes: &[Shape],
    reach: f32,
    instances: &[(usize, Instance)],
    tangents: bool,
) -> Vec<Cell> {
    let Some(lods) = instances.first().map(|i| &shapes[i.0].lods[..]) else {
        return Vec::new();
    };
    let heavy = instances.first().is_some_and(|i| shapes[i.0].heavy());
    let Some(last) = lods.last() else { return Vec::new() };
    let far = last.reach * reach;
    let solid = instances.iter().all(|i| shapes[i.0].solid);
    // Haies et rochers : de petites cases, pour n'en détailler que le voisinage de la voiture.
    let size = if far < 200.0 || solid { 32.0 } else { 64.0 };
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
            let fine = (instances.iter())
                .filter_map(|(model, _)| match &shapes[*model].lods[..] {
                    [.., previous, _] => Some(previous.reach),
                    _ => None,
                })
                .reduce(f32::max);
            let near = match fine {
                _ if heavy => far + spread,
                Some(fine) => fine * reach * 1.06 + spread + 4.0,
                None => 0.0,
            };
            let mut parts: Vec<(Coat, MeshData)> = Vec::new();
            for (model, i) in instances.iter().filter(|_| !heavy) {
                let Some(shown) = shapes[*model].lods.last() else { continue };
                for (id, data) in &shown.parts {
                    let slot = parts.iter().position(|p| p.0 == *id).unwrap_or_else(|| {
                        parts.push((*id, MeshData::default()));
                        parts.len() - 1
                    });
                    if matches!(id, Coat::Plant(..)) {
                        assets::merge_plant(&mut parts[slot].1, data, i, center);
                    } else if id.is_foliage() || *id == Coat::World(MaterialId::Hedge) {
                        assets::merge_instance_tinted(&mut parts[slot].1, data, i, center);
                    } else {
                        assets::merge_instance(&mut parts[slot].1, data, i, center);
                    }
                }
            }
            let merged = parts
                .into_iter()
                .map(|(id, data)| {
                    let (mesh, aabb) = assets::mesh(&data, tangents && !id.is_foliage());
                    (id, mesh, aabb)
                })
                .collect();
            let cast_shadow = instances.iter().any(|(model, _)| shapes[*model].cast_shadow);
            let instances = if near > 0.0 { instances } else { Vec::new() };
            Cell { center, near, far: far + 0.5 * spread, merged, instances, cast_shadow, solid }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadows_come_from_light_shapes() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let of = |name: &str| {
            Shape::world(world.archetypes.iter().find(|a| a.name == name).expect(name))
        };
        for name in ["rock", "hedge_a", "trim_a"] {
            let s = of(name);
            assert!(s.solid && !s.cast_shadow, "{name} projette bloc par bloc");
        }
        assert!(of("hedge_a").shade.is_some() && of("rock").shade.is_none());
        for name in ["fern", "grass_a", "stone"] {
            let s = of(name);
            assert!(!s.solid && !s.cast_shadow && s.shade.is_none(), "{name} projette une ombre");
        }

        // Matière 0 : feuilles, 1 : bois. Un triangle par niveau restant.
        let level = |n: usize| {
            let m = MeshData {
                positions: vec![[0.0; 3]; 3 * n],
                indices: (0..3 * n as u32).collect(),
                ..default()
            };
            vec![(0, m.clone()), (1, m.clone()), (1, m)]
        };
        let plant = |category, lods: usize| Plant {
            category,
            file: "x".into(),
            height: 2.0,
            radius: 1.0,
            lods: (0..lods).map(|k| level(10 - 3 * k)).collect(),
        };
        let leafy = [true, false];
        let tree = plant(Category::Trees, 3);
        let shade = Stand::plant(&tree, &leafy, Quality::High).unwrap();
        let counts: Vec<_> = shade.parts.iter().map(|p| p.1.indices.len() / 3).collect();
        assert_eq!(counts, [7, 14], "feuilles puis bois fondu, du deuxième niveau");
        let bush = plant(Category::Bushes, 3);
        let shade = Stand::plant(&bush, &leafy, Quality::High).unwrap();
        assert!((shade.least - 0.5 * LOW_BUSH).abs() < 1e-6);
        assert!(Stand::plant(&plant(Category::Ferns, 2), &leafy, Quality::High).is_none());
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
