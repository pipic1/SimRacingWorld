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
    ImportGpx,
    Save,
    ExportFolder,
}

pub fn projects_dir() -> PathBuf {
    data_dir().join("projets")
}

pub fn exports_dir() -> PathBuf {
    data_dir().join("exports")
}

/// Projet d'exemple livré à côté de l'exécutable, dans le dossier interne (Android),
/// ou présent dans le dépôt en développement.
pub fn example(name: &str) -> Option<PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("examples")));
    let bundled = Some(data_dir().join("examples"));
    let sources = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let sources = cfg!(debug_assertions).then(|| PathBuf::from(sources));
    beside
        .into_iter()
        .chain(bundled)
        .chain(sources)
        .map(|d| d.join(name).with_extension("rallyproj"))
        .find(|p| p.is_file())
}

/// Projet surveillé par le moteur.
pub fn session_path() -> PathBuf {
    data_dir().join("session.rallyproj")
}
