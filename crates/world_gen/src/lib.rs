//! Génération procédurale : transforme un [`TrackProject`] en monde 3D indépendant
//! du moteur de rendu. Déterministe : même projet, même résultat.
//!
//! Repère : voir `track_core` (x = est, y = haut, z = sud, mètres). Les triangles
//! sont orientés dans le sens antihoraire vus de l'extérieur (glTF, Bevy).

pub mod textures;
mod types;

pub use types::*;

use track_core::{Centerline, TrackProject};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenError {
    /// Tracé trop court ou dégénéré (voir `track_core::validate`).
    InvalidTrack,
}

impl std::fmt::Display for GenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("tracé invalide : pas assez de points distincts")
    }
}

impl std::error::Error for GenError {}

/// Génère le monde complet (coûteux : à appeler hors du thread d'interface).
pub fn generate(project: &TrackProject) -> Result<World, GenError> {
    let line = Centerline::build(project).ok_or(GenError::InvalidTrack)?;
    let _ = line;
    todo!("implémenté par le lot world_gen")
}
