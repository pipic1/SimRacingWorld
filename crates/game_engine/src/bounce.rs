//! Lumière qui rebondit entre les surfaces : autour de la spéciale, une grille de points
//! reçoit la lumière venue de toutes les directions, ciel, sol ensoleillé, murs, rochers et
//! feuillages compris. Le résultat éclaire tout, voiture comprise, par les volumes
//! d'irradiance de Bevy (six directions par point).
//!
//! Trois finesses s'emboîtent : des tronçons serrés le long de la route, un volume large sur
//! toute la spéciale, et l'ambiance dégagée au-delà. Bevy fait la moyenne pondérée des volumes
//! qui se recouvrent, et n'en accepte que huit par vue.

use crate::Quality;
use crate::camera::GameCamera;
use crate::sky::Sky;
use crate::umbra;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::light::{IrradianceVolume, LightProbe};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::render::renderer::RenderDevice;
use rayon::prelude::*;
use std::f32::consts::PI;
use track_core::{SurfaceType, TerrainGrid};
use world_gen::{ColliderShape, MaterialId, World};

/// Marge autour de la spéciale (m).
const MARGIN: f32 = 90.0;
/// Finesse de la carte des obstacles (m).
const CELL: f32 = 1.5;
/// Hauteur calculée au-dessus du sol : plus haut, la lumière ne change plus guère (m).
const TALL: f32 = 18.0;
const RAYS: usize = 64;
const REACH: f32 = 70.0;

/// Longueur de route par tronçon fin, et largeur éclairée de chaque côté (m).
const SPAN: f32 = 140.0;
const ASIDE: f32 = 32.0;
/// Bord d'un tronçon, où il se fond dans son voisin ou dans le volume large (m).
const EDGE: f32 = 8.0;
/// Tronçons actifs à la fois : avec le volume large et le lointain, huit volumes en tout.
const ACTIVE: usize = 6;
/// Écart des points où l'on relève la ligne de crête, et des points où l'on cherche si une
/// colline cache le soleil (m).
const RIM: f32 = 40.0;
const SHADE: f32 = 6.0;

const AXES: [Vec3; 6] = [Vec3::NEG_X, Vec3::X, Vec3::NEG_Y, Vec3::Y, Vec3::NEG_Z, Vec3::Z];
type Cube = [Vec3; 6];

pub struct Bounce {
    /// Tronçons serrés le long de la route.
    pub near: Vec<Volume>,
    /// Toute la spéciale, à gros grain.
    pub wide: Volume,
    /// Ambiance dégagée, pour tout ce qui est au-delà.
    pub far: Image,
}

pub struct Volume {
    pub voxels: Image,
    pub place: Transform,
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
    rim: Rim,
}

