//! Exports d'un monde généré vers glTF 2.0 et Assetto Corsa.

pub mod assetto;
mod common;
mod fbx;
pub mod gltf;
mod overview;
#[cfg(test)]
mod test_world;

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct ExportOptions {
    /// Côté des textures en pixels (puissance de deux, 16 à 2048).
    pub texture_size: u32,
    pub include_vegetation: bool,
    /// Plafond d'instances ; les plus éloignées de la route sont écartées.
    pub max_instances: Option<usize>,
    /// Niveau de détail des modèles répétés près de la route (0 = le plus fin). Loin de
    /// celle-ci, le plus grossier est toujours utilisé.
    pub lod: usize,
    /// Montagnes à l'horizon, si le monde en contient.
    pub include_backdrop: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            texture_size: 1024,
            include_vegetation: true,
            max_instances: Some(40_000),
            lod: 1,
            include_backdrop: true,
        }
    }
}

/// Bilan d'un export réussi.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExportReport {
    /// Fichiers écrits, le principal en premier.
    pub files: Vec<PathBuf>,
    pub bytes: u64,
    pub meshes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub instances: usize,
    /// Limites à signaler à l'utilisateur.
    pub warnings: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("écriture de {path} : {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("encodage d'image : {0}")]
    Image(#[from] image::ImageError),
    #[error("encodage JSON : {0}")]
    Json(#[from] serde_json::Error),
    #[error("taille de texture invalide : {0} (puissance de deux de 16 à 2048 attendue)")]
    TextureSize(u32),
    #[error("maillage « {0} » incohérent")]
    InvalidMesh(String),
    #[error("export trop volumineux (limite de 4 Gio dépassée)")]
    TooLarge,
}
