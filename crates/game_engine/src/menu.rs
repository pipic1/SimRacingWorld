//! Menu de pause (`Échap` / `Start`) et bandeau d'arrivée.

use crate::audio::AudioMute;
use crate::camera::CameraRig;
use crate::input::Driver;
use crate::race::{Phase, format_time};
use crate::stage::{AutoDrive, Frozen, Stage};
use bevy::prelude::*;

/// Jeu figé par le menu de pause.
#[derive(Resource, Default, Clone, Copy)]
pub struct Paused(pub bool);

#[derive(Component)]
struct PauseRoot;

#[derive(Component)]
struct FinishBanner;

#[derive(Component)]
struct FinishText;

#[derive(Component, Clone, Copy)]
enum Action {
    Resume,
    Restart,
    Camera,
    Gearbox,
    Autopilot,
    Sound,
    Quit,
}

#[derive(Component)]
struct ActionLabel(Action);

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Paused>()
            .add_systems(Startup, spawn)
            .add_systems(Update, (handle_keys, handle_buttons, sync_ui).chain());
    }
}

const PANEL: Color = Color::srgba(0.04, 0.05, 0.07, 0.90);
const BTN: Color = Color::srgba(1.0, 1.0, 1.0, 0.12);
const BTN_HOVER: Color = Color::srgba(0.96, 0.47, 0.12, 0.85);
const INK: Color = Color::srgba(1.0, 1.0, 1.0, 0.95);
const ACCENT: Color = Color::srgb(0.96, 0.47, 0.12);

