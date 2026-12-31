//! Affichage tête haute : chrono, notes, carte, état de la voiture, compte-tours.
//!
//! Chaque valeur vient de la simulation. Les textes ne sont réécrits que s'ils changent ;
//! cadrans et jauges sont des figures vectorielles dont seuls les paramètres bougent.

pub mod glyph;
pub mod kit;
mod minimap;

use crate::condition::{Boost, TANK};
use crate::input::TouchUi;
use crate::menu::{Paused, Photo};
use crate::pacenotes::{Callout, Grade, Note};
use crate::race::{Phase, format_clock};
use crate::scene::Notice;
use crate::settings::{HudLevel, Settings};
use crate::splits::FIELD;
use crate::stage::Stage;
use crate::vehicle::MAX_RPM;
use bevy::asset::embedded_asset;
use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::prelude::*;
use bevy::ui::UiScale;
use glyph::{Glyph, Shape};
use kit::*;

/// Textes mis à jour en cours de jeu.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
enum Slot {
    Stage,
    Split,
    SplitCount,
    Clock,
    Delta,
    Position,
    PositionCount,
    Distance,
    NoteLabel(usize),
    NoteDetail(usize),
    Surface,
    Air,
    Grip,
    TyreTemp(usize),
    Throttle,
    Brake,
    Gear,
    Speed,
    Rpm,
    Boost,
    Fuel,
    Fps,
    Credits,
}

/// Figures mises à jour en cours de jeu.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
enum Dial {
    Pin(usize),
    Car,
    Note(usize),
    Plan,
    Suspension,
    Turbo,
    Hybrid,
    Brakes,
    Throttle,
    Brake,
    Handbrake,
    Steering,
    Battery,
    Fuel,
    Tachometer,
}

/// Panneaux et réglage à partir duquel ils s'affichent.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
enum Part {
    Always,
    Timing,
    Progress,
    Notes,
    Map,
    Vitals,
    Cluster,
    Footer,
}

/// Tronçon de la barre de progression entre deux intermédiaires.
#[derive(Component)]
struct Sector(usize);

/// Part parcourue du tronçon en cours.
#[derive(Component)]
struct Travelled;

#[derive(Component)]
struct Track;

/// Conteneur de l'icône de voiture sur la barre.
#[derive(Component)]
struct Marker;

#[derive(Component)]
struct Card(usize);

#[derive(Component)]
struct ThenArrow;

#[derive(Component)]
struct CreditLine;

/// Conteneur plein écran des panneaux de l'affichage tête haute.
#[derive(Component)]
struct HudRoot;

#[derive(Component)]
struct NoticeBox;

#[derive(Component, PartialEq)]
enum NoticeText {
    Title,
    Details,
}

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "glyph.wesl");
        embedded_asset!(app, "map.wesl");
        app.add_plugins((
            FrameTimeDiagnosticsPlugin::default(),
            UiMaterialPlugin::<Glyph>::default(),
            UiMaterialPlugin::<minimap::Map>::default(),
        ))
        .init_resource::<Kit>()
        .add_systems(Startup, spawn)
        .add_systems(PreUpdate, fit)
        .add_systems(
            PostUpdate,
            (
                arrange,
                glass,
                progress,
                notes,
                refresh,
                dials,
                notice,
                fade_credits,
                minimap::update,
            )
                .chain()
                .before(bevy::ui::UiSystems::Prepare),
        );
    }
}

/// Marge de sécurité autour de l'écran.
const SAFE: f32 = 34.0;

/// Échelle de l'interface : suit la hauteur, sans déborder en largeur.
fn fit(
    window: Single<&Window>,
    touch: Res<TouchUi>,
    paused: Res<Paused>,
    mut scale: ResMut<UiScale>,
) {
    let (w, h) = (window.width(), window.height());
    // Petit écran tenu en main : tout grossit, sauf les menus, calés sur la hauteur.
    let hand = if touch.shown && !paused.0 { 1.18 } else { 1.0 };
    let wanted = (h / 720.0 * hand).min(w / 1_200.0).max(0.4);
    if (scale.0 - wanted).abs() > 1e-3 {
        scale.0 = wanted;
    }
}

fn absolute() -> Node {
    Node { position_type: PositionType::Absolute, ..default() }
}

