//! Capture d'image sans interaction, pour vérifier le rendu et pour l'intégration
//! continue.

use crate::camera::{CameraRig, GameCamera};
use crate::dust::Dust;
use crate::input::TouchUi;
use crate::menu::{Focus, Page, Paused, Photo};
use crate::scene::Settling;
use crate::stage::{Frozen, Stage, Tick};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Capturing, Screenshot, ScreenshotCaptured};
use std::path::PathBuf;

#[derive(Debug, Clone, Resource)]
pub struct Shot {
    pub path: PathBuf,
    /// Position de départ le long du tracé ; `None` = ligne de départ.
    pub at: Option<f32>,
    /// Durée de pilotage automatique simulée avant l'image.
    pub time: f32,
    /// Azimut de visée imposé, en degrés depuis le nord.
    pub yaw: Option<f32>,
    /// Page de menu à ouvrir.
    pub menu: Option<Page>,
    pub touch: bool,
    /// Instant de la tournée de survols d'avant-course à montrer (s), au lieu de la voiture.
    pub flyover: Option<f32>,
}

/// Images rendues avant la capture : textures envoyées, ombres et végétation stables, et décor
/// filmé dans les cinq directions pour les reflets.
const WARMUP: u32 = 7;

pub struct ShotPlugin {
    pub shot: Shot,
}

impl Plugin for ShotPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.shot.clone())
            .insert_resource(Frozen(true))
            .add_systems(Update, (prepare.in_set(Tick::Drive), capture.after(Tick::Show)));
    }
}

/// Simule d'un trait : sur un rendu logiciel, chaque image coûte plusieurs secondes.
#[allow(clippy::too_many_arguments)]
fn prepare(
    shot: Res<Shot>,
    mut done: Local<bool>,
    mut stage: ResMut<Stage>,
    mut rig: ResMut<CameraRig>,
    mut dust: ResMut<Dust>,
    mut touch: ResMut<TouchUi>,
    (mut paused, mut focus): (ResMut<Paused>, ResMut<Focus>),
    (mut photo, camera): (ResMut<Photo>, Single<&mut Transform, With<GameCamera>>),
) {
    if std::mem::replace(&mut *done, true) {
        return;
    }
    if let Some(at) = shot.at {
        stage.place(at);
    }
    rig.aim = shot.yaw.map(f32::to_radians);
    let dt = 1.0 / 60.0;
    // Une demi-seconde au minimum : la suspension prend son assiette.
    for i in 0..((shot.time * 60.0) as usize).max(30) {
        let controls = if (i as f32) < shot.time * 60.0 {
            stage.autopilot(dt)
        } else {
            crate::vehicle::Controls { handbrake: true, ..default() }
        };
        stage.advance(dt, controls);
        rig.update(dt, &stage);
        dust.update(dt, &stage.car);
    }
    touch.force = shot.touch;
    if let Some(page) = shot.menu {
        paused.0 = true;
        focus.open(page);
        if page == Page::Photo {
            let mut camera = camera.into_inner();
            *camera = rig.transform();
            photo.open(&camera);
        }
    }
}

fn capture(
    mut commands: Commands,
    shot: Res<Shot>,
    stage: Option<Res<Stage>>,
    settling: Res<Settling>,
    capturing: Query<(), With<Capturing>>,
    mut frames: Local<u32>,
) {
    if stage.is_none() || settling.0 || !capturing.is_empty() {
        return;
    }
    *frames += 1;
    if *frames != WARMUP {
        return;
    }
    let path = shot.path.clone();
    commands.spawn(Screenshot::primary_window()).observe(
        move |captured: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
            let saved = captured
                .image
                .clone()
                .try_into_dynamic()
                .map_err(|e| e.to_string())
                .and_then(|image| image.to_rgb8().save(&path).map_err(|e| e.to_string()));
            exit.write(match saved {
                Ok(()) => {
                    info!("image enregistrée : {}", path.display());
                    AppExit::Success
                }
                Err(e) => {
                    error!("image non enregistrée : {e}");
                    AppExit::error()
                }
            });
        },
    );
}
