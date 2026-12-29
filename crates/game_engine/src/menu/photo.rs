//! Mode photo : caméra libre sur la course figée, image PNG sans affichage.

use super::{Action, Focus, Page, Paused, Press};
use crate::camera::{CameraRig, GameCamera};
use crate::hud::kit::*;
use crate::stage::Stage;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use std::path::PathBuf;

const FOV: [f32; 2] = [15.0, 100.0];

#[derive(Resource, Default)]
pub struct Photo {
    pub active: bool,
    yaw: f32,
    pitch: f32,
    /// Images à attendre, barre masquée, avant la prise de vue.
    countdown: u8,
}

#[derive(Component)]
pub(super) struct PhotoBar;

#[derive(Component)]
pub(super) struct PhotoText;

/// Boutons maintenus de la barre.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Hold {
    Forward,
    Back,
    Up,
    Down,
    Wider,
    Closer,
}

/// Résultat de la dernière prise de vue, écrit par l'observateur.
#[derive(Resource, Default)]
pub(super) struct Saved(Option<String>);

pub(super) const HELP: &str = "Souris ou doigt : viser · ZQSD / stick : déplacer · A E / LB RB : \
                               descendre, monter · Molette / gâchettes : focale";

pub(super) fn spawn(commands: &mut Commands, kit: &Kit) {
    commands
        .spawn((
            PhotoBar,
            Visibility::Hidden,
            GlobalZIndex(12),
            Node {
                position_type: PositionType::Absolute,
                top: px(0.0),
                bottom: px(18.0),
                width: percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::End,
                align_items: AlignItems::Center,
                row_gap: px(8.0),
                ..default()
            },
        ))
        .with_children(|root| {
            root.spawn(panel(Node { padding: UiRect::axes(px(12.0), px(5.0)), ..default() }))
                .with_child((PhotoText, kit.text(HELP, 12.0, INK)));
            root.spawn(row(6.0)).with_children(|r| {
                let node = || Node { padding: UiRect::axes(px(13.0), px(9.0)), ..default() };
                for (hold, label) in [
                    (Hold::Forward, "Avancer"),
                    (Hold::Back, "Reculer"),
                    (Hold::Up, "Monter"),
                    (Hold::Down, "Descendre"),
                    (Hold::Closer, "Zoom +"),
                    (Hold::Wider, "Zoom −"),
                ] {
                    r.spawn((hold, panel(node()))).with_child(kit.text(label, 13.0, INK));
                }
                for (action, label) in
                    [(Action::Shoot, "PHOTO  [Entrée / A]"), (Action::Back, "RETOUR  [Échap / B]")]
                {
                    r.spawn((action, panel(node()))).with_child(kit.bold(label, 13.0, ORANGE));
                }
            });
        });
}

impl Photo {
    pub fn open(&mut self, camera: &Transform) {
        let fwd = camera.forward();
        self.active = true;
        self.countdown = 0;
        self.yaw = fwd.x.atan2(-fwd.z);
        self.pitch = fwd.y.clamp(-1.0, 1.0).asin();
    }