fn spawn(mut commands: Commands, kit: Res<Kit>, mut glyphs: ResMut<Assets<Glyph>>) {
    let mut icon = |shape: Shape, color: Color| MaterialNode(glyphs.add(Glyph::new(shape, color)));
    let hidden = Visibility::Hidden;

    let hud_root = commands
        .spawn((HudRoot, Node { width: percent(100.0), height: percent(100.0), ..absolute() }))
        .id();
    let mut commands = commands.entity(hud_root);
    commands.with_children(|commands| {
        // Chrono, en haut à gauche.
        let node = Node {
            top: px(SAFE),
            left: px(SAFE),
            width: px(284.0),
            height: px(162.0),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            padding: UiRect::axes(px(13.0), px(9.0)),
            ..absolute()
        };
        commands.spawn((Part::Timing, hidden, panel(node))).with_children(|p| {
            p.spawn(Node { overflow: Overflow::clip(), ..default() })
                .with_child((Slot::Stage, kit.bold("", 11.0, INK)));
            p.spawn(rule());
            p.spawn(row(6.0)).with_children(|r| {
                r.spawn((Slot::Split, kit.bold("", 21.0, INK)));
                r.spawn((Slot::SplitCount, kit.text("", 21.0, FAINT)));
            });
            p.spawn(rule());
            p.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(
                |c| {
                    c.spawn(kit.text("TEMPS ACTUEL", 11.0, DIM));
                    c.spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Baseline,
                        ..default()
                    })
                    .with_children(|r| {
                        r.spawn((Slot::Clock, kit.bold("", 26.0, INK)));
                        r.spawn((Slot::Delta, kit.bold("", 22.5, RED)));
                    });
                },
            );
            p.spawn(rule());
            p.spawn(row(5.0)).with_children(|r| {
                r.spawn((Slot::Position, kit.bold("", 16.0, INK)));
                r.spawn((Slot::PositionCount, kit.text("", 16.0, DIM)));
            });
        });

        // Progression, en haut au centre.
        let strip = Node {
            top: px(SAFE),
            width: percent(100.0),
            justify_content: JustifyContent::Center,
            ..absolute()
        };
        commands.spawn((Part::Progress, hidden, strip)).with_children(|p| {
            let node = Node { width: px(552.0), height: px(38.0), ..default() };
            p.spawn(panel(node)).with_child((
                Track,
                Node {
                    left: px(15.0),
                    right: px(15.0),
                    top: px(0.0),
                    height: px(36.0),
                    ..absolute()
                },
            ));
        });

        // Notes de copilote.
        let strip = Node {
            top: px(100.0),
            width: percent(100.0),
            justify_content: JustifyContent::Center,
            ..absolute()
        };
        commands.spawn((Part::Notes, hidden, strip)).with_children(|p| {
            p.spawn(Node { align_items: AlignItems::Center, height: px(84.0), ..default() })
                .with_children(|r| {
                    // Bandeau derrière les cartes.
                    r.spawn(panel(Node {
                        left: px(0.0),
                        right: px(-12.0),
                        top: px(18.0),
                        height: px(48.0),
                        ..absolute()
                    }));
                    r.spawn(Node {
                        width: px(118.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        column_gap: px(3.0),
                        ..default()
                    })
                    .with_children(|d| {
                        d.spawn(kit.text("[", 27.0, FAINT));
                        d.spawn((Slot::Distance, kit.bold("", 27.0, INK)));
                        d.spawn(kit.text("]", 27.0, FAINT));
                    });
                    for k in 0..2 {
                        if k == 1 {
                            r.spawn((
                                ThenArrow,
                                Node { margin: px(8.5).horizontal(), ..size(17.0, 14.0) },
                                icon(Shape::Arrow, DIM),
                            ));
                        }
                        let side = if k == 0 { 81.0 } else { 74.0 };
                        r.spawn((
                            Card(k),
                            BackgroundColor(Color::srgba(15.0 / 255.0, 20.0 / 255.0, 28.0 / 255.0, 0.90)),
                            BorderColor::all(ORANGE),
                            BoxShadow::new(
                                Color::srgba(0.0, 0.0, 0.0, 0.32),
                                px(0.0),
                                px(2.0),
                                px(0.0),
                                px(4.0),
                            ),
                            Node {
                                border: px(2.0).all(),
                                border_radius: BorderRadius::all(px(6.0)),
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                row_gap: px(1.0),
                                min_width: px(side),
                                padding: px(6.0).horizontal(),
                                height: px(side),
                                ..default()
                            },
                        ))
                        .with_children(|c| {
                            let art = side * 0.58;
                            c.spawn((Dial::Note(k), size(art, art), icon(Shape::None, ORANGE)));
                            c.spawn((Slot::NoteLabel(k), kit.bold("", 12.5, ORANGE)));
                        });
                    }
                });
            // Précisions sous les cartes, sans les déformer.
            p.spawn(Node {
                top: px(85.0),
                width: percent(100.0),
                justify_content: JustifyContent::Center,
                column_gap: px(18.0),
                ..absolute()
            })
            .with_children(|r| {
                r.spawn((Slot::NoteDetail(0), kit.bold("", 12.0, INK)));
                r.spawn((Slot::NoteDetail(1), kit.text("", 12.0, DIM)));
            });
        });

        // Revêtement, températures et carte, en haut à droite.
        let node = Node {
            top: px(SAFE),
            right: px(SAFE),
            width: px(202.0),
            height: px(237.0),
            flex_direction: FlexDirection::Column,
            overflow: Overflow::clip(),
            ..absolute()
        };
        commands.spawn((Part::Map, hidden, panel(node))).with_children(|p| {
            p.spawn(Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(px(9.0), px(6.0)),
                row_gap: px(5.0),
                ..default()
            })
            .with_children(|h| {
                h.spawn(Node { justify_content: JustifyContent::End, ..default() })
                    .with_child((Slot::Surface, kit.bold("", 12.5, INK)));
                h.spawn(rule());
                h.spawn(Node {
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|r| {
                    r.spawn(row(3.0)).with_children(|c| {
                        c.spawn((size(12.0, 14.0), icon(Shape::Thermometer, DIM)));
                        c.spawn((Slot::Air, kit.text("", 10.5, INK)));
                    });
                    r.spawn(row(4.0)).with_children(|c| {
                        c.spawn((size(12.0, 12.0), icon(Shape::Tyre, DIM)));
                        c.spawn((Slot::Grip, kit.text("", 10.5, INK)));
                    });
                });
            });
            minimap::spawn(p);
        });

        // État de la voiture, en bas à gauche.
        let node = Node {
            bottom: px(SAFE),
            left: px(SAFE),
            width: px(404.0),
            height: px(116.0),
            align_items: AlignItems::Center,
            column_gap: px(12.0),
            padding: px(12.0).horizontal(),
            ..absolute()
        };
        commands.spawn((Part::Vitals, hidden, panel(node))).with_children(|p| {
            p.spawn(row(3.0)).with_children(|r| {
                let temps = |r: &mut ChildSpawnerCommands, side: usize| {
                    r.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: if side == 0 { AlignItems::End } else { AlignItems::Start },
                        ..size(36.0, 71.0)
                    })
                    .with_children(|c| {
                        c.spawn((Slot::TyreTemp(side), kit.text("", 11.5, INK)));
                        c.spawn((Slot::TyreTemp(side + 2), kit.text("", 11.5, INK)));
                    });
                };
                temps(r, 0);
                r.spawn((Dial::Plan, size(52.0, 98.0), icon(Shape::Plan, INK)));
                temps(r, 1);
            });
            p.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(5.0),
                width: px(100.0),
                ..default()
            })
            .with_children(|c| {
                for (label, dial) in [
                    ("SUSPENSION", Dial::Suspension),
                    ("TURBO", Dial::Turbo),
                    ("HYBRIDE", Dial::Hybrid),
                    ("FREINS", Dial::Brakes),
                ] {
                    c.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: px(2.0),
                        ..default()
                    })
                    .with_children(|b| {
                        b.spawn(kit.text(label, 10.0, INK));
                        b.spawn((dial, size(100.0, 8.0), icon(Shape::Bar, INK)));
                    });
                }
            });
            p.spawn(Node { column_gap: px(9.0), ..default() }).with_children(|r| {
                let columns = [Dial::Throttle, Dial::Brake, Dial::Handbrake, Dial::Steering];
                for dial in columns {
                    let shape =
                        if dial == Dial::Steering { Shape::Steering } else { Shape::Column };
                    r.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: px(5.0),
                        width: px(if dial == Dial::Steering { 18.0 } else { 26.0 }),
                        ..default()
                    })
                    .with_children(|c| {
                        let w = if dial == Dial::Steering { 18.0 } else { 16.0 };
                        c.spawn((dial, size(w, 81.0), icon(shape, INK)));
                        c.spawn(Node {
                            height: px(13.0),
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|l| match dial {
                            Dial::Throttle => {
                                l.spawn((Slot::Throttle, kit.text("", 10.0, INK)));
                            }
                            Dial::Brake => {
                                l.spawn((Slot::Brake, kit.text("", 10.0, INK)));
                            }
                            Dial::Handbrake => {
                                l.spawn((size(14.0, 14.0), icon(Shape::Handbrake, BLUE)));
                            }
                            _ => {
                                l.spawn((size(13.0, 13.0), icon(Shape::Wheel, DIM)));
                            }
                        });
                    });
                }
            });
        });

        // Compte-tours et énergies, en bas à droite.
        let node = Node { bottom: px(SAFE - 10.0), right: px(SAFE), ..absolute() };
        commands
            .spawn((Part::Cluster, hidden, UiTransform::IDENTITY, Node { ..node }))
            .with_children(|root| {
                root.spawn(Node { width: px(314.0), height: px(186.0), ..default() })
                    .with_children(|p| {
                        let energy = Node {
                            left: px(-16.0),
                            top: px(92.0),
                            width: px(166.0),
                            height: px(78.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::new(px(10.0), px(48.0), px(6.0), px(6.0)),
                            justify_content: JustifyContent::SpaceBetween,
                            ..absolute()
                        };
                        p.spawn(panel(energy)).with_children(|c| {
                            c.spawn(Node { column_gap: px(4.0), ..default() }).with_children(|r| {
                                r.spawn(kit.text("BOOST :", 11.0, INK));
                                r.spawn((Slot::Boost, kit.bold("", 11.0, GREEN)));
                            });
                            c.spawn(rule());
                            c.spawn(row(5.0)).with_children(|r| {
                                r.spawn((size(14.0, 13.0), icon(Shape::Battery, DIM)));
                                r.spawn((Dial::Battery, size(76.0, 13.0), icon(Shape::Cells, INK)));
                            });
                            c.spawn(rule());
                            c.spawn(row(5.0)).with_children(|r| {
                                r.spawn((size(14.0, 14.0), icon(Shape::Pump, DIM)));
                                r.spawn((Dial::Fuel, size(47.0, 13.0), icon(Shape::Tank, INK)));
                                r.spawn((Slot::Fuel, kit.text("", 10.0, INK)));
                            });
                        });
                        let hub = Vec2::new(194.0, 93.0);
                        let dial = Node {
                            left: px(hub.x - 120.0),
                            top: px(hub.y - 120.0),
                            ..size(240.0, 240.0)
                        };
                        p.spawn((
                            Dial::Tachometer,
                            Node { position_type: PositionType::Absolute, ..dial },
                            icon(Shape::Tachometer, INK),
                        ));
                        let polar = |deg: f32, r: f32| {
                            let a = deg.to_radians();
                            hub + Vec2::new(a.sin(), -a.cos()) * r
                        };
                        for k in 0..=8 {
                            let color = if k as f32 * 1_000.0 >= RED_LINE { REDS } else { INK };
                            let at = polar(-137.5 + 27.5 * k as f32, 61.0);
                            kit.centered(p, at, kit.bold(k.to_string(), 13.5, color));
                        }
                        let gear = hub + Vec2::new(0.0, -7.0);
                        kit.centered(p, gear, (Slot::Gear, kit.bold("", 58.0, INK)));
                        p.spawn((
                            BackgroundColor(RULE),
                            Node {
                                left: px(hub.x - 31.0),
                                top: px(hub.y + 25.0),
                                width: px(62.0),
                                height: px(1.0),
                                ..absolute()
                            },
                        ));
                        let speed = hub + Vec2::new(0.0, 45.0);
                        kit.centered(p, speed, (Slot::Speed, kit.bold("", 32.0, INK)));
                        kit.centered(p, hub + Vec2::new(0.0, 68.0), kit.text("KM/H", 11.5, DIM));
                        let side = hub + Vec2::new(56.0, 12.0);
                        kit.centered(p, side, kit.text("TR/MIN", 7.5, DIM));
                        let rpm = hub + Vec2::new(54.0, 24.0);
                        kit.centered(p, rpm, (Slot::Rpm, kit.bold("", 11.0, INK)));
                        kit.centered(p, polar(50.0, 114.0), kit.bold("H", 10.0, DIM));
                        kit.centered(p, polar(130.0, 114.0), kit.bold("E", 10.0, DIM));
                    });
            });

        // Mentions en pied d'image.
        let node = Node {
            bottom: px(7.0),
            left: px(SAFE),
            right: px(SAFE),
            height: px(16.0),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            ..absolute()
        };
        commands.spawn((Part::Footer, hidden, node)).with_children(|p| {
            p.spawn((Slot::Credits, CreditLine, kit.text("", 10.0, DIM)));
            p.spawn((Slot::Fps, kit.text("", 10.0, DIM)));
        });

        commands
            .spawn((
                NoticeBox,
                GlobalZIndex(20),
                Node {
                    top: percent(42.0),
                    width: percent(100.0),
                    justify_content: JustifyContent::Center,
                    ..absolute()
                },
            ))
            .with_children(|p| {
                p.spawn(panel(Node {
                    padding: UiRect::axes(px(22.0), px(12.0)),
                    max_width: percent(80.0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(7.0),
                    ..default()
                }))
                .with_children(|b| {
                    b.spawn((NoticeText::Title, kit.text("", 22.0, INK)))
                        .insert(TextLayout::justify(Justify::Center));
                    b.spawn((NoticeText::Details, kit.text("", 11.5, DIM)))
                        .insert(TextLayout::justify(Justify::Center));
                });
            });
    });
}

