//! Moteur de jeu : charge un `.rallyproj`, génère le monde et le fait conduire.

mod assets;
mod audio;
mod autopilot;
mod camera;
mod car;
mod collision;
mod dust;
mod foliage;
mod ghost;
mod ground;
mod hud;
mod input;
mod loading;
mod marks;
mod menu;
mod pacenotes;
mod race;
mod scene;
mod shape;
mod shot;
mod sky;
mod stage;
mod vehicle;

pub use camera::CameraKind;
pub use shot::Shot;

use bevy::prelude::*;
use bevy::window::{ExitCondition, PresentMode, WindowMode};
use bevy::winit::WinitSettings;
use std::path::PathBuf;

/// Finesse du rendu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Resource, clap::ValueEnum)]
pub enum Quality {
    /// Mobiles et rendu logiciel : ni relief des textures, ni anticrénelage.
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// `None` : spéciale de démonstration.
    pub project: Option<PathBuf>,
    /// Recharge le projet à chaque modification du fichier.
    pub watch: bool,
    pub autopilot: bool,
    pub quality: Quality,
    pub camera: CameraKind,
    /// Rend une image puis quitte.
    pub shot: Option<Shot>,
}

/// Lance le moteur et rend la main à la fermeture de la fenêtre.
pub fn run(options: Options) -> AppExit {
    let mobile = cfg!(target_os = "android");
    let shooting = options.shot.is_some();
    let window = Window {
        title: "SimRacingWorld".into(),
        name: Some("simracingworld".into()),
        resolution: (1280, 720).into(),
        present_mode: if shooting { PresentMode::AutoNoVsync } else { PresentMode::AutoVsync },
        mode: if mobile {
            WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
        } else {
            WindowMode::Windowed
        },
        ..default()
    };

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(window),
                exit_condition: ExitCondition::OnPrimaryClosed,
                ..default()
            })
            .set(bevy::render::RenderPlugin {
                synchronous_pipeline_compilation: shooting,
                ..default()
            }),
    )
    .insert_resource(if mobile { WinitSettings::mobile() } else { WinitSettings::continuous() })
    .insert_resource(options.quality)
    .insert_resource(ClearColor(Color::srgb(0.05, 0.06, 0.07)))
    .insert_resource(GlobalAmbientLight::NONE)
    .add_plugins((
        loading::LoadingPlugin { project: options.project, watch: options.watch },
        foliage::FoliagePlugin,
        ground::GroundPlugin,
        scene::ScenePlugin,
        stage::StagePlugin { autopilot: options.autopilot },
        camera::CameraPlugin { kind: options.camera },
        input::InputPlugin,
        car::CarPlugin,
        dust::DustPlugin,
        marks::MarksPlugin,
        ghost::GhostPlugin,
        audio::AudioPlugin { enabled: !shooting },
        menu::MenuPlugin,
        hud::HudPlugin,
    ));
    if let Some(shot) = options.shot {
        app.add_plugins(shot::ShotPlugin { shot });
    }
    app.run()
}

/// Entrée Android : pas de ligne de commande, le projet de session est partagé avec
/// l'éditeur dans le dossier interne de l'application.
#[cfg(target_os = "android")]
#[bevy_main]
fn main() {
    let project = bevy::android::ANDROID_APP
        .get()
        .and_then(|app| app.internal_data_path())
        .map(|dir| dir.join("session.rallyproj"));
    run(Options {
        project,
        watch: true,
        autopilot: false,
        quality: Quality::Low,
        camera: CameraKind::Chase,
        shot: None,
    });
}
