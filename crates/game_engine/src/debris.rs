//! Gravillons et mottes projetés par les roues : un maillage partagé, des instances
//! recyclées, un rebond sur le sol.

use crate::Quality;
use crate::menu::Paused;
use crate::settings::Settings;
use crate::stage::{Frozen, Stage, Tick};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use track_core::SurfaceType;

const POOL: usize = 300;
const LIFE: f32 = 1.5;
const GRAVITY: f32 = 9.81;

#[derive(Component, Default)]
struct Stone {
    vel: Vec3,
    spin: Vec3,
    /// Temps restant ; nul : libre.
    left: f32,
    bounced: bool,
}

#[derive(Resource)]
struct Kit {
    grit: Handle<StandardMaterial>,
    mud: Handle<StandardMaterial>,
    owed: [f32; 4],
    noise: u32,
    next: usize,
    pool: Vec<Entity>,
}

impl Kit {
    fn random(&mut self) -> f32 {
        self.noise = self.noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.noise >> 8) as f32 / (1 << 24) as f32
    }
}

pub struct DebrisPlugin;

impl Plugin for DebrisPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn).add_systems(Update, fly.in_set(Tick::Show));
    }
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(Cuboid::new(1.0, 0.65, 0.8));
    let mut solid = |color| {
        materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.95,
            reflectance: 0.2,
            ..default()
        })
    };
    let grit = solid(Color::srgb(0.28, 0.25, 0.22));
    let mud = solid(Color::srgb(0.16, 0.12, 0.08));
    let pool = (0..POOL)
        .map(|_| {
            commands
                .spawn((
                    Stone::default(),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(grit.clone()),
                    Transform::default(),
                    Visibility::Hidden,
                    NotShadowCaster,
                ))
                .id()
        })
        .collect();
    commands.insert_resource(Kit { grit, mud, owed: [0.0; 4], noise: 7, next: 0, pool });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn fly(
    time: Res<Time>,
    stage: Res<Stage>,
    quality: Res<Quality>,
    frozen: Res<Frozen>,
    paused: Res<Paused>,
    settings: Res<Settings>,
    mut kit: ResMut<Kit>,
    mut stones: Query<(
        &mut Stone,
        &mut Transform,
        &mut Visibility,
        &mut MeshMaterial3d<StandardMaterial>,
    )>,
) {
    if frozen.0 || paused.0 {
        return;
    }
    let dt = time.delta_secs().min(0.05);
    for (mut stone, mut at, mut seen, _) in &mut stones {
        if stone.left <= 0.0 {
            continue;
        }
        stone.left -= dt;
        stone.vel.y -= GRAVITY * dt;
        at.translation += stone.vel * dt;
        at.rotate(Quat::from_scaled_axis(stone.spin * dt));
        let ground = stage.world.ground(at.translation.x, at.translation.z).height;
        if at.translation.y < ground && stone.vel.y < 0.0 {
            at.translation.y = ground;
            if stone.bounced {
                stone.vel = Vec3::ZERO;
                stone.spin = Vec3::ZERO;
            } else {
                stone.bounced = true;
                stone.vel *= vec3(0.55, -0.3, 0.55);
            }
        }
        if stone.left <= 0.0 {
            seen.set_if_neq(Visibility::Hidden);
        }
    }

    let budget = match *quality {
        _ if !settings.particles => 0,
        Quality::Low => 0,
        Quality::Medium => 120,
        Quality::High | Quality::Ultra => POOL,
    };
    let car = &stage.car;
    let speed = car.vel.length();
    let back = -car.forward() * car.forward_speed().signum();
    for (i, wheel) in car.wheels.iter().enumerate() {
        let (rate, muddy) = match wheel.surface {
            SurfaceType::Asphalt => (0.0, false),
            SurfaceType::Gravel => (1.4, false),
            SurfaceType::Dirt => (1.15, true),
            SurfaceType::Grass => (0.35, true),
        };
        if budget == 0 || !wheel.grounded || rate == 0.0 {
            continue;
        }
        // Les roues arrière arrachent le plus de gravier/mottes.
        let axle = if i < 2 { 0.45 } else { 1.25 };
        let effort = (speed * 1.3 + wheel.slip_speed * 5.8) * axle;
        kit.owed[i] += (rate * effort * dt).min(5.0);
        while kit.owed[i] >= 1.0 {
            kit.owed[i] -= 1.0;
            kit.next = (kit.next + 1) % budget;
            let entity = kit.pool[kit.next];
            let spread = Vec3::from([(); 3].map(|_| kit.random() - 0.5));
            let size = 0.018 + 0.062 * kit.random().powi(2);
            let lift = 0.8 + (1.5 + 0.08 * speed) * kit.random();
            let Ok((mut stone, mut at, mut seen, mut material)) = stones.get_mut(entity) else {
                continue;
            };
            *stone = Stone {
                vel: car.vel * 0.35
                    + back * (0.1 * speed + wheel.slip_speed * 0.4)
                    + spread * 2.5
                    + Vec3::Y * lift,
                spin: spread * 30.0,
                left: LIFE,
                bounced: false,
            };
            *at = Transform {
                translation: wheel.contact + Vec3::Y * 0.08 + spread * 0.2,
                rotation: Quat::from_scaled_axis(spread * 6.0),
                scale: Vec3::splat(size),
            };
            seen.set_if_neq(Visibility::Inherited);
            material.0 = if muddy { kit.mud.clone() } else { kit.grit.clone() };
        }
    }
}
