//! Contrôle visuel de la génération, sans GPU : petit rasteriseur logiciel.
//!
//! `cargo run --release -p world_gen --example preview -- <dossier> [filtre]`

use image::{Rgb, RgbImage};
use rayon::prelude::*;
use std::collections::HashMap;
use std::time::Instant;
use track_core::*;
use world_gen::textures::{PbrTextures, synthesize};
use world_gen::*;

type V3 = [f32; 3];
const SIZE: (usize, usize) = (1280, 720);
const TEX: u32 = 512;

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-9);
    a.map(|v| v / l)
}

/// Village de contrôle : bâtiments, haies, murs, bois, champs, rivière, lacet serré.
fn village() -> TrackProject {
    let mut p = TrackProject::new("village", LatLon::new(45.87, 3.035));
    let proj = p.projection();
    let ll = |q: &[[f32; 2]]| q.iter().map(|q| proj.to_latlon(*q)).collect::<Vec<_>>();
    let pts = [
        [-330.0, 120.0],
        [-240.0, 100.0],
        [-150.0, 40.0],
        [-60.0, 20.0],
        [40.0, 30.0],
        [130.0, 5.0],
        [215.0, -10.0],
        [235.0, -26.0],
        [214.0, -42.0],
        [130.0, -50.0],
        [40.0, -80.0],
        [-40.0, -150.0],
        [-20.0, -240.0],
        [90.0, -290.0],
        [240.0, -300.0],
    ];
    p.points = ll(&pts).into_iter().map(SplinePoint::new).collect();
    p.points[9].surface = Some(SurfaceType::Gravel);
    p.points[11].surface = Some(SurfaceType::Dirt);
    p.biome.shoulder = ShoulderKind::Ditch;
    p.terrain = Some(TerrainGrid::from_fn([-900.0, -900.0], 20.0, 91, 91, |x, z| {
        880.0
            + 0.13 * z
            + 16.0 * (x * 0.008).sin() * (z * 0.006).cos()
            + 60.0 * (-((x - 500.0).powi(2) + (z + 500.0).powi(2)) / 60000.0).exp()
    }));
    let mut add = |kind, q: &[[f32; 2]]| {
        let osm_id = p.features.len() as i64 + 1;
        p.features.push(MapFeature { osm_id, kind, geometry: ll(q) });
    };
    let rect = |x: f32, z: f32, w: f32, d: f32, a: f32| -> Vec<[f32; 2]> {
        let (s, c) = a.sin_cos();
        [(-w, -d), (w, -d), (w, d), (-w, d)]
            .map(|(u, v)| [x + (u * c - v * s) * 0.5, z + (u * s + v * c) * 0.5])
            .to_vec()
    };
    let house = |height, roof| FeatureKind::Building { height, roof };
    add(house(6.0, RoofKind::Gabled), &rect(-100.0, 10.0, 14.0, 9.0, -0.3));
    add(house(5.5, RoofKind::Hipped), &rect(-72.0, 38.0, 12.0, 10.0, -0.2));
    add(house(7.0, RoofKind::Gabled), &rect(-45.0, 4.0, 9.0, 13.0, 0.0));
    add(house(6.0, RoofKind::Gabled), &rect(-20.0, 42.0, 16.0, 8.0, 0.1));
    add(house(8.0, RoofKind::Flat), &rect(20.0, 52.0, 18.0, 12.0, 0.1));
    add(
        house(6.0, RoofKind::Gabled),
        &[[20.0, -4.0], [38.0, -6.0], [39.0, 4.0], [31.0, 5.0], [30.0, 13.0], [22.0, 14.0]],
    );
    add(
        FeatureKind::Road { width: 4.5, surface: SurfaceType::Asphalt },
        &[
            [-20.0, 200.0],
            [0.0, 120.0],
            [2.0, 26.0],
            [-5.0, -30.0],
            [-90.0, -90.0],
            [-300.0, -120.0],
        ],
    );
    add(
        FeatureKind::Road { width: 3.0, surface: SurfaceType::Dirt },
        &[[-190.0, 71.0], [-200.0, 0.0], [-280.0, -40.0]],
    );
    // La spéciale emprunte cette route.
    add(FeatureKind::Road { width: 6.0, surface: SurfaceType::Asphalt }, &pts[0..6]);
    add(FeatureKind::Hedge, &[[-140.0, 25.0], [-125.0, -25.0], [-60.0, -40.0]]);
    add(FeatureKind::Wall { height: 1.4 }, &[[-118.0, 38.0], [-95.0, 32.0], [-90.0, 60.0]]);
    add(
        FeatureKind::Forest { leaf: LeafKind::Mixed },
        &[[60.0, 40.0], [220.0, 20.0], [330.0, 60.0], [300.0, 220.0], [90.0, 200.0]],
    );
    add(
        FeatureKind::Forest { leaf: LeafKind::Needleleaved },
        &[[-120.0, -190.0], [20.0, -200.0], [60.0, -400.0], [-160.0, -380.0]],
    );
    add(FeatureKind::Field, &[[-300.0, 130.0], [-170.0, 75.0], [-140.0, 190.0], [-280.0, 230.0]]);
    add(FeatureKind::Meadow, &[[60.0, -110.0], [200.0, -90.0], [220.0, -240.0], [70.0, -250.0]]);
    add(
        FeatureKind::Water,
        &[[120.0, -130.0], [160.0, -120.0], [180.0, -160.0], [140.0, -190.0], [110.0, -165.0]],
    );
    add(
        FeatureKind::Stream { width: 3.0 },
        &[[140.0, -190.0], [100.0, -130.0], [90.0, -20.0], [80.0, 90.0], [60.0, 260.0]],
    );
    add(FeatureKind::Tree, &[[-30.0, -12.0]]);
    let prop =
        |kind, x, z| PlacedProp { kind, pos: proj.to_latlon([x, z]), yaw_deg: 30.0, scale: 1.0 };
    p.props = vec![
        prop(PropKind::HayBale, -146.0, 47.0),
        prop(PropKind::HayBale, -144.0, 47.5),
        prop(PropKind::TireStack, 240.0, -26.0),
        prop(PropKind::RoadSign, 195.0, -2.0),
        prop(PropKind::Rock, -60.0, 28.0),
        prop(PropKind::Tree, -155.0, 60.0),
    ];
    p
}

