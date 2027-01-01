use crate::{AerialImagery, LatLon, Panorama, Projection, TerrainGrid};
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackProject {
    pub schema_version: u32,
    pub name: String,
    pub author: String,
    pub description: String,
    pub country: String,
    pub region: String,
    /// Origine du repère local. Fixée à la création : `terrain` en dépend.
    pub origin: LatLon,
    /// Points de contrôle, dans le sens de la course.
    pub points: Vec<SplinePoint>,
    /// Circuit fermé (`true`) ou spéciale A → B (`false`).
    pub closed: bool,
    pub elevation: ElevationProfile,
    pub biome: BiomeSettings,
    pub props: Vec<PlacedProp>,
    /// Instantané OSM embarqué : la génération ne dépend jamais du réseau.
    pub features: Vec<MapFeature>,
    /// Relief embarqué ; `None` = terrain plat.
    pub terrain: Option<TerrainGrid>,
    /// Sommets à l'horizon, au-delà de `terrain`.
    #[serde(default)]
    pub panorama: Option<Panorama>,
    /// Orthophoto aérienne drappée sur le terrain autour de la spéciale.
    #[serde(default)]
    pub imagery: Option<AerialImagery>,
    /// Graine de toute la génération procédurale.
    pub seed: u64,
    /// Mentions de source des données (ex. « © OpenStreetMap contributors »).
    pub attributions: Vec<String>,
}

impl TrackProject {
    pub fn new(name: impl Into<String>, origin: LatLon) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: name.into(),
            author: String::new(),
            description: String::new(),
            country: String::new(),
            region: String::new(),
            origin,
            points: Vec::new(),
            closed: false,
            elevation: ElevationProfile::default(),
            biome: BiomeSettings::default(),
            props: Vec::new(),
            features: Vec::new(),
            terrain: None,
            panorama: None,
            imagery: None,
            seed: 1,
            attributions: Vec::new(),
        }
    }

    pub fn projection(&self) -> Projection {
        Projection::new(self.origin)
    }

    pub fn terrain_height(&self, x: f32, z: f32) -> f32 {
        self.terrain.as_ref().map_or(0.0, |t| t.height(x, z))
    }
}

/// Point de contrôle. Les champs `None` héritent de [`BiomeSettings`].
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SplinePoint {
    pub pos: LatLon,
    pub width: Option<f32>,
    /// Revêtement à partir de ce point et jusqu'au suivant.
    pub surface: Option<SurfaceType>,
    /// Dévers forcé en degrés (positif = penché vers la droite) ; `None` = automatique.
    pub banking_deg: Option<f32>,
    /// Décalage vertical (remblai / déblai) en mètres.
    pub height_offset: f32,
}

impl SplinePoint {
    pub fn new(pos: LatLon) -> Self {
        Self { pos, ..Default::default() }
    }
}

/// Règles de construction du profil en long à partir du relief brut.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ElevationProfile {
    /// Demi-fenêtre de lissage du profil, en mètres.
    pub smoothing_m: f32,
    /// Pente maximale en pourcentage.
    pub max_grade_pct: f32,
    /// Dévers automatique maximal en virage, en degrés.
    pub max_banking_deg: f32,
}

