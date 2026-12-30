//! Contrôle visuel de la génération, sans GPU : petit rasteriseur logiciel.
//!
//! `cargo run --release -p world_gen --example preview -- <dossier> [filtre] [projet.rallyproj…]`

#[path = "../tests/common/mod.rs"]
mod common;

use common::village;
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
/// Extinction par mètre : air clair, sommets visibles à plusieurs dizaines de km.
const FOG: f32 = 1.0 / 45_000.0;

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

/// Ciel dégradé, plus pâle à l'horizon.
fn sky(up: f32) -> V3 {
    let t = up.clamp(0.0, 1.0).powf(0.45);
    [0.62 - 0.45 * t, 0.74 - 0.38 * t, 0.88 - 0.14 * t]
}

impl Frame<'_> {
    /// Perspective aérienne : le bleu diffuse plus que le rouge.
    fn air(&self, c: V3, d: f32) -> V3 {
        let density = [0.55, 0.85, 1.35].map(|k: f32| (-d * self.fog * k).exp());
        let glow = sky(0.02);
        std::array::from_fn(|k| c[k] * density[k] + glow[k] * (1.0 - density[k]))
    }

    /// Montagnes : normale par pixel issue de la carte, comme dans le moteur.
    fn backdrop(&mut self, b: &Backdrop) {
        let [w, h] = b.texture_size.map(|v| v as usize);
        for s in &b.sectors {
            for t in s.mesh.indices.chunks(3) {
                let k = [0, 1, 2].map(|k| t[k] as usize);
                let p = k.map(|k| -> V3 {
                    std::array::from_fn(|a| s.mesh.positions[k][a] + s.origin[a])
                });
                let (uv, n) = (k.map(|k| s.mesh.uvs[k]), k.map(|k| s.mesh.normals[k]));
                let view = p.map(|p| self.cam.axes.map(|a| dot(a, sub(p, self.cam.eye))));
                if view.iter().any(|v| v[2] < 20.0) {
                    continue;
                }
                let (sx, sy) = (SIZE.0 as f32, SIZE.1 as f32);
                let q = view.map(|v| {
                    let f = self.cam.focal / v[2];
                    [sx * 0.5 + v[0] * f, sy * 0.5 - v[1] * f, 1.0 / v[2]]
                });
                let area = (q[1][0] - q[0][0]) * (q[2][1] - q[0][1])
                    - (q[2][0] - q[0][0]) * (q[1][1] - q[0][1]);
                if area >= 0.0 {
                    continue;
                }
                let range = |k: usize, max: f32| {
                    let lo = q.iter().map(|p| p[k]).fold(f32::MAX, f32::min).max(0.0);
                    let hi = q.iter().map(|p| p[k]).fold(f32::MIN, f32::max).min(max - 1.0);
                    (lo as i32, hi as i32)
                };
                let ((x0, x1), (y0, y1)) = (range(0, sx), range(1, sy));
                // Tangente déduite des UV, comme MikkTSpace.
                let (e1, e2) = (sub(p[1], p[0]), sub(p[2], p[0]));
                let (d1, d2) = (uv[1][1] - uv[0][1], uv[2][1] - uv[0][1]);
                let det = (uv[1][0] - uv[0][0]) * d2 - (uv[2][0] - uv[0][0]) * d1;
                let along: V3 = std::array::from_fn(|k| (e1[k] * d2 - e2[k] * d1) / det);
                for y in y0..=y1 {
                    for x in x0..=x1 {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let e = |a: V3, b: V3| {
                            (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0])
                        };
                        let w3 = [e(q[1], q[2]) / area, e(q[2], q[0]) / area, e(q[0], q[1]) / area];
                        if w3.iter().any(|v| *v < 0.0) {
                            continue;
                        }
                        let iz: f32 = (0..3).map(|i| w3[i] * q[i][2]).sum();
                        let slot = y as usize * SIZE.0 + x as usize;
                        if iz <= self.depth[slot] {
                            continue;
                        }
                        self.depth[slot] = iz;
                        let m: V3 = std::array::from_fn(|i| w3[i] * q[i][2] / iz);
                        let mix =
                            |f: &dyn Fn(usize) -> f32| m[0] * f(0) + m[1] * f(1) + m[2] * f(2);
                        let (u, v) = (
                            mix(&|i| uv[i][0]) * w as f32 - 0.5,
                            mix(&|i| uv[i][1]) * h as f32 - 0.5,
                        );
                        let tap = |img: &[u8], lin: bool| -> V3 {
                            let at = |i: i64, j: i64| -> V3 {
                                let o = (j.clamp(0, h as i64 - 1) as usize * w
                                    + i.rem_euclid(w as i64) as usize)
                                    * 4;
                                std::array::from_fn(|k| {
                                    let c = img[o + k] as f32 / 255.0;
                                    if lin { c.powf(2.2) } else { c }
                                })
                            };
                            let (i, j) = (u.floor() as i64, v.floor() as i64);
                            let (fx, fy) = (u - u.floor(), v - v.floor());
                            let (a, b, c, d) =
                                (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
                            std::array::from_fn(|k| {
                                (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy)
                                    + (c[k] * (1.0 - fx) + d[k] * fx) * fy
                            })
                        };
                        let color = tap(&b.albedo, true);
                        let nm = tap(&b.normal, false).map(|v| v * 2.0 - 1.0);
                        let nv = unit(std::array::from_fn(|k| mix(&|i| n[i][k])));
                        let along_n = dot(along, nv);
                        let tangent = unit(std::array::from_fn(|k| along[k] - nv[k] * along_n));
                        let up = cross(nv, tangent);
                        let world: V3 = unit(std::array::from_fn(|k| {
                            tangent[k] * nm[0] + up[k] * nm[1] + nv[k] * nm[2]
                        }));
                        self.color[slot] = self.air(self.light(world, color), 1.0 / iz);
                    }
                }
            }
        }
    }

    fn light(&self, n: V3, c: V3) -> V3 {
        let lambert = dot(n, self.sun).max(0.0);
        let up = 0.5 + 0.5 * n[1];
        let l: V3 = [
            1.9 * lambert + 0.30 + 0.22 * up,
            1.72 * lambert + 0.31 + 0.28 * up,
            1.38 * lambert + 0.30 + 0.42 * up,
        ];
        std::array::from_fn(|k| c[k] * l[k])
    }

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
                let lit = self.light(n, std::array::from_fn(|k| t[k] * mix(&|v| v.color[k])));
                self.color[slot] = self.air(lit, 1.0 / iz);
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
    let color = (0..n)
        .map(|k| {
            let x = (k % SIZE.0) as f32 - SIZE.0 as f32 * 0.5;
            let y = SIZE.1 as f32 * 0.5 - (k / SIZE.0) as f32;
            let d = unit([x / cam.focal, y / cam.focal, 1.0]);
            sky((0..3).map(|i| d[i] * cam.axes[i][1]).sum())
        })
        .collect();
    let mut f = Frame { cam, depth: vec![0.0; n], color, textures, sun, fog };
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
    if let Some(b) = &world.backdrop {
        f.backdrop(b);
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

/// Un exemplaire de chaque végétal aligné sur un sol plat, à trois niveaux de détail.
fn orchard(dir: &std::path::Path, textures: &HashMap<MaterialId, Texture>) {
    let mut world = generate(&village()).expect("génération");
    let ground = MeshData {
        positions: vec![
            [-500.0, 0.0, 500.0],
            [500.0, 0.0, 500.0],
            [500.0, 0.0, -500.0],
            [-500.0, 0.0, -500.0],
        ],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uvs: vec![[0.0, 333.0], [333.0, 333.0], [333.0, 0.0], [0.0, 0.0]],
        colors: Vec::new(),
        indices: vec![0, 1, 2, 0, 2, 3],
    };
    world.meshes.truncate(1);
    let sol = &mut world.meshes[0];
    (sol.mesh, sol.material, sol.origin) = (ground, MaterialId::Grass, [0.0; 3]);
    world.backdrop = None;
    let plants: Vec<usize> = (0..world.archetypes.len())
        .filter(|k| world.archetypes[*k].lods[0].parts.iter().any(|p| p.0.is_foliage()))
        .collect();
    let groups: Vec<Vec<usize>> = plants.chunks(3).map(<[usize]>::to_vec).collect();
    for (g, group) in groups.iter().enumerate() {
        let small = group.iter().all(|k| world.archetypes[*k].radius < 4.0);
        let pitch = if small { 2.0 } else { 11.0 };
        let backup: Vec<_> = group.iter().map(|k| world.archetypes[*k].lods.clone()).collect();
        for level in 0..3 {
            world.batches = group
                .iter()
                .enumerate()
                .map(|(i, k)| InstanceBatch {
                    archetype: *k,
                    center: [0.0; 3],
                    instances: vec![Instance {
                        lean: [0.0; 2],
                        stretch: [1.0; 3],
                        pos: [(i as f32 - 1.0) * pitch, 0.0, 0.0],
                        yaw: 0.6 + i as f32,
                        scale: 1.0,
                    }],
                })
                .collect();
            for (k, lods) in group.iter().zip(&backup) {
                let mut lod = lods[level.min(lods.len() - 1)].clone();
                lod.max_distance = 1e6;
                world.archetypes[*k].lods = vec![lod];
            }
            let back = pitch * 2.2;
            let cam = Camera::look(
                [0.0, 1.7, back],
                [0.0, pitch * if small { 0.3 } else { 0.95 }, 0.0],
                66.0,
            );
            let img = render(&world, textures, cam, FOG);
            img.save(dir.join(format!("trees_{g}_{level}.png"))).expect("écriture");
        }
    }
    for id in MaterialId::ALL.into_iter().filter(|m| m.is_foliage()) {
        let t = synthesize(id, 1024, 1);
        let img = RgbImage::from_fn(1024, 1024, |x, y| {
            let p = &t.albedo[((y * 1024 + x) * 4) as usize..][..4];
            if p[3] < 128 { Rgb([190, 200, 215]) } else { Rgb([p[0], p[1], p[2]]) }
        });
        img.save(dir.join(format!("trees_{}.png", id.slug()))).expect("écriture");
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(args.next().unwrap_or_else(|| "preview".into()));
    let filter = args.next().unwrap_or_default();
    std::fs::create_dir_all(&dir).expect("dossier de sortie");
    let clock = Instant::now();
    let set: Vec<_> = MaterialId::ALL
        .iter()
        .map(|m| {
            let clock = Instant::now();
            let t = synthesize(*m, TEX, 1);
            println!("  {:<12} {:.2} s", m.slug(), clock.elapsed().as_secs_f32());
            (*m, t)
        })
        .collect();
    println!("textures : {:.2} s", clock.elapsed().as_secs_f32());
    let save = |img: RgbImage, name: String| {
        if name.contains(&filter) {
            img.save(dir.join(name)).expect("écriture");
        }
    };
    save(sheet(&set), "textures.png".into());
    let textures: HashMap<_, _> = set.iter().map(|(m, t)| (*m, Texture::new(t))).collect();
    if "trees".contains(&filter) || filter.starts_with("trees") {
        orchard(&dir, &textures);
        if filter.starts_with("trees") {
            return;
        }
    }
    let mut scenes = vec![("demo".to_owned(), demo_project()), ("village".to_owned(), village())];
    for path in args {
        let bytes = std::fs::read(&path).expect("projet illisible");
        let stem = std::path::Path::new(&path).file_stem().unwrap_or_default();
        let project = TrackProject::from_bytes(&bytes).expect("projet invalide");
        scenes.push((stem.to_string_lossy().into_owned(), project));
    }
    scenes.retain(|s| s.0.contains(filter.split('_').next().unwrap_or("")));
    for (label, project) in scenes {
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
            views.push((format!("{label}_drive{k}.png"), Camera::look(eye, target, 75.0), FOG));
        }
        // Un gros plan par modèle réellement posé, vu depuis l'axe de la route.
        for (k, a) in world.archetypes.iter().enumerate() {
            let near = |i: &Instance| world.line.nearest(i.pos[0], i.pos[2], 120.0).map(|n| n.gap);
            let all = world.batches.iter().filter(|b| b.archetype == k).flat_map(|b| &b.instances);
            let Some(i) =
                all.min_by(|a, b| near(a).unwrap_or(1e3).total_cmp(&near(b).unwrap_or(1e3)))
            else {
                continue;
            };
            let Some(n) = world.line.nearest(i.pos[0], i.pos[2], 200.0) else { continue };
            let road = world.line.interpolate(n.index, n.t).pos;
            let back = 1.0 + 1.6 * a.radius * i.scale;
            let d = unit(sub(road, i.pos));
            let eye: V3 = std::array::from_fn(|k| {
                i.pos[k] + d[k] * back + [d[2] * back * 0.6, 0.0, -d[0] * back * 0.6][k]
            });
            let eye = [eye[0], world.ground(eye[0], eye[2]).height + 1.6, eye[2]];
            let target = [i.pos[0], i.pos[1] + a.radius * 0.45, i.pos[2]];
            views.push((
                format!("{label}_at_{}.png", a.name),
                Camera::look(eye, target, 60.0),
                FOG,
            ));
        }
        let mid = world.line.sample_at(world.line.length * 0.5).pos;
        for (k, (dx, dy, dz)) in [(0.0, 420.0, 1.0), (170.0, 90.0, 190.0), (-420.0, 260.0, 420.0)]
            .into_iter()
            .enumerate()
        {
            let eye = [mid[0] + dx, mid[1] + dy, mid[2] + dz];
            views.push((format!("{label}_air{k}.png"), Camera::look(eye, mid, 60.0), FOG));
        }
        if let Some(b) = &world.backdrop {
            let n: usize = b.sectors.iter().map(|s| s.mesh.indices.len() / 3).sum();
            println!("  fond : {} secteurs, {n} triangles", b.sectors.len());
            let [w, h] = b.texture_size;
            for (name, img) in [("albedo", &b.albedo), ("normal", &b.normal)] {
                let img = RgbImage::from_fn(w, h, |x, y| {
                    let o = ((y * w + x) * 4) as usize;
                    Rgb([img[o], img[o + 1], img[o + 2]])
                });
                save(img, format!("{label}_back_{name}.png"));
            }
            let s = world.line.sample_at(world.line.length * 0.5).pos;
            for k in 0..8 {
                let a = k as f32 / 8.0 * std::f32::consts::TAU;
                let eye = [s[0], s[1] + 25.0, s[2]];
                let to = [s[0] + a.sin() * 100.0, s[1] + 31.0, s[2] - a.cos() * 100.0];
                views.push((format!("{label}_pan{k}.png"), Camera::look(eye, to, 62.0), FOG));
                let far = [to[0], s[1] + 36.0, to[2]];
                views.push((format!("{label}_tele{k}.png"), Camera::look(eye, far, 14.0), FOG));
            }
            let high = [s[0] - 2500.0, s[1] + 1800.0, s[2] + 2500.0];
            views.push((format!("{label}_seam.png"), Camera::look(high, s, 60.0), FOG));
        }
        if label == "village" {
            // Planche des modèles sur fond neutre, neuf par vue.
            let names: Vec<usize> = (0..world.archetypes.len()).collect();
            for (page, group) in names.chunks(8).enumerate() {
                let mut stand = world.clone();
                stand.meshes.clear();
                stand.backdrop = None;
                stand.batches = Vec::new();
                let mut x = 0.0;
                for k in group {
                    let r = world.archetypes[*k].radius.min(9.0);
                    let pos = [x + r, 0.0, 0.0];
                    let one = Instance {
                        pos,
                        yaw: std::f32::consts::PI - 0.6,
                        scale: 1.0,
                        lean: [0.0; 2],
                        stretch: [1.0; 3],
                    };
                    stand.batches.push(InstanceBatch {
                        archetype: *k,
                        center: pos,
                        instances: vec![one],
                    });
                    x += 2.0 * r;
                }
                let name = format!("{label}_gallery{page}.png");
                if name.contains(&filter) {
                    let eye = [x * 0.5, 0.9 + x * 0.12, x * 0.75];
                    let cam = Camera::look(eye, [x * 0.5, x * 0.06, 0.0], 72.0);
                    save(render(&stand, &textures, cam, 0.0), name);
                }
            }
            for (k, (eye, to)) in [
                ([-130.0, 35.0, 90.0], [-40.0, 0.0, 20.0]),
                ([196.0, 11.0, -26.0], [226.0, 0.0, -26.0]),
                ([98.0, 9.0, -112.0], [135.0, 0.0, -150.0]),
                ([24.0, 9.0, 4.0], [0.0, 0.0, 24.0]),
                ([204.0, 1.6, -9.0], [225.0, 0.8, -12.0]),
                ([-55.0, 2.2, 22.0], [-45.0, 3.0, 4.0]),
                ([-84.0, 2.2, 26.0], [-100.0, 3.0, 10.0]),
                ([-31.0, 2.2, 26.0], [-20.0, 3.0, 42.0]),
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