struct Texture {
    levels: Vec<(usize, Vec<[f32; 4]>)>,
}

impl Texture {
    fn new(t: &PbrTextures) -> Self {
        let lin = |v: u8| (v as f32 / 255.0).powf(2.2);
        let mut cur: Vec<[f32; 4]> = t
            .albedo
            .chunks(4)
            .map(|c| [lin(c[0]), lin(c[1]), lin(c[2]), c[3] as f32 / 255.0])
            .collect();
        let mut n = t.size as usize;
        let mut levels = vec![(n, cur.clone())];
        while n > 1 {
            let h = n / 2;
            cur = (0..h * h)
                .map(|k| {
                    let (i, j) = (k % h * 2, k / h * 2);
                    let q = [
                        cur[j * n + i],
                        cur[j * n + i + 1],
                        cur[(j + 1) * n + i],
                        cur[(j + 1) * n + i + 1],
                    ];
                    std::array::from_fn(|a| q.iter().map(|c| c[a]).sum::<f32>() * 0.25)
                })
                .collect();
            n = h;
            levels.push((n, cur.clone()));
        }
        Self { levels }
    }

    fn get(&self, u: f32, v: f32, level: f32) -> [f32; 4] {
        let (n, t) = &self.levels[(level.max(0.0) as usize).min(self.levels.len() - 1)];
        let (x, y) = (u * *n as f32 - 0.5, v * *n as f32 - 0.5);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let at = |i: i64, j: i64| {
            t[j.rem_euclid(*n as i64) as usize * n + i.rem_euclid(*n as i64) as usize]
        };
        let (i, j) = (x.floor() as i64, y.floor() as i64);
        let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
        std::array::from_fn(|k| {
            (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy
        })
    }
}

struct Camera {
    eye: V3,
    axes: [V3; 3],
    focal: f32,
}

impl Camera {
    fn look(eye: V3, target: V3, fov_deg: f32) -> Self {
        let f = unit(sub(target, eye));
        let r = unit(cross(f, if f[1].abs() > 0.99 { [0.0, 0.0, -1.0] } else { [0.0, 1.0, 0.0] }));
        Self {
            eye,
            axes: [r, cross(r, f), f],
            focal: SIZE.0 as f32 * 0.5 / (fov_deg.to_radians() * 0.5).tan(),
        }
    }
}

#[derive(Clone, Copy)]
struct Vert {
    cam: V3,
    normal: V3,
    uv: [f32; 2],
    color: V3,
}

struct Frame<'a> {
    cam: Camera,
    depth: Vec<f32>,
    color: Vec<V3>,
    textures: &'a HashMap<MaterialId, Texture>,
    sun: V3,
    fog: f32,
}

