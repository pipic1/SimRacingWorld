//! Lumière qui rebondit entre les surfaces : autour de la spéciale, une grille de points
//! reçoit la lumière venue de toutes les directions, ciel, sol ensoleillé, murs, rochers et
//! feuillages compris. Le résultat éclaire tout, voiture comprise, par les volumes
//! d'irradiance de Bevy (six directions par point).

use crate::Quality;
use crate::sky::Sky;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::light::{IrradianceVolume, LightProbe};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::renderer::RenderDevice;
use rayon::prelude::*;
use std::f32::consts::PI;
use track_core::SurfaceType;
use world_gen::{ColliderShape, MaterialId, World};

/// Marge autour de la spéciale (m).
const MARGIN: f32 = 90.0;
/// Finesse de la carte des obstacles (m).
const CELL: f32 = 1.5;
/// Hauteur calculée au-dessus du sol : plus haut, la lumière ne change plus guère (m).
const TALL: f32 = 18.0;
const RAYS: usize = 64;
const REACH: f32 = 70.0;

const AXES: [Vec3; 6] = [Vec3::NEG_X, Vec3::X, Vec3::NEG_Y, Vec3::Y, Vec3::NEG_Z, Vec3::Z];
type Cube = [Vec3; 6];

pub struct Bounce {
    /// Volume fin autour de la spéciale.
    pub near: Image,
    pub center: Vec3,
    pub extent: Vec3,
    /// Ambiance dégagée, pour tout ce qui est au-delà.
    pub far: Image,
}

/// Ce que contient une case du plan : sol, puis obstacle plein, puis feuillage.
#[derive(Clone, Copy)]
struct Spot {
    ground: f32,
    normal: Vec3,
    soil: Vec3,
    solid: f32,
    paint: Vec3,
    leaves: [f32; 2],
    density: f32,
    /// Part du soleil qui atteint le sol, et lumière que celui-ci renvoie.
    sunlit: f32,
    glow: Vec3,
}

struct Map {
    min: Vec2,
    size: UVec2,
    spots: Vec<Spot>,
    sun: Vec3,
    sun_lux: Vec3,
    sky_lux: Vec3,
}

/// Couleur moyenne réfléchie et transmise par un houppier (transmission foliaire comprise).
const CANOPY_TRANSMIT: Vec3 = Vec3::new(0.105, 0.155, 0.078);
/// Part minimale du ciel diffus qui traverse encore les trouées d'une voûte fermée.
const CANOPY_FLOOR: f32 = 0.20;

fn soil(surface: SurfaceType) -> Vec3 {
    match surface {
        SurfaceType::Asphalt => vec3(0.07, 0.07, 0.072),
        SurfaceType::Gravel => vec3(0.30, 0.26, 0.20),
        SurfaceType::Dirt => vec3(0.24, 0.17, 0.11),
        SurfaceType::Grass => vec3(0.13, 0.155, 0.065),
    }
}

impl Map {
    fn new(world: &World, sky: &Sky, min: Vec2, max: Vec2) -> Self {
        let size = ((max - min) / CELL).ceil().as_uvec2().max(UVec2::ONE);
        let spots = (0..size.x * size.y)
            .into_par_iter()
            .map(|i| {
                let p = min + (uvec2(i % size.x, i / size.x).as_vec2() + 0.5) * CELL;
                let hit = world.ground(p.x, p.y);
                Spot {
                    ground: hit.height,
                    normal: hit.normal.into(),
                    soil: soil(hit.surface),
                    solid: f32::MIN,
                    paint: Vec3::ZERO,
                    leaves: [f32::MAX, f32::MIN],
                    density: 0.0,
                    sunlit: 1.0,
                    glow: Vec3::ZERO,
                }
            })
            .collect();
        let tint = sky.sun_color;
        let sun_lux = vec3(tint.red, tint.green, tint.blue) * sky.sun_lux;
        let mut map = Self { min, size, spots, sun: sky.sun_dir, sun_lux, sky_lux: Vec3::ZERO };
        map.plant(world);
        map.build(world);
        map
    }

