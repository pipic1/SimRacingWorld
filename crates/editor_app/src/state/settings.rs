use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BaseMap {
    Osm,
    Satellite,
    #[default]
    Relief,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrackColor {
    #[default]
    Surface,
    Slope,
}

/// Préférences conservées d'une session à l'autre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dark: bool,
    pub base_map: BaseMap,
    pub track_color: TrackColor,
    /// Les points ajoutés sont reliés en suivant les routes.
    pub follow_roads: bool,
    /// Adapte automatiquement la largeur de la chaussée à la photo satellite après téléchargement.
    pub match_width_from_satellite: bool,
    /// Réécrit la session du moteur après chaque modification.
    pub live_sync: bool,
    pub show_profile: bool,
    pub binary: bool,
    pub recent: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark: true,
            base_map: BaseMap::default(),
            track_color: TrackColor::default(),
            follow_roads: false,
            match_width_from_satellite: false,
            live_sync: true,
            show_profile: true,
            binary: false,
            recent: Vec::new(),
        }
    }
}

impl Settings {
    pub fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(8);
    }
}

/// Session en cours, restaurée au démarrage suivant.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub settings: Settings,
    /// Fichier du projet restauré, s'il en avait un.
    pub path: Option<PathBuf>,
    pub dirty: bool,
}
