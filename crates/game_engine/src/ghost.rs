//! Fantôme du meilleur temps (enregistrement et lecture interpolée).

use crate::camera::CameraRig;
use crate::car;
use crate::race::Phase;
use crate::stage::{Frozen, Stage, Tick};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

const SAMPLE_DT: f32 = 1.0 / 15.0;
const MAX_SAMPLES: usize = 12_000;

#[derive(Clone, Copy)]
struct GhostSample {
    time: f32,
    pos: Vec3,
    rot: Quat,
}

#[derive(Resource, Default)]
pub struct Ghost {
    best: Vec<GhostSample>,
    current: Vec<GhostSample>,
    next_at: f32,
    last_phase: Option<Phase>,
    last_laps: u32,
    /// Position actuelle du fantôme, pour la mini-carte.
    pub position: Option<Vec3>,
}

#[derive(Component)]
struct GhostBody;

pub struct GhostPlugin;

impl Plugin for GhostPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Ghost>()
            .add_systems(Startup, spawn)
            .add_systems(Update, update.in_set(Tick::Show));
    }
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        GhostBody,
        Mesh3d(meshes.add(car::ghost_mesh())),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(0.35, 0.85, 1.0, 0.28),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        })),
        Transform::default(),
        Visibility::Hidden,
        NotShadowCaster,
    ));
}

fn sample_at(samples: &[GhostSample], time: f32) -> Option<(Vec3, Quat)> {
    let first = samples.first()?;
    let last = samples.last()?;
    if time <= first.time {
        return Some((first.pos, first.rot));
    }
    if time >= last.time {
        return Some((last.pos, last.rot));
    }
    let idx = samples.partition_point(|s| s.time < time);
    let (a, b) = (samples[idx - 1], samples[idx]);
    let t = ((time - a.time) / (b.time - a.time).max(1e-4)).clamp(0.0, 1.0);
    Some((a.pos.lerp(b.pos, t), a.rot.slerp(b.rot, t)))
}

fn update(
    stage: Res<Stage>,
    frozen: Res<Frozen>,
    rig: Res<CameraRig>,
    mut ghost: ResMut<Ghost>,
    body: Single<(&mut Transform, &mut Visibility), With<GhostBody>>,
) {
    let race = &stage.race;
    // Nouvelle manche ou nouveau tour : on archive si le temps est un record.
    if race.laps > ghost.last_laps {
        ghost.last_laps = race.laps;
        if race.best == race.last && ghost.current.len() >= 2 {
            ghost.best = std::mem::take(&mut ghost.current);
        } else {
            ghost.current.clear();
        }
        ghost.next_at = 0.0;
    } else if race.phase == Phase::Ready && ghost.last_phase != Some(Phase::Ready) {
        ghost.current.clear();
        ghost.next_at = 0.0;
    }
    ghost.last_phase = Some(race.phase);

    if !frozen.0 && race.phase == Phase::Running && race.time >= ghost.next_at {
        if ghost.current.len() < MAX_SAMPLES {
            ghost.current.push(GhostSample {
                time: race.time,
                pos: stage.car.visual_pos(),
                rot: stage.car.rot,
            });
        }
        ghost.next_at = race.time + SAMPLE_DT;
    }

    let (mut transform, mut visible) = body.into_inner();
    if race.phase == Phase::Running
        && let Some((pos, rot)) = sample_at(&ghost.best, race.time)
    {
        ghost.position = Some(pos);
        *transform = Transform { translation: pos, rotation: rot, scale: Vec3::ONE };
        let show = pos.distance(stage.car.visual_pos()) >= 2.8 && !rig.is_onboard();
        visible.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
    } else {
        ghost.position = None;
        visible.set_if_neq(Visibility::Hidden);
    }
}
