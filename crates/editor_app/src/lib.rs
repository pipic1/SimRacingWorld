//! Éditeur de spéciales : `state` porte le document et les tâches, `ui` l'affiche.

mod platform;
mod state;
mod ui;

use eframe::egui;
use std::path::PathBuf;

struct Launch {
    open: Option<PathBuf>,
    touch: bool,
    size: [f32; 2],
}

fn start(options: eframe::NativeOptions, launch: Launch) -> eframe::Result {
    eframe::run_native(
        "SimRacingWorld",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(&cc.egui_ctx, launch.open, launch.touch)))),
    )
}

fn options(size: [f32; 2]) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("SimRacingWorld")
            .with_app_id("simracingworld")
            .with_inner_size(size)
            .with_min_inner_size([340.0, 480.0]),
        ..Default::default()
    }
}

/// `editor_app [projet.rallyproj] [--tactile]`
#[cfg(not(target_os = "android"))]
pub fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let mut launch = Launch { open: None, touch: false, size: [1440.0, 900.0] };
    for arg in std::env::args_os().skip(1) {
        if arg == "--tactile" {
            // Mise en page du téléphone, pour les essais sur ordinateur.
            launch.touch = true;
            launch.size = [400.0, 800.0];
        } else {
            launch.open = Some(arg.into());
        }
    }
    if let Err(e) = start(options(launch.size), launch) {
        log::error!("affichage : {e}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    platform::init(app.clone());
    let mut options = options([400.0, 800.0]);
    options.android_app = Some(app);
    let launch = Launch { open: None, touch: true, size: [400.0, 800.0] };
    if let Err(e) = start(options, launch) {
        // La sortie standard est redirigée vers logcat.
        eprintln!("affichage : {e}");
    }
}
