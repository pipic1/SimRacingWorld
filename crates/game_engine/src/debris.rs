//! Gravillons et mottes projetés par les roues : un maillage partagé, des instances
//! recyclées, un rebond sur le sol.

use crate::Quality;
use crate::menu::Paused;
use crate::settings::Settings;
use crate::stage::{Frozen, Stage, Tick};
use bevy::asset::RenderAssetUsages;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use track_core::SurfaceType;

const POOL: usize = 140;
const LIFE: f32 = 0.85;
const GRAVITY: f32 = 13.5;

#[derive(Component, Default)]
struct Stone {
    vel: Vec3,
    spin: Vec3,
    /// Temps restant ; nul : libre.
    left: f32,
    bounced: bool,
    settled: bool,
}

#[derive(Resource)]
struct Kit {
    grit: Handle<StandardMaterial>,
    dark_grit: Handle<StandardMaterial>,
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

/// Caillou anguleux à 20 facettes (icosaèdre déformé) : remplace les cubes gris irréalistes.
fn pebble_mesh() -> Mesh {
    let t = (1.0 + 5.0_f32.sqrt()) * 0.5;
    let raw = [
        vec3(-1.0, t, 0.0),
        vec3(1.0, t, 0.0),
        vec3(-1.0, -t, 0.0),
        vec3(1.0, -t, 0.0),
        vec3(0.0, -1.0, t),
        vec3(0.0, 1.0, t),
        vec3(0.0, -1.0, -t),
        vec3(0.0, 1.0, -t),
        vec3(t, 0.0, -1.0),
        vec3(t, 0.0, 1.0),
        vec3(-t, 0.0, -1.0),
        vec3(-t, 0.0, 1.0),
    ];
    let scale = [0.92, 1.08, 0.84, 1.04, 1.12, 0.88, 0.96, 1.06, 0.82, 1.10, 0.90, 1.02];
    let verts: [Vec3; 12] = std::array::from_fn(|i| {
        let p = raw[i].normalize() * scale[i];
        vec3(p.x * 1.15, p.y * 0.72, p.z * 0.95)
    });
    let faces: [[usize; 3]; 20] = [
        [0, 11, 5],
        [0, 5, 1],
        [0, 1, 7],
        [0, 7, 10],
        [0, 10, 11],
        [1, 5, 9],
        [5, 11, 4],
        [11, 10, 2],
        [10, 7, 6],
        [7, 1, 8],
        [3, 9, 4],
        [3, 4, 2],
        [3, 2, 6],
        [3, 6, 8],
        [3, 8, 9],
        [4, 9, 5],
        [2, 4, 11],
        [6, 2, 10],
        [8, 6, 7],
        [9, 8, 1],
    ];
    let mut positions = Vec::with_capacity(faces.len() * 3);
    let mut normals = Vec::with_capacity(faces.len() * 3);
    let mut uvs = Vec::with_capacity(faces.len() * 3);
    let mut indices = Vec::with_capacity(faces.len() * 3);
    for (f, [ia, ib, ic]) in faces.into_iter().enumerate() {
        let (a, mut b, mut c) = (verts[ia], verts[ib], verts[ic]);
        let mut n = (b - a).cross(c - a).normalize_or_zero();
        if n.dot(a) < 0.0 {
            std::mem::swap(&mut b, &mut c);
            n = -n;
        }
        let base = (f * 3) as u32;
        positions.extend([a.to_array(), b.to_array(), c.to_array()]);
        normals.extend([n.to_array(); 3]);
        uvs.extend([[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]);
        indices.extend([base, base + 1, base + 2]);
    }
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U32(indices))
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(pebble_mesh());
    let mut solid = |color| {
        materials.add(StandardMaterial {
            base_color: color,
            perceptual_roughness: 0.96,
            reflectance: 0.12,
            ..default()
        })
    };
    let grit = solid(Color::srgb(0.145, 0.130, 0.112));
    let dark_grit = solid(Color::srgb(0.088, 0.082, 0.076));
    let mud = solid(Color::srgb(0.082, 0.062, 0.044));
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
    commands.insert_resource(Kit {
        grit,
        dark_grit,
        mud,
        owed: [0.0; 4],
        noise: 7,
        next: 0,
        pool,
    });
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
        if stone.left <= 0.0 {
            seen.set_if_neq(Visibility::Hidden);
            continue;
        }
        if stone.settled {
            continue;
        }
        stone.vel.y -= GRAVITY * dt;
        at.translation += stone.vel * dt;
        at.rotate(Quat::from_scaled_axis(stone.spin * dt));
        let ground = stage.world.ground(at.translation.x, at.translation.z).height;
        if at.translation.y < ground && stone.vel.y < 0.0 {
            at.translation.y = ground + 0.008;
            if stone.bounced {
                stone.vel = Vec3::ZERO;
                stone.spin = Vec3::ZERO;
                stone.settled = true;
                stone.left = stone.left.min(0.18);
            } else {
                stone.bounced = true;
                stone.vel *= vec3(0.45, -0.25, 0.45);
                stone.spin *= 0.45;
            }
        }
    }

