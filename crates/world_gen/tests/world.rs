//! Cohérence entre les maillages visibles et la surface analytique.

mod common;

use common::village;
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

/// Triangle, revêtement, appartenance au terrain.
type Face = ([V3; 3], SurfaceType, bool);

struct Rays {
    bins: HashMap<(i32, i32), Vec<Face>>,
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
            if u.min(v).min(w) < -1e-4 || !det.is_normal() {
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

/// Les normales pointent du côté d'où le triangle est antihoraire.
fn facing(name: &str, m: &MeshData) {
    for t in m.indices.chunks(3) {
        let p: [V3; 3] = std::array::from_fn(|k| m.positions[t[k] as usize]);
        let e = |a: V3, b: V3| -> V3 { std::array::from_fn(|k| b[k] - a[k]) };
        let (u, v) = (e(p[0], p[1]), e(p[0], p[2]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let sum: f32 =
            t.iter().map(|i| (0..3).map(|k| m.normals[*i as usize][k] * n[k]).sum::<f32>()).sum();
        assert!(sum > -1e-3, "{name} : face et normale opposées ({sum}) {p:?}");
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

/// Derrière l'accotement creusé, le sol remonte sans arête ni tranchée.
#[test]
fn verge_joins_the_bank_without_a_trench() {
    let p = demo_project();
    let options = Options { blended_ground: true, ..Options::default() };
    let w = generate_with(&p, &options).unwrap();
    let (mut seen, mut dug) = (0, 0);
    for s in w.line.samples.iter().step_by(5) {
        for side in [-1.0f32, 1.0] {
            let edge = 0.5 * s.width + w.shoulder_width;
            let height = |o: f32| {
                let l = side * (edge + o);
                w.ground(s.pos[0] + s.right[0] * l, s.pos[2] + s.right[1] * l).height
            };
            let depth = (0..12)
                .map(|k| 0.3 + 0.1 * k as f32)
                .map(|o| height(o - 0.5).min(height(o + 0.5)) - height(o))
                .fold(f32::MIN, f32::max);
            seen += 1;
            dug += (depth > 0.10) as u32;
        }
    }
    assert!(dug * 50 < seen, "{dug} tranchées sur {seen} profils");
}

#[test]
fn ground_matches_visible_triangles() {
    for p in [demo_project(), hairpin(), circuit(), village()] {
        check_ground(&p);
    }
}

#[test]
fn meshes_are_well_formed() {
    for p in [hairpin(), circuit(), village()] {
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
            facing(&m.name, &m.mesh);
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

fn gap_to_edge(w: &World, x: f32, z: f32) -> f32 {
    let n = w.line.nearest(x, z, 60.0);
    n.map_or(60.0, |n| n.gap - w.line.interpolate(n.index, n.t).width * 0.5)
}

#[test]
fn nothing_stands_on_the_road() {
    for p in [demo_project(), hairpin(), village()] {
        let w = generate(&p).unwrap();
        let mut trees = 0;
        for b in &w.batches {
            let a = &w.archetypes[b.archetype];
            let tree = a.radius > 9.0 && a.name != "start_arch";
            for i in &b.instances {
                trees += tree as usize;
                if a.name != "start_arch" {
                    let gap = gap_to_edge(&w, i.pos[0], i.pos[2]);
                    assert!(gap > if tree { 1.0 } else { 0.1 }, "{} à {gap} m", a.name);
                }
                let ground = w.ground(i.pos[0], i.pos[2]);
                let lift = i.pos[1] - ground.height;
                // Les pierres de couronnement reposent sur un muret, le reste au sol.
                let stone = a.name.starts_with("coping") || a.name == "stone";
                // Une falaise est montée en avant de la pente : ses vires portent de l'herbe.
                let tuft = a.name.starts_with("grass") || a.name == "fern";
                let (low, high) = match () {
                    // Origine au centre du bloc.
                    _ if a.name == "rock" => (-3.5, 2.5),
                    _ if tuft && ground.normal[1] < 0.87 => (-0.8, 2.5),
                    _ if stone => (-0.3, 1.5),
                    _ => (-0.8, 0.8),
                };
                assert!((low..high).contains(&lift), "{} à {lift} m du sol", a.name);
                assert!((i.pos[0] - b.center[0]).abs() <= CHUNK_SIZE * 0.5 + 0.1);
            }
        }
        assert!(trees > 500 && trees <= 60_100, "{trees}");
        for m in w.meshes.iter().filter(|m| m.physics == PhysicsClass::Wall) {
            for q in &m.mesh.positions {
                let gap = gap_to_edge(&w, q[0] + m.origin[0], q[2] + m.origin[2]);
                assert!(gap > 0.05, "{} à {gap} m", m.name);
            }
        }
        for c in &w.colliders {
            assert!(c.y[0] < c.y[1]);
            let gap = match c.shape {
                ColliderShape::Circle { center, radius } => {
                    gap_to_edge(&w, center[0], center[1]) - radius
                }
                ColliderShape::Capsule { a, b, radius } => {
                    gap_to_edge(&w, a[0], a[1]).min(gap_to_edge(&w, b[0], b[1])) - radius
                }
            };
            assert!(gap > -0.05, "{c:?} à {gap} m");
        }
    }
}

#[test]
fn tight_bends_get_chevrons_and_barriers() {
    let w = generate(&hairpin()).unwrap();
    let placed = |prefix: &str| -> Vec<(String, Instance)> {
        w.batches
            .iter()
            .map(|b| (&w.archetypes[b.archetype].name, b))
            .filter(|(name, _)| name.starts_with(prefix))
            .flat_map(|(name, b)| b.instances.iter().map(|i| (name.clone(), *i)))
            .collect()
    };
    let chevrons = placed("chevron");
    assert!(chevrons.len() >= 2 && placed("barrier").len() >= 4);
    for a in w.archetypes.iter().filter(|a| a.name.starts_with("chevron")) {
        let (_, red) = a.lods[0].parts.iter().find(|p| p.0 == MaterialId::RedPaint).unwrap();
        assert!(red.positions.iter().all(|p| p[2] < -0.04), "chevrons au dos du panneau");
        assert!(red.normals.iter().any(|n| n[2] < -0.99), "chevrons sans face avant");
    }
    for (name, i) in chevrons {
        let near = w.line.nearest(i.pos[0], i.pos[2], 60.0).unwrap();
        let s = w.line.interpolate(near.index, near.t);
        // Face au pilote, flèche vers l'intérieur du virage.
        let face = [-i.yaw.sin(), -i.yaw.cos()];
        assert!(face[0] * s.forward[0] + face[1] * s.forward[1] < -0.7);
        let lateral = (i.pos[0] - s.pos[0]) * s.right[0] + (i.pos[2] - s.pos[2]) * s.right[1];
        assert_eq!(name == "chevron_right", lateral < 0.0);
    }
}

#[test]
fn archetypes_face_outward_within_budget() {
    let w = generate(&circuit()).unwrap();
    for a in &w.archetypes {
        assert!(
            !a.lods.is_empty() && a.lods.windows(2).all(|l| l[0].max_distance < l[1].max_distance)
        );
        let counts: Vec<usize> =
            a.lods.iter().map(|l| l.parts.iter().map(|p| p.1.indices.len() / 3).sum()).collect();
        assert!(
            counts[0] <= 4200 && counts.windows(2).all(|c| c[1] < c[0]),
            "{} {counts:?}",
            a.name
        );
        for (material, mesh) in a.lods.iter().flat_map(|l| &l.parts) {
            if !material.is_foliage() {
                facing(&a.name, mesh);
            }
        }
    }
}

#[test]
fn generation_is_deterministic() {
    let (a, b) = (generate(&village()).unwrap(), generate(&village()).unwrap());
    assert_eq!(a.meshes.len(), b.meshes.len());
    for (x, y) in a.meshes.iter().zip(&b.meshes) {
        assert!(x.name == y.name && x.mesh == y.mesh, "{}", x.name);
    }
    assert_eq!(a.colliders, b.colliders);
    let all = |w: &World| -> Vec<Instance> {
        w.batches.iter().flat_map(|b| b.instances.clone()).collect()
    };
    assert_eq!(all(&a), all(&b));
}

#[test]
fn textures_tile_seamlessly_and_are_deterministic() {
    for m in MaterialId::ALL {
        let t = textures::synthesize(m, 128, 3);
        assert_eq!(t.albedo, textures::synthesize(m, 128, 3).albedo);
        for img in [&t.albedo, &t.normal, &t.orm] {
            assert_eq!(img.len(), 128 * 128 * 4);
        }
        if m.is_foliage() {
            let hidden = t.albedo.chunks(4).filter(|p| p[3] < 128).count();
            assert!((1500..15000).contains(&hidden), "{m:?} {hidden}");
            continue;
        }
        assert!(t.albedo.chunks(4).all(|p| p[3] == 255));
        // Le saut au raccord ne dépasse pas les écarts ordinaires entre voisins.
        let px = |x: usize, y: usize| t.albedo[(y * 128 + x) * 4 + 1] as f32;
        let column =
            |x: usize| (0..128).map(|y| (px(x, y) - px((x + 1) % 128, y)).abs()).sum::<f32>();
        let row = |y: usize| (0..128).map(|x| (px(x, y) - px(x, (y + 1) % 128)).abs()).sum::<f32>();
        let peak = |f: &dyn Fn(usize) -> f32| (0..127).map(f).fold(0.0, f32::max);
        assert!(column(127) <= 1.15 * peak(&column) + 40.0, "{m:?} colonnes");
        assert!(row(127) <= 1.15 * peak(&row) + 40.0, "{m:?} lignes");
    }
}

#[test]
fn hostile_features_are_ignored() {
    let mut p = circuit();
    let bad = LatLon::new(f64::NAN, 3.0);
    let o = p.origin;
    for kind in [
        FeatureKind::Building {
            height: f32::NAN,
            roof: RoofKind::Hipped,
            kind: track_core::BuildingKind::default(),
            wall_color: None,
            roof_color: None,
        },
        FeatureKind::Road { width: -3.0, surface: SurfaceType::Asphalt },
        FeatureKind::Water,
        FeatureKind::Stream { width: f32::INFINITY },
        FeatureKind::Hedge,
        FeatureKind::Tree,
    ] {
        for geometry in [vec![], vec![o], vec![o; 5], vec![bad, o, bad, o]] {
            p.features.push(MapFeature { osm_id: -1, kind, geometry, name: None });
        }
    }
    p.props.push(PlacedProp { kind: PropKind::Rock, pos: bad, yaw_deg: 0.0, scale: 1.0 });
    let w = generate(&p).unwrap();
    assert!(w.meshes.iter().all(|m| m.mesh.positions.iter().flatten().all(|v| v.is_finite())));
}

#[test]
fn streams_and_cliffs_build_bridges_and_retaining_walls() {
    let mut p = at("pont_falaise", &[[-120.0, 0.0], [0.0, 0.0], [120.0, 0.0]], false);
    // Forte pente transversale : la route surplombe le versant sud.
    p.terrain =
        Some(TerrainGrid::from_fn([-200.0, -200.0], 20.0, 21, 21, |_x, z| 500.0 - z * 0.65));
    let proj = p.projection();
    p.features.push(MapFeature {
        osm_id: 42,
        kind: FeatureKind::Stream { width: 4.0 },
        geometry: vec![proj.to_latlon([0.0, -60.0]), proj.to_latlon([0.0, 60.0])],
        name: None,
    });
    let w = generate(&p).unwrap();
    let parapets: Vec<_> =
        w.meshes.iter().filter(|m| m.name.starts_with("bridge_parapet")).collect();
    let walls: Vec<_> = w.meshes.iter().filter(|m| m.name.starts_with("retaining_wall")).collect();
    assert!(!parapets.is_empty(), "parapet de pont attendu");
    assert!(!walls.is_empty(), "mur de soutènement attendu");
    for m in parapets.into_iter().chain(walls) {
        facing(&m.name, &m.mesh);
    }
    for m in w.meshes.iter().filter(|m| m.name.starts_with("bridge_parapet")) {
        for q in &m.mesh.positions {
            let gap = gap_to_edge(&w, q[0] + m.origin[0], q[2] + m.origin[2]);
            assert!(gap > 0.05, "{} à {gap} m", m.name);
        }
    }
}

#[test]
fn aerial_imagery_and_urban_features_are_generated() {
    let mut p = at("village_ortho", &[[-120.0, 0.0], [0.0, 0.0], [120.0, 0.0]], false);
    let proj = p.projection();
    let img = image::RgbImage::from_pixel(64, 64, image::Rgb([110, 140, 95]));
    let mut jpeg = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
    p.imagery = Some(track_core::AerialImagery {
        min: [-180.0, -180.0],
        size: [360.0, 360.0],
        dimensions: [64, 64],
        jpeg,
    });
    let ll = |pts: &[[f32; 2]]| pts.iter().map(|q| proj.to_latlon(*q)).collect::<Vec<_>>();
    p.features.push(MapFeature {
        osm_id: 1,
        kind: FeatureKind::Parking,
        geometry: ll(&[[20.0, 12.0], [45.0, 12.0], [45.0, 28.0], [20.0, 28.0]]),
        name: None,
    });
    p.features.push(MapFeature {
        osm_id: 2,
        kind: FeatureKind::Railway,
        geometry: ll(&[[-80.0, -35.0], [80.0, -35.0]]),
        name: None,
    });
    p.features.push(MapFeature {
        osm_id: 3,
        kind: FeatureKind::Crossing,
        geometry: ll(&[[0.0, 0.0]]),
        name: None,
    });
    p.features.push(MapFeature {
        osm_id: 4,
        kind: FeatureKind::Fence { height: 1.4 },
        geometry: ll(&[[-40.0, 12.0], [-10.0, 12.0]]),
        name: None,
    });
    p.features.push(MapFeature {
        osm_id: 5,
        kind: FeatureKind::StreetLamp,
        geometry: ll(&[[10.0, 6.0]]),
        name: None,
    });
    p.features.push(MapFeature {
        osm_id: 6,
        kind: FeatureKind::Building {
            height: 8.0,
            roof: RoofKind::Flat,
            kind: track_core::BuildingKind::Commercial,
            wall_color: Some([220, 210, 195]),
            roof_color: Some([90, 95, 102]),
        },
        geometry: ll(&[[-50.0, -25.0], [-30.0, -25.0], [-30.0, -10.0], [-50.0, -10.0]]),
        name: None,
    });

    let w = generate(&p).unwrap();
    let aerial = w.aerial.as_ref().expect("terrain orthophoto généré");
    assert_eq!(aerial.texture_size, [64, 64]);
    assert!(!aerial.meshes.is_empty());
    assert!(w.meshes.iter().any(|m| m.name.starts_with("parking")));
    assert!(w.meshes.iter().any(|m| m.name.starts_with("railway")));
    assert!(w.meshes.iter().any(|m| m.name.starts_with("crossing")));
    assert!(w.meshes.iter().any(|m| m.name.starts_with("fence")));
    let lamp_idx = w.archetypes.iter().position(|a| a.name == "street_lamp").unwrap();
    assert!(w.batches.iter().any(|b| b.archetype == lamp_idx && !b.instances.is_empty()));
}

#[test]
fn fields_are_bounded_by_walls_and_ash_trees() {
    let count = |p: &TrackProject, name: &str| -> usize {
        let w = generate(p).unwrap();
        let of = |b: &&InstanceBatch| w.archetypes[b.archetype].name.starts_with(name);
        w.batches.iter().filter(of).map(|b| b.instances.len()).sum()
    };
    let mut p = demo_project();
    p.features.retain(|f| !matches!(f.kind, FeatureKind::Tree));
    assert!(count(&p, "ash") > 200, "haies de frênes absentes");
    assert!(count(&p, "coping") > 500, "murets absents");
    // Au-dessus de la limite du frêne, seuls les murets d'alpage restent.
    let high = p.terrain.as_mut().unwrap();
    high.heights.iter_mut().for_each(|h| *h += 1600.0);
    assert_eq!(count(&p, "ash"), 0, "frênes en haute montagne");
}

/// Photo synthétique : bois grumeleux au nord, chaume à l'est, pré ailleurs, une haie.
fn photographed() -> TrackProject {
    let mut p = at("photo", &[[-150.0, 0.0], [0.0, 3.0], [150.0, 0.0]], false);
    p.biome.forest_density = 0.5;
    let (n, half) = (800u32, 400.0f32);
    let img = image::RgbImage::from_fn(n, n, |i, j| {
        let (x, z) = (i as f32 - half, j as f32 - half);
        let lump = ((x * 0.9).sin() * (z * 0.8).cos() * 22.0) as i32;
        let tree = [38 + lump, 58 + lump, 44 + lump].map(|v| v.max(8) as u8);
        image::Rgb(match () {
            _ if z < -40.0 => tree,
            _ if (60.0..66.0).contains(&z) && x < 0.0 => tree,
            _ if x > 20.0 && z > 15.0 => [186, 168, 140],
            _ => [120, 142, 96],
        })
    });
    let mut jpeg = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
    p.imagery =
        Some(AerialImagery { min: [-half; 2], size: [2.0 * half; 2], dimensions: [n; 2], jpeg });
    p
}

#[test]
fn aerial_photo_places_woods_hedges_and_bales() {
    let w = generate(&photographed()).unwrap();
    let count = |tall: bool, name: &str, inside: &dyn Fn(f32, f32) -> bool| -> usize {
        let of = |b: &&InstanceBatch| {
            let a = &w.archetypes[b.archetype];
            a.name.starts_with(name) && (!tall || a.radius > 5.0)
        };
        let all = w.batches.iter().filter(of).flat_map(|b| &b.instances);
        all.filter(|i| inside(i.pos[0], i.pos[2])).count()
    };
    let wood = count(true, "", &|x, z| x.abs() < 150.0 && (-150.0..-50.0).contains(&z));
    let meadow = count(true, "", &|x, z| (-150.0..0.0).contains(&x) && (80.0..180.0).contains(&z));
    let hedge = count(false, "", &|x, z| (-150.0..0.0).contains(&x) && (58.0..68.0).contains(&z));
    assert!(wood > 480, "bois clairsemé : {wood}");
    assert!(meadow < 12, "arbres dans le pré : {meadow}");
    assert!(hedge > 12, "haie absente : {hedge}");
    let stubble = |x: f32, z: f32| x > 20.0 && z > 15.0;
    assert!(count(false, "hay_bale", &stubble) > 15, "bottes absentes");
    assert_eq!(count(false, "hay_bale", &|x, z| !stubble(x, z) && z > 25.0), 0);
}

/// Ce que la carte dit des essences l'emporte sur la teinte de la photo.
#[test]
fn mapped_leaf_type_decides_the_species() {
    let stand = |leaf: LeafKind| {
        let mut project = photographed();
        let proj = project.projection();
        let ring = [[-150.0, -150.0], [150.0, -150.0], [150.0, -50.0], [-150.0, -50.0]];
        project.features.push(MapFeature {
            osm_id: 1,
            kind: FeatureKind::Forest { leaf },
            geometry: ring.map(|p| proj.to_latlon(p)).to_vec(),
            name: None,
        });
        let w = generate(&project).unwrap();
        let count = |names: &[&str]| -> usize {
            let of = |b: &&InstanceBatch| {
                let a = &w.archetypes[b.archetype];
                a.radius > 2.5 && names.iter().any(|n| a.name.starts_with(n))
            };
            let inside = |p: [f32; 3]| p[0].abs() < 145.0 && (-145.0..-55.0).contains(&p[2]);
            let all = w.batches.iter().filter(of).flat_map(|b| &b.instances);
            all.filter(|i| inside(i.pos)).count()
        };
        let broad = count(&["oak", "beech", "maple", "birch"]);
        (broad, count(&["spruce", "fir", "pine", "larch"]))
    };
    let (broad, needle) = stand(LeafKind::Needleleaved);
    assert!(needle > 300 && broad * 50 < needle, "sapinière : {needle} et {broad} feuillus");
    let (broad, needle) = stand(LeafKind::Broadleaved);
    assert!(broad > 300 && needle * 50 < broad, "feuillus : {broad} et {needle} conifères");
}

/// Une clairière verte visible sur la photo satellite reste dégagée même à l'intérieur
/// d'un polygone forêt OSM trop large.
#[test]
fn satellite_clearing_overrides_osm_forest_polygon() {
    let mut project = photographed();
    let proj = project.projection();
    // Polygone forêt OSM couvrant à la fois le bois au nord (z < -40) et le pré au sud (z > 80).
    let ring = [[-150.0, -150.0], [150.0, -150.0], [150.0, 180.0], [-150.0, 180.0]];
    project.features.push(MapFeature {
        osm_id: 2,
        kind: FeatureKind::Forest { leaf: LeafKind::Broadleaved },
        geometry: ring.map(|p| proj.to_latlon(p)).to_vec(),
        name: None,
    });
    let w = generate(&project).unwrap();
    let tall_in = |inside: &dyn Fn(f32, f32) -> bool| -> usize {
        w.batches
            .iter()
            .filter(|b| w.archetypes[b.archetype].radius > 2.5)
            .flat_map(|b| &b.instances)
            .filter(|i| inside(i.pos[0], i.pos[2]))
            .count()
    };
    let in_wood = tall_in(&|x, z| x.abs() < 145.0 && (-145.0..-55.0).contains(&z));
    let in_clearing = tall_in(&|x, z| (-145.0..-5.0).contains(&x) && (85.0..175.0).contains(&z));
    assert!(in_wood > 400, "bois OSM+satellite trop clairsemé : {in_wood}");
    assert_eq!(in_clearing, 0, "arbres plantés dans la clairière satellite : {in_clearing}");
}

/// Un circuit fermé génère des vibreurs, une grille de départ, des panneaux de freinage et des
/// piles de pneus aux extérieurs de virages.
#[test]
fn closed_circuit_gets_kerbs_start_grid_and_track_furniture() {
    let mut p = circuit();
    p.biome.road_width = 9.5;
    p.biome.guardrails = true;
    let w = generate(&p).unwrap();
    assert!(w.meshes.iter().any(|m| m.name.starts_with("kerb")), "vibreurs absents");
    assert!(w.meshes.iter().any(|m| m.name.starts_with("start_grid")), "grille de départ absente");
    let count = |prefix: &str| -> usize {
        w.batches
            .iter()
            .filter(|b| w.archetypes[b.archetype].name.starts_with(prefix))
            .map(|b| b.instances.len())
            .sum()
    };
    assert!(count("tire_stack") > 0, "murs de pneus absents");
    assert!(count("brake_") > 0, "panneaux de freinage absents");
}

/// La lisse d'une glissière file avec la route : ni les bosses de l'accotement ni les fossés ne
/// la font onduler, et elle reste à hauteur utile au-dessus du sol.
#[test]
fn guardrails_follow_the_road_not_the_ground() {
    let w = generate(&hairpin()).unwrap();
    // Base de chaque tronçon : milieu en plan et altitude.
    let rails: Vec<_> = w
        .colliders
        .iter()
        .filter_map(|c| match c.shape {
            ColliderShape::Capsule { a, b, radius } if radius == 0.1 && c.softness == 0.15 => {
                Some((a, b, (c.y[0] + c.y[1] - 0.5) * 0.5))
            }
            _ => None,
        })
        .collect();
    assert!(rails.len() > 20, "glissières absentes : {}", rails.len());
    for r in rails.windows(3).filter(|r| r[0].1 == r[1].0 && r[1].1 == r[2].0) {
        let kink = (r[2].2 - 2.0 * r[1].2 + r[0].2).abs();
        assert!(kink < 0.025, "glissière cassée de {:.1} cm en {:?}", kink * 100.0, r[1].0);
    }
    for (a, b, y) in rails {
        let soil = w.ground((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5).height;
        // La lisse commence 45 cm au-dessus de la base.
        assert!((-0.30..0.40).contains(&(y - soil)), "base à {:.2} m du sol en {a:?}", y - soil);
    }
}
