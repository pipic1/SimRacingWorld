//! Cohérence entre les maillages visibles et la surface analytique.

use std::collections::HashMap;
use track_core::*;
use world_gen::*;

type V3 = [f32; 3];

fn at(name: &str, points: &[[f32; 2]], closed: bool) -> TrackProject {
    let mut p = TrackProject::new(name, LatLon::new(45.87, 3.035));
    let proj = p.projection();
    p.points = points.iter().map(|q| SplinePoint::new(proj.to_latlon(*q))).collect();
    p.closed = closed;
    p
}

/// Lacet serré sur une pente de 20 %, entouré de fossés.
fn hairpin() -> TrackProject {
    let mut p = at(
        "lacet",
        &[
            [-150.0, 0.0],
            [-60.0, 4.0],
            [20.0, 0.0],
            [34.0, 11.0],
            [20.0, 22.0],
            [-60.0, 26.0],
            [-150.0, 40.0],
        ],
        false,
    );
    p.biome.shoulder = ShoulderKind::Ditch;
    p.terrain = Some(TerrainGrid::from_fn([-400.0, -300.0], 20.0, 41, 31, |x, z| {
        700.0 + 0.2 * z + 4.0 * (x * 0.02).sin()
    }));
    p
}

fn circuit() -> TrackProject {
    let pts: Vec<_> = (0..14)
        .map(|i| {
            let a = i as f32 / 14.0 * std::f32::consts::TAU;
            let r = 120.0 + 30.0 * (3.0 * a).sin();
            [r * a.sin(), -r * a.cos()]
        })
        .collect();
    at("circuit", &pts, true)
}

struct Rays {
    bins: HashMap<(i32, i32), Vec<([V3; 3], SurfaceType, bool)>>,
}

impl Rays {
    fn new(w: &World) -> Self {
        let mut bins: HashMap<_, Vec<_>> = HashMap::new();
        for m in &w.meshes {
            let PhysicsClass::Ground(surface) = m.physics else { continue };
            for t in m.mesh.indices.chunks(3) {
                let p: [V3; 3] = std::array::from_fn(|k| {
                    let q = m.mesh.positions[t[k] as usize];
                    std::array::from_fn(|a| q[a] + m.origin[a])
                });
                let r = |a: usize| {
                    let lo = p.iter().map(|q| q[a]).fold(f32::MAX, f32::min);
                    let hi = p.iter().map(|q| q[a]).fold(f32::MIN, f32::max);
                    (lo / 8.0).floor() as i32..=(hi / 8.0).floor() as i32
                };
                for z in r(2) {
                    for x in r(0) {
                        bins.entry((x, z)).or_default().push((
                            p,
                            surface,
                            m.name.starts_with("terrain"),
                        ));
                    }
                }
            }
        }
        Self { bins }
    }

    /// Altitudes `(route, terrain)` sous un rayon vertical, avec le revêtement.
    fn cast(&self, x: f32, z: f32) -> [Option<(f32, SurfaceType)>; 2] {
        let mut out = [None; 2];
        let key = ((x / 8.0).floor() as i32, (z / 8.0).floor() as i32);
        for (p, s, terrain) in self.bins.get(&key).into_iter().flatten() {
            let [a, b, c] = p.map(|q| [q[0] as f64, q[1] as f64, q[2] as f64]);
            let (px, pz) = (x as f64, z as f64);
            let det = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
            let u = ((b[2] - c[2]) * (px - c[0]) + (c[0] - b[0]) * (pz - c[2])) / det;
            let v = ((c[2] - a[2]) * (px - c[0]) + (a[0] - c[0]) * (pz - c[2])) / det;
            let w = 1.0 - u - v;
            if u.min(v).min(w) < -1e-4 {
                continue;
            }
            let h = (u * a[1] + v * b[1] + w * c[1]) as f32;
            let slot = &mut out[*terrain as usize];
            if slot.is_none_or(|(best, _)| h > best) {
                *slot = Some((h, *s));
            }
        }
        out
    }
}