impl Frame<'_> {
    fn draw(
        &mut self,
        mesh: &MeshData,
        material: MaterialId,
        place: impl Fn(V3) -> V3,
        turn: impl Fn(V3) -> V3,
    ) {
        let verts: Vec<Vert> = (0..mesh.positions.len())
            .map(|k| {
                let d = sub(place(mesh.positions[k]), self.cam.eye);
                let c = mesh.colors.get(k).copied().unwrap_or([1.0; 4]);
                Vert {
                    cam: self.cam.axes.map(|a| dot(a, d)),
                    normal: turn(mesh.normals[k]),
                    uv: mesh.uvs[k],
                    color: [c[0], c[1], c[2]],
                }
            })
            .collect();
        for t in mesh.indices.chunks(3) {
            self.triangle([0, 1, 2].map(|k| verts[t[k] as usize]), material);
        }
    }

    fn triangle(&mut self, v: [Vert; 3], material: MaterialId) {
        const NEAR: f32 = 0.15;
        if v.iter().all(|v| v.cam[2] < NEAR) {
            return;
        }
        // Découpe au plan proche.
        let mut poly: Vec<Vert> = Vec::with_capacity(4);
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            if a.cam[2] >= NEAR {
                poly.push(a);
            }
            if (a.cam[2] >= NEAR) != (b.cam[2] >= NEAR) {
                let t = (NEAR - a.cam[2]) / (b.cam[2] - a.cam[2]);
                let m = |x: V3, y: V3| -> V3 { std::array::from_fn(|k| x[k] + (y[k] - x[k]) * t) };
                poly.push(Vert {
                    cam: m(a.cam, b.cam),
                    normal: m(a.normal, b.normal),
                    uv: std::array::from_fn(|k| a.uv[k] + (b.uv[k] - a.uv[k]) * t),
                    color: m(a.color, b.color),
                });
            }
        }
        for k in 1..poly.len().saturating_sub(1) {
            self.fill([poly[0], poly[k], poly[k + 1]], material);
        }
    }

    fn fill(&mut self, v: [Vert; 3], material: MaterialId) {
        let (w, h) = (SIZE.0 as f32, SIZE.1 as f32);
        let s = v.map(|v| {
            let iz = 1.0 / v.cam[2];
            [w * 0.5 + v.cam[0] * self.cam.focal * iz, h * 0.5 - v.cam[1] * self.cam.focal * iz, iz]
        });
        let area =
            (s[1][0] - s[0][0]) * (s[2][1] - s[0][1]) - (s[2][0] - s[0][0]) * (s[1][1] - s[0][1]);
        // Écran en Y vers le bas : face avant = aire négative.
        if area == 0.0 || (area > 0.0 && !material.is_foliage()) {
            return;
        }
        let bound = |k: usize, max: usize| {
            let lo = s.iter().map(|p| p[k]).fold(f32::MAX, f32::min).max(0.0) as usize;
            let hi = s.iter().map(|p| p[k]).fold(f32::MIN, f32::max).min(max as f32 - 1.0);
            (lo, hi)
        };
        let ((x0, x1), (y0, y1)) = (bound(0, SIZE.0), bound(1, SIZE.1));
        if x1 < 0.0 || y1 < 0.0 {
            return;
        }
        let texture = &self.textures[&material];
        let uv_area = ((v[1].uv[0] - v[0].uv[0]) * (v[2].uv[1] - v[0].uv[1])
            - (v[2].uv[0] - v[0].uv[0]) * (v[1].uv[1] - v[0].uv[1]))
            .abs();
        let level = 0.5 * (uv_area * (TEX * TEX) as f32 / area.abs().max(1e-6)).max(1e-6).log2();
        for y in y0..=y1 as usize {
            for x in x0..=x1 as usize {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let e = |a: [f32; 3], b: [f32; 3]| {
                    (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])
                };
                let b = [e(s[1], s[2]) / area, e(s[2], s[0]) / area, e(s[0], s[1]) / area];
                if b.iter().any(|v| *v < 0.0) {
                    continue;
                }
                let iz = b[0] * s[0][2] + b[1] * s[1][2] + b[2] * s[2][2];
                let slot = y * SIZE.0 + x;
                if iz <= self.depth[slot] {
                    continue;
                }
                let p: [f32; 3] = std::array::from_fn(|k| b[k] * s[k][2] / iz);
                let mix =
                    |f: &dyn Fn(&Vert) -> f32| p[0] * f(&v[0]) + p[1] * f(&v[1]) + p[2] * f(&v[2]);
                let t = texture.get(mix(&|v| v.uv[0]), mix(&|v| v.uv[1]), level);
                if material.is_foliage() && t[3] < 0.5 - 0.06 * level.clamp(0.0, 6.0) {
                    continue;
                }
                self.depth[slot] = iz;
                let n = unit(std::array::from_fn(|k| mix(&|v| v.normal[k])));
                let lambert = dot(n, self.sun).max(0.0);
                let up = 0.5 + 0.5 * n[1];
                let light: V3 = [
                    1.9 * lambert + 0.30 + 0.22 * up,
                    1.72 * lambert + 0.31 + 0.28 * up,
                    1.38 * lambert + 0.30 + 0.42 * up,
                ];
                let haze = 1.0 - (-self.fog / iz).exp();
                let sky = [0.62, 0.72, 0.82];
                self.color[slot] = std::array::from_fn(|k| {
                    t[k] * mix(&|v| v.color[k]) * light[k] * (1.0 - haze) + sky[k] * haze
                });
            }
        }
    }
}

