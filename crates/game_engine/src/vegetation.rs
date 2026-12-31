//! Végétation et roches modelées : `.glb` lus dans `assets/models/vegetation/{trees,bushes,ferns}`
//! et `assets/models/{rocks,stones}`.
//!
//! Tout fichier déposé dans un de ces dossiers est pris en compte, sans liste à tenir. Un nœud
//! `nom_LOD0`, `nom_LOD1`… décrit un niveau de détail ; un fichier sans ces suffixes forme un
//! seul sujet. Dans `trees`, le début du nom choisit l'emploi : `conifer_…` (dont `…pine` et
//! `…young`), tout autre nom valant feuillu.
//!
//! Dossier vide, fichier illisible ou machine trop lente : la catégorie garde ses modèles
//! procéduraux.

use crate::Quality;
use crate::assets::{self, Mips};
use crate::foliage::Skin;
use crate::leaf::{LeafCoat, LeafMaterial, LeafParams};
use bevy::asset::{AssetEvent, LoadState};
use bevy::gltf::{Gltf, GltfMaterial, GltfMesh, GltfNode};
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::pbr::gltf::standard_material_from_gltf_material;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use world_gen::MeshData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Trees,
    Bushes,
    Ferns,
    /// Blocs et affleurements.
    Rocks,
    /// Pierres et cailloux, vus de près seulement.
    Stones,
}

impl Category {
    const ALL: [Self; 5] = [Self::Trees, Self::Bushes, Self::Ferns, Self::Rocks, Self::Stones];

    fn folder(self) -> &'static str {
        match self {
            Self::Trees => "vegetation/trees",
            Self::Bushes => "vegetation/bushes",
            Self::Ferns => "vegetation/ferns",
            Self::Rocks => "rocks",
            Self::Stones => "stones",
        }
    }

    /// Portée de chaque niveau de détail (m), dernier compris. Une plante à deux niveaux
    /// saute celui du milieu.
    pub fn ranges(self) -> [f32; 3] {
        match self {
            Self::Trees => world_gen::trees::RANGES,
            Self::Bushes => [35.0, 90.0, 260.0],
            Self::Ferns => [26.0, 50.0, 85.0],
            Self::Rocks => [24.0, 70.0, 420.0],
            Self::Stones => [16.0, 40.0, 90.0],
        }
    }

    /// Hauteur à laquelle le vent agit pleinement (m).
    fn sway(self) -> f32 {
        match self {
            Self::Trees => 9.0,
            Self::Bushes => 1.6,
            Self::Ferns => 0.5,
            // Sans effet sur une matière minérale.
            Self::Rocks | Self::Stones => 1.0,
        }
    }
}

/// Indice de matière dans [`Skins`] et maillage de chaque morceau.
pub type Parts = Vec<(usize, MeshData)>;

/// Un sujet : ses niveaux de détail, du plus fin au plus simple.
pub struct Plant {
    pub category: Category,
    /// Nom du fichier, sans extension.
    pub file: String,
    pub height: f32,
    pub radius: f32,
    pub lods: Vec<Parts>,
}

#[derive(Default)]
pub struct Pack {
    pub plants: Vec<Plant>,
    /// Matières de feuillage, par indice.
    pub leafy: Vec<bool>,
}