/// Ce qu'on voit au-delà de la portée des rayons : le ciel, ou la montagne qui le cache.
#[derive(Default)]
struct Rim {
    size: UVec2,
    light: Vec<Vec3>,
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
        let mut map = Self {
            min,
            size,
            spots,
            sun: sky.sun_dir,
            sun_lux,
            sky_lux: Vec3::ZERO,
            rim: default(),
        };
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
    fn lighten(&mut self, sky: &[(Vec3, Vec3)], hills: Option<&TerrainGrid>) {
        let up = |s: &&(Vec3, Vec3)| s.0.y > 0.0;
        self.sky_lux = sky.iter().filter(up).map(|(d, l)| *l * d.y).sum::<Vec3>() * 4.0 * PI
            / sky.len() as f32;
        let clear = hills.map(|grid| self.hills(grid));
        let lit: Vec<_> = self
            .spots
            .par_iter()
            .enumerate()
            .map(|(i, s)| {
                let i = i as u32;
                let p = self.min + (uvec2(i % self.size.x, i / self.size.x).as_vec2() + 0.5) * CELL;
                let foot = vec3(p.x, s.ground + 0.4, p.y);
                let clear = clear.as_ref().map_or(1.0, |f| f(p));
                let sunlit = if clear > 0.0 { clear * self.trace(foot, self.sun).1 } else { 0.0 };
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

    /// Relève les crêtes autour de la spéciale : au fond d'une vallée, le bas du ciel manque et
    /// le versant d'en face éclaire à sa place.
    fn survey(&mut self, grid: &TerrainGrid, sky: &[(Vec3, Vec3)]) {
        let size = (self.size.as_vec2() * CELL / RIM).ceil().as_uvec2() + 1;
        let map = &*self;
        let light = (0..size.x * size.y)
            .into_par_iter()
            .flat_map_iter(|i| {
                let p = map.min + uvec2(i % size.x, i / size.x).as_vec2() * RIM;
                let eye = vec3(p.x, map.spots[map.at(p)].ground + 3.0, p.y);
                sky.iter().map(move |(d, beyond)| {
                    if !umbra::hidden(grid, eye, *d, REACH) {
                        return *beyond;
                    }
                    let slope = vec3(-d.x, 1.0, -d.z).normalize();
                    let sun = map.sun_lux * slope.dot(map.sun).max(0.0);
                    soil(SurfaceType::Grass) / PI * (sun + 0.7 * map.sky_lux)
                })
            })
            .collect();
        self.rim = Rim { size, light };
    }

    /// Part du soleil que laissent passer les collines, aux nœuds d'une grille de `SHADE`.
    fn hills(&self, grid: &TerrainGrid) -> impl Fn(Vec2) -> f32 + Sync + use<> {
        let size = (self.size.as_vec2() * CELL / SHADE).ceil().as_uvec2() + 1;
        let open: Vec<f32> = (0..size.x * size.y)
            .into_par_iter()
            .map(|i| {
                let p = self.min + uvec2(i % size.x, i / size.x).as_vec2() * SHADE;
                let eye = vec3(p.x, self.spots[self.at(p)].ground + 1.0, p.y);
                if umbra::hidden(grid, eye, self.sun, umbra::HILLS) { 0.0 } else { 1.0 }
            })
            .collect();
        let min = self.min;
        move |p| corners((p - min) / SHADE, size).iter().map(|(k, w)| open[*k] * w).sum()
    }

    fn probe(&self, from: Vec3, sky: &[(Vec3, Vec3)]) -> Cube {
        let from = self.surface(from);
        let near = corners((from.xz() - self.min) / RIM, self.rim.size);
        gather(sky.iter().enumerate().map(|(r, (d, _))| {
            let (light, through) = self.trace(from, *d);
            let beyond =
                near.iter().map(|(k, w)| self.rim.light[k * sky.len() + r] * *w).sum::<Vec3>();
            (*d, light + beyond * through)
        }))
    }

    /// Un point noyé dans un mur ou un rocher n'y voit que du noir, qui suinterait sur la
    /// façade : il prend la lumière de la case libre la plus proche.
    fn surface(&self, from: Vec3) -> Vec3 {
        let free = |p: Vec2| self.spots[self.at(p)].solid <= from.y;
        if free(from.xz()) {
            return from;
        }
        let around = (-3..=3).flat_map(|j| (-3..=3).map(move |i| vec2(i as f32, j as f32) * CELL));
        around
            .filter(|d| free(from.xz() + d))
            .min_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
            .map_or(from, |d| from + vec3(d.x, 0.0, d.y))
    }
}

/// Les quatre nœuds autour de `p` (en mailles) et leur poids.
fn corners(p: Vec2, size: UVec2) -> [(usize, f32); 4] {
    let p = p.clamp(Vec2::ZERO, size.as_vec2() - 1.0);
    let low = p.as_uvec2().min(size.saturating_sub(UVec2::splat(2)));
    let t = p - low.as_vec2();
    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| {
        let c = (low + uvec2(i, j)).min(size - 1);
        let side = |k: u32, t: f32| if k == 1 { t } else { 1.0 - t };
        ((c.y * size.x + c.x) as usize, side(i, t.x) * side(j, t.y))
    })
}

/// Points calculés d'un volume : par colonne, du sol jusqu'à `TALL`.
struct Lattice {
    place: Transform,
    size: UVec3,
    columns: Vec<(u32, Vec<Cube>)>,
}

impl Lattice {
    fn new(map: &Map, rays: &[(Vec3, Vec3)], place: Transform, size: UVec3) -> Self {
        let pitch = place.scale / size.as_vec3();
        let floor = place.translation.y - 0.5 * place.scale.y;
        let columns = (0..size.x * size.z)
            .into_par_iter()
            .map(|i| {
                let at = Self::point(&place, size, uvec3(i % size.x, 0, i / size.x));
                let ground = map.spots[map.at(at.xz())].ground;
                // Sous le sol, le premier point utile est recopié : rien ne fuit vers le noir.
                let first = ((ground - floor) / pitch.y - 0.5).floor().max(0.0) as u32;
                let first = first.min(size.y - 1);
                let last = (first + (TALL / pitch.y).ceil() as u32).min(size.y - 1);
                let cubes = (first..=last).map(|k| {
                    let y = (floor + (k as f32 + 0.5) * pitch.y).max(ground + 0.5);
                    map.probe(at.with_y(y), rays)
                });
                (first, cubes.collect())
            })
            .collect();
        Self { place, size, columns }
    }

    /// Centre de la case `c`, dans le monde.
    fn point(place: &Transform, size: UVec3, c: UVec3) -> Vec3 {
        place.transform_point((c.as_vec3() + 0.5) / size.as_vec3() - 0.5)
    }

    fn at(&self, c: UVec3) -> &Cube {
        let (first, cubes) = &self.columns[(c.z * self.size.x + c.x) as usize];
        &cubes[(c.y.saturating_sub(*first) as usize).min(cubes.len() - 1)]
    }

    /// Lumière en un point quelconque, comme la lira la carte graphique.
    fn sample(&self, p: Vec3) -> Cube {
        let local = self.place.compute_affine().inverse().transform_point3(p);
        let last = self.size.as_vec3() - 1.0;
        let q = ((local + 0.5) * self.size.as_vec3() - 0.5).clamp(Vec3::ZERO, last);
        let (low, t) = (q.floor(), q.fract());
        let mut out = [Vec3::ZERO; 6];
        for k in 0..8u32 {
            let side = uvec3(k & 1, k >> 1 & 1, k >> 2);
            let w = Vec3::ONE - side.as_vec3() + t * (2.0 * side.as_vec3() - 1.0);
            let cube = self.at((low.as_uvec3() + side).min(self.size - 1));
            for (o, c) in out.iter_mut().zip(cube) {
                *o += *c * w.element_product();
            }
        }
        out
    }

    /// Le volume prêt pour Bevy ; près de ses bords, il rejoint la lumière de `outer`.
    fn finish(&self, outer: Option<&Self>) -> Volume {
        let voxels = volume(self.size, |x, y, z| {
            let c = uvec3(x, y, z);
            let cube = *self.at(c);
            let Some(outer) = outer else { return cube };
            let centre = (c.as_vec3() + 0.5) / self.size.as_vec3();
            let inside = (centre.min(1.0 - centre) * self.place.scale).min_element() / EDGE;
            if inside >= 0.5 {
                return cube;
            }
            let around = outer.sample(Self::point(&self.place, self.size, c));
            std::array::from_fn(|k| around[k].lerp(cube[k], 2.0 * inside))
        });
        Volume { voxels, place: self.place }
    }
}

/// Découpe la route en boîtes qui la suivent et se chevauchent.
fn sections(map: &Map, road: &[(f32, Vec3)]) -> Vec<Transform> {
    let mut out = Vec::new();
    for part in road.chunk_by(|a, b| (a.0 / SPAN).floor() == (b.0 / SPAN).floor()) {
        let (first, last) = (part[0].1, part[part.len() - 1].1);
        let way = (last - first).with_y(0.0).normalize_or(Vec3::X);
        let turn = Quat::from_rotation_y((-way.z).atan2(way.x));
        let local = || part.iter().map(|(_, p)| turn.inverse() * *p);
        let low = local().fold(Vec3::MAX, Vec3::min);
        let high = local().fold(Vec3::MIN, Vec3::max);
        let (mut low, mut high) =
            (low - vec3(EDGE, 0.0, ASIDE), high + vec3(EDGE + 1.0, 0.0, ASIDE));
        // Hauteur utile : le sol de la boîte, sans descendre au fond d'un ravin ni suivre une
        // paroi jusqu'à sa crête.
        let steps = ((high - low).xz() / 4.0).ceil().as_uvec2();
        let (mut under, mut over) = (f32::MAX, f32::MIN);
        for j in 0..=steps.y {
            for i in 0..=steps.x {
                let q = low.xz() + (high - low).xz() * uvec2(i, j).as_vec2() / steps.as_vec2();
                let ground = map.spots[map.at((turn * vec3(q.x, 0.0, q.y)).xz())].ground;
                (under, over) = (under.min(ground), over.max(ground));
            }
        }
        low.y = under.max(low.y - 20.0) - EDGE;
        high.y = over.min(high.y + 16.0) + 12.0;
        out.push(Transform {
            translation: turn * (0.5 * (low + high)),
            rotation: turn,
            scale: high - low,
        });
    }
    out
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
    let grid = Some(&world.terrain.grid).filter(|g| g.is_consistent());
    // Sous la qualité haute, le relief ne projette pas d'ombre à l'image : rester d'accord.
    map.lighten(&rays, grid.filter(|_| quality >= Quality::High));
    match grid {
        Some(grid) => map.survey(grid, &rays),
        None => map.rim = Rim { size: UVec2::ONE, light: rays.iter().map(|r| r.1).collect() },
    }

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
    let center = vec3(min.x, floor, min.y) + 0.5 * extent;
    let wide =
        Lattice::new(&map, &rays, Transform::from_translation(center).with_scale(extent), size);

    let fine = match quality {
        Quality::Ultra => 2.0,
        Quality::High => 2.5,
        _ => 4.0,
    };
    let road: Vec<(f32, Vec3)> =
        world.line.samples.iter().map(|s| (s.distance, Vec3::from(s.pos))).collect();
    // Sur une petite spéciale, le volume large est déjà assez fin.
    let places = if cell > 1.3 * fine { sections(&map, &road) } else { Vec::new() };
    let near = places
        .into_par_iter()
        .map(|place| {
            let size = (place.scale / fine).ceil().as_uvec3().max(UVec3::splat(2));
            Lattice::new(&map, &rays, place, size).finish(Some(&wide))
        })
        .collect();
    let open = gather(rays.iter().copied());
    let far = volume(UVec3::splat(2), |_, _, _| open);
    Bounce { near, wide: wide.finish(None), far }
}

/// Bevy ne sait mêler plusieurs volumes que sur une carte graphique qui accepte les listes
/// de textures ; et sans tampons de stockage, sa recherche tourne sans fin.
pub fn usable(device: &RenderDevice) -> bool {
    let limits = device.limits();
    limits.max_binding_array_elements_per_shader_stage >= 64
        && limits.max_binding_array_sampler_elements_per_shader_stage >= 64
        && limits.max_storage_buffers_per_shader_stage >= 3
}

/// Tronçon fin, allumé quand la caméra approche.
#[derive(Component)]
pub(crate) struct Section;

/// Ambiance du lointain : suit la caméra, sans quoi Bevy, qui garde les volumes les plus
/// proches, pourrait l'écarter.
#[derive(Component)]
pub(crate) struct Everywhere;

pub fn spawn(
    commands: &mut Commands,
    root: Entity,
    bounce: Bounce,
    intensity: f32,
    images: &mut Assets<Image>,
) {
    let mut light = |voxels: Image, place: Transform, falloff: Vec3| {
        (
            LightProbe { falloff },
            IrradianceVolume { voxels: images.add(voxels), intensity, ..default() },
            place,
            ChildOf(root),
        )
    };
    // Bevy pondère par la distance au bord divisée par `falloff` : un tronçon pèse 1 dès `EDGE`
    // mètres, le volume large un centième, le lointain presque rien.
    for Volume { voxels, place } in bounce.near {
        let falloff = EDGE / place.scale;
        commands.spawn((Section, Visibility::Hidden, light(voxels, place, falloff)));
    }
    commands.spawn(light(bounce.wide.voxels, bounce.wide.place, Vec3::splat(40.0)));
    let all = Transform::from_translation(bounce.wide.place.translation)
        .with_scale(Vec3::splat(200_000.0));
    commands.spawn((Everywhere, light(bounce.far, all, Vec3::splat(1e6))));
}

/// Allume les tronçons les plus proches de la caméra.
pub(crate) fn pick(
    camera: Single<&Transform, With<GameCamera>>,
    mut sections: Query<(&Transform, &mut Visibility), (With<Section>, Without<GameCamera>)>,
    mut all: Query<&mut Transform, (With<Everywhere>, Without<Section>, Without<GameCamera>)>,
) {
    let eye = camera.translation;
    for mut place in &mut all {
        place.translation = eye;
    }
    let gap = |place: &Transform| {
        let local = place.rotation.inverse() * (eye - place.translation);
        (local.abs() - 0.5 * place.scale).max(Vec3::ZERO).length()
    };
    let mut gaps: Vec<f32> = sections.iter().map(|(place, _)| gap(place)).collect();
    gaps.sort_by(f32::total_cmp);
    let limit = gaps.get(ACTIVE).copied().unwrap_or(f32::MAX);
    for (place, mut seen) in &mut sections {
        let want = if gap(place) < limit { Visibility::Inherited } else { Visibility::Hidden };
        seen.set_if_neq(want);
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
        let sky = crate::sky::bake(&project.biome, project.origin, project.seed, Quality::Low);
        let began = std::time::Instant::now();
        let bounce = bake(&world, &sky, Quality::High);
        let weight: usize =
            bounce.near.iter().map(|v| v.voxels.data.as_ref().unwrap().len()).sum::<usize>();
        println!("{} tronçons, {} Ko, {:.1?}", bounce.near.len(), weight / 1024, began.elapsed());
        // Lumière venue d'un côté, et poids du volume à cet endroit.
        let read = |v: &Volume, p: Vec3, side: u32| {
            let full = v.voxels.texture_descriptor.size;
            let size = uvec3(full.width, full.height / 2, full.depth_or_array_layers / 3);
            let local = v.place.compute_affine().inverse().transform_point3(p) + 0.5;
            if local.cmplt(Vec3::ZERO).any() || local.cmpge(Vec3::ONE).any() {
                return None;
            }
            let inside = (local.min(1.0 - local) * v.place.scale).min_element() / EDGE;
            let c = (local * size.as_vec3()).as_uvec3();
            let c = c + uvec3(0, side % 2 * size.y, side / 2 * size.z);
            let i = 4 * ((c.z * full.height + c.y) * full.width + c.x) as usize;
            let data = v.voxels.data.as_ref().unwrap();
            let light = unpack(u32::from_le_bytes(data[i..i + 4].try_into().unwrap()));
            Some((light.element_sum(), inside.min(1.0)))
        };
        for s in &world.line.samples {
            let p = Vec3::from(s.pos) + Vec3::Y;
            for side in [2, 3] {
                assert!(read(&bounce.wide, p, side).unwrap().0 > 50.0, "point noir en {p}");
                let fine: Vec<_> = bounce.near.iter().filter_map(|v| read(v, p, side)).collect();
                assert!(fine.iter().all(|f| f.0 > 20.0), "point noir en {p} : {fine:?}");
                // Partout sur la route, un tronçon au moins éclaire à plein.
                assert!(fine.iter().any(|f| f.1 >= 0.99), "trou en {p} : {fine:?}");
            }
        }
    }
}
