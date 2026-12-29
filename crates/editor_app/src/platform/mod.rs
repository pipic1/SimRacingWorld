//! Ce qui dépend du système : dossiers, lancement du moteur, sélecteurs de fichiers.

#[cfg(target_os = "android")]
mod android;
#[cfg(not(target_os = "android"))]
mod desktop;

#[cfg(target_os = "android")]
pub use android::*;
#[cfg(not(target_os = "android"))]
pub use desktop::*;

use std::path::PathBuf;

/// Suite à donner à un chemin choisi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Open,
    Save,
    ExportFolder,
}

pub fn projects_dir() -> PathBuf {
    data_dir().join("projets")
}

pub fn exports_dir() -> PathBuf {
    data_dir().join("exports")
}

/// Projet surveillé par le moteur.
pub fn session_path() -> PathBuf {
    data_dir().join("session.rallyproj")
}
