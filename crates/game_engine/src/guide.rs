//! Trajectoire conseillée : chevrons peints sur la route, du vert au rouge selon le
//! freinage nécessaire pour passer la suite.

use crate::camera::CameraKind;
use crate::settings::Settings;
use crate::stage::{Stage, Tick};
use bevy::asset::RenderAssetUsages;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use std::sync::Arc;
use track_core::Centerline;

const COUNT: usize = 26;
const SPACING: f32 = 4.0;
/// Marge entre la trajectoire et le bord de la chaussée (m).
const EDGE: f32 = 1.35;

/// Paliers d'opacité, du plus proche au plus lointain.
const FADES: [f32; 4] = [0.30, 0.62, 0.46, 0.22];

#[derive(Component)]
struct Chevron(usize);

/// Teintes : libre, à surveiller, freiner ; une par palier.
#[derive(Resource)]
struct Paints([[Handle<StandardMaterial>; FADES.len()]; 3]);

#[derive(Resource, Default)]
struct Path {
    world: usize,
    /// Décalage latéral par échantillon de l'axe, positif à droite.
    offsets: Vec<f32>,
}

pub struct GuidePlugin;

impl Plugin for GuidePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Path>()
            .add_systems(Startup, spawn)
            .add_systems(Update, update.in_set(Tick::Show));
    }
}

fn chevron() -> Mesh {
    // Pointe vers l'avant (−Z), 1,7 m de large.
    let (w, sweep, thick) = (0.85, 0.42, 0.30);
    let positions = vec![
        [-w, 0.0, sweep],
        [0.0, 0.0, 0.0],
        [w, 0.0, sweep],
        [w, 0.0, sweep + thick],
        [0.0, 0.0, thick],
        [-w, 0.0, sweep + thick],
    ];
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; 6])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 6])
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_indices(Indices::U16(vec![0, 5, 4, 0, 4, 1, 1, 4, 3, 1, 3, 2]))
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let tints = [(0.42, 1.0, 0.58), (0.92, 0.98, 1.0), (1.0, 0.22, 0.14)];
    let paints = tints.map(|(r, g, b)| {
        FADES.map(|a| {
            materials.add(StandardMaterial {
                base_color: Color::srgba(r, g, b, a),
                alpha_mode: AlphaMode::Blend,
                perceptual_roughness: 0.8,
                // Lisible aussi dans l'ombre des arbres.
                emissive: LinearRgba::rgb(r * r, g * g, b * b) * 900.0,
                depth_bias: 12.0,
                double_sided: true,
                cull_mode: None,
                ..default()
            })
        })
    });
    let mesh = meshes.add(chevron());
    for k in 0..COUNT {
        commands.spawn((
            Chevron(k),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(paints[0][0].clone()),
            Transform::default(),
            Visibility::Hidden,
            NotShadowCaster,
            NotShadowReceiver,
        ));
    }
    commands.insert_resource(Paints(paints));
}

/// Bande élastique tendue dans la chaussée : coupe les virages et élargit l'entrée.
fn racing_line(line: &Centerline) -> Vec<f32> {
    let s = &line.samples;
    let n = s.len();
    let mut offsets = vec![0.0f32; n];
    if n < 5 {
        return offsets;
    }
    let place = |i: usize, o: f32| {
        Vec2::new(s[i].pos[0] + s[i].right[0] * o, s[i].pos[2] + s[i].right[1] * o)
    };
    // Des grands écarts vers les petits : la tension se propage vite.
    for reach in [16usize, 8, 4, 2] {
        for _ in 0..30 {
            for i in 0..n {
                let (a, b) = if line.closed {
                    ((i + n - reach % n) % n, (i + reach) % n)
                } else if i >= reach && i + reach < n {
                    (i - reach, i + reach)
                } else {
                    continue;
                };
                let mid = (place(a, offsets[a]) + place(b, offsets[b])) * 0.5;
                let pull = mid - Vec2::new(s[i].pos[0], s[i].pos[2]);
                let wanted = pull.dot(Vec2::from(s[i].right));
                let limit = (0.5 * s[i].width - EDGE).max(0.0);
                offsets[i] += 0.7 * (wanted.clamp(-limit, limit) - offsets[i]);
            }
        }
    }
    offsets
}

