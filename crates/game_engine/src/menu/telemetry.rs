//! Page « Télémétrie et classement » : tracés dessinés une fois à l'ouverture.

use crate::hud::kit::*;
use crate::race::format_clock;
use crate::stage::Stage;
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

const W: f32 = 700.0;
const SPEED_H: f32 = 190.0;
const PEDAL_H: f32 = 84.0;

pub(super) fn spawn(
    parent: &mut ChildSpawnerCommands,
    kit: &Kit,
    stage: &Stage,
    images: &mut Assets<Image>,
    scale: f32,
) {
    let race = &stage.race;
    let rows = stage.standings.table(race.done(), race.time);
    let best = rows[0].time;
    parent.spawn(Node { column_gap: px(28.0), ..default() }).with_children(|page| {
        page.spawn(Node { flex_direction: FlexDirection::Column, width: px(390.0), ..default() })
            .with_children(|c| {
                let km = race.done() / 1_000.0;
                c.spawn(kit.text(format!("CLASSEMENT AU KM {km:.2}"), 12.0, DIM));
                for r in &rows {
                    let ink = if r.player { ORANGE } else { INK };
                    let gap = r.time - best;
                    let gap = if gap > 0.0 { format!("+{gap:.2}s") } else { String::new() };
                    c.spawn((
                        BorderColor::all(RULE.with_alpha(0.14)),
                        Node {
                            height: px(24.5),
                            align_items: AlignItems::Center,
                            border: UiRect::bottom(px(1.0)),
                            ..default()
                        },
                    ))
                    .with_children(|l| {
                        let mut cell = |w: f32, right: bool, text: String, color: Color| {
                            l.spawn(Node {
                                width: px(w),
                                justify_content: if right {
                                    JustifyContent::End
                                } else {
                                    JustifyContent::Start
                                },
                                ..default()
                            })
                            .with_child(kit.text(text, 13.0, color));
                        };
                        cell(30.0, false, format!("{}.", r.rank), ink);
                        cell(180.0, false, r.name.into(), ink);
                        cell(85.0, true, format_clock(r.time), ink);
                        cell(90.0, true, gap, if r.player { ORANGE } else { RED });
                    });
                }
            });
        page.spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(4.0), ..default() })
            .with_children(|c| {
                let samples = &stage.telemetry.samples;
                if samples.len() < 2 {
                    c.spawn(kit.text(
                        "Aucune mesure : franchissez d'abord la ligne de départ.",
                        13.0,
                        DIM,
                    ));
                } else {
                    let top = samples.iter().map(|s| s.speed).fold(0.0, f32::max);
                    let limit = ((top / 50.0).floor() + 1.0) * 50.0;
                    let x = |d: f32| d / race.length();
                    let marks: Vec<f32> = race.marks().map(x).collect();
                    let title = format!("VITESSE — max {top:.0} km/h, échelle 0 à {limit:.0}");
                    let speed: Vec<_> =
                        samples.iter().map(|s| (x(s.distance), s.speed / limit)).collect();
                    let gas: Vec<_> = samples.iter().map(|s| (x(s.distance), s.throttle)).collect();
                    let brake: Vec<_> = samples.iter().map(|s| (x(s.distance), s.brake)).collect();
                    for (title, curve, height, color, lines) in [
                        (title, speed, SPEED_H, INK, (limit / 50.0) as u32),
                        ("ACCÉLÉRATEUR — 0 à 100 %".into(), gas, PEDAL_H, GREEN, 2),
                        ("FREIN — 0 à 100 %".into(), brake, PEDAL_H, RED, 2),
                    ] {
                        c.spawn(kit.text(title, 11.0, DIM));
                        let image =
                            plot(&curve, &marks, lines, color, Vec2::new(W, height) * scale);
                        c.spawn((
                            ImageNode::new(images.add(image)),
                            Node { width: px(W), height: px(height), ..default() },
                        ));
                    }
                }
                // Intermédiaires sous leurs repères.
                c.spawn(Node { width: px(W), ..default() }).with_children(|r| {
                    for k in 0..race.splits.len() {
                        r.spawn(Node {
                            flex_direction: FlexDirection::Column,
                            align_items: AlignItems::End,
                            width: percent(100.0 / race.splits.len() as f32),
                            ..default()
                        })
                        .with_children(|s| {
                            s.spawn(kit.text(format!("SPLIT {}", k + 1), 10.5, FAINT));
                            let time = race.splits[k].map_or("—".into(), format_clock);
                            s.spawn(kit.bold(time, 12.5, INK));
                            let delta = stage.standings.split_delta(race, k);
                            let tone = if delta.is_some_and(|d| d <= 0.0) { GREEN } else { RED };
                            let delta = delta.map_or(String::new(), |d| format!("{d:+.2}s"));
                            s.spawn(kit.text(delta, 11.5, tone));
                        });
                    }
                });
            });
    });
}

/// Courbe pleine sur fond quadrillé, lissée au quart de pixel.
fn plot(curve: &[(f32, f32)], marks: &[f32], lines: u32, color: Color, size: Vec2) -> Image {
    let (w, h) = (size.x.round().max(16.0) as usize, size.y.round().max(16.0) as usize);
    let ink = color.to_srgba();
    let mut data = vec![0u8; w * h * 4];
    let mut k = 0;
    let end = curve.last().map_or(0.0, |c| c.0);
    let value = |x: f32, k: &mut usize| {
        while *k + 2 < curve.len() && curve[*k + 1].0 < x {
            *k += 1;
        }
        let (a, b) = (curve[*k], curve[*k + 1]);
        a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0)
    };
    let mut before = None;
    let thick = (size.y / 110.0).max(1.4);
    for x in 0..w {
        let at = (x as f32 + 0.5) / w as f32;
        let level = (at <= end && at >= curve[0].0)
            .then(|| (1.0 - value(at, &mut k).clamp(0.0, 1.0)) * (h as f32 - 2.0 * thick) + thick);
        let (lo, hi) = match (level, before) {
            (Some(a), Some(b)) => (f32::min(a, b), f32::max(a, b)),
            (Some(a), None) => (a, a),
            _ => (0.0, 0.0),
        };
        before = level;
        let mark = marks.iter().any(|m| (m * w as f32 - x as f32 - 0.5).abs() <= 0.75);
        for y in 0..h {
            let py = y as f32 + 0.5;
            let grid = (0..=lines)
                .any(|i| (i as f32 / lines as f32 * (h as f32 - 1.0) + 0.5 - py).abs() < 0.6);
            let mut rgba = [0.03, 0.04, 0.06, 0.55];
            let mut paint = |c: [f32; 3], a: f32| {
                for i in 0..3 {
                    rgba[i] += (c[i] - rgba[i]) * a;
                }
                rgba[3] += (1.0 - rgba[3]) * a;
            };
            if grid {
                paint([0.75, 0.80, 0.88], 0.20);
            }
            if mark {
                paint([0.965, 0.62, 0.22], 0.55);
            }
            if let Some(level) = level {
                let c = [ink.red, ink.green, ink.blue];
                if py > level {
                    paint(c, 0.16);
                }
                let gap = (lo - py).max(py - hi).max(0.0);
                paint(c, (thick * 0.5 + 0.5 - gap).clamp(0.0, 1.0));
            }
            let i = (y * w + x) * 4;
            data[i..i + 4].copy_from_slice(&rgba.map(|v| (v * 255.0 + 0.5) as u8));
        }
    }
    Image::new(
        Extent3d { width: w as u32, height: h as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}