    fn at(&self, p: Vec2) -> usize {
        let last = self.size.as_vec2() - 1.0;
        let c = ((p - self.min) / CELL).clamp(Vec2::ZERO, last).as_uvec2();
        (c.y * self.size.x + c.x) as usize
    }

    /// Cases dont le centre est à moins de `radius` de `p` ; toujours au moins une.
    fn disk(&self, p: Vec2, radius: f32) -> Vec<usize> {
        let n = (radius / CELL).ceil() as i32;
        let mut out = vec![self.at(p)];
        for j in -n..=n {
            for i in -n..=n {
                let d = vec2(i as f32, j as f32) * CELL;
                if (i, j) != (0, 0) && d.length() < radius {
                    out.push(self.at(p + d));
                }
            }
        }
        out
    }

    fn plant(&mut self, world: &World) {
        // Rayon, hauteur, feuillage ou pierre, de chaque modèle.
        let shapes: Vec<_> = world
            .archetypes
            .iter()
            .map(|a| {
                let parts = || a.lods.first().into_iter().flat_map(|l| &l.parts);
                let points = || parts().flat_map(|(_, m)| &m.positions);
                let height = points().map(|p| p[1]).fold(0.0, f32::max);
                let radius = points().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
                let leafy = parts().any(|(id, _)| id.is_foliage());
                let stone = parts().any(|(id, _)| *id == MaterialId::Rock);
                (radius, height, leafy, stone)
            })
            .collect();
        let max = self.min + self.size.as_vec2() * CELL;
        for batch in &world.batches {
            let (radius, height, leafy, stone) = shapes[batch.archetype];
            if (leafy && height < 0.5) || !(leafy || stone) {
                continue;
            }
            for i in &batch.instances {
                let (r, h, p) = (radius * i.scale, height * i.scale, vec2(i.pos[0], i.pos[2]));
                if h < 0.5 || p.cmplt(self.min).any() || p.cmpgt(max).any() {
                    continue;
                }
                let base = i.pos[1];
                let reach = if leafy { 0.7 * r } else { 0.6 * r };
                for k in self.disk(p, reach) {
                    let spot = &mut self.spots[k];
                    if leafy {
                        let low = base + if h > 3.0 { 0.22 * h } else { 0.0 };
                        spot.leaves = [spot.leaves[0].min(low), spot.leaves[1].max(base + 0.9 * h)];
                        // Un objet plus fin qu'une case arrête d'autant moins de lumière.
                        // Plafond modéré : une vraie voûte laisse filtrer le ciel entre les feuilles.
                        let filled = (r / CELL).min(1.0).powi(2);
                        spot.density = (spot.density + 0.48 * filled / r.max(1.0)).min(0.42);
                    } else if r > 0.5 * CELL {
                        spot.solid = spot.solid.max(base + 0.75 * h);
                        spot.paint = vec3(0.32, 0.30, 0.27);
                    }
                }
            }
        }
    }

    fn build(&mut self, world: &World) {
        for c in &world.colliders {
            let ColliderShape::Capsule { a, b, .. } = c.shape else { continue };
            let height = c.y[1] - c.y[0];
            if height < 1.4 || c.softness > 0.0 {
                continue;
            }
            let (a, b) = (Vec2::from(a), Vec2::from(b));
            let steps = (a.distance(b) / (0.6 * CELL)).ceil().max(1.0) as usize;
            for k in 0..=steps {
                let p = a.lerp(b, k as f32 / steps as f32);
                if p.cmplt(self.min).any() || p.cmpgt(self.min + self.size.as_vec2() * CELL).any() {
                    continue;
                }
                let k = self.at(p);
                let spot = &mut self.spots[k];
                spot.solid = spot.solid.max(c.y[1]);
                // Façades enduites, murets de pierre.
                spot.paint =
                    if height > 3.0 { vec3(0.48, 0.44, 0.36) } else { vec3(0.30, 0.28, 0.25) };
            }
        }
    }