/// Début de la zone rouge, juste sous le rupteur.
const RED_LINE: f32 = MAX_RPM - 200.0;
const REDS: Color = Color::srgb(0.93, 0.22, 0.20);

/// Visibilité et place des panneaux selon le réglage, la pause et les commandes tactiles.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn arrange(
    stage: Option<Res<Stage>>,
    settings: Res<Settings>,
    paused: Res<Paused>,
    photo: Res<Photo>,
    intro: Res<crate::intro::Intro>,
    touch: Res<TouchUi>,
    window: Single<&Window>,
    scale: Res<UiScale>,
    mut parts: Query<(&Part, &mut Visibility, &mut Node, Option<&mut UiTransform>)>,
) {
    let width = window.width() / scale.0;
    let hands = touch.shown && !paused.0;
    let announced = stage.as_deref().is_some_and(|s| callout(s).is_some());
    for (part, mut visible, mut node, transform) in &mut parts {
        if *part == Part::Always {
            continue;
        }
        let level = match part {
            Part::Timing | Part::Notes | Part::Cluster => settings.hud != HudLevel::Off,
            Part::Footer => true,
            _ => matches!(settings.hud, HudLevel::Full | HudLevel::Light),
        };
        // Le menu occupe le tiers gauche.
        let room = match part {
            Part::Timing | Part::Footer => !paused.0,
            Part::Vitals => !paused.0 && !touch.shown && width >= 1_020.0,
            Part::Progress => width >= 1_080.0,
            Part::Notes => announced,
            _ => true,
        };
        let show = stage.is_some() && level && room && !photo.active && !intro.is_blocking();
        visible.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
        if let Some(mut transform) = transform {
            // Entre les deux mains : à gauche des boutons de droite, un peu réduit.
            let vh = window.height() / scale.0 / 100.0;
            let shrink = if hands { 0.74 } else { 1.0 };
            // L'échelle s'applique depuis le centre : 314 × 186 px de maquette.
            let (right, bottom) = if hands {
                (56.0 * vh - 157.0 * (1.0 - shrink), 5.0 - 93.0 * (1.0 - shrink))
            } else {
                (SAFE, SAFE - 10.0)
            };
            let (right, bottom) = (px(right), px(bottom));
            if node.right != right || node.bottom != bottom {
                (node.right, node.bottom) = (right, bottom);
            }
            if transform.scale != Vec2::splat(shrink) {
                transform.scale = Vec2::splat(shrink);
            }
        }
    }
}

