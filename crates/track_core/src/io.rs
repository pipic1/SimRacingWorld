use crate::{
    BiomeSettings, BuildingKind, ElevationProfile, FeatureKind, LatLon, LeafKind, MapFeature,
    Panorama, PlacedProp, RoofKind, SCHEMA_VERSION, SplinePoint, SurfaceType, TerrainGrid,
    TrackProject,
};
use serde::Deserialize;
use std::{fs, io, path::Path};

/// En-tête du format binaire : signature puis version (u32 petit-boutiste).
const MAGIC: &[u8; 4] = b"RLYB";

/// Disposition binaire `postcard` du schéma v1 (rétro-compatibilité lecture).
#[derive(Deserialize)]
struct TrackProjectV1 {
    #[allow(dead_code)]
    schema_version: u32,
    name: String,
    author: String,
    description: String,
    country: String,
    region: String,
    origin: LatLon,
    points: Vec<SplinePoint>,
    closed: bool,
    elevation: ElevationProfile,
    biome: BiomeSettings,
    props: Vec<PlacedProp>,
    features: Vec<MapFeatureV1>,
    terrain: Option<TerrainGrid>,
    panorama: Option<Panorama>,
    seed: u64,
    attributions: Vec<String>,
}

#[derive(Deserialize)]
struct MapFeatureV1 {
    osm_id: i64,
    kind: FeatureKindV1,
    geometry: Vec<LatLon>,
}

#[derive(Deserialize)]
enum FeatureKindV1 {
    Road { width: f32, surface: SurfaceType },
    Building { height: f32, roof: RoofKind },
    Hedge,
    Wall { height: f32 },
    Forest { leaf: LeafKind },
    Field,
    Meadow,
    Water,
    Stream { width: f32 },
    Tree,
}