impl Pack {
    /// Sujets qui remplacent un modèle procédural, avec l'échelle qui leur en donne la taille.
    /// Vide : le modèle procédural reste en place.
    pub fn stand_ins(&self, name: &str, height: f32, radius: f32) -> Vec<(usize, f32)> {
        let kind = name.split('_').next().unwrap_or(name);
        let (category, conifer) = match kind {
            "spruce" | "fir" | "larch" | "pine" => (Category::Trees, true),
            "oak" | "beech" | "maple" | "birch" | "ash" | "hawthorn" | "hazel" => {
                (Category::Trees, false)
            }
            "bush" => (Category::Bushes, false),
            "fern" => (Category::Ferns, false),
            "crag" | "rock" | "mossy" => (Category::Rocks, false),
            "stone" => (Category::Stones, false),
            _ => return Vec::new(),
        };
        let mut pool: Vec<usize> =
            (0..self.plants.len()).filter(|i| self.plants[*i].category == category).collect();
        let narrow = |pool: &mut Vec<usize>, keep: &dyn Fn(&Plant) -> bool| {
            let some: Vec<_> = pool.iter().copied().filter(|i| keep(&self.plants[*i])).collect();
            if !some.is_empty() {
                *pool = some;
            }
        };
        if matches!(category, Category::Rocks | Category::Stones) {
            // Un bloc se cale contre ses voisins : seule son emprise compte.
            return pool.into_iter().map(|i| (i, radius / self.plants[i].radius)).collect();
        }
        if category == Category::Trees {
            narrow(&mut pool, &|p| p.file.starts_with("conifer") == conifer);
            if conifer {
                let (young, pine) = (name.ends_with("_young"), kind == "pine");
                narrow(&mut pool, &|p| p.file.contains("young") == young);
                if !young {
                    narrow(&mut pool, &|p| p.file.contains("pine") == pine);
                }
            }
        }
        let fit = |p: &Plant| (height / p.height).min(1.5 * radius / p.radius);
        // Un arbuste gonflé en chêne ou un géant réduit à un buisson se remarquent.
        narrow(&mut pool, &|p| (0.45..2.7).contains(&fit(p)));
        pool.into_iter().map(|i| (i, fit(&self.plants[i]).clamp(0.2, 4.0))).collect()
    }
}

/// Matières prêtes à l'emploi : version proche, animée, et version des cases fusionnées.
#[derive(Resource, Default)]
pub struct Skins(pub Vec<(Skin, Skin)>);

struct Entry {
    category: Category,
    file: String,
    handle: Handle<Gltf>,
}

/// Fichiers attendus, puis textures en préparation.
#[derive(Resource)]
struct Nursery {
    waiting: Vec<Entry>,
    pack: Pack,
    mipping: Vec<(Handle<Image>, Task<Image>)>,
    /// Destinataire du lot ; `None` une fois livré.
    out: Option<Sender<Arc<Pack>>>,
}

pub struct VegetationPlugin {
    pub root: Option<PathBuf>,
    pub out: Sender<Arc<Pack>>,
}

impl Plugin for VegetationPlugin {
    fn build(&self, app: &mut App) {
        let files = self.root.as_deref().map(scan).unwrap_or_default();
        let server = app.world().resource::<AssetServer>();
        let waiting: Vec<Entry> = files
            .into_iter()
            .map(|(category, file)| Entry {
                category,
                handle: server.load(format!("{FOLDER}/{}/{file}.glb", category.folder())),
                file,
            })
            .collect();
        if waiting.is_empty() {
            info!("aucun modèle de végétation : plantes procédurales");
        }
        app.init_resource::<Skins>()
            .insert_resource(Nursery {
                waiting,
                pack: Pack::default(),
                mipping: Vec::new(),
                out: Some(self.out.clone()),
            })
            .add_systems(PreUpdate, (harvest, deliver).chain());
    }
}

const FOLDER: &str = "models";

/// Dossier `assets` : à côté de l'exécutable une fois installé, à la racine du dépôt en
/// développement, ou dans le dossier courant.
pub fn assets_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    let beside = exe.iter().flat_map(|e| e.ancestors().skip(1).take(5)).map(Path::to_owned);
    beside
        .chain(std::env::current_dir().ok())
        .map(|dir| dir.join("assets"))
        .find(|dir| Category::ALL.iter().any(|c| dir.join(FOLDER).join(c.folder()).is_dir()))
}

fn scan(root: &Path) -> Vec<(Category, String)> {
    let mut out = Vec::new();
    for category in Category::ALL {
        let dir = root.join(FOLDER).join(category.folder());
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "glb"))
            .filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned()))
            .collect();
        // L'ordre du système de fichiers varie d'une machine à l'autre, pas le décor.
        files.sort();
        out.extend(files.into_iter().map(|f| (category, f)));
    }
    out
}

/// Feuillage, d'après le nom de la matière ou du maillage, ou une texture découpée.
fn is_leafy(names: [&str; 2], material: &GltfMaterial) -> bool {
    const WORDS: [&str; 9] =
        ["leaf", "leaves", "foliage", "needle", "frond", "fern", "grass", "twig", "feuill"];
    material.alpha_mode != AlphaMode::Opaque
        || names.iter().any(|n| WORDS.iter().any(|w| n.to_lowercase().contains(w)))
}

