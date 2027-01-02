use crate::GroundIndex;
use track_core::{Centerline, SurfaceType};

/// Maillage indexé, positions relatives à l'origine de son conteneur.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshData {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Teinte linéaire multipliée à l'albédo ; vide ou un élément par sommet.
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MaterialId {
    Asphalt,
    Gravel,
    Dirt,
    Grass,
    /// Cultures et labours.
    Field,
    Rock,
    DryStone,
    Plaster,
    RoofTile,
    RoofSlate,
    Bark,
    /// Feuillage de feuillu / haie / buisson (découpe alpha, double face).
    Leaves,
    /// Rameaux de conifère (découpe alpha, double face).
    Needles,
    /// Touffes d'herbe (découpe alpha, double face).
    GrassBlades,
    Metal,
    Water,
    /// Peinture blanche (lignes, poteaux, panneaux).
    WhitePaint,
    RedPaint,
    Straw,
    Rubber,
    Snow,
    /// Écorce blanche du bouleau.
    BirchBark,
    /// Arbres entiers vus de loin, cuits dans une planche (découpe alpha, double face).
    TreeFar,
    /// Feuillage serré et opaque : le volume des haies.
    Hedge,
}

impl MaterialId {
    pub const ALL: [Self; 24] = [
        Self::Asphalt,
        Self::Gravel,
        Self::Dirt,
        Self::Grass,
        Self::Field,
        Self::Rock,
        Self::DryStone,
        Self::Plaster,
        Self::RoofTile,
        Self::RoofSlate,
        Self::Bark,
        Self::Leaves,
        Self::Needles,
        Self::GrassBlades,
        Self::Metal,
        Self::Water,
        Self::WhitePaint,
        Self::RedPaint,
        Self::Straw,
        Self::Rubber,
        Self::Snow,
        Self::BirchBark,
        Self::TreeFar,
        Self::Hedge,
    ];

    /// Identifiant ASCII stable (noms de fichiers et de matériaux exportés).
    pub fn slug(self) -> &'static str {
        match self {
            Self::Asphalt => "asphalt",
            Self::Gravel => "gravel",
            Self::Dirt => "dirt",
            Self::Grass => "grass",
            Self::Field => "field",
            Self::Rock => "rock",
            Self::DryStone => "dry_stone",
            Self::Plaster => "plaster",
            Self::RoofTile => "roof_tile",
            Self::RoofSlate => "roof_slate",
            Self::Bark => "bark",
            Self::Leaves => "leaves",
            Self::Needles => "needles",
            Self::GrassBlades => "grass_blades",
            Self::Metal => "metal",
            Self::Water => "water",
            Self::WhitePaint => "white_paint",
            Self::RedPaint => "red_paint",
            Self::Straw => "straw",
            Self::Rubber => "rubber",
            Self::Snow => "snow",
            Self::BirchBark => "birch_bark",
            Self::TreeFar => "tree_far",
            Self::Hedge => "hedge",
        }
    }

    /// Côté en mètres d'une répétition de texture. Les UV des maillages en tiennent
    /// déjà compte : une unité d'UV = une répétition complète.
    pub fn tile_size(self) -> f32 {
        match self {
            Self::Rock => 4.0,
            Self::Asphalt => 1.5,
            Self::Gravel | Self::Dirt | Self::Grass | Self::Plaster => 3.0,
            Self::Field | Self::Snow => 5.0,
            Self::DryStone | Self::RoofTile | Self::RoofSlate => 2.0,
            Self::Water => 8.0,
            _ => 1.0,
        }
    }

    /// Découpe alpha (seuil 0,5) et rendu double face.
    pub fn is_foliage(self) -> bool {
        matches!(self, Self::Leaves | Self::Needles | Self::GrassBlades | Self::TreeFar)
    }
}

/// Rôle physique d'un maillage ; détermine aussi le préfixe Assetto Corsa.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhysicsClass {
    /// Sol roulable.
    Ground(SurfaceType),
    /// Obstacle.
    Wall,
    /// Décor sans collision.
    Visual,
}

/// Morceau statique du monde, limité à une case de [`CHUNK_SIZE`] m pour le culling.
#[derive(Debug, Clone)]
pub struct WorldMesh {
    /// ASCII, unique dans le monde.
    pub name: String,
    pub material: MaterialId,
    pub physics: PhysicsClass,
    /// Position monde de l'origine locale du maillage.
    pub origin: [f32; 3],
    pub mesh: MeshData,
}

pub const CHUNK_SIZE: f32 = 128.0;

/// Modèle répété (arbre, buisson, panneau…), base au sol en `y = 0`.
#[derive(Debug, Clone)]
pub struct Archetype {
    pub name: String,
    /// Niveaux de détail, du plus fin au plus grossier (au moins un).
    pub lods: Vec<ArchetypeLod>,
    /// Rayon englobant à l'échelle 1.
    pub radius: f32,
}

#[derive(Debug, Clone)]
pub struct ArchetypeLod {
    /// Distance maximale d'affichage en mètres ; au-delà du dernier : invisible.
    pub max_distance: f32,
    pub parts: Vec<(MaterialId, MeshData)>,
}

