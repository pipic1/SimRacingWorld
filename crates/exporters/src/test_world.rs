//! Petit monde au contenu maîtrisé, posé sur les repères de `world_gen::generate`.

use std::path::PathBuf;
use track_core::{Centerline, LatLon, SplinePoint, SurfaceType, TrackProject};
use world_gen::*;

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Self {
        let unique =
            format!("exporters-{label}-{}-{:?}", std::process::id(), std::thread::current().id());
        let dir = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn quad(corners: [[f32; 3]; 4], normal: [f32; 3]) -> MeshData {
    MeshData {
        positions: corners.into(),
        normals: vec![normal; 4],
        uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        colors: vec![],
        indices: vec![0, 1, 2, 0, 2, 3],
    }
}

/// Grille horizontale de `n × n` sommets.
fn ground(half: f32, n: u32) -> MeshData {
    let mut m = MeshData::default();
    let cell = 2.0 * half / (n - 1) as f32;
    for j in 0..n {
        for i in 0..n {
            m.positions.push([i as f32 * cell - half, 0.0, j as f32 * cell - half]);
            // Longueur volontairement incorrecte : l'export doit normaliser.
            m.normals.push([0.0, 2.0, 0.0]);
            m.uvs.push([i as f32, j as f32]);
            m.colors.push([0.8, 1.0, 0.7, 1.0]);
            if i + 1 < n && j + 1 < n {
                let a = j * n + i;
                m.indices.extend([a, a + n, a + 1, a + 1, a + n, a + n + 1]);
            }
        }
    }
    m
}

fn road(line: &Centerline) -> MeshData {
    let mut m = MeshData::default();
    let n = line.samples.len() as u32;
    for s in &line.samples {
        for (lateral, u) in [(-s.width * 0.5, 0.0), (s.width * 0.5, 1.0)] {
            let mut p = s.offset(lateral);
            p[1] += 0.05;
            m.positions.push(p);
            m.normals.push([0.0, 1.0, 0.0]);
            m.uvs.push([u, s.distance / 5.0]);
        }
    }
    for i in 0..line.segment_count() as u32 {
        let (a, b) = (2 * i, 2 * ((i + 1) % n));
        m.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
    }
    m
}

/// Deux secteurs d'horizon, à l'est et à l'ouest.
fn backdrop() -> Backdrop {
    let sector = |side: f32, u: f32| BackdropSector {
        origin: [side * 9_000.0, 0.0, 0.0],
        mesh: MeshData {
            uvs: vec![[u, 0.0], [u + 0.5, 0.0], [u + 0.5, 1.0], [u, 1.0]],
            ..quad(
                [
                    [0.0, 0.0, side * -4_000.0],
                    [0.0, 0.0, side * 4_000.0],
                    [0.0, 1_500.0, side * 4_000.0],
                    [0.0, 1_500.0, side * -4_000.0],
                ],
                [-side, 0.0, 0.0],
            )
        },
    };
    let texture_size = [256, 64];
    let fill = |c: [u8; 4]| c.repeat(256 * 64);
    Backdrop {
        sectors: vec![sector(1.0, 0.0), sector(-1.0, 0.5)],
        texture_size,
        albedo: fill([200, 205, 215, 255]),
        normal: fill([128, 128, 255, 255]),
    }
}

/// Projet et monde cohérents : route, sol de plus de 65 535 sommets, mur, décor, 60 arbres.
pub fn build(closed: bool) -> (TrackProject, World) {
    let mut project = TrackProject::new("Spéciale d'été no1", LatLon::new(45.87, 3.035));
    project.closed = closed;
    project.attributions = vec!["© OpenStreetMap contributors".into()];
    let proj = project.projection();
    let points: &[[f32; 2]] = if closed {
        &[[-150.0, -80.0], [150.0, -80.0], [150.0, 80.0], [-150.0, 80.0]]
    } else {
        &[[-150.0, 60.0], [-50.0, -40.0], [50.0, 40.0], [150.0, -60.0]]
    };
    project.points = points.iter().map(|&p| SplinePoint::new(proj.to_latlon(p))).collect();
    let base = generate(&project).unwrap();

    let mesh = |name: &str, material, physics, origin, mesh| WorldMesh {
        name: name.into(),
        material,
        physics,
        origin,
        mesh,
    };
    let panel = |w: f32, h: f32| {
        quad([[-w, 0.0, 0.0], [w, 0.0, 0.0], [w, h, 0.0], [-w, h, 0.0]], [0.0, 0.0, 1.0])
    };
    let meshes = vec![
        mesh(
            "ground",
            MaterialId::Grass,
            PhysicsClass::Ground(SurfaceType::Grass),
            [0.0; 3],
            ground(250.0, 260),
        ),
        mesh(
            "road",
            MaterialId::Asphalt,
            PhysicsClass::Ground(SurfaceType::Asphalt),
            [0.0; 3],
            road(&base.line),
        ),
        mesh(
            "wall",
            MaterialId::DryStone,
            PhysicsClass::Wall,
            [0.0, 0.0, -120.0],
            panel(20.0, 1.2),
        ),
        mesh(
            "house",
            MaterialId::Plaster,
            PhysicsClass::Visual,
            [0.0, 0.0, 120.0],
            panel(5.0, 6.0),
        ),
    ];

    let lod = |max_distance| ArchetypeLod {
        max_distance,
        parts: vec![
            (MaterialId::Bark, panel(0.2, 2.0)),
            (
                MaterialId::Leaves,
                quad(
                    [[-2.0, 2.0, 0.0], [2.0, 2.0, 0.0], [2.0, 6.0, 0.0], [-2.0, 6.0, 0.0]],
                    [0.0, 1.0, 1.0],
                ),
            ),
        ],
    };
    let batches: Vec<InstanceBatch> = [-1.0f32, 1.0]
        .iter()
        .map(|side| InstanceBatch {
            archetype: 0,
            center: [0.0, 0.0, side * 130.0],
            instances: (0..30)
                .map(|i| Instance {
                    lean: [0.0; 2],
                    stretch: [1.0; 3],
                    pos: [i as f32 * 8.0 - 120.0, 0.0, side * (90.0 + (i % 5) as f32)],
                    yaw: i as f32,
                    scale: 0.8 + 0.01 * i as f32,
                })
                .collect(),
        })
        .collect();
    let colliders = [100.0f32, 5000.0]
        .into_iter()
        .map(|x| Collider {
            shape: ColliderShape::Circle { center: [x, -20.0], radius: 0.3 },
            y: [0.0, 6.0],
            softness: 0.0,
        })
        .collect();

    let world = World {
        meshes,
        archetypes: vec![Archetype {
            name: "tree".into(),
            lods: vec![lod(60.0), lod(150.0), lod(400.0)],
            radius: 6.0,
        }],
        batches,
        colliders,
        backdrop: Some(backdrop()),
        ..base
    };
    (project, world)
}
