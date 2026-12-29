//! Affichage tête haute : vitesse, rapport, régime, chrono, progression, sources.

use crate::ghost::Ghost;
use crate::pacenotes::Grade;
use crate::race::{Phase, format_time};
use crate::scene::Notice;
use crate::stage::Stage;
use crate::vehicle::MAX_RPM;
use bevy::asset::RenderAssetUsages;
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use track_core::Centerline;

#[derive(Component, Clone, Copy, PartialEq)]
enum Field {
    Speed,
    Gear,
    Clock,
    Best,
    Split,
    NoteBadge,
    NoteText,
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
struct NoteBox;

#[derive(Component)]
struct NoteChip;

#[derive(Component)]
struct MinimapImage;

#[derive(Component)]
struct PlayerDot;

#[derive(Component)]
struct GhostDot;

#[derive(Resource, Default)]
struct MinimapState {
    world_ptr: usize,
    min: Vec2,
    span: f32,
}

#[derive(Component)]
struct CreditLine;

#[derive(Component)]
struct NoticeBox;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
            .init_resource::<MinimapState>()
            .add_systems(Startup, spawn)
            .add_systems(
                PostUpdate,
                (refresh, notice, fade_credits, update_minimap)
                    .chain()
                    .before(bevy::ui::UiSystems::Prepare),
            );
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
                    TextFont { font: (&label).into(), font_size: FontSize::VMin(2.8), ..default() },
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
            p.spawn(text(Field::Split, &digits, 2.2, ACCENT));
            p.spawn(gauge(Gauge::Progress, 0.6));
        });
    // Notes de copilote centrées en haut de l'écran.
    commands
        .spawn((
            NoteBox,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                top: Val::VMin(2.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_child((
            BackgroundColor(SHADE),
            Node {
                align_items: AlignItems::Center,
                column_gap: Val::VMin(1.4),
                padding: UiRect::axes(Val::VMin(1.6), Val::VMin(1.0)),
                border_radius: BorderRadius::all(Val::VMin(1.2)),
                ..default()
            },
            children![
                (
                    NoteChip,
                    BackgroundColor(ACCENT),
                    Node {
                        min_width: Val::VMin(8.5),
                        height: Val::VMin(6.5),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        padding: UiRect::horizontal(Val::VMin(0.8)),
                        border_radius: BorderRadius::all(Val::VMin(0.8)),
                        ..default()
                    },
                    children![(text(Field::NoteBadge, &digits, 3.0, INK), TextLayout::no_wrap())],
                ),
                (text(Field::NoteText, &label, 2.6, INK), TextLayout::no_wrap()),
            ],
        ));
    // Mini-carte sous le chrono (dégage le bas pour les commandes tactiles).
    commands
        .spawn((
            Panel,
            Visibility::Hidden,
            BackgroundColor(SHADE),
            Node {
                position_type: PositionType::Absolute,
                top: Val::VMin(19.5),
                left: Val::VMin(2.0),
                width: Val::VMin(15.0),
                height: Val::VMin(15.0),
                border_radius: BorderRadius::all(Val::VMin(1.2)),
                overflow: Overflow::clip(),
                ..default()
            },
        ))
        .with_children(|m| {
            m.spawn((
                MinimapImage,
                ImageNode::default(),
                Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            ));
            m.spawn((
                GhostDot,
                Visibility::Hidden,
                BackgroundColor(Color::srgb(0.35, 0.85, 1.0)),
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::VMin(1.1),
                    height: Val::VMin(1.1),
                    margin: UiRect::new(Val::VMin(-0.55), Val::ZERO, Val::VMin(-0.55), Val::ZERO),
                    border_radius: BorderRadius::all(Val::Percent(50.0)),
                    ..default()
                },
            ));
            m.spawn((
                PlayerDot,
                BackgroundColor(ACCENT),
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::VMin(1.3),
                    height: Val::VMin(1.3),
                    margin: UiRect::new(Val::VMin(-0.65), Val::ZERO, Val::VMin(-0.65), Val::ZERO),
                    border_radius: BorderRadius::all(Val::Percent(50.0)),
                    ..default()
                },
            ));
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

#[allow(clippy::too_many_arguments)]
fn refresh(
    stage: Option<Res<Stage>>,
    diagnostics: Res<DiagnosticsStore>,
    time: Res<Time>,
    mut fps_at: Local<f32>,
    mut split_seen: Local<Option<(usize, f32, f32)>>,
    mut texts: Query<(&Field, &mut Text, &mut TextColor)>,
    mut gauges: Query<(&Gauge, &mut Node)>,
    mut panels: Query<&mut Visibility, (With<Panel>, Without<NoteBox>)>,
    mut note_box: Single<&mut Visibility, (With<NoteBox>, Without<Panel>)>,
    mut note_chip: Single<&mut BackgroundColor, With<NoteChip>>,
) {
    let Some(stage) = stage else { return };
    for mut p in &mut panels {
        p.set_if_neq(Visibility::Inherited);
    }
    let (car, race) = (&stage.car, &stage.race);
    let now = time.elapsed_secs();
    if let Some((idx, split_t, _)) = race.last_split
        && split_seen.is_none_or(|(pi, pt, _)| pi != idx || (pt - split_t).abs() > 1e-3)
    {
        *split_seen = Some((idx, split_t, now));
    }
    let split_active = split_seen.is_some_and(|(_, _, shown_at)| now - shown_at < 4.5);
    let callout = stage.pacenotes.callout(
        race.distance,
        car.vel.length(),
        stage.world.line.closed,
        stage.world.line.length,
    );
    note_box.set_if_neq(if callout.is_some() { Visibility::Inherited } else { Visibility::Hidden });
    if let Some(call) = &callout {
        note_chip.0 = match call.primary.grade {
            Grade::Hairpin | Grade::One => Color::srgb(0.86, 0.16, 0.14),
            Grade::Two | Grade::Three => Color::srgb(0.95, 0.45, 0.10),
            Grade::Four | Grade::Five => Color::srgb(0.86, 0.72, 0.12),
            Grade::Six | Grade::Crest => Color::srgb(0.24, 0.62, 0.34),
        };
    }

    let fps_due = now - *fps_at > 0.4;
    if fps_due {
        *fps_at = now;
    }
    for (field, mut text, mut color) in &mut texts {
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
            Field::Split => match (split_active, race.last_split) {
                (true, Some((idx, t, delta))) => {
                    if let Some(d) = delta {
                        color.0 = if d <= 0.0 {
                            Color::srgb(0.28, 0.88, 0.42)
                        } else {
                            Color::srgb(0.98, 0.36, 0.28)
                        };
                        format!("S{} {} ({d:+.2})", idx + 1, format_time(t))
                    } else {
                        color.0 = DIM;
                        format!("S{} {}", idx + 1, format_time(t))
                    }
                }
                _ => String::new(),
            },
            Field::NoteBadge => callout
                .as_ref()
                .map_or_else(String::new, |c| c.primary.grade.badge(c.primary.right).into()),
            Field::NoteText => callout.as_ref().map_or_else(String::new, CalloutText::call),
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

trait CalloutText {
    fn call(&self) -> String;
}

impl CalloutText for crate::pacenotes::Callout {
    fn call(&self) -> String {
        self.text()
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn update_minimap(
    stage: Option<Res<Stage>>,
    ghost: Res<Ghost>,
    mut state: ResMut<MinimapState>,
    mut images: ResMut<Assets<Image>>,
    mut map_node: Single<&mut ImageNode, With<MinimapImage>>,
    mut player_dot: Single<&mut Node, (With<PlayerDot>, Without<GhostDot>)>,
    mut ghost_dot: Single<(&mut Node, &mut Visibility), (With<GhostDot>, Without<PlayerDot>)>,
) {
    let Some(stage) = stage else { return };
    let ptr = std::sync::Arc::as_ptr(&stage.world) as usize;
    if state.world_ptr != ptr {
        let (img, min, span) = rasterize_minimap(&stage.world.line);
        map_node.image = images.add(img);
        *state = MinimapState { world_ptr: ptr, min, span };
    }
    let to_pct = |pos: Vec3| {
        let u = (pos.x - state.min.x) / state.span;
        let v = (pos.z - state.min.y) / state.span;
        (Val::Percent((u * 100.0).clamp(2.0, 98.0)), Val::Percent((v * 100.0).clamp(2.0, 98.0)))
    };
    let (left, top) = to_pct(stage.car.visual_pos());
    player_dot.left = left;
    player_dot.top = top;
    if let Some(pos) = ghost.position {
        let (gl, gt) = to_pct(pos);
        ghost_dot.0.left = gl;
        ghost_dot.0.top = gt;
        ghost_dot.1.set_if_neq(Visibility::Inherited);
    } else {
        ghost_dot.1.set_if_neq(Visibility::Hidden);
    }
}

fn rasterize_minimap(line: &Centerline) -> (Image, Vec2, f32) {
    const N: usize = 160;
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for s in &line.samples {
        let p = Vec2::new(s.pos[0], s.pos[2]);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let size = hi - lo;
    let span = size.x.max(size.y).max(20.0) * 1.18;
    let center = (lo + hi) * 0.5;
    let min = center - Vec2::splat(span * 0.5);

    let mut data = vec![0u8; N * N * 4];
    let mut plot = |x: i32, y: i32, rgba: [u8; 4]| {
        if (0..N as i32).contains(&x) && (0..N as i32).contains(&y) {
            let i = (y as usize * N + x as usize) * 4;
            if rgba[3] >= data[i + 3] {
                data[i..i + 4].copy_from_slice(&rgba);
            }
        }
    };
    let samples = &line.samples;
    let count = if line.closed { samples.len() } else { samples.len().saturating_sub(1) };
    for i in 0..count {
        let a = samples[i].pos;
        let b = samples[(i + 1) % samples.len()].pos;
        let pa = Vec2::new((a[0] - min.x) / span * N as f32, (a[2] - min.y) / span * N as f32);
        let pb = Vec2::new((b[0] - min.x) / span * N as f32, (b[2] - min.y) / span * N as f32);
        let steps = (pa.distance(pb).ceil() as usize).max(1);
        for k in 0..=steps {
            let p = pa.lerp(pb, k as f32 / steps as f32);
            let (cx, cy) = (p.x.round() as i32, p.y.round() as i32);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let alpha = if dx == 0 && dy == 0 { 225 } else { 110 };
                    plot(cx + dx, cy + dy, [240, 240, 245, alpha]);
                }
            }
        }
    }
    let image = Image::new(
        Extent3d { width: N as u32, height: N as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    (image, min, span)
}