/// Réglages imposés à tout feuillage, quoi que dise le fichier.
fn tame(m: &mut StandardMaterial) {
    // Découpe franche, jamais de fondu : profondeur et ombres restent justes.
    m.alpha_mode = AlphaMode::Mask(0.5);
    m.double_sided = true;
    m.cull_mode = None;
    m.metallic = 0.0;
    m.perceptual_roughness = 0.75;
    m.reflectance = 0.2;
}

/// Récolte chaque fichier dès qu'il est chargé avec ses dépendances : corrige ses matières et
/// recopie ses maillages pour le thread de chargement, qui les fusionne au loin.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn harvest(
    mut events: MessageReader<AssetEvent<Gltf>>,
    mut nursery: ResMut<Nursery>,
    mut skins: ResMut<Skins>,
    quality: Res<Quality>,
    server: Res<AssetServer>,
    (gltfs, nodes, gltf_meshes, gltf_materials): (
        Res<Assets<Gltf>>,
        Res<Assets<GltfNode>>,
        Res<Assets<GltfMesh>>,
        Res<Assets<GltfMaterial>>,
    ),
    meshes: Res<Assets<Mesh>>,
    images: Res<Assets<Image>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut leaves: ResMut<Assets<LeafMaterial>>,
) {
    let ready: Vec<_> = events
        .read()
        .filter_map(|e| match e {
            AssetEvent::LoadedWithDependencies { id } => Some(*id),
            _ => None,
        })
        .collect();
    let Nursery { waiting, pack, mipping, .. } = &mut *nursery;
    waiting.retain(|entry| {
        let failed = match server.load_state(&entry.handle) {
            LoadState::Failed(why) => Some(why.to_string()),
            _ => server
                .recursive_dependency_load_state(&entry.handle)
                .is_failed()
                .then(|| "dépendance illisible".to_owned()),
        };
        if let Some(why) = failed {
            warn!("végétation « {} » ignorée : {why}", entry.file);
            return false;
        }
        if !ready.contains(&entry.handle.id()) {
            return true;
        }
        let Some(gltf) = gltfs.get(&entry.handle) else { return false };

        // Matières du fichier, une seule fois chacune : le regroupement des dessins en dépend.
        let mut known: HashMap<AssetId<GltfMaterial>, usize> = HashMap::default();
        let names: HashMap<_, &str> =
            gltf.named_materials.iter().map(|(n, h)| (h.id(), &**n)).collect();
        let mut dress = |handle: &Handle<GltfMaterial>, mesh: &str| {
            if let Some(k) = known.get(&handle.id()) {
                return Some(*k);
            }
            let source = gltf_materials.get(handle)?;
            let name = names.get(&handle.id()).copied().unwrap_or("");
            let leafy = is_leafy([name, mesh], source);
            let mut m = standard_material_from_gltf_material(source);
            let side = m.base_color_texture.as_ref().and_then(|h| images.get(h)).map(Image::width);
            // Le glTF n'apporte pas de mipmaps : sans elles, le feuillage scintille.
            let mut mip = |image: &Option<Handle<Image>>, kind: Mips| {
                if let Some(handle) = image
                    && let Some(image) = images.get(handle)
                    && !mipping.iter().any(|(h, _)| h == handle)
                {
                    let (image, half) = (image.clone(), *quality <= Quality::Medium);
                    let task = AsyncComputeTaskPool::get()
                        .spawn(async move { assets::with_mips(image, kind, half) });
                    mipping.push((handle.clone(), task));
                }
            };
            mip(&m.base_color_texture, if leafy { Mips::Leaves } else { Mips::Color });
            mip(&m.normal_map_texture, Mips::Normal);
            mip(&m.occlusion_texture, Mips::Matter);
            if *quality == Quality::Low {
                m.normal_map_texture = None;
            }
            let skin = if leafy {
                tame(&mut m);
                if *quality == Quality::Low {
                    let plain = Skin::Plain(standard.add(m));
                    (plain.clone(), plain)
                } else {
                    let texels = side.unwrap_or(1024) as f32;
                    let mut coat = |near: f32| {
                        let params = LeafParams {
                            wind: vec4(entry.category.sway(), near, near, texels),
                            glow: vec4(1.08, 1.0, 0.42, 0.13),
                        };
                        let extension = LeafCoat { params };
                        Skin::Leaf(leaves.add(LeafMaterial { base: m.clone(), extension }))
                    };
                    (coat(1.0), coat(0.0))
                }
            } else {
                m.reflectance = 0.12;
                let plain = Skin::Plain(standard.add(m));
                (plain.clone(), plain)
            };
            skins.0.push(skin);
            pack.leafy.push(leafy);
            known.insert(handle.id(), skins.0.len() - 1);
            Some(skins.0.len() - 1)
        };

        // Nœuds racines : tous, moins ceux qu'un autre contient.
        let mut inner = Vec::new();
        for n in gltf.nodes.iter().filter_map(|h| nodes.get(h)) {
            inner.extend(n.children.iter().map(Handle::id));
        }
        let mut subjects: Vec<(String, Vec<(usize, Parts)>)> = Vec::new();
        for root in gltf.nodes.iter().filter(|h| !inner.contains(&h.id())) {
            let Some(node) = nodes.get(root) else { continue };
            let (name, level) = level_of(&node.name, &entry.file);
            let mut parts = Vec::new();
            let mut todo = vec![(root.clone(), Transform::IDENTITY)];
            while let Some((handle, at)) = todo.pop() {
                let Some(node) = nodes.get(&handle) else { continue };
                let at = at * node.transform;
                todo.extend(node.children.iter().map(|c| (c.clone(), at)));
                let Some(mesh) = node.mesh.as_ref().and_then(|m| gltf_meshes.get(m)) else {
                    continue;
                };
                for p in &mesh.primitives {
                    if let Some(material) = &p.material
                        && let Some(k) = dress(material, &mesh.name)
                        && let Some(data) = meshes.get(&p.mesh).and_then(|m| copy(m, &at))
                    {
                        parts.push((k, data));
                    }
                }
            }
            let slot = subjects.iter().position(|s| s.0 == name).unwrap_or_else(|| {
                subjects.push((name, Vec::new()));
                subjects.len() - 1
            });
            match subjects[slot].1.iter_mut().find(|l| l.0 == level) {
                Some(l) => l.1.extend(parts),
                None => subjects[slot].1.push((level, parts)),
            }
        }
        for (_, mut lods) in subjects {
            lods.retain(|l| !l.1.is_empty());
            lods.sort_by_key(|l| l.0);
            let points = || lods.iter().take(1).flat_map(|l| &l.1).flat_map(|(_, m)| &m.positions);
            let height = points().map(|p| p[1]).fold(0.0, f32::max);
            let radius = points().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
            if height < 0.02 || radius < 0.01 {
                continue;
            }
            pack.plants.push(Plant {
                category: entry.category,
                file: entry.file.clone(),
                height,
                radius,
                lods: lods.into_iter().map(|l| l.1).collect(),
            });
        }
        false
    });
}

