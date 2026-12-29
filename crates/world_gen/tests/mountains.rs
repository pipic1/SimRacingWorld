//! Montagnes à l'horizon et étagement en altitude.

use std::collections::HashMap;
use track_core::*;
use world_gen::*;

type V3 = [f32; 3];

/// Relief continu : vallée de montagne vers 1900 m, sommets de plus de 3500 m.
fn height(x: f32, z: f32) -> f32 {
    let r = x.hypot(z);
    let ridge = |s: f32| 1.0 - ((x / s).sin() * (z / s * 1.3 + 0.7).cos()).abs();
    let massif = (r / 9000.0).min(1.0);
    1900.0 + 0.18 * z + 40.0 * (x / 260.0).sin() + massif * 1500.0 * ridge(4100.0).powi(2)
}

fn alps() -> TrackProject {
    let mut p = TrackProject::new("col", LatLon::new(45.05, 6.4));
    let proj = p.projection();
    let pts = [[-500.0, 80.0], [-250.0, -40.0], [0.0, 30.0], [250.0, -60.0], [520.0, 20.0]];
    p.points = pts.iter().map(|q| SplinePoint::new(proj.to_latlon(*q))).collect();
    p.terrain = Some(TerrainGrid::from_fn([-1200.0, -700.0], 12.0, 201, 118, height));
    let radii: Vec<f32> =
        (0..90).map(|k| 600.0 * (80_000.0f32 / 600.0).powf(k as f32 / 89.0)).collect();
    p.panorama = Some(Panorama::from_fn([0.0, 0.0], radii, 1024, height));
    p.biome.forest_density = 0.7;
    p.biome.snow_line = 2700.0;
    p
}

fn world(p: &TrackProject) -> World {
    let small = Options { backdrop_texture: [1024, 256], ..Options::default() };
    generate_with(p, &small).expect("projet valide")
}

fn faces(b: &Backdrop) -> Vec<[V3; 3]> {
    let mut out = Vec::new();
    for s in &b.sectors {
        for t in s.mesh.indices.chunks(3) {
            out.push([0, 1, 2].map(|k| {
                let q = s.mesh.positions[t[k] as usize];
                std::array::from_fn(|a| q[a] + s.origin[a])
            }));
        }
    }
    out
}

/// Altitude du fond à la verticale d'un point.
fn sky_ray(faces: &[[V3; 3]], x: f32, z: f32) -> Option<f32> {
    faces.iter().find_map(|[a, b, c]| {
        let edge = |p: &V3, q: &V3| (q[0] - p[0]) * (z - p[2]) - (q[2] - p[2]) * (x - p[0]);
        let w = [edge(b, c), edge(c, a), edge(a, b)];
        let sum: f32 = w.iter().sum();
        (sum.abs() > 1e-3 && w.iter().all(|v| v / sum >= -1e-4))
            .then(|| (w[0] * a[1] + w[1] * b[1] + w[2] * c[1]) / sum)
    })
}

#[test]
fn no_panorama_no_backdrop() {
    let mut p = alps();
    p.panorama = None;
    assert!(world(&p).backdrop.is_none());
}

#[test]
fn backdrop_is_light_and_well_formed() {
    let w = world(&alps());
    let b = w.backdrop.as_ref().expect("fond attendu");
    assert!((12..=24).contains(&b.sectors.len()));
    let [tw, th] = b.texture_size;
    assert_eq!(b.albedo.len(), (tw * th * 4) as usize);
    assert_eq!(b.normal.len(), b.albedo.len());
    let (mut lo, mut hi, mut count) = (f32::MAX, f32::MIN, 0);
    for s in &b.sectors {
        let n = s.mesh.positions.len();
        assert!(s.mesh.normals.len() == n && s.mesh.uvs.len() == n);
        assert!(s.mesh.indices.iter().all(|i| (*i as usize) < n));
        count += s.mesh.indices.len() / 3;
        for uv in &s.mesh.uvs {
            assert!((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]));
            (lo, hi) = (lo.min(uv[0]), hi.max(uv[0]));
        }
    }
    assert!(count <= 120_000, "{count} triangles");
    assert_eq!((lo, hi), (0.0, 1.0), "raccord en azimut");
    // Faces visibles du dessus.
    for [a, b, c] in faces(b) {
        assert!((b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]) >= 0.0);
    }
}

#[test]
fn backdrop_has_no_cracks() {
    let w = world(&alps());
    let b = w.backdrop.as_ref().expect("fond attendu");
    let key = |p: V3| p.map(|v| (v * 2.0).round() as i32);
    let near = |p: V3| w.ground_index.terrain(p[0], p[2]).is_some();
    let mut edges: HashMap<_, (u32, [V3; 2])> = HashMap::new();
    for t in faces(b) {
        for k in 0..3 {
            let (p, q) = (t[k], t[(k + 1) % 3]);
            let id = (key(p).min(key(q)), key(p).max(key(q)));
            edges.entry(id).or_insert((0, [p, q])).0 += 1;
        }
    }
    let open = edges.values().filter(|(n, _)| *n == 1);
    let bad = open.filter(|(_, [p, q])| {
        let rim = |v: &V3| v[0].hypot(v[2]) > 79_000.0;
        !(rim(p) && rim(q)) && !(near(*p) && near(*q))
    });
    // Les arrondis de position peuvent séparer quelques arêtes lointaines.
    assert!(bad.count() * 1000 < edges.len());
}

#[test]
fn backdrop_meets_the_terrain_from_below() {
    let w = world(&alps());
    let faces: Vec<_> = faces(w.backdrop.as_ref().expect("fond attendu"))
        .into_iter()
        .filter(|t| t.iter().any(|p| p[0].abs() < 3000.0 && p[2].abs() < 3000.0))
        .collect();
    let (mut under, mut beyond) = (0, 0);
    for i in 0..60 {
        for j in 0..60 {
            let (x, z) = (-2300.0 + i as f32 * 78.7, -2300.0 + j as f32 * 78.3);
            let back = sky_ray(&faces, x, z);
            match (w.ground_index.terrain(x, z), back) {
                (Some(g), Some(h)) => {
                    assert!(h < g.height + 0.3, "fond visible en {x} {z} : {h} > {}", g.height);
                    under += 1;
                }
                (None, back) => {
                    let h = back.unwrap_or_else(|| panic!("trou en {x} {z}"));
                    assert!((h - height(x, z)).abs() < 40.0, "relief faux en {x} {z} : {h}");
                    beyond += 1;
                }
                _ => {}
            }
        }
    }
    assert!(under > 50 && beyond > 500, "{under} {beyond}");
}

#[test]
fn altitude_rules_the_near_world() {
    let mut p = alps();
    let low = world(&p);
    let trees = |w: &World| -> usize {
        let kinds = ["spruce", "fir", "larch", "pine", "oak", "beech", "maple", "birch"];
        let tree = |b: &&InstanceBatch| {
            let name = &w.archetypes[b.archetype].name;
            kinds.iter().any(|k| name.starts_with(k))
        };
        w.batches.iter().filter(tree).map(|b| b.instances.len()).sum()
    };
    let snow = |w: &World| w.meshes.iter().any(|m| m.material == MaterialId::Snow);
    assert!(trees(&low) > 200 && !snow(&low));
    // Même route, mille mètres plus haut.
    if let Some(t) = &mut p.terrain {
        t.heights.iter_mut().for_each(|h| *h += 1000.0);
    }
    p.panorama = None;
    let high = world(&p);
    assert_eq!(trees(&high), 0);
    assert!(snow(&high));
}
