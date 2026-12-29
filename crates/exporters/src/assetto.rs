use crate::{ExportError, ExportOptions, ExportReport};
use std::path::Path;
use track_core::TrackProject;
use world_gen::World;

/// Crée `<dir>/<slug>/` ; le FBX produit doit ensuite passer par ksEditor.
pub fn export(
    project: &TrackProject,
    world: &World,
    opts: &ExportOptions,
    dir: &Path,
) -> Result<ExportReport, ExportError> {
    let _ = (project, world, opts, dir);
    todo!("en cours")
}
