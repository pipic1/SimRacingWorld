//! Affichage tête haute : vitesse, rapport, régime, chrono, progression, sources.

use crate::race::{Phase, format_time};
use crate::scene::Notice;
use crate::stage::Stage;
use crate::vehicle::MAX_RPM;
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;

#[derive(Component, Clone, Copy, PartialEq)]
enum Field {
    Speed,
    Gear,
    Clock,
    Best,
    Fps,
    Credits,
    Notice,
    Details,
}

#[derive(Component, Clone, Copy, PartialEq)]
enum Gauge {
    Rpm,
    Progress,
}

/// Panneaux masqués tant qu'aucun monde n'est chargé.
#[derive(Component)]
struct Panel;

#[derive(Component)]
struct CreditLine;

#[derive(Component)]
struct NoticeBox;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_systems(Startup, spawn)
            .add_systems(PostUpdate, (refresh, notice, fade_credits).chain().before(bevy::ui::UiSystems::Prepare));
    }
}

const INK: Color = Color::srgba(1.0, 1.0, 1.0, 0.94);
const DIM: Color = Color::srgba(1.0, 1.0, 1.0, 0.66);
const SHADE: Color = Color::srgba(0.03, 0.04, 0.05, 0.42);
const ACCENT: Color = Color::srgb(0.96, 0.47, 0.12);

