use bevy::app::AppExit;
use clap::Parser;
use game_engine::{CameraKind, Options, Quality, Shot, run};
use std::path::PathBuf;
use std::process::ExitCode;

/// Conduit une spéciale de rallye en 3D.
#[derive(Parser)]
#[command(name = "game_engine", version)]
struct Args {
    /// Fichier .rallyproj ; sans lui, la spéciale de démonstration est chargée.
    #[arg(long)]
    project: Option<PathBuf>,
    /// Recharge le projet dès que le fichier change.
    #[arg(long, requires = "project")]
    watch: bool,
    /// La voiture suit la route toute seule.
    #[arg(long)]
    autopilot: bool,
    #[arg(long, value_enum, default_value = "high")]
    quality: Quality,
    #[arg(long, value_enum, default_value = "chase")]
    camera: CameraKind,
    /// Enregistre une image PNG puis quitte.
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Distance de la voiture depuis le début du tracé, en mètres.
    #[arg(long, requires = "screenshot")]
    at: Option<f32>,
    /// Secondes de pilotage automatique simulées avant l'image.
    #[arg(long, requires = "screenshot", default_value_t = 0.0)]
    time: f32,
    /// Azimut de visée de la caméra en degrés depuis le nord ; sinon, dans l'axe de la voiture.
    #[arg(long, requires = "screenshot", allow_negative_numbers = true)]
    yaw: Option<f32>,
}

fn main() -> ExitCode {
    let args = Args::parse();
    // Hors surveillance, un projet illisible est une erreur franche ; avec --watch,
    // le moteur affiche le problème et attend un fichier valide.
    if let (Some(path), false) = (&args.project, args.watch)
        && let Err(e) = track_core::TrackProject::load(path)
    {
        eprintln!("{} : {e}", path.display());
        return ExitCode::FAILURE;
    }
    let exit = run(Options {
        project: args.project,
        watch: args.watch,
        autopilot: args.autopilot,
        quality: args.quality,
        camera: args.camera,
        shot: args.screenshot.map(|path| Shot {
            path,
            at: args.at,
            time: args.time,
            yaw: args.yaw,
        }),
    });
    match exit {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}