/// Transparence des panneaux de l'affichage ; ceux des menus gardent leur fond.
fn glass(
    settings: Res<Settings>,
    fresh: Query<(), Added<Pane>>,
    root: Single<Entity, With<HudRoot>>,
    children: Query<&Children>,
    mut panes: Query<(&mut BackgroundColor, &mut BorderColor), With<Pane>>,
) {
    if !settings.is_changed() && fresh.is_empty() {
        return;
    }
    let veil = settings.hud.veil();
    for entity in children.iter_descendants(*root) {
        if let Ok((mut back, mut edge)) = panes.get_mut(entity) {
            back.0 = PANEL.with_alpha(PANEL.alpha() * veil);
            *edge = BorderColor::all(EDGE.with_alpha(EDGE.alpha() * (0.35 + 0.65 * veil)));
        }
    }
}

/// Barre de progression : refaite quand le nombre d'intermédiaires change.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn progress(
    mut commands: Commands,
    stage: Option<Res<Stage>>,
    mut glyphs: ResMut<Assets<Glyph>>,
    mut built: Local<usize>,
    track: Single<Entity, With<Track>>,
    mut sectors: Query<(&Sector, &mut BackgroundColor), Without<Travelled>>,
    mut bars: Query<(&mut Node, &mut BackgroundColor), (With<Travelled>, Without<Marker>)>,
    mut marker: Query<&mut Node, (With<Marker>, Without<Travelled>)>,
) {
    let Some(stage) = stage else { return };
    let race = &stage.race;
    let n = race.splits.len();
    if *built != n {
        *built = n;
        commands.entity(*track).despawn_children().with_children(|t| {
            let mut icon = |shape, color| MaterialNode(glyphs.add(Glyph::new(shape, color)));
            let at = |k: usize| percent(100.0 * k as f32 / n as f32);
            for k in 0..n {
                t.spawn((
                    Sector(k),
                    BackgroundColor(FAINT),
                    Node {
                        left: at(k),
                        width: percent(100.0 / n as f32),
                        top: px(24.5),
                        height: px(4.0),
                        ..absolute()
                    },
                ));
            }
            t.spawn((
                Travelled,
                BackgroundColor(INK),
                Node { top: px(24.5), height: px(4.0), ..absolute() },
            ));
            for k in 0..=n {
                t.spawn((
                    BackgroundColor(INK),
                    Node {
                        left: at(k),
                        top: px(23.0),
                        margin: UiRect::left(px(-0.75)),
                        ..Node { position_type: PositionType::Absolute, ..size(1.5, 7.0) }
                    },
                ));
                let (shape, w, h) =
                    if k == n { (Shape::Flag, 15.0, 15.0) } else { (Shape::Pin, 12.0, 17.0) };
                let mut pin = t.spawn((
                    Node {
                        left: at(k),
                        top: px(5.0),
                        margin: UiRect::left(px(-0.5 * w)),
                        ..Node { position_type: PositionType::Absolute, ..size(w, h) }
                    },
                    icon(shape, INK),
                ));
                if k > 0 && k < n {
                    pin.insert(Dial::Pin(k - 1));
                }
            }
            t.spawn((
                Marker,
                Dial::Car,
                Node {
                    top: px(18.0),
                    margin: UiRect::left(px(-17.0)),
                    ..Node { position_type: PositionType::Absolute, ..size(34.0, 13.5) }
                },
                icon(Shape::Car, INK),
            ));
        });
        return;
    }
    let share = race.progress();
    let current = race.splits.iter().position(|s| s.is_none()).unwrap_or(n);
    for (sector, mut color) in &mut sectors {
        let wanted = match stage.standings.sector_delta(race, sector.0) {
            Some(d) if d <= 0.0 => GREEN,
            Some(_) => RED,
            None => Color::srgba(0.75, 0.80, 0.88, 0.28),
        };
        if color.0 != wanted {
            color.0 = wanted;
        }
    }
    // Un demi-pixel de maquette suffit : pas de remise en page à chaque image.
    let round = |v: f32| percent((v * 1_000.0).round() / 10.0);
    let from = (current as f32 / n as f32).min(share);
    let live_color = if race.phase != Phase::Ready && race.done() > 1.0 {
        let delta = race.time - stage.standings.leader(race.done());
        if delta <= 0.0 { GREEN } else { RED }
    } else {
        INK
    };
    for (mut bar, mut color) in &mut bars {
        let (left, width) = (round(from), round(share - from));
        if bar.left != left || bar.width != width {
            (bar.left, bar.width) = (left, width);
        }
        if color.0 != live_color {
            color.0 = live_color;
        }
    }
    for mut node in &mut marker {
        let left = round(share);
        if node.left != left {
            node.left = left;
        }
    }
}