fn spawn(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    let font = fonts.add(Font::from_bytes(epaint_default_fonts::UBUNTU_LIGHT.to_vec()));
    let entries = [
        (Action::Resume, "Reprendre"),
        (Action::Restart, "Recommencer la spéciale"),
        (Action::Camera, "Caméra : —"),
        (Action::Gearbox, "Boîte : —"),
        (Action::Autopilot, "Pilote auto : —"),
        (Action::Sound, "Son : —"),
        (Action::Quit, "Quitter"),
    ];
    commands
        .spawn((
            PauseRoot,
            Visibility::Hidden,
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.45)),
            Node {
                position_type: PositionType::Absolute,
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_children(|root| {
            root.spawn((
                BackgroundColor(PANEL),
                Node {
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::VMin(3.0)),
                    row_gap: Val::VMin(1.2),
                    min_width: Val::VMin(46.0),
                    border_radius: BorderRadius::all(Val::VMin(1.6)),
                    align_items: AlignItems::Stretch,
                    ..default()
                },
            ))
            .with_children(|card| {
                card.spawn((
                    Text::new("SimRacingWorld — Pause"),
                    TextFont { font: (&font).into(), font_size: FontSize::VMin(3.4), ..default() },
                    TextColor(ACCENT),
                    Node { margin: UiRect::bottom(Val::VMin(1.0)), ..default() },
                ));
                for (action, text) in entries {
                    card.spawn((
                        action,
                        BackgroundColor(BTN),
                        Node {
                            padding: UiRect::axes(Val::VMin(2.4), Val::VMin(1.3)),
                            border_radius: BorderRadius::all(Val::VMin(0.9)),
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                    ))
                    .with_child((
                        ActionLabel(action),
                        Text::new(text),
                        TextFont {
                            font: (&font).into(),
                            font_size: FontSize::VMin(2.5),
                            ..default()
                        },
                        TextColor(INK),
                    ));
                }
            });
        });

    commands
        .spawn((
            FinishBanner,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(20.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_child((
            BackgroundColor(PANEL),
            Node {
                padding: UiRect::axes(Val::VMin(3.5), Val::VMin(2.0)),
                border_radius: BorderRadius::all(Val::VMin(1.4)),
                ..default()
            },
            children![(
                FinishText,
                Text::default(),
                TextFont { font: (&font).into(), font_size: FontSize::VMin(2.6), ..default() },
                TextColor(INK),
                TextLayout::justify(Justify::Center),
            )],
        ));
}

fn handle_keys(
    frozen: Res<Frozen>,
    mut paused: ResMut<Paused>,
    mut mute: ResMut<AudioMute>,
    mut driver: ResMut<Driver>,
    mut stage: Option<ResMut<Stage>>,
) {
    if std::mem::take(&mut driver.mute) {
        mute.0 = !mute.0;
    }
    if frozen.0 {
        paused.0 = false;
        return;
    }
    if std::mem::take(&mut driver.pause) {
        paused.0 = !paused.0;
    }
    if std::mem::take(&mut driver.restart)
        && let Some(stage) = stage.as_mut()
        && stage.race.phase == Phase::Finished
        && !paused.0
    {
        stage.restart();
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_buttons(
    window: Single<&Window>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    mut paused: ResMut<Paused>,
    mut rig: ResMut<CameraRig>,
    mut driver: ResMut<Driver>,
    mut auto: ResMut<AutoDrive>,
    mut mute: ResMut<AudioMute>,
    mut stage: Option<ResMut<Stage>>,
    mut exit: MessageWriter<AppExit>,
    mut buttons: Query<(&Action, &ComputedNode, &UiGlobalTransform, &mut BackgroundColor)>,
) {
    if !paused.0 {
        return;
    }
    let scale = window.scale_factor();
    let cursor = window.cursor_position().map(|p| p * scale);
    let clicked = mouse.just_pressed(MouseButton::Left);
    for (action, node, at, mut bg) in &mut buttons {
        let hovered = cursor.is_some_and(|p| node.contains_point(*at, p));
        let tapped =
            touches.iter_just_pressed().any(|t| node.contains_point(*at, t.position() * scale));
        bg.0 = if hovered || tapped { BTN_HOVER } else { BTN };
        if !((hovered && clicked) || tapped) {
            continue;
        }
        match action {
            Action::Resume => paused.0 = false,
            Action::Restart => {
                if let Some(stage) = stage.as_mut() {
                    stage.restart();
                }
                paused.0 = false;
            }
            Action::Camera => rig.next_kind(),
            Action::Gearbox => {
                let manual = !driver.is_manual();
                driver.set_manual(manual);
            }
            Action::Autopilot => auto.0 = !auto.0,
            Action::Sound => mute.0 = !mute.0,
            Action::Quit => {
                exit.write(AppExit::Success);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_ui(
    paused: Res<Paused>,
    driver: Res<Driver>,
    auto: Res<AutoDrive>,
    mute: Res<AudioMute>,
    stage: Option<Res<Stage>>,
    mut pause_root: Single<&mut Visibility, (With<PauseRoot>, Without<FinishBanner>)>,
    mut finish_banner: Single<&mut Visibility, (With<FinishBanner>, Without<PauseRoot>)>,
    mut finish_text: Single<&mut Text, (With<FinishText>, Without<ActionLabel>)>,
    mut labels: Query<(&ActionLabel, &mut Text), Without<FinishText>>,
) {
    pause_root.set_if_neq(if paused.0 { Visibility::Visible } else { Visibility::Hidden });
    if paused.0 {
        for (ActionLabel(action), mut text) in &mut labels {
            let value = match action {
                Action::Resume => "Reprendre  (Échap)".into(),
                Action::Restart => "Recommencer la spéciale".into(),
                Action::Camera => "Changer de caméra  (C)".into(),
                Action::Gearbox => {
                    format!(
                        "Boîte : {}",
                        if driver.is_manual() { "Manuelle" } else { "Automatique" }
                    )
                }
                Action::Autopilot => {
                    format!("Pilote auto : {}", if auto.0 { "Oui" } else { "Non" })
                }
                Action::Sound => format!("Son : {}", if mute.0 { "Muet" } else { "Actif" }),
                Action::Quit => "Quitter".into(),
            };
            if text.0 != value {
                text.0 = value;
            }
        }
    }

    let finished = !paused.0 && stage.as_ref().is_some_and(|s| s.race.phase == Phase::Finished);
    finish_banner.set_if_neq(if finished { Visibility::Visible } else { Visibility::Hidden });
    if finished && let Some(stage) = stage {
        let race = &stage.race;
        let splits: Vec<String> = (0..3)
            .filter_map(|k| race.splits[k].map(|t| format!("S{} {}", k + 1, format_time(t))))
            .collect();
        let best =
            race.best.map_or_else(String::new, |b| format!(" · Meilleur {}", format_time(b)));
        let value = format!(
            "Arrivée — {}{best}\n{}\nEntrée : recommencer · Échap : menu",
            format_time(race.time),
            splits.join("  |  "),
        );
        if finish_text.0 != value {
            finish_text.0 = value;
        }
    }
}
