//! Chargement et rechargement du projet sur un thread dédié.
//!
//! Le thread lit le fichier, génère le monde et prépare maillages et textures ; le
//! thread principal ne fait plus qu'enregistrer des ressources. En mode surveillance,
//! il compare ensuite date et taille du fichier.

use crate::Quality;
use crate::assets::{self, TextureSet};
use crate::sky::{self, Sky};
use bevy::camera::primitives::Aabb;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use track_core::{TrackProject, demo_project};
use world_gen::{Instance, MaterialId, PhysicsClass, World as RallyWorld};

const POLL: Duration = Duration::from_millis(300);

pub struct LoadingPlugin {
    pub project: Option<PathBuf>,
    pub watch: bool,
}

/// Nouvelles du thread de chargement.
pub enum News {
    Working,
    Ready(Box<Built>),
    Failed(String),
}

#[derive(Resource)]
pub struct Loader(Mutex<Receiver<News>>);

impl Loader {
    pub fn poll(&self) -> Option<News> {
        self.0.lock().ok()?.try_recv().ok()
    }
}

/// Monde généré et ses ressources, prêts à être affichés.
pub struct Built {
    pub project: TrackProject,
    pub world: Arc<RallyWorld>,
    pub chunks: Vec<Chunk>,
    pub models: Vec<Model>,
    pub cells: Vec<Cell>,
    /// Absentes si elles n'ont pas changé depuis le monde précédent.
    pub textures: Option<HashMap<MaterialId, TextureSet>>,
    pub sky: Sky,
}

/// Morceau fixe du décor.
pub struct Chunk {
    pub mesh: Mesh,
    pub aabb: Aabb,
    pub material: MaterialId,
    pub origin: Vec3,
    pub ground: bool,
}

/// Archétype de végétation ou d'accessoire, niveaux de détail compris.
pub struct Model {
    pub lods: Vec<Lod>,
}

pub struct Lod {
    pub start: f32,
    pub end: f32,
    pub parts: Vec<(MaterialId, Mesh, Aabb)>,
}

/// Groupe d'instances voisines. De loin, un seul maillage fusionné par matériau ; en deçà
/// de `near`, des instances individuelles avec leurs niveaux de détail.
pub struct Cell {
    pub model: usize,
    pub center: Vec3,
    pub near: f32,
    pub far: f32,
    pub merged: Vec<(MaterialId, Mesh, Aabb)>,
    /// Vide si l'archétype n'a qu'un niveau de détail.
    pub instances: Vec<Instance>,
}

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        let quality = *app.world().resource::<Quality>();
        let (tx, rx) = channel();
        let (path, watch) = (self.project.clone(), self.watch);
        std::thread::Builder::new()
            .name("chargement".into())
            .spawn(move || work(path, watch, quality, tx))
            .expect("création du thread de chargement");
        app.insert_resource(Loader(Mutex::new(rx)));
    }
}