impl Default for ElevationProfile {
    fn default() -> Self {
        Self { smoothing_m: 30.0, max_grade_pct: 16.0, max_banking_deg: 4.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SurfaceType {
    #[default]
    Asphalt,
    Gravel,
    Dirt,
    Grass,
}

impl SurfaceType {
    pub const ALL: [Self; 4] = [Self::Asphalt, Self::Gravel, Self::Dirt, Self::Grass];

    pub fn label(self) -> &'static str {
        match self {
            Self::Asphalt => "Asphalte",
            Self::Gravel => "Gravier",
            Self::Dirt => "Terre",
            Self::Grass => "Herbe",
        }
    }

    /// Coefficient d'adhérence de référence, partagé par le moteur et l'export.
    pub fn grip(self) -> f32 {
        match self {
            Self::Asphalt => 1.0,
            Self::Gravel => 0.68,
            Self::Dirt => 0.62,
            Self::Grass => 0.48,
        }
    }

    /// Résistance au roulement (fraction du poids).
    pub fn rolling_resistance(self) -> f32 {
        match self {
            Self::Asphalt => 0.013,
            Self::Gravel => 0.035,
            Self::Dirt => 0.045,
            Self::Grass => 0.08,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShoulderKind {
    None,
    Grass,
    Gravel,
    /// Accotement herbeux bordé d'un fossé d'évacuation d'eau.
    #[default]
    Ditch,
}

impl ShoulderKind {
    pub const ALL: [Self; 4] = [Self::None, Self::Grass, Self::Gravel, Self::Ditch];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Aucun",
            Self::Grass => "Herbe",
            Self::Gravel => "Gravier",
            Self::Ditch => "Fossé",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SunPreset {
    Morning,
    Noon,
    #[default]
    GoldenHour,
    Overcast,
    /// Ciel clair, soleil calculé d'après le lieu. Variante ajoutée en dernier : les fichiers
    /// plus anciens, qui rangent la variante par son rang, restent lisibles.
    Clock {
        /// Jour de l'année, compté depuis 0.
        day: u16,
        /// Heure légale, en minutes depuis minuit.
        minute: u16,
    },
}

impl SunPreset {
    /// Ambiances toutes faites ; l'heure réelle se règle à part.
    pub const ALL: [Self; 4] = [Self::Morning, Self::Noon, Self::GoldenHour, Self::Overcast];

    pub fn label(self) -> &'static str {
        match self {
            Self::Morning => "Matin",
            Self::Noon => "Midi",
            Self::GoldenHour => "Golden hour",
            Self::Overcast => "Couvert",
            Self::Clock { .. } => "Heure réelle",
        }
    }

    /// `(azimut depuis le nord, sens horaire ; hauteur)` en degrés ; négative la nuit.
    /// `place` ne sert qu'à l'heure réelle.
    pub fn sun_angles_deg(self, place: crate::LatLon) -> (f32, f32) {
        match self {
            Self::Morning => (95.0, 22.0),
            Self::Noon => (180.0, 62.0),
            Self::GoldenHour => (278.0, 11.0),
            Self::Overcast => (200.0, 48.0),
            Self::Clock { day, minute } => crate::sun::sun_angles_deg(place, day, minute),
        }
    }
}

/// Réglages de génération. Les densités sont comprises entre 0 et 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BiomeSettings {
    pub road_width: f32,
    pub road_surface: SurfaceType,
    /// Usure du revêtement (fissures, rustines), 0 à 1.
    pub road_wear: f32,
    pub shoulder: ShoulderKind,
    pub shoulder_width: f32,
    pub forest_density: f32,
    /// 0 = conifères uniquement, 1 = feuillus uniquement.
    pub broadleaf_ratio: f32,
    /// Buissons et hautes herbes.
    pub undergrowth_density: f32,
    /// Part du bord de route garnie de haies (en plus des haies OSM).
    pub hedge_density: f32,
    /// Part du bord de route garnie de murets en pierre sèche.
    pub wall_density: f32,
    /// Glissières à l'extérieur des virages exposés.
    pub guardrails: bool,
    /// 0 = herbe verte, 1 = herbe sèche.
    pub dryness: f32,
    pub sun: SunPreset,
    /// Altitude des neiges en mètres ; les pentes raides restent rocheuses.
    #[serde(default = "default_snow_line")]
    pub snow_line: f32,
    /// Brouillard, 0 (air clair) à 1 (visibilité d'environ 150 m).
    pub fog: f32,
}

fn default_snow_line() -> f32 {
    2800.0
}

impl Default for BiomeSettings {
    fn default() -> Self {
        Self {
            road_width: 5.5,
            road_surface: SurfaceType::Asphalt,
            road_wear: 0.4,
            shoulder: ShoulderKind::Ditch,
            shoulder_width: 1.2,
            forest_density: 0.55,
            broadleaf_ratio: 0.45,
            undergrowth_density: 0.4,
            hedge_density: 0.2,
            wall_density: 0.2,
            guardrails: true,
            dryness: 0.25,
            sun: SunPreset::GoldenHour,
            snow_line: default_snow_line(),
            fog: 0.15,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PropKind {
    HayBale,
    TireStack,
    RoadSign,
    StartArch,
    Tree,
    Rock,
}

impl PropKind {
    pub const ALL: [Self; 6] =
        [Self::HayBale, Self::TireStack, Self::RoadSign, Self::StartArch, Self::Tree, Self::Rock];

    pub fn label(self) -> &'static str {
        match self {
            Self::HayBale => "Botte de paille",
            Self::TireStack => "Pile de pneus",
            Self::RoadSign => "Panneau",
            Self::StartArch => "Arche",
            Self::Tree => "Arbre",
            Self::Rock => "Rocher",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlacedProp {
    pub kind: PropKind,
    pub pos: LatLon,
    /// Cap depuis le nord, sens horaire.
    pub yaw_deg: f32,
    pub scale: f32,
}

/// Élément cartographique réduit à ce dont la génération a besoin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapFeature {
    pub osm_id: i64,
    pub kind: FeatureKind,
    /// Polyligne, ou anneau extérieur sans répétition du premier point si
    /// [`FeatureKind::is_area`]. Un arbre isolé a un seul point.
    pub geometry: Vec<LatLon>,
    /// Nom OSM éventuel (village/hameau `place=*`, zone résidentielle…).
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FeatureKind {
    Road {
        width: f32,
        surface: SurfaceType,
    },
    Building {
        height: f32,
        roof: RoofKind,
        #[serde(default)]
        kind: BuildingKind,
        /// Couleur sRGB de façade (`building:colour`), si renseignée dans OSM.
        #[serde(default)]
        wall_color: Option<[u8; 3]>,
        /// Couleur sRGB de toiture (`roof:colour` / matériau), si renseignée dans OSM.
        #[serde(default)]
        roof_color: Option<[u8; 3]>,
    },
    Hedge,
    Wall {
        height: f32,
    },
    Forest {
        leaf: LeafKind,
    },
    Field,
    Meadow,
    Water,
    Stream {
        width: f32,
    },
    Tree,
    /// Aire de stationnement (`amenity=parking`).
    Parking,
    /// Zone bâtie / résidentielle / commerciale (`landuse=residential|...`).
    Residential,
    /// Clôture légère ou grillage (`barrier=fence`).
    Fence {
        height: f32,
    },
    /// Voie ferrée ou tramway (`railway=rail|light_rail|tram`).
    Railway,
    StreetLamp,
    TrafficSignal,
    StopSign,
    BusStop,
    Crossing,
    UtilityPole,
    /// Localité nommée (`place=village|hamlet|town|suburb|city`).
    Place,
}

impl FeatureKind {
    pub fn is_area(self) -> bool {
        matches!(
            self,
            Self::Building { .. }
                | Self::Forest { .. }
                | Self::Field
                | Self::Meadow
                | Self::Water
                | Self::Parking
                | Self::Residential
        )
    }

    pub fn min_points(self) -> usize {
        match self {
            Self::Tree
            | Self::StreetLamp
            | Self::TrafficSignal
            | Self::StopSign
            | Self::BusStop
            | Self::Crossing
            | Self::UtilityPole
            | Self::Place => 1,
            k if k.is_area() => 3,
            _ => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BuildingKind {
    #[default]
    House,
    Apartments,
    Commercial,
    Industrial,
    Church,
    Garage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RoofKind {
    Flat,
    #[default]
    Gabled,
    Hipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LeafKind {
    Broadleaved,
    Needleleaved,
    #[default]
    Mixed,
}