fn render(
    world: &World,
    textures: &HashMap<MaterialId, Texture>,
    cam: Camera,
    fog: f32,
) -> RgbImage {
    let n = SIZE.0 * SIZE.1;
    let sun = unit([0.55, 0.62, 0.45]);
    let eye = cam.eye;
    let forward = cam.axes[2];
    let mut f =
        Frame { cam, depth: vec![0.0; n], color: vec![[0.55, 0.68, 0.84]; n], textures, sun, fog };
    for m in &world.meshes {
        f.draw(&m.mesh, m.material, |p| std::array::from_fn(|k| p[k] + m.origin[k]), |n| n);
    }
    for b in &world.batches {
        let a = &world.archetypes[b.archetype];
        for i in &b.instances {
            let d = sub(i.pos, eye);
            let dist = dot(d, d).sqrt();
            if dot(d, forward) < -a.radius * i.scale {
                continue;
            }
            let Some(lod) = a.lods.iter().find(|l| dist <= l.max_distance) else { continue };
            let (s, c) = i.yaw.sin_cos();
            let turn = |p: V3| [p[0] * c + p[2] * s, p[1], p[2] * c - p[0] * s];
            for (material, mesh) in &lod.parts {
                f.draw(
                    mesh,
                    *material,
                    |p| {
                        let q = turn(p);
                        std::array::from_fn(|k| q[k] * i.scale + i.pos[k])
                    },
                    turn,
                );
            }
        }
    }
    let mut img = RgbImage::new(SIZE.0 as u32, SIZE.1 as u32);
    for (k, c) in f.color.iter().enumerate() {
        let tone = c.map(|v| {
            let v = v * 0.95;
            ((v * (2.51 * v + 0.03) / (v * (2.43 * v + 0.59) + 0.14))
                .clamp(0.0, 1.0)
                .powf(1.0 / 2.2)
                * 255.0) as u8
        });
        img.put_pixel((k % SIZE.0) as u32, (k / SIZE.0) as u32, Rgb(tone));
    }
    img
}

