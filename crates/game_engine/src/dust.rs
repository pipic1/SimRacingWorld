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
        Quality::Low => 60,
        Quality::Medium => 320,
        Quality::High | Quality::Ultra => 600,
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
            p.vel *= (-1.8 * dt).exp();
            p.pos += p.vel * dt;
            p.age < p.life
        });
        for (i, wheel) in car.wheels.iter().enumerate() {
            let (rate, color, opacity) = match wheel.surface {
                SurfaceType::Asphalt => (0.0, Vec3::ZERO, 0.0),
                SurfaceType::Gravel => (1.0, Vec3::new(0.46, 0.405, 0.33), 0.42),
                SurfaceType::Dirt => (1.1, Vec3::new(0.44, 0.33, 0.23), 0.50),
                SurfaceType::Grass => (0.25, Vec3::new(0.30, 0.27, 0.17), 0.22),
            };
            if !wheel.grounded || rate == 0.0 {
                continue;
            }
            let effort = car.vel.length() * 0.5 + wheel.slip_speed * 2.0;
            self.owed[i] += (rate * effort * dt).min(3.0);
            while self.owed[i] >= 1.0 {
                self.owed[i] -= 1.0;
                if self.puffs.len() >= self.capacity {
                    continue;
                }
                let spread = Vec3::from([(); 3].map(|_| self.random() - 0.5));
                // Quelques volutes traînent bien après le passage.
                let lazy = self.random();
                let (life, size) = (1.1 + 2.9 * lazy * lazy, 0.26 + 0.30 * self.random());
                let spin = std::f32::consts::TAU * self.random();
                self.puffs.push(Puff {
                    pos: wheel.contact + Vec3::Y * 0.12 + spread * 0.25,
                    vel: car.vel * 0.22 + spread * 1.6 + Vec3::Y * 0.9,
                    age: 0.0,
                    life,
                    size,
                    color,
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
    let mut order: Vec<Puff> = dust.puffs.clone();
    order.sort_by(|a, b| eye.distance_squared(b.pos).total_cmp(&eye.distance_squared(a.pos)));

    let count = order.len();
    let mut positions = Vec::with_capacity(4 * count);
    let mut colors = Vec::with_capacity(4 * count);
    let mut uvs = Vec::with_capacity(4 * count);
    for p in &order {
        let t = p.age / p.life;
        let size = p.size * (1.0 + 4.6 * t.sqrt());
        let near = ((eye.distance(p.pos) - 0.8) / 2.0).clamp(0.0, 1.0);
        let alpha = p.opacity * (1.0 - t).powi(2) * (p.age / 0.08).min(1.0) * near;
        let (s, c) = (p.spin + 0.35 * p.age).sin_cos();
        let (right, up) = (right * c + up * s, up * c - right * s);
        for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            positions.push(p.pos - origin + right * (u * size) + up * (v * size));
            uvs.push(vec2(u * 0.5 + 0.5, v * 0.5 + 0.5));
            colors.push(p.color.extend(alpha).to_array());
        }
    }
    let indices = (0..count as u32).flat_map(|k| [0, 1, 2, 0, 2, 3].map(|i| 4 * k + i)).collect();
    let fresh = empty_mesh()
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![Vec3::Y; positions.len()])
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices));
    if let Err(e) = meshes.insert(&mesh.0, fresh) {
        warn!("poussière non affichée : {e}");
    }
}