fn spawn(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    let label = fonts.add(Font::from_bytes(epaint_default_fonts::UBUNTU_LIGHT.to_vec()));
    let digits = fonts.add(Font::from_bytes(epaint_default_fonts::HACK_REGULAR.to_vec()));
    let text = |field: Field, font: &Handle<Font>, size: f32, color: Color| {
        (
            field,
            Text::default(),
            TextFont { font: font.into(), font_size: FontSize::VMin(size), ..default() },
            TextColor(color),
        )
    };
    let panel = |node: Node| {
        (
            Panel,
            Visibility::Hidden,
            BackgroundColor(SHADE),
            Node {
                position_type: PositionType::Absolute,
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::VMin(2.0), Val::VMin(1.2)),
                border_radius: BorderRadius::all(Val::VMin(1.2)),
                ..node
            },
        )
    };
    let gauge = |gauge: Gauge, height: f32| {
        (
            Node {
                width: Val::Percent(100.0),
                height: Val::VMin(height),
                margin: UiRect::top(Val::VMin(0.8)),
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.16)),
            children![(
                gauge,
                Node { width: Val::Percent(0.0), height: Val::Percent(100.0), ..default() },
                BackgroundColor(ACCENT),
            )],
        )
    };

    // En haut à droite : le bas de l'écran appartient aux commandes tactiles.
    commands
        .spawn(panel(Node {
            top: Val::VMin(2.0),
            right: Val::VMin(2.0),
            width: Val::VMin(33.0),
            ..default()
        }))
        .with_children(|p| {
            p.spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Baseline,
                ..default()
            })
            .with_children(|row| {
                row.spawn(text(Field::Speed, &digits, 7.5, INK));
                row.spawn((
                    Text::new("km/h"),
                    TextFont {
                        font: (&label).into(),
                        font_size: FontSize::VMin(2.8),
                        ..default()
                    },
                    TextColor(DIM),
                ));
                row.spawn(text(Field::Gear, &digits, 6.0, ACCENT));
            });
            p.spawn(gauge(Gauge::Rpm, 0.9));
        });
    commands
        .spawn(panel(Node {
            top: Val::VMin(2.0),
            left: Val::VMin(2.0),
            width: Val::VMin(36.0),
            ..default()
        }))
        .with_children(|p| {
            p.spawn(text(Field::Clock, &digits, 5.2, INK));
            p.spawn(text(Field::Best, &label, 2.5, DIM));
            p.spawn(gauge(Gauge::Progress, 0.6));
        });
    commands
        .spawn((
            Panel,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::VMin(0.8),
                left: Val::VMin(1.5),
                right: Val::VMin(1.5),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            },
        ))
        .with_children(|p| {
            p.spawn((text(Field::Credits, &label, 1.7, DIM), CreditLine));
            p.spawn((text(Field::Fps, &label, 1.9, DIM), TextLayout::no_wrap()));
        });
    commands
        .spawn((
            NoticeBox,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(42.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_children(|p| {
            p.spawn((
                Node {
                    padding: UiRect::axes(Val::VMin(3.0), Val::VMin(1.6)),
                    max_width: Val::Percent(80.0),
                    border_radius: BorderRadius::all(Val::VMin(1.2)),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::VMin(1.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.04, 0.05, 0.72)),
            ))
            .with_children(|b| {
                b.spawn(text(Field::Notice, &label, 3.6, INK));
                b.spawn(text(Field::Details, &label, 1.6, DIM));
            });
        });
}

/// `F1` affiche les sources complètes en jeu.
fn notice(
    notice: Res<Notice>,
    stage: Option<Res<Stage>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut sources: Local<bool>,
    mut bubble: Single<(&mut Visibility, &mut Node), With<NoticeBox>>,
    mut texts: Query<(&Field, &mut Text)>,
) {
    *sources ^= keys.just_pressed(KeyCode::F1);
    let (title, details) = match (&notice.text, &stage) {
        (Some(text), _) => (text.as_str(), notice.details.as_str()),
        (None, Some(stage)) if *sources => ("Sources des données", stage.attributions.as_str()),
        _ => {
            bubble.0.set_if_neq(Visibility::Hidden);
            return;
        }
    };
    bubble.0.set_if_neq(Visibility::Visible);
    // Une fois en jeu, le message ne doit pas cacher la route.
    bubble.1.top = Val::Percent(if stage.is_some() { 14.0 } else { 38.0 });
    for (field, mut text) in &mut texts {
        let value = match field {
            Field::Notice => title,
            Field::Details => details,
            _ => continue,
        };
        if text.0 != value {
            text.0 = value.into();
        }
    }
}

/// La mention courte s'estompe une fois lue.
fn fade_credits(
    time: Res<Time>,
    mut line: Single<(Ref<Text>, &mut TextColor), With<CreditLine>>,
    mut shown: Local<f32>,
) {
    if line.0.is_changed() {
        *shown = time.elapsed_secs();
    }
    let left = 1.0 - ((time.elapsed_secs() - *shown - 8.0) / 1.5).clamp(0.0, 1.0);
    let color = DIM.with_alpha(DIM.alpha() * left);
    if line.1.0 != color {
        line.1.0 = color;
    }
}

fn refresh(
    stage: Option<Res<Stage>>,
    diagnostics: Res<DiagnosticsStore>,
    time: Res<Time>,
    mut fps_at: Local<f32>,
    mut texts: Query<(&Field, &mut Text)>,
    mut gauges: Query<(&Gauge, &mut Node)>,
    mut panels: Query<&mut Visibility, With<Panel>>,
) {
    let Some(stage) = stage else { return };
    for mut p in &mut panels {
        p.set_if_neq(Visibility::Inherited);
    }
    let (car, race) = (&stage.car, &stage.race);
    let fps_due = time.elapsed_secs() - *fps_at > 0.4;
    if fps_due {
        *fps_at = time.elapsed_secs();
    }
    for (field, mut text) in &mut texts {
        let value = match field {
            Field::Speed => format!("{:3.0}", (car.forward_speed() * 3.6).abs()),
            Field::Gear => match car.gear {
                g if g < 0 => "R".into(),
                g => format!("{}{g}", if stage.controls.manual { "M" } else { "" }),
            },
            Field::Clock => format_time(race.time),
            Field::Best => match (race.best, race.phase) {
                (Some(best), _) if race.laps > 1 => {
                    let last = race.last.unwrap_or(best);
                    format!("Meilleur {} · dernier {}", format_time(best), format_time(last))
                }
                (Some(best), Phase::Finished) => format!("Arrivée · {}", format_time(best)),
                (Some(best), _) => format!("Meilleur {}", format_time(best)),
                (None, Phase::Ready) => stage.name.clone(),
                (None, _) => format!("{:.1} km", race.distance / 1000.0),
            },
            Field::Credits => stage.credits.clone(),
            Field::Fps if fps_due => diagnostics
                .get(&FrameTimeDiagnosticsPlugin::FPS)
                .and_then(|d| d.smoothed())
                .map_or_else(String::new, |v| format!("{v:.0} i/s")),
            Field::Fps | Field::Notice | Field::Details => continue,
        };
        // N'écrire que les changements : la mise en page du texte est coûteuse.
        if text.0 != value {
            text.0 = value;
        }
    }
    for (gauge, mut node) in &mut gauges {
        let share = match gauge {
            Gauge::Rpm => (car.rpm / MAX_RPM).clamp(0.0, 1.0),
            Gauge::Progress => race.progress(),
        };
        let width = Val::Percent((share * 200.0).round() * 0.5);
        if node.width != width {
            node.width = width;
        }
    }
}
