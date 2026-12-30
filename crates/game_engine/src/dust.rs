//! Poussière et projections sur sol meuble : un seul maillage de facettes, reconstruit à
//! chaque image, donc un seul appel de rendu.

use crate::Quality;
use crate::camera::GameCamera;
use crate::stage::{Stage, Tick};
use crate::vehicle::Vehicle;
use bevy::asset::{RenderAssetUsages, embedded_asset};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use track_core::SurfaceType;

#[derive(Clone, Copy)]
struct Puff {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: f32,
    color: Vec3,
    opacity: f32,
    /// Orientation de la volute (rad), pour ne jamais montrer deux fois la même.
    spin: f32,
}

#[derive(Resource)]
pub struct Dust {
    puffs: Vec<Puff>,
    capacity: usize,
    owed: [f32; 4],
    noise: u32,
}

#[derive(Component)]
struct Cloud;

/// Fondu à la rencontre du décor (voir `soft.wesl`).
#[derive(Asset, AsBindGroup, TypePath, Debug, Clone, Default)]
struct Soft {}

impl MaterialExtension for Soft {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/soft.wesl".into()
    }
}

type DustMaterial = ExtendedMaterial<StandardMaterial, Soft>;

pub struct DustPlugin;

impl Plugin for DustPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "soft.wesl");
        app.add_plugins(MaterialPlugin::<DustMaterial>::default());
        app.insert_resource(Dust {
            puffs: Vec::new(),
            capacity: capacity(*app.world().resource::<Quality>()),
            owed: [0.0; 4],
            noise: 1,
        })
        .add_systems(Startup, spawn)
        .add_systems(Update, show.in_set(Tick::Show));
    }
}

fn capacity(quality: Quality) -> usize {
    match quality {
        Quality::Low => 64,
        Quality::Medium => 260,
        Quality::High => 420,
        Quality::Ultra => 560,
    }
}

impl Dust {
    fn random(&mut self) -> f32 {
        self.noise = self.noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.noise >> 8) as f32 / (1 << 24) as f32
    }

    pub fn update(&mut self, dt: f32, car: &Vehicle) {
        self.puffs.retain_mut(|p| {
            p.age += dt;
            // Traînée persistante en suspension avec légère montée thermique.
            p.vel *= (-1.25 * dt).exp();
            p.vel.y += 0.25 * dt;
            p.pos += p.vel * dt;
            p.age < p.life
        });
        let speed = car.vel.length();
        let back = -car.forward() * car.forward_speed().signum();
        for (i, wheel) in car.wheels.iter().enumerate() {
            let rear = i >= 2;
            let (rate, color, opacity) = match wheel.surface {
                SurfaceType::Asphalt if wheel.slip_speed > 3.2 => {
                    (0.45, Vec3::new(0.72, 0.74, 0.77), 0.22)
                }
                SurfaceType::Asphalt => (0.0, Vec3::ZERO, 0.0),
                SurfaceType::Gravel => (1.35, Vec3::new(0.54, 0.46, 0.36), 0.52),
                SurfaceType::Dirt => (1.45, Vec3::new(0.48, 0.36, 0.25), 0.58),
                SurfaceType::Grass => (0.38, Vec3::new(0.34, 0.30, 0.20), 0.28),
            };
            if !wheel.grounded || rate == 0.0 {
                continue;
            }
            // Les roues arrière soulèvent le panache principal, amplifié par la glisse.
            let axle = if rear { 1.45 } else { 0.65 };
            let effort = if wheel.surface == SurfaceType::Asphalt {
                (wheel.slip_speed - 3.0) * 1.4
            } else {
                (speed * 0.65 + wheel.slip_speed * 3.4) * axle
            };
            self.owed[i] += (rate * effort * dt).min(5.0);
            while self.owed[i] >= 1.0 {
                self.owed[i] -= 1.0;
                if self.puffs.len() >= self.capacity {
                    continue;
                }
                let spread = Vec3::from([(); 3].map(|_| self.random() - 0.5));
                // Mélange de volutes basses rapides et de panaches durables en suspension.
                let lazy = self.random();
                let (life, size) = (
                    1.2 + 3.2 * lazy * lazy,
                    (0.28 + 0.34 * self.random()) * if rear { 1.15 } else { 0.85 },
                );
                let spin = std::f32::consts::TAU * self.random();
                let tone = 0.90 + 0.22 * self.random();
                let lift = 0.85 + 0.6 * self.random();
                let kick = if rear { 0.22 * speed + 0.32 * wheel.slip_speed } else { 0.08 * speed };
                self.puffs.push(Puff {
                    pos: wheel.contact + Vec3::Y * 0.14 + spread * 0.28,
                    vel: car.vel * 0.20
                        + back * kick.min(7.5)
                        + spread * (1.8 + 0.15 * wheel.slip_speed)
                        + Vec3::Y * lift,
                    age: 0.0,
                    life,
                    size,
                    color: color * tone,
                    opacity,
                    spin,
                });
            }
        }
    }
}

fn empty_mesh() -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
}

