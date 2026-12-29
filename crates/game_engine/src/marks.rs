//! Traces de pneus (gomme sur asphalte, sillons sur gravier et terre) en un seul maillage.

use crate::stage::{Frozen, Stage, Tick};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use track_core::SurfaceType;

const MAX_QUADS: usize = 1_024;
const HALF_WIDTH: f32 = 0.11;
const MIN_STEP: f32 = 0.35;
const MAX_STEP: f32 = 2.5;

#[derive(Clone, Copy)]
struct Quad {
    verts: [Vec3; 4],
    color: [f32; 4],
}

#[derive(Resource)]
struct Marks {
    quads: Vec<Quad>,
    cursor: usize,
    prev: [Option<(Vec3, Vec3)>; 4],
    dirty: bool,
}

#[derive(Component)]
struct Ribbon;

pub struct MarksPlugin;

impl Plugin for MarksPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Marks {
            quads: Vec::with_capacity(MAX_QUADS),
            cursor: 0,
            prev: [None; 4],
            dirty: false,
        })
        .add_systems(Startup, spawn)
        .add_systems(Update, update.in_set(Tick::Show));
    }
}

fn placeholder_mesh() -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 3])
        .with_inserted_indices(Indices::U32(vec![0, 1, 2]))
}

fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Ribbon,
        Mesh3d(meshes.add(placeholder_mesh())),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::WHITE,
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.9,
            reflectance: 0.05,
            depth_bias: 6.0,
            double_sided: true,
            cull_mode: None,
            ..default()
        })),
        Transform::default(),
        Visibility::Hidden,
        NoFrustumCulling,
        NotShadowCaster,
    ));
}

fn update(
    stage: Res<Stage>,
    frozen: Res<Frozen>,
    mut marks: ResMut<Marks>,
    ribbon: Single<(&Mesh3d, &mut Visibility), With<Ribbon>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    if frozen.0 {
        return;
    }
    let car = &stage.car;
    let right = car.rot * Vec3::X;
    for (i, w) in car.wheels.iter().enumerate() {
        let (threshold, rgb, max_alpha) = match w.surface {
            SurfaceType::Asphalt => (3.0, [0.05, 0.05, 0.055], 0.58),
            SurfaceType::Gravel => (1.8, [0.34, 0.31, 0.27], 0.42),
            SurfaceType::Dirt => (1.6, [0.24, 0.17, 0.11], 0.48),
            SurfaceType::Grass => (1.8, [0.16, 0.17, 0.09], 0.38),
        };
        if !w.grounded || w.slip_speed < threshold {
            marks.prev[i] = None;
            continue;
        }
        let n = Vec3::from(stage.world.ground(w.contact.x, w.contact.z).normal);
        let center = w.contact + n * 0.018;
        let side = right * HALF_WIDTH;
        let (l, r) = (center - side, center + side);
        if let Some((pl, pr)) = marks.prev[i] {
            let dist = ((pl + pr) * 0.5).distance(center);
            if dist > MAX_STEP {
                marks.prev[i] = Some((l, r));
                continue;
            }
            if dist < MIN_STEP {
                continue;
            }
            let alpha = ((w.slip_speed - threshold) / 8.0 + 0.35).clamp(0.0, 1.0) * max_alpha;
            let quad = Quad { verts: [pl, pr, r, l], color: [rgb[0], rgb[1], rgb[2], alpha] };
            if marks.quads.len() < MAX_QUADS {
                marks.quads.push(quad);
            } else {
                let k = marks.cursor;
                marks.quads[k] = quad;
                marks.cursor = (k + 1) % MAX_QUADS;
            }
            marks.dirty = true;
        }
        marks.prev[i] = Some((l, r));
    }

    if !marks.dirty {
        return;
    }
    marks.dirty = false;
    let (mesh, mut visible) = ribbon.into_inner();
    if marks.quads.is_empty() {
        visible.set_if_neq(Visibility::Hidden);
        return;
    }
    visible.set_if_neq(Visibility::Inherited);
    let count = marks.quads.len();
    let mut positions = Vec::with_capacity(4 * count);
    let mut colors = Vec::with_capacity(4 * count);
    let mut indices = Vec::with_capacity(6 * count);
    for (k, q) in marks.quads.iter().enumerate() {
        positions.extend(q.verts);
        colors.extend([q.color; 4]);
        let b = (k * 4) as u32;
        indices.extend([b, b + 1, b + 2, b, b + 2, b + 3]);
    }
    let fresh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![Vec3::Y; 4 * count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![Vec2::ZERO; 4 * count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
        .with_inserted_indices(Indices::U32(indices));
    if let Err(e) = meshes.insert(&mesh.0, fresh) {
        warn!("traces de pneus non affichées : {e}");
    }
}
