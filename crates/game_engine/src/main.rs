use bevy::app::AppExit;
use clap::Parser;
use game_engine::{CameraKind, HudLevel, Options, Page, Quality, Shot, Spot, run};
use std::path::PathBuf;
use std::process::ExitCode;
use track_core::SunPreset;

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
    /// Date et heure légale sur place, par exemple « 21/06 22:30 » ; remplace la lumière du projet.
    #[arg(long, value_parser = clock)]
    clock: Option<SunPreset>,
    /// La voiture suit la route toute seule.
    #[arg(long)]
    autopilot: bool,
    /// Finesse du rendu ; par défaut, celle choisie dans le menu.
    #[arg(long, value_enum)]
    quality: Option<Quality>,
    #[arg(long, value_enum, default_value = "chase")]
    camera: CameraKind,
    /// Affichage à l'écran ; par défaut, celui choisi dans le menu.
    #[arg(long, value_enum)]
    hud: Option<HudLevel>,
    /// Rendu des couleurs AgX ; sinon, celui choisi dans le menu.
    #[arg(long)]
    agx: bool,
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
    /// Page de menu ouverte sur l'image.
    #[arg(long, requires = "screenshot", value_enum)]
    menu: Option<Page>,
    /// Montre les commandes tactiles sur l'image.
    #[arg(long, requires = "screenshot")]
    touch: bool,
    /// Montre les survols d'avant-course à cet instant de leur tournée, en secondes.
    #[arg(long, requires = "screenshot")]
    flyover: Option<f32>,
    /// Relève entités, dessins et triangles vus par la caméra et par le soleil.
    #[arg(long, requires = "screenshot")]
    audit: bool,
    /// Autre point de vue à enregistrer ensuite sans recharger : ABSCISSE,SECONDES[,AZIMUT].
    /// Répétable ; les images prennent le nom de la première suivi de _1, _2…
    #[arg(long, requires = "screenshot", allow_hyphen_values = true)]
    also: Vec<Spot>,
    /// Taille de la fenêtre, par exemple 2340x1080.
    #[arg(long, value_parser = size)]
    size: Option<(u32, u32)>,
}

fn clock(text: &str) -> Result<SunPreset, String> {
    let pair = |t: &str, by: char| {
        t.split_once(by).and_then(|(a, b)| Some((a.parse::<u16>().ok()?, b.parse::<u16>().ok()?)))
    };
    text.trim()
        .split_once(' ')
        .and_then(|(date, time)| Some((pair(date, '/')?, pair(time.trim(), ':')?)))
        .filter(|((d, m), (h, min))| {
            (1..=31).contains(d) && (1..=12).contains(m) && *h < 24 && *min < 60
        })
        .map(|((d, m), (h, min))| SunPreset::Clock {
            day: track_core::sun::day_of(m, d),
            minute: h * 60 + min,
        })
        .ok_or_else(|| "attendu : JJ/MM HH:MM".into())
}

fn size(text: &str) -> Result<(u32, u32), String> {
    text.split_once('x')
        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
        .filter(|(w, h)| (320..=7680).contains(w) && (240..=4320).contains(h))
        .ok_or_else(|| "attendu : LARGEURxHAUTEUR".into())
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
        clock: args.clock,
        watch: args.watch,
        autopilot: args.autopilot,
        quality: args.quality,
        camera: args.camera,
        hud: args.hud,
        agx: args.agx,
        shot: args.screenshot.map(|path| Shot {
            path,
            at: args.at,
            time: args.time,
            yaw: args.yaw,
            menu: args.menu,
            touch: args.touch,
            flyover: args.flyover,
            audit: args.audit,
            also: args.also,
        }),
        size: args.size,
    });
    match exit {
        AppExit::Success => ExitCode::SUCCESS,
        AppExit::Error(code) => ExitCode::from(code.get()),
    }
}