/// Nom du sujet et niveau de détail d'un nœud. Sans suffixe, tout le fichier est un sujet.
fn level_of(node: &str, file: &str) -> (String, usize) {
    match node.rsplit_once("_LOD").and_then(|(n, l)| Some((n, l.parse().ok()?))) {
        Some((name, level)) => (name.to_owned(), level),
        None => (file.to_owned(), 0),
    }
}

/// Copie un maillage glTF, posé par `at`.
fn copy(mesh: &Mesh, at: &Transform) -> Option<MeshData> {
    let points = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
    let normals = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).and_then(|n| n.as_float3());
    let uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(v)) => v.clone(),
        _ => vec![[0.0; 2]; points.len()],
    };
    let colors = match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(VertexAttributeValues::Float32x4(v)) => v.clone(),
        _ => vec![[1.0; 4]; points.len()],
    };
    let turn = |n: &[f32; 3]| (at.rotation * (Vec3::from(*n) / at.scale)).normalize_or(Vec3::Y);
    Some(MeshData {
        positions: points.iter().map(|p| at.transform_point((*p).into()).to_array()).collect(),
        normals: match normals {
            Some(n) => n.iter().map(|n| turn(n).to_array()).collect(),
            None => vec![[0.0, 1.0, 0.0]; points.len()],
        },
        uvs,
        colors,
        indices: match mesh.indices() {
            Some(Indices::U16(v)) => v.iter().map(|i| *i as u32).collect(),
            Some(Indices::U32(v)) => v.clone(),
            None => (0..points.len() as u32).collect(),
        },
    })
}