fn callout(stage: &Stage) -> Option<Callout> {
    let line = &stage.world.line;
    if stage.race.phase == Phase::Finished {
        return None;
    }
    stage.pacenotes.callout(stage.race.distance, line.closed, line.length)
}

fn note(callout: &Option<Callout>, k: usize) -> Option<Note> {
    let c = callout.as_ref()?;
    if k == 0 { Some(c.primary) } else { c.then }
}

/// Teinte d'une carte : l'orange signale un virage à préparer, le rouge un très lent.
fn severity(grade: Grade) -> Color {
    match grade {
        Grade::Hairpin | Grade::One => Color::srgb(0.96, 0.40, 0.22),
        Grade::Six => Color::srgb(0.55, 0.82, 0.42),
        Grade::Crest | Grade::Surface(_) => Color::srgb(0.90, 0.92, 0.95),
        _ => ORANGE,
    }
}

#[allow(clippy::type_complexity)]
fn notes(
    stage: Option<Res<Stage>>,
    mut cards: Query<
        (&Card, &mut Visibility, &mut Node, &mut BorderColor),
        Without<ThenArrow>,
    >,
    mut arrow: Single<(&mut Visibility, &mut Node), (With<ThenArrow>, Without<Card>)>,
) {
    let Some(stage) = stage else { return };
    let call = callout(&stage);
    for (card, mut visible, mut node, mut border) in &mut cards {
        let note = note(&call, card.0);
        let (show, display) = if note.is_some() {
            (Visibility::Inherited, Display::Flex)
        } else {
            (Visibility::Hidden, Display::None)
        };
        visible.set_if_neq(show);
        if node.display != display {
            node.display = display;
        }
        if card.0 == 1 {
            arrow.0.set_if_neq(show);
            if arrow.1.display != display {
                arrow.1.display = display;
            }
        }
        let Some(note) = note else { continue };
        let color = severity(note.grade);
        if border.top != color {
            *border = BorderColor::all(color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn refresh(
    stage: Option<Res<Stage>>,
    settings: Res<Settings>,
    diagnostics: Res<DiagnosticsStore>,
    time: Res<Time>,
    mut fps_at: Local<f32>,
    mut texts: Query<(&Slot, &mut Text, &mut TextColor)>,
) {
    let Some(stage) = stage else { return };
    let (car, race) = (&stage.car, &stage.race);
    let now = time.elapsed_secs();
    let fps_due = now - *fps_at > 0.4;
    if fps_due {
        *fps_at = now;
    }
    let call = callout(&stage);
    let running = race.phase != Phase::Ready;
    let n = race.splits.len();
    let sector = race.splits.iter().position(|s| s.is_none()).map_or(n, |k| k + 1);
    let delta = race.time - stage.standings.leader(race.done());

    for (slot, mut text, mut color) in &mut texts {
        let value = match *slot {
            Slot::Stage => {
                let short = stage.region.split(',').next().unwrap_or("").trim();
                let name = stage.name.to_uppercase();
                if short.is_empty() || name.chars().count() + short.chars().count() > 28 {
                    name
                } else {
                    format!("{name}  |  {}", short.to_uppercase())
                }
            }
            Slot::Split => format!("SPLIT {sector}"),
            Slot::SplitCount => format!("/ {n}"),
            Slot::Clock => format_clock(race.time),
            Slot::Delta if running && race.done() > 1.0 => {
                tint(&mut color, if delta <= 0.0 { GREEN } else { RED });
                format!("{delta:+.2}s")
            }
            Slot::Delta => String::new(),
            Slot::Position if running => {
                format!("P{}", stage.standings.position(race.done(), race.time))
            }
            Slot::Position => "P–".into(),
            Slot::PositionCount => format!("/ {FIELD}"),
            Slot::Distance => call.as_ref().map_or_else(String::new, |c| {
                let step = if c.distance > 50.0 { 10.0 } else { 5.0 };
                format!("{:.0}m", (c.distance / step).round() * step)
            }),
            Slot::NoteLabel(k) => match note(&call, k) {
                Some(note) => {
                    tint(&mut color, severity(note.grade));
                    note.label()
                }
                None => String::new(),
            },
            Slot::NoteDetail(k) => note(&call, k).map_or_else(String::new, |note| {
                let detail = note.detail();
                if k == 1 && !detail.is_empty() { format!("puis {detail}") } else { detail }
            }),
            Slot::Surface => {
                format!(
                    "{}  •  {:.0}°C",
                    car.wheels[0].surface.label().to_uppercase(),
                    stage.road()
                )
            }
            Slot::Air => format!("AIR : {:.0}°C", car.condition.air),
            Slot::Grip => format!("ADHÉRENCE : {:.0}%", car.grip() * 100.0),
            Slot::TyreTemp(i) => format!("{:.0}°C", car.condition.tyres[i].temp),
            Slot::Throttle => format!("{:.0}%", stage.controls.throttle * 100.0),
            Slot::Brake => format!("{:.0}%", stage.controls.brake * 100.0),
            Slot::Gear => {
                if car.gear < 0 {
                    "R".into()
                } else {
                    car.gear.to_string()
                }
            }
            Slot::Speed => format!("{:.0}", (car.forward_speed() * 3.6).abs()),
            Slot::Rpm => {
                let rpm = (car.rpm / 10.0).round() as i32 * 10;
                format!("{}\u{202f}{:03}", rpm / 1000, rpm % 1000)
            }
            Slot::Boost => {
                let (label, tone) = match car.condition.boost() {
                    Boost::Ready => ("PRÊT", GREEN),
                    Boost::Active => ("ACTIF", ORANGE),
                    Boost::Charging => ("CHARGE", RED),
                };
                tint(&mut color, tone);
                label.into()
            }
            Slot::Fuel => format!("{:.1} L", car.condition.fuel),
            Slot::Credits => stage.credits.clone(),
            Slot::Fps if settings.hud == HudLevel::Off => String::new(),
            Slot::Fps if fps_due => diagnostics
                .get(&FrameTimeDiagnosticsPlugin::FPS)
                .and_then(|d| d.smoothed())
                .map_or_else(String::new, |v| format!("{v:.0} i/s")),
            Slot::Fps => continue,
        };
        put(&mut text, &value);
    }
}

fn dials(
    stage: Option<Res<Stage>>,
    settings: Res<Settings>,
    mut glyphs: ResMut<Assets<Glyph>>,
    dials: Query<(&Dial, &MaterialNode<Glyph>)>,
) {
    let Some(stage) = stage else { return };
    let (car, race, state) = (&stage.car, &stage.race, &stage.car.condition);
    let call = callout(&stage);
    let c = &stage.controls;
    // Le fond du compte-tours suit la transparence des panneaux.
    let disk = INK.with_alpha(settings.hud.veil());
    let bar = |v: f32, color: Color| Glyph::new(Shape::Bar, color).value(v.clamp(0.0, 1.0));
    let column = |v: f32, color: Color| Glyph::new(Shape::Column, color).value(v.clamp(0.0, 1.0));
    for (dial, node) in &dials {
        let value = match *dial {
            Dial::Pin(k) => {
                let color = match stage.standings.split_delta(race, k) {
                    Some(d) if d <= 0.0 => GREEN,
                    Some(_) => RED,
                    None => INK,
                };
                Glyph::new(Shape::Pin, color)
            }
            Dial::Car => continue,
            Dial::Note(k) => match note(&call, k) {
                Some(note) => {
                    let color = severity(note.grade);
                    match note.grade {
                        Grade::Crest => Glyph::new(Shape::Crest, color),
                        Grade::Surface(_) => Glyph::new(Shape::Surface, color),
                        grade => Glyph::bend(grade.turn(), note.right, color),
                    }
                }
                None => Glyph::new(Shape::None, INK),
            },
            Dial::Plan => {
                let mut g = Glyph::new(Shape::Plan, INK);
                g.q = Vec4::from_array(state.tyres.map(|t| t.temp.round()));
                g
            }
            Dial::Suspension => bar((0..4).map(|i| car.compression(i)).sum::<f32>() / 4.0, INK),
            Dial::Turbo => bar(car.turbo(), INK),
            // Poussée en orange, récupération en vert.
            Dial::Hybrid => {
                let color = if state.electric < 0.0 { GREEN } else { ORANGE };
                bar(
                    state.electric.abs() / 100_000.0,
                    if state.electric == 0.0 { INK } else { color },
                )
            }
            Dial::Brakes => {
                let hottest = state.brakes.iter().copied().fold(0.0, f32::max);
                let share = hottest / crate::condition::BRAKE_FADE;
                bar(share, if share > 0.9 { RED } else { INK })
            }
            Dial::Throttle => column(c.throttle, GREEN),
            Dial::Brake => column(c.brake, Color::srgb(0.80, 0.16, 0.16)),
            Dial::Handbrake => column(c.handbrake as i8 as f32, BLUE),
            Dial::Steering => Glyph::new(Shape::Steering, INK).value(c.steer),
            Dial::Battery => {
                let color = match state.battery {
                    b if b < 0.25 => RED,
                    b if b < 0.5 => ORANGE,
                    _ => INK,
                };
                Glyph::new(Shape::Cells, color).value(state.battery).params(9.0, 0.0)
            }
            Dial::Fuel => Glyph::new(Shape::Tank, INK).value(state.fuel / TANK),
            Dial::Tachometer => Glyph::new(Shape::Tachometer, disk)
                .value(car.rpm / 1_000.0)
                .params(RED_LINE / 1_000.0, (state.fuel / TANK * 500.0).round() / 500.0),
        };
        draw(&mut glyphs, node, value);
    }
}

/// `F1` affiche les sources complètes en jeu.
fn notice(
    notice: Res<Notice>,
    stage: Option<Res<Stage>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut sources: Local<bool>,
    mut bubble: Single<(&mut Visibility, &mut Node), With<NoticeBox>>,
    mut texts: Query<(&NoticeText, &mut Text)>,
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
    let top = percent(if stage.is_some() { 30.0 } else { 38.0 });
    if bubble.1.top != top {
        bubble.1.top = top;
    }
    for (field, mut text) in &mut texts {
        put(&mut text, if *field == NoticeText::Title { title } else { details });
    }
}

/// La mention courte s'estompe une fois lue.
fn fade_credits(
    time: Res<Time>,
    line: Single<(Ref<Text>, &mut TextColor), With<CreditLine>>,
    mut shown: Local<f32>,
) {
    let (text, mut color) = line.into_inner();
    if text.is_changed() {
        *shown = time.elapsed_secs();
    }
    let left = 1.0 - ((time.elapsed_secs() - *shown - 8.0) / 1.5).clamp(0.0, 1.0);
    tint(&mut color, DIM.with_alpha(DIM.alpha() * left));
}
