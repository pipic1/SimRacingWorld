use crate::{ExportError, ExportOptions, ExportReport};
use std::path::Path;
use world_gen::World;

pub fn export_glb(
    world: &World,
    project_name: &str,
    opts: &ExportOptions,
    path: &Path,
) -> Result<ExportReport, ExportError> {
    let _ = (world, project_name, opts, path);
    todo!("en cours")
}
