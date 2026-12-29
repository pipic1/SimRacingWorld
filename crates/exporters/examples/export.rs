//! Exporte un projet (ou la démo) en glTF et pour Assetto Corsa :
//! `cargo run --release -p exporters --example export -- <dossier> [projet.rallyproj]`

use exporters::{ExportOptions, assetto, gltf};
use std::{error::Error, path::PathBuf, time::Instant};
use track_core::{TrackProject, demo_project};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let dir = args.next().ok_or("usage : export <dossier> [projet.rallyproj]")?;
    let project = args.next().map_or_else(|| Ok(demo_project()), TrackProject::load)?;
    let opts = ExportOptions::default();

    let t = Instant::now();
    let world = world_gen::generate(&project)?;
    println!("monde : {:.1?}", t.elapsed());
    let t = Instant::now();
    let glb = gltf::export_project_glb(&project, &world, &opts, &dir.join("speciale.glb"))?;
    println!("glTF : {:.1?}\n{glb:#?}", t.elapsed());
    let t = Instant::now();
    let ac = assetto::export(&project, &world, &opts, &dir)?;
    println!("Assetto Corsa : {:.1?}\n{ac:#?}", t.elapsed());
    Ok(())
}
