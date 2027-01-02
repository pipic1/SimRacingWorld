//! Moteur de jeu : charge un `.rallyproj`, génère le monde et le fait conduire.

mod assets;
mod audio;
mod autopilot;
mod bodywork;
mod bounce;
mod camera;
mod car;
mod clouds;
mod cockpit;
mod collision;
mod condition;
mod crown;
mod display;
mod dust;
mod exposure;
mod foliage;
mod ghost;
mod gloss;
mod ground;
mod guide;
mod hud;
mod input;
mod intro;
mod leaf;
mod livery;
mod loading;
mod marks;
mod menu;
mod openness;
mod pacenotes;
mod race;
mod rock;
mod scene;
mod settings;
mod shadow;
mod shape;
mod shot;
mod sky;
mod splits;
mod stage;
mod telemetry;
mod town_sign;
mod umbra;
mod vegetation;
mod vehicle;
mod village;
mod water;

mod debris;
mod dents;
mod film;
mod flyover;
mod mud;
mod tape;
mod tarmac;

pub use camera::CameraKind;
pub use menu::Page;
pub use settings::HudLevel;
pub use shot::Shot;

use bevy::prelude::*;
use bevy::window::{ExitCondition, PresentMode, WindowMode};
use bevy::winit::WinitSettings;
use std::path::PathBuf;
use track_core::SunPreset;

/// Finesse du rendu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Resource, clap::ValueEnum)]
pub enum Quality {
    /// Mobiles et rendu logiciel : ni relief des textures, ni anticrénelage.
    Low,
    Medium,
    High,
    /// Cartes graphiques puissantes : ombres et détails portés plus loin.
    Ultra,
}

#[derive(Debug, Clone)]
pub struct Options {
    /// `None` : spéciale de démonstration.
    pub project: Option<PathBuf>,
    /// Heure réelle imposée, à la place de la lumière du projet.
    pub clock: Option<SunPreset>,
    /// Recharge le projet à chaque modification du fichier.
    pub watch: bool,
    pub autopilot: bool,
    /// `None` : celle des réglages du joueur.
    pub quality: Option<Quality>,
    pub camera: CameraKind,
    /// `None` : celui des réglages du joueur.
    pub hud: Option<HudLevel>,
    /// Rendu des couleurs AgX au lieu du réglage du joueur.
    pub agx: bool,
    /// Rend une image puis quitte.
    pub shot: Option<Shot>,
    /// Taille de la fenêtre.
    pub size: Option<(u32, u32)>,
}

/// Lance le moteur et rend la main à la fermeture de la fenêtre.
pub fn run(options: Options) -> AppExit {
    let mobile = cfg!(target_os = "android");
    let shooting = options.shot.is_some();
    let hold = options.shot.as_ref().and_then(|s| s.flyover);
    // Une capture ne dépend pas des préférences de la machine.
    let saved = if shooting { None } else { settings::Settings::load() };
    let mut settings = saved.unwrap_or_default();
    settings.quality = options.quality.unwrap_or(settings.quality);
    settings.hud = options.hud.unwrap_or(settings.hud);
    settings.aces &= !options.agx;
    // Une taille demandée à la main l'emporte sur le plein écran.
    settings.fullscreen &= options.size.is_none();
    let low = settings.quality == Quality::Low;
    let (mode, present) = display::wanted(&settings);
    let window = Window {
        title: "SimRacingWorld".into(),
        name: Some("simracingworld".into()),
        resolution: options.size.unwrap_or((1280, 720)).into(),
        present_mode: if shooting { PresentMode::AutoNoVsync } else { present },
        mode: if mobile {
            WindowMode::BorderlessFullscreen(MonitorSelection::Primary)
        } else {
            mode
        },
        ..default()
    };

    let root = vegetation::assets_root();
    let assets = AssetPlugin {
        file_path: root
            .as_deref()
            .map_or_else(|| "assets".into(), |r| r.to_string_lossy().into_owned()),
        ..default()
    };
    let (out, plants) = std::sync::mpsc::channel();

    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(assets)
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
    .insert_resource(settings.quality)
    .insert_resource(settings)
    .insert_resource(ClearColor(Color::srgb(0.05, 0.06, 0.07)))
    .insert_resource(GlobalAmbientLight::NONE)
    .add_plugins((
        loading::LoadingPlugin {
            project: options.project,
            watch: options.watch,
            clock: options.clock,
            plants: std::sync::Mutex::new(Some(plants)),
        },
        // Matières et effets : Bevy limite la longueur d'une liste d'extensions.
        (
            foliage::FoliagePlugin,
            leaf::LeafPlugin,
            vegetation::VegetationPlugin { root, out },
            ground::GroundPlugin,
            rock::RockPlugin,
            tarmac::TarmacPlugin,
            tape::TapePlugin,
            water::WaterPlugin,
            mud::MudPlugin,
            gloss::GlossPlugin,
            clouds::CloudsPlugin,
            dents::DentsPlugin,
        ),
        (dust::DustPlugin, debris::DebrisPlugin, film::FilmPlugin, exposure::ExposurePlugin),
        (shadow::ShadowPlugin, village::VillagePlugin),
        scene::ScenePlugin,
        stage::StagePlugin { autopilot: options.autopilot },
        camera::CameraPlugin { kind: options.camera },
        input::InputPlugin,
        (car::CarPlugin, cockpit::CockpitPlugin),
        (marks::MarksPlugin, guide::GuidePlugin),
        ghost::GhostPlugin,
        audio::AudioPlugin { enabled: !shooting },
        intro::IntroPlugin { enabled: !shooting || hold.is_some(), hold },
        menu::MenuPlugin,
        hud::HudPlugin,
    ));
    if (mobile || low)
        && let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp)
    {
        // Bevy agrandit un tampon de maillages en le recopiant : à 512 Mo, sa taille d'origine,
        // l'ancien et le nouveau ne tiennent pas ensemble sur un téléphone.
        let mut slabs = bevy::render::mesh::allocator::MeshAllocatorSettings::default();
        (slabs.max_slab_size, slabs.large_threshold) = (48 << 20, 24 << 20);
        render.insert_resource(slabs);
    }
    if !mobile && !shooting {
        app.add_plugins(display::DisplayPlugin);
    }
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
        clock: None,
        watch: true,
        autopilot: false,
        quality: None,
        camera: CameraKind::Chase,
        hud: None,
        agx: false,
        shot: None,
        size: None,
    });
}