/// Triangle dégénéré : évite l'avertissement de maillage vide au démarrage.
fn placeholder_mesh() -> Mesh {
    empty_mesh()
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 3])
        .with_inserted_indices(Indices::U32(vec![0, 1, 2]))
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<DustMaterial>>,
) {
    // Volute : opacité décroissante depuis le centre, rongée par un bruit.
    let n = 128;
    let puff = |p: Vec2| {
        let value = |p: Vec2| {
            let (cell, f) = (p.floor(), p - p.floor());
            let f = f * f * (3.0 - 2.0 * f);
            let at =
                |o: Vec2| ((cell + o).dot(vec2(127.1, 311.7)).sin() * 43_758.547).rem_euclid(1.0);
            let top = at(Vec2::ZERO).lerp(at(Vec2::X), f.x);
            top.lerp(at(Vec2::Y).lerp(at(Vec2::ONE), f.x), f.y)
        };
        (0..4).map(|o| value(p * 2f32.powi(o) + 9.0) * 0.5f32.powi(o + 1)).sum::<f32>() / 0.94
    };
    let data = (0..n * n)
        .flat_map(|i| {
            let d = vec2((i % n) as f32 + 0.5, (i / n) as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let ragged = 0.9 * (puff(d * 2.6) - 0.5);
            let rim = ((1.0 - d.length()) * 5.0).clamp(0.0, 1.0);
            let a = (1.0 - d.length() + ragged).clamp(0.0, 1.0) * rim;
            [255, 255, 255, (a * a * (3.0 - 2.0 * a) * 255.0) as u8]
        })
        .collect();
    let blob = Image::new(
        Extent3d { width: n, height: n, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    commands.spawn((
        Cloud,
        Mesh3d(meshes.add(placeholder_mesh())),
        MeshMaterial3d(materials.add(DustMaterial {
            base: StandardMaterial {
                base_color_texture: Some(images.add(blob)),
                alpha_mode: AlphaMode::Blend,
                perceptual_roughness: 1.0,
                reflectance: 0.0,
                double_sided: true,
                cull_mode: None,
                ..default()
            },
            extension: Soft {},
        })),
        Transform::default(),
        Visibility::Hidden,
        NoFrustumCulling,
        NotShadowCaster,
    ));
}

#[derive(Default)]
struct DustScratch {
    order: Vec<Puff>,
}

#[allow(clippy::too_many_arguments)]
fn show(
    time: Res<Time>,
    stage: Res<Stage>,
    frozen: Res<crate::stage::Frozen>,
    paused: Res<crate::menu::Paused>,
    quality: Res<Quality>,
    settings: Res<crate::settings::Settings>,
    mut dust: ResMut<Dust>,
    camera: Single<&Transform, (With<GameCamera>, Without<Cloud>)>,
    cloud: Single<(&Mesh3d, &mut Transform, &mut Visibility), With<Cloud>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut scratch: Local<DustScratch>,
) {
    dust.capacity = if settings.particles { capacity(*quality) } else { 0 };
    if !frozen.0 && !paused.0 {
        dust.update(time.delta_secs().min(0.1), &stage.car);
    }
    let (mesh, mut transform, mut visible) = cloud.into_inner();
    if dust.puffs.is_empty() {
        visible.set_if_neq(Visibility::Hidden);
        return;
    }
    visible.set_if_neq(Visibility::Inherited);
    // Positions relatives à la voiture : le tri de transparence reste cohérent.
    let origin = stage.car.pos;
    transform.translation = origin;
    let (right, up) = (camera.right(), camera.up());
    let eye = camera.translation;
    scratch.order.clear();
    scratch.order.extend_from_slice(&dust.puffs);
    scratch.order.sort_by(|a, b| eye.distance_squared(b.pos).total_cmp(&eye.distance_squared(a.pos)));

    let count = scratch.order.len();
    let Some(mut m) = meshes.get_mut(&mesh.0) else { return };
    // Mutation en place des buffers du maillage : zéro clone, zéro réallocation de slab GPU.
    let mut positions = match m.remove_attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(bevy::mesh::VertexAttributeValues::Float32x3(v)) => v,
        _ => Vec::with_capacity(4 * count),
    };
    let mut normals = match m.remove_attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(bevy::mesh::VertexAttributeValues::Float32x3(v)) => v,
        _ => Vec::with_capacity(4 * count),
    };
    let mut uvs = match m.remove_attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(bevy::mesh::VertexAttributeValues::Float32x2(v)) => v,
        _ => Vec::with_capacity(4 * count),
    };
    let mut colors = match m.remove_attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(bevy::mesh::VertexAttributeValues::Float32x4(v)) => v,
        _ => Vec::with_capacity(4 * count),
    };
    let mut indices = match m.remove_indices() {
        Some(Indices::U32(v)) => v,
        _ => Vec::with_capacity(6 * count),
    };
    positions.clear();
    normals.clear();
    uvs.clear();
    colors.clear();
    indices.clear();
    for (k, p) in scratch.order.iter().enumerate() {
        let t = p.age / p.life;
        let size = p.size * (1.0 + 5.2 * t.sqrt());
        let near = ((eye.distance(p.pos) - 0.8) / 2.0).clamp(0.0, 1.0);
        let alpha = p.opacity * (1.0 - t).powi(2) * (p.age / 0.06).min(1.0) * near;
        let (s, c) = (p.spin + 0.35 * p.age).sin_cos();
        let (right, up) = (right * c + up * s, up * c - right * s);
        for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            positions.push((p.pos - origin + right * (u * size) + up * (v * size)).to_array());
            normals.push([0.0, 1.0, 0.0]);
            uvs.push([u * 0.5 + 0.5, v * 0.5 + 0.5]);
            colors.push(p.color.extend(alpha).to_array());
        }
        let b = (k * 4) as u32;
        indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    m.insert_indices(Indices::U32(indices));
}