fn check_ground(p: &TrackProject) {
    let w = generate(p).unwrap();
    let rays = Rays::new(&w);
    let (mut seen, mut worst_poke) = (0, f32::MIN);
    for i in 0..(w.line.length / 1.7) as usize {
        let s = w.line.sample_at(i as f32 * 1.7);
        let half = s.width * 0.5;
        for l in [
            -40.0,
            -17.0,
            -9.3,
            -half - 2.1,
            -half - 0.6,
            -half + 0.2,
            -1.1,
            0.0,
            0.7,
            half - 0.1,
            half + 0.3,
            half + 1.3,
            half + 3.0,
            half + 5.5,
            25.0,
            70.0,
        ] {
            let (x, z) = (s.pos[0] + s.right[0] * l + 0.013, s.pos[2] + s.right[1] * l + 0.017);
            let g = w.ground(x, z);
            let [road, terrain] = rays.cast(x, z);
            let (t, _) = terrain.expect("trou dans le terrain");
            let (top, surface) = road.filter(|r| r.0 >= t).or(terrain).unwrap();
            assert!(
                (g.height - top).abs() < 0.01,
                "{} en ({x}, {z}) l={l} : {} / {top}",
                p.name,
                g.height
            );
            if road.is_none_or(|r| (r.0 - t).abs() > 0.01) && l.abs() < half - 0.5 {
                assert_eq!(g.surface, surface);
            }
            assert!(g.normal[1] > 0.3 && g.normal.iter().all(|v| v.is_finite()));
            if l.abs() < half - 0.05 {
                let (r, _) = road.expect("trou dans la chaussée");
                worst_poke = worst_poke.max(t - r);
                assert!((r - s.pos[1]).abs() < 1.2);
            }
            seen += 1;
        }
    }
    assert!(seen > 1000);
    assert!(worst_poke < -0.02, "{} : terrain à {worst_poke} m de la chaussée", p.name);
}

#[test]
fn ground_matches_visible_triangles() {
    for p in [demo_project(), hairpin(), circuit()] {
        check_ground(&p);
    }
}

#[test]
fn meshes_are_well_formed() {
    for p in [hairpin(), circuit()] {
        let w = generate(&p).unwrap();
        let mut names = std::collections::HashSet::new();
        for m in &w.meshes {
            assert!(m.name.is_ascii() && names.insert(m.name.clone()), "{}", m.name);
            let n = m.mesh.positions.len();
            assert!(m.mesh.normals.len() == n && m.mesh.uvs.len() == n && m.mesh.colors.len() == n);
            assert!(!m.mesh.indices.is_empty() && m.mesh.indices.len() % 3 == 0);
            assert!(m.mesh.indices.iter().all(|i| (*i as usize) < n));
            for q in &m.mesh.positions {
                assert!(q.iter().all(|v| v.is_finite()));
                let reach = CHUNK_SIZE * 0.5 + 25.0;
                assert!(q[0].abs() < reach && q[2].abs() < reach, "{} {q:?}", m.name);
            }
            for q in &m.mesh.normals {
                assert!((q.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-2);
            }
            if let PhysicsClass::Ground(_) = m.physics {
                for t in m.mesh.indices.chunks(3) {
                    let [a, b, c] = std::array::from_fn(|k| m.mesh.positions[t[k] as usize]);
                    let ny = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
                    assert!(ny > -1e-3, "{} : triangle retourné ({ny})", m.name);
                }
            }
        }
    }
}

#[test]
fn ground_is_defined_everywhere() {
    let w = generate(&circuit()).unwrap();
    for (x, z) in [(1e9, -1e9), (f32::NAN, 0.0), (f32::INFINITY, 3.0), (5000.0, 0.0)] {
        let g = w.ground(x, z);
        assert!(g.height.is_finite() && g.normal[1] > 0.0);
    }
}

#[test]
fn closed_track_starts_where_it_ends() {
    let w = generate(&circuit()).unwrap();
    assert_eq!(w.markers.start_line, w.markers.finish_line);
    assert_eq!(w.finish_distance(), w.line.length);
}