    /// Suit un rayon : lumière rencontrée, puis part qui file jusqu'au ciel.
    fn trace(&self, from: Vec3, dir: Vec3) -> (Vec3, f32) {
        let (mut t, mut step) = (0.7 * CELL, 0.7 * CELL);
        let (mut light, mut through) = (Vec3::ZERO, 1.0);
        let mut last = self.at(from.xz());
        while t < REACH {
            let p = from + dir * t;
            let k = self.at(p.xz());
            let spot = &self.spots[k];
            if p.y < spot.ground {
                return (light + spot.glow * through, 0.0);
            }
            if p.y < spot.solid {
                // Mur ou rocher : on voit la face tournée vers le point de départ.
                let face = vec3(-dir.x, 0.0, -dir.z).normalize_or(Vec3::Y);
                let sun = self.sun_lux * face.dot(self.sun).max(0.0) * self.spots[last].sunlit;
                return (light + spot.paint / PI * (sun + 0.6 * self.sky_lux) * through, 0.0);
            }
            if p.y > spot.leaves[0] && p.y < spot.leaves[1] {
                let kept = (-spot.density * step).exp();
                // Les houppiers laissent passer un fond de ciel diffus par leurs trouées et
                // transmettent une lumière verte douce vers les troncs et le sol.
                let next_through = (through * kept).max(CANOPY_FLOOR.min(through));
                let absorbed = (through - next_through).max(0.0);
                if absorbed > 0.0 {
                    let lit = 0.40 * spot.sunlit.max(0.25) * self.sun_lux + 0.85 * self.sky_lux;
                    light += CANOPY_TRANSMIT / PI * lit * absorbed;
                    through = next_through;
                }
            }
            last = k;
            step *= 1.12;
            t += step;
        }
        (light, through)
    }

    /// Lumière renvoyée par chaque case de sol, une fois les ombres connues.
    fn lighten(&mut self, sky: &[(Vec3, Vec3)]) {
        let up = |s: &&(Vec3, Vec3)| s.0.y > 0.0;
        self.sky_lux = sky.iter().filter(up).map(|(d, l)| *l * d.y).sum::<Vec3>() * 4.0 * PI
            / sky.len() as f32;
        let lit: Vec<_> = self
            .spots
            .par_iter()
            .enumerate()
            .map(|(i, s)| {
                let i = i as u32;
                let p = self.min + (uvec2(i % self.size.x, i / self.size.x).as_vec2() + 0.5) * CELL;
                let foot = vec3(p.x, s.ground + 0.4, p.y);
                let sunlit = self.trace(foot, self.sun).1;
                let open = 0.4 + 0.6 * self.trace(foot, Vec3::Y).1;
                let sun = self.sun_lux * s.normal.dot(self.sun).max(0.0) * sunlit;
                (sunlit, s.soil / PI * (sun + self.sky_lux * open))
            })
            .collect();
        // Rebonds suivants, supposés venir du voisinage moyen.
        let mean = lit.iter().map(|l| l.1).sum::<Vec3>() / lit.len() as f32;
        for (spot, (sunlit, glow)) in self.spots.iter_mut().zip(lit) {
            (spot.sunlit, spot.glow) = (sunlit, glow + 0.72 * spot.soil * mean);
        }
    }

    fn probe(&self, from: Vec3, sky: &[(Vec3, Vec3)]) -> Cube {
        gather(sky.iter().map(|(d, beyond)| {
            let (light, through) = self.trace(from, *d);
            (*d, light + *beyond * through)
        }))
    }
}

/// Moyenne pondérée par le cosinus, dans chacune des six directions.
fn gather(rays: impl Iterator<Item = (Vec3, Vec3)>) -> Cube {
    let (mut sum, mut total) = ([Vec3::ZERO; 6], [1e-6f32; 6]);
    for (d, light) in rays {
        for (k, axis) in AXES.iter().enumerate() {
            let w = d.dot(*axis).max(0.0);
            sum[k] += light * w;
            total[k] += w;
        }
    }
    std::array::from_fn(|k| sum[k] / total[k])
}

