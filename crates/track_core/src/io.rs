use crate::{SCHEMA_VERSION, TrackProject};
use std::{fs, io, path::Path};

/// En-tête du format binaire : signature puis version (u32 petit-boutiste).
const MAGIC: &[u8; 4] = b"RLYB";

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
            check(u32::from_le_bytes(*version))?;
            postcard::from_bytes(body)?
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
}