impl From<TrackProjectV1> for TrackProject {
    fn from(v: TrackProjectV1) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            name: v.name,
            author: v.author,
            description: v.description,
            country: v.country,
            region: v.region,
            origin: v.origin,
            points: v.points,
            closed: v.closed,
            elevation: v.elevation,
            biome: v.biome,
            props: v.props,
            features: v
                .features
                .into_iter()
                .map(|f| MapFeature {
                    osm_id: f.osm_id,
                    kind: match f.kind {
                        FeatureKindV1::Road { width, surface } => {
                            FeatureKind::Road { width, surface }
                        }
                        FeatureKindV1::Building { height, roof } => FeatureKind::Building {
                            height,
                            roof,
                            kind: BuildingKind::default(),
                            wall_color: None,
                            roof_color: None,
                        },
                        FeatureKindV1::Hedge => FeatureKind::Hedge,
                        FeatureKindV1::Wall { height } => FeatureKind::Wall { height },
                        FeatureKindV1::Forest { leaf } => FeatureKind::Forest { leaf },
                        FeatureKindV1::Field => FeatureKind::Field,
                        FeatureKindV1::Meadow => FeatureKind::Meadow,
                        FeatureKindV1::Water => FeatureKind::Water,
                        FeatureKindV1::Stream { width } => FeatureKind::Stream { width },
                        FeatureKindV1::Tree => FeatureKind::Tree,
                    },
                    geometry: f.geometry,
                    name: None,
                })
                .collect(),
            terrain: v.terrain,
            panorama: v.panorama,
            imagery: None,
            seed: v.seed,
            attributions: v.attributions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectFormat {
    /// Lisible et versionnable.
    #[default]
    Json,
    /// Compact (postcard).
    Binary,
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error("accès au fichier : {0}")]
    Io(#[from] io::Error),
    #[error("JSON invalide : {0}")]
    Json(#[from] serde_json::Error),
    #[error("données binaires invalides : {0}")]
    Binary(#[from] postcard::Error),
    #[error("version de projet {found} non prise en charge (maximum {SCHEMA_VERSION})")]
    Version { found: u32 },
    #[error("contenu incohérent : {0}")]
    Corrupt(&'static str),
}

impl TrackProject {
    pub fn to_bytes(&self, format: ProjectFormat) -> Result<Vec<u8>, ProjectError> {
        Ok(match format {
            ProjectFormat::Json => serde_json::to_vec_pretty(self)?,
            ProjectFormat::Binary => {
                let mut out = MAGIC.to_vec();
                out.extend(SCHEMA_VERSION.to_le_bytes());
                out.extend(postcard::to_stdvec(self)?);
                out
            }
        })
    }

    /// Détecte le format à partir du contenu.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ProjectError> {
        let check = |found| {
            if found > SCHEMA_VERSION { Err(ProjectError::Version { found }) } else { Ok(()) }
        };
        let project: Self = if let Some(rest) = bytes.strip_prefix(MAGIC) {
            let (version, body) =
                rest.split_first_chunk::<4>().ok_or(ProjectError::Corrupt("en-tête tronqué"))?;
            let found = u32::from_le_bytes(*version);
            check(found)?;
            if found == 1 {
                postcard::from_bytes::<TrackProjectV1>(body)?.into()
            } else {
                postcard::from_bytes(body)?
            }
        } else {
            // La version est lue seule d'abord : un schéma futur donne une erreur claire.
            #[derive(serde::Deserialize)]
            struct Header {
                schema_version: u32,
            }
            check(serde_json::from_slice::<Header>(bytes)?.schema_version)?;
            serde_json::from_slice(bytes)?
        };
        if project.terrain.as_ref().is_some_and(|t| !t.is_consistent()) {
            return Err(ProjectError::Corrupt("grille de relief"));
        }
        if project.panorama.as_ref().is_some_and(|p| !p.is_consistent()) {
            return Err(ProjectError::Corrupt("panorama"));
        }
        if project.imagery.as_ref().is_some_and(|i| !i.is_consistent()) {
            return Err(ProjectError::Corrupt("imagerie aérienne"));
        }
        Ok(project)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, ProjectError> {
        Self::from_bytes(&fs::read(path)?)
    }

    /// Écriture atomique : un moteur qui surveille le fichier n'en lit jamais une moitié.
    pub fn save(&self, path: impl AsRef<Path>, format: ProjectFormat) -> Result<(), ProjectError> {
        let path = path.as_ref();
        let bytes = self.to_bytes(format)?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_project;

    #[test]
    fn both_formats_round_trip() {
        let p = demo_project();
        for f in [ProjectFormat::Json, ProjectFormat::Binary] {
            assert_eq!(TrackProject::from_bytes(&p.to_bytes(f).unwrap()).unwrap(), p, "{f:?}");
        }
    }

    #[test]
    fn save_replaces_existing_file_without_leftover() {
        let dir = std::env::temp_dir().join(format!("rallyproj-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.rallyproj");
        fs::write(&path, "ancien").unwrap();
        let p = demo_project();
        p.save(&path, ProjectFormat::Binary).unwrap();
        assert_eq!(TrackProject::load(&path).unwrap(), p);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        assert!(TrackProject::from_bytes(b"").is_err());
        assert!(TrackProject::from_bytes(b"RLYB\x01").is_err());
        assert!(matches!(
            TrackProject::from_bytes(br#"{"schema_version": 99, "nouveau": 1}"#),
            Err(ProjectError::Version { found: 99 })
        ));
        let mut p = demo_project();
        p.terrain.as_mut().unwrap().heights.pop();
        let bytes = p.to_bytes(ProjectFormat::Binary).unwrap();
        assert!(matches!(TrackProject::from_bytes(&bytes), Err(ProjectError::Corrupt(_))));
    }

    #[test]
    fn loads_legacy_v1_alpes_project() {
        let bytes = include_bytes!("../../../examples/alpes.rallyproj");
        let p = TrackProject::from_bytes(bytes).expect("alpes.rallyproj v1 lisible");
        assert!(p.points.len() >= 2);
        assert!(p.terrain.is_some());
        assert!(p.panorama.is_some());
        assert!(!p.features.is_empty());
        assert!(p.imagery.is_none());
    }

    #[test]
    fn round_trips_v2_with_imagery_and_urban_features() {
        let mut p = demo_project();
        p.imagery = Some(crate::AerialImagery {
            min: [-500.0, -500.0],
            size: [1000.0, 1000.0],
            dimensions: [64, 64],
            jpeg: vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10],
        });
        let o = p.origin;
        p.features.push(MapFeature {
            osm_id: 42,
            kind: FeatureKind::Building {
                height: 11.0,
                roof: RoofKind::Flat,
                kind: BuildingKind::Industrial,
                wall_color: Some([210, 200, 185]),
                roof_color: Some([90, 95, 100]),
            },
            geometry: vec![o, LatLon::new(o.lat + 0.001, o.lon), LatLon::new(o.lat, o.lon + 0.001)],
            name: None,
        });
        p.features.push(MapFeature {
            osm_id: 43,
            kind: FeatureKind::StreetLamp,
            geometry: vec![o],
            name: None,
        });
        for f in [ProjectFormat::Json, ProjectFormat::Binary] {
            let decoded = TrackProject::from_bytes(&p.to_bytes(f).unwrap()).unwrap();
            assert_eq!(decoded, p, "{f:?}");
        }
    }
}