/// Trois mantisses de neuf bits sous un exposant commun.
fn pack(c: Vec3) -> u32 {
    let c = c.clamp(Vec3::ZERO, Vec3::splat(65_000.0));
    let peak = c.max_element();
    if peak < 1e-4 {
        return 0;
    }
    let mut e = (peak.log2().floor() as i32 + 1).max(-15);
    if (peak / (e as f32 - 9.0).exp2()).round() > 511.0 {
        e += 1;
    }
    let q = (c / (e as f32 - 9.0).exp2()).round().as_uvec3().min(UVec3::splat(511));
    q.x | q.y << 9 | q.z << 18 | ((e + 15) as u32) << 27
}

/// Range les points dans l'ordre attendu par Bevy : faces négatives puis positives le long
/// de Y, axes X, Y et Z le long de Z.
fn volume(size: UVec3, at: impl Fn(u32, u32, u32) -> Cube + Sync) -> Image {
    let full = size * uvec3(1, 2, 3);
    let data: Vec<u32> = (0..full.x * full.y * full.z)
        .into_par_iter()
        .map(|i| {
            let (x, y, z) = (i % full.x, i / full.x % full.y, i / (full.x * full.y));
            let side = 2 * (z / size.z) + y / size.y;
            pack(at(x, y % size.y, z % size.z)[side as usize])
        })
        .collect();
    let mut image = Image::new(
        Extent3d { width: full.x, height: full.y, depth_or_array_layers: full.z },
        TextureDimension::D3,
        data.iter().flat_map(|v| v.to_le_bytes()).collect(),
        TextureFormat::Rgb9e5Ufloat,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    image
}

pub fn bake(world: &World, sky: &Sky, quality: Quality) -> Bounce {
    let samples = || world.line.samples.iter().map(|s| vec2(s.pos[0], s.pos[2]));
    let min = samples().fold(Vec2::MAX, Vec2::min) - MARGIN;
    let max = samples().fold(Vec2::MIN, Vec2::max) + MARGIN;
    // Directions réparties sur la sphère en spirale.
    let rays: Vec<(Vec3, Vec3)> = (0..RAYS)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / RAYS as f32;
            let (s, c) = (i as f32 * 2.399_963).sin_cos();
            let r = (1.0 - y * y).sqrt();
            let d = vec3(r * c, y, r * s);
            (d, sky.air.light_from(d))
        })
        .collect();
    let mut map = Map::new(world, sky, min, max);
    map.lighten(&rays);

    let floor = map.spots.iter().map(|s| s.ground).fold(f32::MAX, f32::min) - 2.0;
    let top = map.spots.iter().map(|s| s.ground).fold(f32::MIN, f32::max) + TALL + 40.0;
    let extent = vec3(max.x - min.x, top - floor, max.y - min.y);
    let budget = if quality >= Quality::High { 1.5e6 } else { 0.5e6 };
    let mut cell = 2.5f32;
    let size = loop {
        let n = (extent / vec3(cell, cell.min(5.0), cell)).ceil().max(Vec3::splat(2.0));
        // Une texture 3D ne dépasse pas 2048 cases de côté.
        if n.element_product() < budget && n.x < 2000.0 && n.y < 1000.0 && n.z < 680.0 {
            break n.as_uvec3();
        }
        cell *= 1.1;
    };
    let pitch = extent / size.as_vec3();
    let origin = vec3(min.x, floor, min.y);
    let columns: Vec<(u32, Vec<Cube>)> = (0..size.x * size.z)
        .into_par_iter()
        .map(|i| {
            let at = origin + uvec3(i % size.x, 0, i / size.x).as_vec3() * pitch;
            let at = at + vec3(0.5 * pitch.x, 0.0, 0.5 * pitch.z);
            let ground = map.spots[map.at(at.xz())].ground;
            // Sous le sol, le premier point utile est recopié : rien ne fuit vers le noir.
            let first = ((ground - floor) / pitch.y - 0.5).floor().max(0.0) as u32;
            let last = (first + (TALL / pitch.y).ceil() as u32).min(size.y - 1);
            let cubes = (first..=last).map(|k| {
                let y = (floor + (k as f32 + 0.5) * pitch.y).max(ground + 0.5);
                map.probe(at.with_y(y), &rays)
            });
            (first, cubes.collect())
        })
        .collect();
    let near = volume(size, |x, y, z| {
        let (first, cubes) = &columns[(z * size.x + x) as usize];
        cubes[(y.saturating_sub(*first) as usize).min(cubes.len() - 1)]
    });
    let open = gather(rays.iter().copied());
    let far = volume(UVec3::splat(2), |_, _, _| open);
    Bounce { near, center: origin + 0.5 * extent, extent, far }
}