/// Pose les mipmaps finies, puis livre le lot quand plus rien n'est attendu.
fn deliver(
    mut nursery: ResMut<Nursery>,
    skins: Res<Skins>,
    mut images: ResMut<Assets<Image>>,
    mut standard: ResMut<Assets<StandardMaterial>>,
    mut leaves: ResMut<Assets<LeafMaterial>>,
) {
    if nursery.out.is_none() {
        return;
    }
    nursery.mipping.retain_mut(|(handle, task)| match block_on(poll_once(task)) {
        Some(image) => {
            // Échec seulement si l'image a été libérée entre-temps.
            let _ = images.insert(handle.id(), image);
            false
        }
        None => true,
    });
    if nursery.waiting.is_empty() && nursery.mipping.is_empty() {
        // Une matière garde la texture GPU de sa création : la modifier la fait relier aux
        // images à mipmaps qui viennent de la remplacer.
        for skin in skins.0.iter().flat_map(|(near, far)| [near, far]) {
            match skin {
                Skin::Plain(h) => {
                    if let Some(mut m) = standard.get_mut(h) {
                        m.metallic = 0.0;
                    }
                }
                Skin::Leaf(h) => {
                    if let Some(mut m) = leaves.get_mut(h) {
                        m.base.metallic = 0.0;
                    }
                }
                _ => {}
            }
        }
        let pack = std::mem::take(&mut nursery.pack);
        if !pack.plants.is_empty() {
            info!("modèles : {} sujets, {} matières", pack.plants.len(), pack.leafy.len());
        }
        if let Some(out) = nursery.out.take() {
            // Un thread de chargement déjà parti n'en a plus besoin.
            let _ = out.send(Arc::new(pack));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plant(category: Category, file: &str, height: f32) -> Plant {
        Plant { category, file: file.into(), height, radius: 0.25 * height, lods: Vec::new() }
    }

    #[test]
    fn stand_ins_follow_species_and_size() {
        let pack = Pack {
            plants: vec![
                plant(Category::Trees, "conifer_fir", 20.0),
                plant(Category::Trees, "conifer_pine", 18.0),
                plant(Category::Trees, "conifer_young", 7.0),
                plant(Category::Trees, "broadleaf_a", 5.0),
                plant(Category::Trees, "broadleaf_ash", 19.0),
                plant(Category::Ferns, "fern", 0.4),
            ],
            leafy: Vec::new(),
        };
        let who = |name: &str, h: f32| -> Vec<usize> {
            pack.stand_ins(name, h, 0.25 * h).into_iter().map(|p| p.0).collect()
        };
        assert_eq!(who("spruce_b", 14.0), [0]);
        assert_eq!(who("pine_a", 15.0), [1]);
        assert_eq!(who("spruce_young", 5.0), [2]);
        assert_eq!(who("oak_a", 13.0), [3, 4]);
        // Trop grand pour l'arbuste de 5 m.
        assert_eq!(who("oak_old", 20.0), [4]);
        assert_eq!(who("fern", 0.6), [5]);
        // Catégorie vide ou modèle sans rapport : le procédural reste.
        assert!(who("bush_a", 1.5).is_empty());
        assert!(who("crag_a", 1.0).is_empty());
        assert!(who("log_a", 1.0).is_empty());
        let (_, fit) = pack.stand_ins("spruce_a", 22.0, 3.3)[0];
        assert!((fit - 0.99).abs() < 0.01, "largeur bornée : {fit}");
    }

    #[test]
    fn rocks_fit_by_footprint() {
        let pack = Pack {
            plants: vec![
                plant(Category::Rocks, "rock", 0.8),
                plant(Category::Stones, "stone", 0.8),
            ],
            leafy: Vec::new(),
        };
        // Rayon du lot : 0,2 m ; la hauteur ne compte pas.
        assert_eq!(pack.stand_ins("crag_b", 9.0, 2.0), [(0, 10.0)]);
        assert_eq!(pack.stand_ins("stone_c", 0.3, 1.0), [(1, 5.0)]);
        assert!(pack.stand_ins("coping_a", 0.3, 1.0).is_empty());
    }

    #[test]
    fn node_names_give_levels() {
        assert_eq!(level_of("fir_a_LOD2", "x"), ("fir_a".into(), 2));
        assert_eq!(level_of("Tree", "mon_arbre"), ("mon_arbre".into(), 0));
    }

    #[test]
    fn missing_folders_are_empty() {
        assert!(scan(Path::new("/dossier/absent")).is_empty());
    }
}