/// Instances d'un archétype dans une même case.
#[derive(Debug, Clone)]
pub struct InstanceBatch {
    /// Indice dans [`World::archetypes`].
    pub archetype: usize,
    /// Centre de la case.
    pub center: [f32; 3],
    pub instances: Vec<Instance>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Instance {
    /// Inclinaison autour de X et Z (rad), appliquée après le cap.
    pub lean: [f32; 2],
    /// Étirement propre à l'objet, multiplié par `scale`.
    pub stretch: [f32; 3],
    /// Position monde.
    pub pos: [f32; 3],
    /// Rotation autour de +Y en radians (main droite).
    pub yaw: f32,
    pub scale: f32,
}

/// Obstacle pour la physique, prisme vertical en coordonnées monde.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collider {
    pub shape: ColliderShape,
    /// Altitudes basse et haute.
    pub y: [f32; 2],
    /// 0 = rigide (mur) … 1 = traversable en freinant (buisson, haie, paille).
    pub softness: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColliderShape {
    Circle {
        center: [f32; 2],
        radius: f32,
    },
    /// Segment épaissi (mur, haie, glissière, façade).
    Capsule {
        a: [f32; 2],
        b: [f32; 2],
        radius: f32,
    },
}

/// Repère orienté (départ, chronos, stand).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marker {
    pub pos: [f32; 3],
    /// Cap depuis le nord, sens horaire, en radians.
    pub heading: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Markers {
    pub start: Marker,
    pub pit: Marker,
    /// Bords gauche et droit de la ligne de départ.
    pub start_line: [Marker; 2],
    /// Bords gauche et droit de l'arrivée (= départ si le tracé est fermé).
    pub finish_line: [Marker; 2],
}

/// Relief final après terrassement (ne contient pas la chaussée), échantillonné sur
/// une grille régulière d'aperçu. Pour la surface exacte, utiliser [`World::ground`].
#[derive(Debug, Clone)]
pub struct Heightfield {
    pub grid: track_core::TerrainGrid,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundHit {
    pub height: f32,
    pub normal: [f32; 3],
    pub surface: SurfaceType,
}

#[derive(Debug, Clone)]
pub struct World {
    pub line: Centerline,
    pub meshes: Vec<WorldMesh>,
    pub archetypes: Vec<Archetype>,
    pub batches: Vec<InstanceBatch>,
    pub colliders: Vec<Collider>,
    pub terrain: Heightfield,
    pub markers: Markers,
    /// Accotement, nécessaire à [`World::ground`].
    pub shoulder_width: f32,
    pub shoulder_surface: SurfaceType,
    /// Index des triangles de sol interrogé par [`World::ground`].
    pub ground_index: GroundIndex,
    /// Montagnes à l'horizon, si le projet contient un panorama.
    pub backdrop: Option<Backdrop>,
    /// Sol texturé par orthophoto aérienne réelle, si le projet en contient.
    pub aerial: Option<AerialTerrain>,
    /// Sol naturel à mélanger au pixel, à la place des maillages « terrain » et
    /// « aerial » ; vide sans [`crate::Options::blended_ground`].
    pub ground_patches: Vec<GroundPatch>,
    /// Teinte saisonnière des feuillages (RGB linéaire) déduite de l'imagerie satellite.
    pub foliage_tint: [f32; 3],
    /// Panneaux français d'entrée/sortie d'agglomération (EB10 / EB20) nommés d'après OSM.
    pub town_signs: Vec<TownSign>,
}

/// Panneau d'entrée ou de sortie de village/bourg (`EB10` / `EB20`).
#[derive(Debug, Clone, PartialEq)]
pub struct TownSign {
    pub pos: [f32; 3],
    /// Orientation en radians (face vers l'arrivée du pilote).
    pub yaw: f32,
    /// Nom affiché en majuscules (issu d'OSM `place=*` ou du projet).
    pub name: String,
    /// `true` = sortie d'agglomération (barre diagonale rouge).
    pub exit: bool,
}

/// Case de sol naturel d'un seul tenant : chaque sommet porte la part de chaque sol, le
/// moteur les mélange au pixel. Les UV se déduisent de la position monde en plan.
#[derive(Debug, Clone, Default)]
pub struct GroundPatch {
    /// Position monde de l'origine locale.
    pub origin: [f32; 3],
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Teinte linéaire de l'herbe, puis éclaircissement de la roche ; au bord de route, part
    /// de bosselé de l'accotement.
    pub tints: Vec<[f32; 4]>,
    /// Terrain : culture, neige, roche, éboulis, de 0 à 1 ; frontière à 0,5, comme la
    /// physique. Bord de route si le premier est négatif : écart latéral à l'axe moins
    /// 40 m, demi-largeur, revêtement (0 enrobé, 1 gravier, 2 terre, 3 herbe) et largeur
    /// d'accotement gravillonné.
    pub weights: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// Portion du terrain couverte par une photographie aérienne géoréférencée.
#[derive(Debug, Clone)]
pub struct AerialTerrain {
    /// Emprise au sol : coin nord-ouest et étendue, en mètres.
    pub min: [f32; 2],
    pub size: [f32; 2],
    pub meshes: Vec<WorldMesh>,
    pub texture_size: [u32; 2],
    /// RGBA8 sRGB prêt pour le GPU.
    pub albedo: Vec<u8>,
}

/// Paysage lointain : peu de triangles, aspect porté par une texture unique.
/// Visuel uniquement ; à dessiner sans ombres projetées ni collisions.
#[derive(Debug, Clone)]
pub struct Backdrop {
    /// Secteurs découpés pour le culling. Courbure terrestre déjà appliquée.
    pub sectors: Vec<BackdropSector>,
    /// Dimensions des deux images ; `u` = azimut (raccordable), `v` = rayon (borné).
    pub texture_size: [u32; 2],
    /// RGBA8 sRGB : forêts, alpages, roche, neige.
    pub albedo: Vec<u8>,
    /// RGBA8 linéaire, espace tangent (convention glTF).
    pub normal: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct BackdropSector {
    pub origin: [f32; 3],
    pub mesh: MeshData,
}

impl Markers {
    pub(crate) const EMPTY: Self = {
        let m = Marker { pos: [0.0; 3], heading: 0.0 };
        Self { start: m, pit: m, start_line: [m; 2], finish_line: [m; 2] }
    };
}