/// Planche : albédo répété 2 × 2 à gauche, éclairé par la carte de normales à droite.
fn sheet(set: &[(MaterialId, PbrTextures)]) -> RgbImage {
    let (cols, tile) = (5u32, 300u32);
    let mut img = RgbImage::new(cols * tile, set.len().div_ceil(cols as usize) as u32 * tile);
    for (k, (_, t)) in set.iter().enumerate() {
        let (ox, oy) = (k as u32 % cols * tile, k as u32 / cols * tile);
        for y in 0..tile - 4 {
            for x in 0..tile - 4 {
                let at = |x: u32, y: u32| {
                    ((y * 2 * t.size / tile % t.size * t.size + x * 2 * t.size / tile % t.size) * 4)
                        as usize
                };
                let i = at(x, y);
                let n: V3 = std::array::from_fn(|k| t.normal[i + k] as f32 / 127.5 - 1.0);
                let l = if x + y < tile {
                    1.0
                } else {
                    0.45 + 0.9 * dot(unit(n), unit([-0.6, 0.6, 0.6])).max(0.0)
                };
                let a = t.albedo[i + 3] as f32 / 255.0;
                let c: [u8; 3] = std::array::from_fn(|k| {
                    ((t.albedo[i + k] as f32 * l) * a + 200.0 * (1.0 - a)).min(255.0) as u8
                });
                img.put_pixel(ox + x, oy + y, Rgb(c));
            }
        }
    }
    img
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().unwrap_or_else(|| "preview".into()));
    let filter = args.next().unwrap_or_default();
    std::fs::create_dir_all(&dir).expect("dossier de sortie");
    let clock = Instant::now();
    let set: Vec<_> = MaterialId::ALL.iter().map(|m| (*m, synthesize(*m, TEX, 1))).collect();
    println!("textures : {:.2} s", clock.elapsed().as_secs_f32());
    let save = |img: RgbImage, name: String| {
        if name.contains(&filter) {
            img.save(dir.join(name)).expect("écriture");
        }
    };
    save(sheet(&set), "textures.png".into());
    let textures: HashMap<_, _> = set.iter().map(|(m, t)| (*m, Texture::new(t))).collect();
    for (label, project) in [("demo", demo_project()), ("village", village())] {
        let clock = Instant::now();
        let world = generate(&project).expect("génération");
        let tris: usize = world.meshes.iter().map(|m| m.mesh.indices.len() / 3).sum();
        println!(
            "{label} : {:.2} s, {} maillages, {tris} triangles, {} obstacles",
            clock.elapsed().as_secs_f32(),
            world.meshes.len(),
            world.colliders.len()
        );
        let mut counts = vec![0; world.archetypes.len()];
        world.batches.iter().for_each(|b| counts[b.archetype] += b.instances.len());
        for (a, n) in world.archetypes.iter().zip(&counts) {
            let lods: Vec<usize> = a
                .lods
                .iter()
                .map(|l| l.parts.iter().map(|p| p.1.indices.len() / 3).sum())
                .collect();
            println!("  {:<16} x{n:<6} triangles par niveau {lods:?}", a.name);
        }
        let mut views: Vec<(String, Camera, f32)> = Vec::new();
        for k in 0..8 {
            let d = world.line.length * k as f32 / 8.0;
            let (a, b) = (world.line.sample_at(d), world.line.sample_at(d + 14.0));
            let eye = [a.pos[0], a.pos[1] + 1.5, a.pos[2]];
            let target = [b.pos[0], b.pos[1] + 1.0, b.pos[2]];
            views.push((format!("{label}_drive{k}.png"), Camera::look(eye, target, 75.0), 0.0009));
        }
        let mid = world.line.sample_at(world.line.length * 0.5).pos;
        for (k, (dx, dy, dz)) in [(0.0, 420.0, 1.0), (170.0, 90.0, 190.0), (-420.0, 260.0, 420.0)]
            .into_iter()
            .enumerate()
        {
            let eye = [mid[0] + dx, mid[1] + dy, mid[2] + dz];
            views.push((format!("{label}_air{k}.png"), Camera::look(eye, mid, 60.0), 0.0002));
        }
        if label == "village" {
            for (k, (eye, to)) in [
                ([-130.0, 35.0, 90.0], [-40.0, 0.0, 20.0]),
                ([265.0, 14.0, 10.0], [215.0, 0.0, -28.0]),
                ([60.0, 30.0, -30.0], [150.0, -8.0, -160.0]),
                ([30.0, 14.0, 60.0], [0.0, 0.0, 22.0]),
            ]
            .into_iter()
            .enumerate()
            {
                let up = |p: V3| [p[0], world.ground(p[0], p[2]).height + p[1], p[2]];
                views.push((
                    format!("{label}_spot{k}.png"),
                    Camera::look(up(eye), up(to), 65.0),
                    0.0004,
                ));
            }
        }
        views.into_par_iter().filter(|v| v.0.contains(&filter)).for_each(|(name, cam, fog)| {
            save(render(&world, &textures, cam, fog), name);
        });
    }
}