    pub(super) fn shoot(&mut self) {
        if self.countdown == 0 {
            self.countdown = 4;
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn fly(
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    wheel: Res<AccumulatedMouseScroll>,
    touches: Res<Touches>,
    pads: Query<&Gamepad>,
    window: Single<&Window>,
    stage: Option<Res<Stage>>,
    mut photo: ResMut<Photo>,
    holds: Query<(&Hold, &ComputedNode, &UiGlobalTransform)>,
    camera: Single<(&mut Transform, &mut Projection), With<GameCamera>>,
) {
    let (true, Some(stage)) = (photo.active, stage) else { return };
    let dt = time.delta_secs().min(0.1);
    let (mut transform, mut projection) = camera.into_inner();
    let scale = window.scale_factor();
    let cursor = window.cursor_position().filter(|_| mouse.pressed(MouseButton::Left));
    let points: Vec<Vec2> =
        touches.iter().map(|t| t.position()).chain(cursor).map(|p| p * scale).collect();
    let held = |hold: Hold| {
        holds
            .iter()
            .any(|(h, node, at)| *h == hold && points.iter().any(|p| node.contains_point(*at, *p)))
    };
    let on_bar =
        holds.iter().any(|(_, node, at)| points.iter().any(|p| node.contains_point(*at, *p)));

    let axis = |neg: &[KeyCode], pos: &[KeyCode]| {
        keys.any_pressed(pos.iter().copied()) as i8 as f32
            - keys.any_pressed(neg.iter().copied()) as i8 as f32
    };
    let on = |v: bool| v as i8 as f32;
    let mut walk = Vec3::new(
        axis(&[KeyCode::KeyA, KeyCode::ArrowLeft], &[KeyCode::KeyD, KeyCode::ArrowRight]),
        axis(&[KeyCode::KeyQ], &[KeyCode::KeyE]) + on(held(Hold::Up)) - on(held(Hold::Down)),
        axis(&[KeyCode::KeyS, KeyCode::ArrowDown], &[KeyCode::KeyW, KeyCode::ArrowUp])
            + on(held(Hold::Forward))
            - on(held(Hold::Back)),
    );
    let mut look = Vec2::ZERO;
    if mouse.any_pressed([MouseButton::Left, MouseButton::Right]) && !on_bar {
        look += motion.delta * 0.0028;
    }
    if !on_bar && let Some(t) = touches.iter().next() {
        look += t.delta() * 0.0040;
    }
    let mut zoom = -wheel.delta.y.clamp(-4.0, 4.0) * 2.0
        + (on(held(Hold::Wider)) - on(held(Hold::Closer))) * 35.0 * dt;
    let dead = |v: Vec2| if v.length() > 0.15 { v } else { Vec2::ZERO };
    for pad in &pads {
        let (l, r) = (dead(pad.left_stick()), dead(pad.right_stick()));
        walk += Vec3::new(l.x, 0.0, l.y);
        look += Vec2::new(r.x, -r.y) * 1.8 * dt;
        walk.y += on(pad.pressed(GamepadButton::RightTrigger))
            - on(pad.pressed(GamepadButton::LeftTrigger));
        let trigger = |b| pad.get(b).unwrap_or(0.0);
        zoom += (trigger(GamepadButton::LeftTrigger2) - trigger(GamepadButton::RightTrigger2))
            * 35.0
            * dt;
    }
    photo.yaw += look.x;
    photo.pitch = (photo.pitch - look.y).clamp(-1.5, 1.5);
    let dir = Vec3::new(
        photo.yaw.sin() * photo.pitch.cos(),
        photo.pitch.sin(),
        -photo.yaw.cos() * photo.pitch.cos(),
    );
    let right = Vec3::new(photo.yaw.cos(), 0.0, photo.yaw.sin());
    let pace = if keys.pressed(KeyCode::ShiftLeft) { 24.0 } else { 6.0 };
    let mut eye = transform.translation
        + (right * walk.x + dir * walk.z + Vec3::Y * walk.y).clamp_length_max(1.0) * pace * dt;
    // Reste autour de la voiture et au-dessus du sol.
    let car = stage.car.visual_pos();
    eye = car + (eye - car).clamp_length_max(150.0);
    eye.y = eye.y.max(stage.world.ground(eye.x, eye.z).height + 0.25);
    *transform = Transform::from_translation(eye).looking_to(dir, Vec3::Y);
    if let Projection::Perspective(p) = projection.as_mut()
        && zoom != 0.0
    {
        p.fov = (p.fov.to_degrees() + zoom).clamp(FOV[0], FOV[1]).to_radians();
    }
}

/// Masque la barre, attend qu'elle ait disparu, puis enregistre.
#[allow(clippy::type_complexity)]
pub(super) fn capture(
    mut commands: Commands,
    mut photo: ResMut<Photo>,
    mut saved: ResMut<Saved>,
    bar: Single<&mut Visibility, With<PhotoBar>>,
    mut text: Single<&mut Text, With<PhotoText>>,
) {
    let visible = photo.active && photo.countdown == 0;
    bar.into_inner().set_if_neq(if visible { Visibility::Inherited } else { Visibility::Hidden });
    if let Some(message) = saved.0.take() {
        put(&mut text, &message);
        photo.countdown = 0;
    }
    if photo.countdown > 1 {
        photo.countdown -= 1;
        if photo.countdown > 1 {
            return;
        }
        // Reste à 1 jusqu'au résultat : la barre ne doit pas entrer dans l'image.
        commands.spawn(Screenshot::primary_window()).observe(
            |shot: On<ScreenshotCaptured>, mut saved: ResMut<Saved>| {
                saved.0 = Some(match write(&shot.image) {
                    Ok(path) => format!("Photo enregistrée : {}", path.display()),
                    Err(e) => format!("Photo non enregistrée : {e}"),
                });
            },
        );
    }
}

fn write(image: &Image) -> Result<PathBuf, String> {
    let dir = directory().ok_or("aucun dossier d'images")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{} : {e}", dir.display()))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let path = dir.join(format!("SimRacingWorld-{stamp}.png"));
    let image = image.clone().try_into_dynamic().map_err(|e| e.to_string())?;
    image.to_rgb8().save(&path).map_err(|e| e.to_string())?;
    Ok(path)
}

fn directory() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    let base = {
        let app = bevy::android::ANDROID_APP.get()?;
        app.external_data_path().or_else(|| app.internal_data_path())?
    };
    #[cfg(not(target_os = "android"))]
    let base = {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        var("XDG_PICTURES_DIR").or_else(|| {
            let home = var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
            // « Images » sur un Linux en français.
            let local = home.join("Images");
            Some(if local.is_dir() { local } else { home.join("Pictures") })
        })?
    };
    Some(base.join("SimRacingWorld"))
}

/// Quitte le mode photo et rend la caméra au jeu.
pub(super) fn close(photo: &mut Photo, rig: &mut CameraRig, focus: &mut Focus) {
    photo.active = false;
    rig.recenter();
    focus.open(Page::Main);
}

pub(super) fn press_active(paused: &Paused, photo: &Photo, press: &Press) -> bool {
    paused.0 && photo.active && press.ok
}