fn work(path: Option<PathBuf>, watch: bool, quality: Quality, tx: Sender<News>) {
    let mut seed = None;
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
    let mut deliver = |project: Result<TrackProject, String>| {
        let built = project.and_then(|p| build(p, quality, &mut seed));
        tx.send(match built {
            Ok(b) => News::Ready(Box::new(b)),
            Err(e) => News::Failed(e),
        })
        .is_ok()
    };
    // Projet initial illisible : la démo reste conduisible en attendant mieux.
    if let Err(e) = &first {
        error!("projet illisible : {e}");
        let demo_ok = deliver(Ok(demo_project()));
        if !demo_ok || !deliver(first) {
            return;
        }
    } else if !deliver(first) {
        return;
    }
    let (Some(path), true) = (path, watch) else { return };
    loop {
        std::thread::sleep(POLL);
        let now = stamp(&path);
        if now.is_none() || now == seen {
            continue;
        }
        seen = now;
        info!("{} modifié : régénération", path.display());
        if tx.send(News::Working).is_err()
            || !deliver(TrackProject::load(&path).map_err(|e| e.to_string()))
        {
            return;
        }
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

fn build(
    project: TrackProject,
    quality: Quality,
    texture_seed: &mut Option<u64>,
) -> Result<Built, String> {
    let begin = Instant::now();
    // La génération traite des données externes : une panique ne doit pas tuer la
    // surveillance du fichier.
    let world = std::panic::catch_unwind(|| world_gen::generate(&project))
        .map_err(|_| "échec interne de la génération".to_owned())?
        .map_err(|e| e.to_string())?;
    let generated = begin.elapsed();
    let detailed = quality > Quality::Low;

    let chunks: Vec<Chunk> = world
        .meshes
        .par_iter()
        .filter(|m| !m.mesh.indices.is_empty())
        .map(|m| {
            let (mesh, aabb) = assets::mesh(&m.mesh, detailed);
            Chunk {
                mesh,
                aabb,
                material: m.material,
                origin: m.origin.into(),
                ground: matches!(m.physics, PhysicsClass::Ground(_)),
            }
        })
        .collect();

    // Sur mobile, le niveau le plus fin est sauté et les distances sont réduites.
    let (skip, reach) = match quality {
        Quality::Low => (1, 0.6),
        Quality::Medium => (0, 0.85),
        Quality::High => (0, 1.0),
    };
    let lods_of = |i: usize| {
        let lods = &world.archetypes[i].lods;
        &lods[skip.min(lods.len().saturating_sub(1))..]
    };
    let models = (0..world.archetypes.len())
        .into_par_iter()
        .map(|i| {
            let mut start = 0.0;
            let lods = lods_of(i)
                .iter()
                .map(|lod| {
                    let end = lod.max_distance * reach;
                    let parts = lod.parts.iter().map(|(id, data)| {
                        let (mesh, aabb) = assets::mesh(data, detailed);
                        (*id, mesh, aabb)
                    });
                    let lod = Lod { start, end, parts: parts.collect() };
                    start = end;
                    lod
                })
                .collect();
            Model { lods }
        })
        .collect();

    let cells = world
        .batches
        .par_iter()
        .flat_map_iter(|batch| {
            let lods = lods_of(batch.archetype);
            split_cells(batch.archetype, lods, reach, &batch.instances, detailed)
        })
        .collect();

    let textures = (*texture_seed != Some(project.seed)).then(|| {
        let size = match quality {
            Quality::Low => 256,
            Quality::Medium => 512,
            Quality::High => 1024,
        };
        let anisotropy = if detailed { 8 } else { 1 };
        *texture_seed = Some(project.seed);
        MaterialId::ALL
            .par_iter()
            .map(|&id| {
                let source = world_gen::textures::synthesize(id, size, project.seed);
                (id, assets::textures(source, id.is_foliage(), detailed, anisotropy))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .collect()
    });
    let sky = sky::bake(&project.biome, project.seed, quality);
    info!(
        "monde prêt en {:.1} s (génération {:.1} s) : {} maillages, {} instances",
        begin.elapsed().as_secs_f32(),
        generated.as_secs_f32(),
        world.meshes.len(),
        world.batches.iter().map(|b| b.instances.len()).sum::<usize>(),
    );
    Ok(Built { project, world: Arc::new(world), chunks, models, cells, textures, sky })
}

/// Découpe les instances en cases d'autant plus petites qu'elles s'effacent près de la
/// caméra : une touffe d'herbe visible à 60 m ne doit pas entraîner 128 m de prairie.
fn split_cells(
    model: usize,
    lods: &[world_gen::ArchetypeLod],
    reach: f32,
    instances: &[Instance],
    tangents: bool,
) -> Vec<Cell> {
    let (Some(first), Some(last)) = (lods.first(), lods.last()) else { return Vec::new() };
    let far = last.max_distance * reach;
    // Les touffes d'herbe sont trop nombreuses pour être des entités, et leur niveau fin
    // ne coûte que quelques triangles : toujours fusionnées, sans second niveau.
    let grass = first.parts.iter().all(|p| p.0 == MaterialId::GrassBlades);
    let lods = if grass { &lods[..1] } else { lods };
    let shown = if grass { first } else { last };
    let size = if far < 200.0 { 32.0 } else { 64.0 };
    let mut groups: HashMap<(i32, i32), Vec<Instance>> = HashMap::default();
    for i in instances {
        let key = ((i.pos[0] / size).floor() as i32, (i.pos[2] / size).floor() as i32);
        groups.entry(key).or_default().push(*i);
    }
    groups
        .into_values()
        .map(|instances| {
            let sum: Vec3 = instances.iter().map(|i| Vec3::from(i.pos)).sum();
            let center = sum / instances.len() as f32;
            let spread = instances
                .iter()
                .map(|i| Vec3::from(i.pos).distance(center))
                .fold(0.0, f32::max);
            // Au-delà, chaque instance montrerait de toute façon son dernier niveau : le
            // passage au maillage fusionné est invisible.
            let near = match lods {
                [.., previous, _] => previous.max_distance * reach + spread + 4.0,
                _ => 0.0,
            };
            let merged = shown
                .parts
                .iter()
                .map(|(id, data)| {
                    let data = assets::merge_instances(data, &instances, center);
                    let (mesh, aabb) = assets::mesh(&data, tangents);
                    (*id, mesh, aabb)
                })
                .collect();
            let instances = if near > 0.0 { instances } else { Vec::new() };
            Cell { model, center, near, far: far + 0.5 * spread, merged, instances }
        })
        .collect()
}