/// Bevy ne sait mêler plusieurs volumes que sur une carte graphique qui accepte les listes
/// de textures ; et sans tampons de stockage, sa recherche tourne sans fin.
pub fn usable(device: &RenderDevice) -> bool {
    let limits = device.limits();
    limits.max_binding_array_elements_per_shader_stage >= 64
        && limits.max_binding_array_sampler_elements_per_shader_stage >= 64
        && limits.max_storage_buffers_per_shader_stage >= 3
}

pub fn spawn(
    commands: &mut Commands,
    root: Entity,
    bounce: Bounce,
    intensity: f32,
    images: &mut Assets<Image>,
) {
    // Hors du volume fin, Bevy n'éclairerait plus rien : un second volume, immense et de
    // poids infime, prend le relais sans se mêler au premier.
    let volumes = [
        (bounce.near, bounce.center, bounce.extent, 1e-4),
        (bounce.far, bounce.center, Vec3::splat(200_000.0), 2_000.0),
    ];
    for (voxels, center, extent, falloff) in volumes {
        commands.spawn((
            LightProbe { falloff: Vec3::splat(falloff) },
            IrradianceVolume { voxels: images.add(voxels), intensity, ..default() },
            Transform::from_translation(center).with_scale(extent),
            ChildOf(root),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unpack(v: u32) -> Vec3 {
        let scale = ((v >> 27) as f32 - 15.0 - 9.0).exp2();
        uvec3(v & 511, v >> 9 & 511, v >> 18 & 511).as_vec3() * scale
    }

    #[test]
    fn packed_light_keeps_its_colour() {
        for c in [vec3(5200.0, 4100.0, 900.0), vec3(1023.9, 1.0, 0.0), vec3(0.02, 0.01, 0.03)] {
            let error = (unpack(pack(c)) - c).abs().max_element();
            assert!(error <= c.max_element() / 250.0, "{c} devient {}", unpack(pack(c)));
        }
    }

    #[test]
    fn light_bounces_off_the_ground_and_never_dies() {
        let project = track_core::demo_project();
        let world = world_gen::generate(&project).unwrap();
        let sky = crate::sky::bake(&project.biome, project.seed, Quality::Low);
        let bounce = bake(&world, &sky, Quality::Medium);
        let full = bounce.near.texture_descriptor.size;
        let size = uvec3(full.width, full.height / 2, full.depth_or_array_layers / 3);
        let data = bounce.near.data.as_ref().unwrap();
        let read = |p: Vec3, side: u32| {
            let c = ((p - bounce.center) / bounce.extent + 0.5) * size.as_vec3();
            let c = c.as_uvec3() + uvec3(0, side % 2 * size.y, side / 2 * size.z);
            let i = 4 * ((c.z * full.height + c.y) * full.width + c.x) as usize;
            unpack(u32::from_le_bytes(data[i..i + 4].try_into().unwrap())).element_sum()
        };
        for s in &world.line.samples {
            let p = Vec3::from(s.pos) + Vec3::Y;
            let (from_ground, from_sky) = (read(p, 2), read(p, 3));
            assert!(from_ground > 50.0 && from_sky > 50.0, "point noir en {p}");
        }
    }
}
