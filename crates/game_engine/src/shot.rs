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
    /// Relève ce que coûte la scène, voir `audit.rs`.
    pub audit: bool,
    /// Autres points de vue, enregistrés à la suite sans recharger le monde.
    pub also: Vec<Spot>,
}

/// Un autre point de vue du même monde : son image prend le nom de la première, suivi d'un rang.
#[derive(Debug, Clone, Copy)]
pub struct Spot {
    pub at: f32,
    pub time: f32,
    pub yaw: Option<f32>,
}

impl std::str::FromStr for Spot {
    type Err = String;

    /// `ABSCISSE,SECONDES[,AZIMUT]`
    fn from_str(text: &str) -> Result<Self, String> {
        let parts: Result<Vec<f32>, _> = text.split(',').map(|p| p.trim().parse()).collect();
        match parts.as_deref() {
            Ok([at, time]) => Ok(Self { at: *at, time: *time, yaw: None }),
            Ok([at, time, yaw]) => Ok(Self { at: *at, time: *time, yaw: Some(*yaw) }),
            _ => Err("attendu : ABSCISSE,SECONDES[,AZIMUT]".into()),
        }
    }
}

/// Avancement de la série.
#[derive(Resource, Default)]
struct Reel {
    /// Rang du point de vue en cours.
    view: usize,
    ready: bool,
    frames: u32,
}

/// Images rendues avant la capture : textures envoyées, ombres et végétation stables, et décor
/// filmé dans les cinq directions pour les reflets.
const WARMUP: u32 = 7;

pub struct ShotPlugin {
    pub shot: Shot,
}

impl Plugin for ShotPlugin {
    fn build(&self, app: &mut App) {
        if self.shot.audit {
            app.add_plugins(crate::audit::AuditPlugin);
        }
        app.insert_resource(self.shot.clone())
            .insert_resource(Frozen(true))
            .init_resource::<Reel>()
            .add_systems(Update, (prepare.in_set(Tick::Drive), capture.after(Tick::Show)));
    }
}

/// Simule d'un trait : sur un rendu logiciel, chaque image coûte plusieurs secondes.
#[allow(clippy::too_many_arguments)]
fn prepare(
    shot: Res<Shot>,
    mut reel: ResMut<Reel>,
    mut stage: ResMut<Stage>,
    mut rig: ResMut<CameraRig>,
    mut dust: ResMut<Dust>,
    mut touch: ResMut<TouchUi>,
    (mut paused, mut focus): (ResMut<Paused>, ResMut<Focus>),
    (mut photo, camera): (ResMut<Photo>, Single<&mut Transform, With<GameCamera>>),
) {
    if std::mem::replace(&mut reel.ready, true) {
        return;
    }
    let extra = reel.view.checked_sub(1).map(|k| shot.also[k]);
    let (at, seconds, yaw) =
        extra.map_or((shot.at, shot.time, shot.yaw), |s| (Some(s.at), s.time, s.yaw));
    if let Some(at) = at {
        stage.place(at);
    }
    if extra.is_some() {
        dust.clear();
        rig.recenter();
    }
    rig.aim = yaw.map(f32::to_radians);
    let dt = 1.0 / 60.0;
    // Une demi-seconde au minimum : la suspension prend son assiette.
    for i in 0..((seconds * 60.0) as usize).max(30) {
        let controls = if (i as f32) < seconds * 60.0 {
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
    mut reel: ResMut<Reel>,
) {
    if stage.is_none() || settling.0 || !capturing.is_empty() {
        return;
    }
    reel.frames += 1;
    if reel.frames != WARMUP {
        return;
    }
    let path = match reel.view {
        0 => shot.path.clone(),
        k => {
            let stem = shot.path.file_stem().unwrap_or_default().to_string_lossy();
            shot.path.with_file_name(format!("{stem}_{k}.png"))
        }
    };
    let last = reel.view == shot.also.len();
    commands.spawn(Screenshot::primary_window()).observe(
        move |captured: On<ScreenshotCaptured>,
              mut reel: ResMut<Reel>,
              mut exit: MessageWriter<AppExit>| {
            let saved = captured
                .image
                .clone()
                .try_into_dynamic()
                .map_err(|e| e.to_string())
                .and_then(|image| image.to_rgb8().save(&path).map_err(|e| e.to_string()));
            match saved {
                Ok(()) => info!("image enregistrée : {}", path.display()),
                Err(e) => {
                    error!("image non enregistrée : {e}");
                    exit.write(AppExit::error());
                    return;
                }
            }
            if last {
                exit.write(AppExit::Success);
            } else {
                *reel = Reel { view: reel.view + 1, ..default() };
            }
        },
    );
}