/// Décélération (m/s²) pour respecter toutes les vitesses visées après `distance`.
fn braking(stage: &Stage, distance: f32, speed: f32) -> f32 {
    let line = &stage.world.line;
    let here = stage.race.distance;
    let gap = (distance - here).max(4.0);
    let wanted = stage.pilot.target(line, distance);
    (speed * speed - wanted * wanted) / (2.0 * gap)
}

#[allow(clippy::too_many_arguments)]
fn update(
    stage: Res<Stage>,
    settings: Res<Settings>,
    rig: Res<crate::camera::CameraRig>,
    paints: Res<Paints>,
    mut path: ResMut<Path>,
    mut chevrons: Query<(
        &Chevron,
        &mut Transform,
        &mut Visibility,
        &mut MeshMaterial3d<StandardMaterial>,
    )>,
) {
    let line = &stage.world.line;
    let world = Arc::as_ptr(&stage.world) as usize;
    if path.world != world {
        *path = Path { world, offsets: racing_line(line) };
    }
    let speed = stage.car.forward_speed().max(0.0);
    // Laisse la voiture dégagée, même vue de derrière.
    let near = stage.race.distance + 5.0;
    let first = (near / SPACING).ceil();
    let grip = 9.81 * stage.car.grip();
    for (Chevron(k), mut at, mut visible, mut paint) in &mut chevrons {
        let slot = first + *k as f32;
        let mut distance = slot * SPACING;
        let ends = !line.closed && distance > line.length - 1.0;
        if !settings.line || ends || rig.kind() == CameraKind::Aerial {
            visible.set_if_neq(Visibility::Hidden);
            continue;
        }
        let need = braking(&stage, distance, speed);
        if line.closed {
            distance = distance.rem_euclid(line.length);
        }
        let s = line.sample_at(distance);
        let i = ((distance / line.step) as usize).min(path.offsets.len() - 1);
        let next = if line.closed { (i + 1) % path.offsets.len() } else { i + 1 };
        let next = next.min(path.offsets.len() - 1);
        let t = (distance / line.step).fract();
        let lateral = path.offsets[i] + (path.offsets[next] - path.offsets[i]) * t;
        let p = Vec3::from(s.offset(lateral));
        let hit = stage.world.ground(p.x, p.z);
        let n = Vec3::from(hit.normal).normalize_or(Vec3::Y);
        let slope = (path.offsets[next] - path.offsets[i]) / line.step;
        let fwd = Vec2::from(s.forward) + Vec2::from(s.right) * slope;
        let place = Transform::from_translation(Vec3::new(p.x, hit.height, p.z) + n * 0.025)
            .looking_to(Vec3::new(fwd.x, 0.0, fwd.y), n);
        // Ne réécrit que les chevrons qui ont changé de place.
        if at.translation.distance_squared(place.translation) > 1e-6 {
            *at = place;
        }
        let tone = match need / grip {
            x if x < 0.12 => 0,
            x if x < 0.45 => 1,
            _ => 2,
        };
        let fade = match distance - stage.race.distance {
            d if d < 9.0 => 0,
            _ if *k < COUNT / 2 => 1,
            _ if *k < COUNT * 3 / 4 => 2,
            _ => 3,
        };
        let wanted = &paints.0[tone][fade];
        if paint.0 != *wanted {
            paint.0 = wanted.clone();
        }
        visible.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn racing_line_stays_on_the_road_and_straightens_bends() {
        let line = Centerline::build(&track_core::demo_project()).unwrap();
        let offsets = racing_line(&line);
        for (o, s) in offsets.iter().zip(&line.samples) {
            assert!(o.abs() <= 0.5 * s.width - EDGE + 1e-3);
        }
        let length = |o: &dyn Fn(usize) -> f32| -> f32 {
            let p = |i: usize| Vec3::from(line.samples[i].offset(o(i)));
            (1..line.samples.len()).map(|i| p(i).distance(p(i - 1))).sum()
        };
        assert!(length(&|i| offsets[i]) < length(&|_| 0.0));
    }
}