    let budget = match *quality {
        _ if !settings.particles => 0,
        Quality::Low => 0,
        Quality::Medium => 64,
        Quality::High | Quality::Ultra => POOL,
    };
    let car = &stage.car;
    let speed = car.vel.length();
    let dir = if car.forward_speed() < -0.5 { 1.0 } else { -1.0 };
    let back = car.forward() * dir;
    for (i, wheel) in car.wheels.iter().enumerate() {
        let (rate, muddy) = match wheel.surface {
            SurfaceType::Asphalt => (0.0, false),
            SurfaceType::Gravel => (1.15, false),
            SurfaceType::Dirt => (0.95, true),
            SurfaceType::Grass => (0.25, true),
        };
        if budget == 0 || !wheel.grounded || rate == 0.0 {
            continue;
        }
        // Les roues arrière projettent des gerbes tendues de gravillons derrière le diffuseur.
        let axle = if i < 2 { 0.40 } else { 1.25 };
        let slip = wheel.slip_speed.min(12.0);
        let effort = (speed * 0.95 + slip * 3.2) * axle;
        kit.owed[i] = (kit.owed[i] + (rate * effort * dt).min(2.5)).min(4.0);
        while kit.owed[i] >= 1.0 {
            kit.owed[i] -= 1.0;
            kit.next = (kit.next + 1) % budget;
            let entity = kit.pool[kit.next];
            let spread = Vec3::from([(); 3].map(|_| kit.random() - 0.5));
            let base = 0.011 + 0.022 * kit.random().powi(2);
            let scale = vec3(
                base * (0.80 + 0.45 * kit.random()),
                base * (0.55 + 0.40 * kit.random()),
                base * (0.80 + 0.45 * kit.random()),
            );
            let lift = 0.35 + (0.95 + 0.045 * speed + 0.09 * slip) * kit.random();
            let kick = 0.18 * speed + 0.48 * slip;
            let dark = kit.random() < 0.45;
            let Ok((mut stone, mut at, mut seen, mut material)) = stones.get_mut(entity) else {
                continue;
            };
            *stone = Stone {
                vel: car.vel * 0.25
                    + back * kick.min(11.0)
                    + spread * vec3(2.2, 0.6, 2.2)
                    + Vec3::Y * lift,
                spin: spread * 38.0,
                left: LIFE * (0.70 + 0.30 * kit.random()),
                bounced: false,
                settled: false,
            };
            *at = Transform {
                translation: wheel.contact
                    + back * 0.28
                    + Vec3::Y * 0.05
                    + spread * vec3(0.18, 0.04, 0.18),
                rotation: Quat::from_scaled_axis(spread * 6.0),
                scale,
            };
            seen.set_if_neq(Visibility::Inherited);
            material.0 = if muddy {
                kit.mud.clone()
            } else if dark {
                kit.dark_grit.clone()
            } else {
                kit.grit.clone()
            };
        }
    }
}
