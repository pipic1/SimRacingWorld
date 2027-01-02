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
    /// Dernière position de création par roue, pour éviter d'empiler des dizaines de nappes
    /// au même point quand les roues patinent sur place (bac à gravier).
    last_pos: [Vec3; 4],
    cooldown: [f32; 4],
    noise: u32,
}

impl Dust {
    /// Plus rien en l'air : la voiture vient d'être déplacée.
    pub fn clear(&mut self) {
        self.puffs.clear();
        self.owed = [0.0; 4];
        self.last_pos = [Vec3::splat(f32::INFINITY); 4];
        self.cooldown = [0.0; 4];
    }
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
            last_pos: [Vec3::splat(f32::INFINITY); 4],
            cooldown: [0.0; 4],
            noise: 1,
        })
        .add_systems(Startup, spawn)
        .add_systems(Update, show.in_set(Tick::Show));
    }
}

fn capacity(quality: Quality) -> usize {
    match quality {
        Quality::Low => 32,
        Quality::Medium => 90,
        Quality::High => 150,
        Quality::Ultra => 210,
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
            // Freinage aérodynamique rapide : la poussière reste dans le sillage au ras du sol.
            p.vel *= (-1.85 * dt).exp();
            p.vel.y += 0.10 * dt;
            p.pos += p.vel * dt;
            p.age < p.life
        });
        let speed = car.vel.length();
        let dir = if car.forward_speed() < -0.5 { 1.0 } else { -1.0 };
        let back = car.forward() * dir;
        for (i, wheel) in car.wheels.iter().enumerate() {
            self.cooldown[i] = (self.cooldown[i] - dt).max(0.0);
            let rear = i >= 2;
            let (rate, color, opacity) = match wheel.surface {
                SurfaceType::Asphalt if wheel.slip_speed > 3.2 => {
                    (0.38, Vec3::new(0.76, 0.78, 0.80), 0.16)
                }
                SurfaceType::Asphalt => (0.0, Vec3::ZERO, 0.0),
                SurfaceType::Gravel => (1.05, Vec3::new(0.49, 0.43, 0.35), 0.42),
                SurfaceType::Dirt => (1.10, Vec3::new(0.43, 0.33, 0.23), 0.46),
                SurfaceType::Grass => (0.30, Vec3::new(0.32, 0.28, 0.19), 0.22),
            };
            if !wheel.grounded || rate == 0.0 {
                continue;
            }
            // Les roues arrière soulèvent le panache principal ; le patinage sur place reste borné
            // pour ne pas noyer la voiture dans un mur opaque et faire chuter les FPS.
            let axle = if rear { 1.35 } else { 0.55 };
            let slip = wheel.slip_speed.min(10.0);
            let effort = if wheel.surface == SurfaceType::Asphalt {
                (slip - 3.0).max(0.0) * 1.1
            } else {
                (speed * 0.55 + slip * 1.35) * axle
            };
            self.owed[i] = (self.owed[i] + (rate * effort * dt).min(2.0)).min(3.0);
            let moved_sq = wheel.contact.distance_squared(self.last_pos[i]);
            if moved_sq < 0.55 * 0.55 && self.cooldown[i] > 0.0 {
                continue;
            }
            let mut spawned = false;
            while self.owed[i] >= 1.0 {
                self.owed[i] -= 1.0;
                if self.puffs.len() >= self.capacity {
                    continue;
                }
                let spread = Vec3::from([(); 3].map(|_| self.random() - 0.5));
                // Volutes nerveuses au ras du sol + quelques nappes un peu plus persistantes.
                let lazy = self.random();
                let life = 0.75 + 1.45 * lazy * lazy;
                let size = (0.20 + 0.18 * self.random()) * if rear { 1.18 } else { 0.82 };
                let spin = std::f32::consts::TAU * self.random();
                let tone = 0.86 + 0.26 * self.random();
                let lift = 0.28 + 0.36 * self.random() + (0.045 * slip).min(0.42);
                let kick = if rear {
                    0.28 * speed + 0.38 * slip
                } else {
                    0.12 * speed + 0.18 * slip
                };
                let rear_offset = if rear { 0.42 } else { 0.25 };
                self.puffs.push(Puff {
                    pos: wheel.contact
                        + back * rear_offset
                        + Vec3::Y * 0.10
                        + spread * vec3(0.22, 0.08, 0.22),
                    vel: car.vel * 0.16
                        + back * kick.min(8.5)
                        + spread * (1.35 + 0.12 * slip)
                        + Vec3::Y * lift,
                    age: 0.0,
                    life,
                    size,
                    color: color * tone,
                    opacity,
                    spin,
                });
                spawned = true;
                // Sur place dans le gravier : une seule volute par impulsion.
                if speed < 3.5 {
                    self.owed[i] = 0.0;
                    break;
                }
            }
            if spawned {
                self.last_pos[i] = wheel.contact;
                self.cooldown[i] = 0.14;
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
            let r = d.length();
            let wisp = puff(d * 3.0) * 0.65 + puff(d * 6.2 + vec2(4.7, 2.3)) * 0.35;
            let ragged = 1.05 * (wisp - 0.52);
            let rim = ((0.96 - r) * 3.6).clamp(0.0, 1.0);
            let a = (1.0 - r * r + ragged).clamp(0.0, 1.0) * rim;
            let shade = (0.88 + 0.12 * wisp) * 255.0;
            let c = shade as u8;
            [c, c, c, (a * a * (3.0 - 2.0 * a) * 255.0) as u8]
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
    let mut emitted = 0u32;
    for p in &scratch.order {
        let t = p.age / p.life;
        let size = p.size * (1.0 + 2.6 * t.sqrt());
        // Fondu proportionnel à la taille de la volute : net derrière les roues, invisible sur l'objectif.
        let near = ((eye.distance(p.pos) - (0.7 + 0.55 * size)) / (1.2 + 0.6 * size)).clamp(0.0, 1.0);
        let alpha = p.opacity * (1.0 - t).powi(2) * (p.age / 0.04).min(1.0) * near;
        if alpha < 0.015 {
            continue;
        }
        let (s, c) = (p.spin + 0.45 * p.age).sin_cos();
        let (right, up) = (right * c + up * s, up * c - right * s);
        for (u, v) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            positions.push((p.pos - origin + right * (u * size) + up * (v * size)).to_array());
            normals.push([0.0, 1.0, 0.0]);
            uvs.push([u * 0.5 + 0.5, v * 0.5 + 0.5]);
            colors.push(p.color.extend(alpha).to_array());
        }
        let b = emitted * 4;
        emitted += 1;
        indices.extend_from_slice(&[b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    if emitted == 0 {
        // Évite d'injecter un maillage vide : on réinsère un triangle dégénéré et on masque.
        positions.extend_from_slice(&[[0.0; 3]; 3]);
        normals.extend_from_slice(&[[0.0, 1.0, 0.0]; 3]);
        uvs.extend_from_slice(&[[0.0; 2]; 3]);
        colors.extend_from_slice(&[[0.0; 4]; 3]);
        indices.extend_from_slice(&[0, 1, 2]);
        visible.set_if_neq(Visibility::Hidden);
    }
    m.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    m.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    m.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    m.insert_indices(Indices::U32(indices));
}
