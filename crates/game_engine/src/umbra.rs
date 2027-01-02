//! Ombre du relief : un maillage grossier du terrain, que seul le soleil voit, arrête la lumière
//! derrière les collines et les talus. La brume volumétrique, la voiture et les arbres en
//! profitent comme le sol.
//!
//! Seules les faces opposées au soleil sont gravées dans les ombres (`cull_mode` inversé) : une
//! pente éclairée ne peut donc pas se tacher elle-même, défaut qui réservait les ombres du
//! terrain détaillé à la qualité ultra.

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::Face;
use rayon::prelude::*;
use track_core::TerrainGrid;
use world_gen::World;

/// Mailles par côté de tuile.
const TILE: u32 = 32;
/// Au-delà de cette distance à la route (m), une maille sur quatre suffit.
const FINE: f32 = 90.0;
const COARSE: u32 = 4;
/// Sous le sol visible (m) : la grille passe parfois au-dessus d'un fossé.
const SINK: f32 = 0.12;
/// Jupe des tuiles grossières (m) : bouche le jour entre deux finesses.
const SKIRT: f32 = 15.0;

/// Calque que le soleil éclaire et que les caméras ignorent.
const LAYER: usize = 1;

/// Calque de la voiture : ni ses propres reflets ni son rétroviseur ne la montrent.
const CAR: usize = 2;

/// Calques du soleil : le monde visible, la voiture et ce qui ne fait que de l'ombre.
pub fn sun_layers() -> RenderLayers {
    RenderLayers::from_layers(&[0, LAYER, CAR])
}

/// Calques de la caméra du joueur, la seule à voir la voiture.
pub fn eye_layers() -> RenderLayers {
    RenderLayers::from_layers(&[0, CAR])
}

/// À poser sur chaque pièce de la voiture.
pub fn car_layer() -> RenderLayers {
    RenderLayers::layer(CAR)
}

/// À poser sur un maillage qui ne doit exister que dans les ombres.
pub fn caster_layer() -> RenderLayers {
    RenderLayers::layer(LAYER)
}

pub fn material() -> StandardMaterial {
    StandardMaterial { cull_mode: Some(Face::Front), ..default() }
}

pub fn tiles(world: &World) -> Vec<(Mesh, Aabb, Vec3)> {
    let grid = &world.terrain.grid;
    if !grid.is_consistent() {
        return Vec::new();
    }
    let road: Vec<Vec2> =
        world.line.samples.iter().step_by(8).map(|s| vec2(s.pos[0], s.pos[2])).collect();
    let count = uvec2((grid.nx - 1).div_ceil(TILE), (grid.nz - 1).div_ceil(TILE));
    (0..count.x * count.y)
        .into_par_iter()
        .map(|i| {
            let from = uvec2(i % count.x, i / count.x) * TILE;
            let middle = Vec2::from(grid.min) + (from.as_vec2() + 0.5 * TILE as f32) * grid.cell;
            let half = 0.5 * TILE as f32 * grid.cell;
            let near = road.iter().any(|p| (*p - middle).abs().max_element() < half + FINE);
            tile(grid, from, if near { 1 } else { COARSE })
        })
        .collect()
}

fn tile(grid: &TerrainGrid, from: UVec2, step: u32) -> (Mesh, Aabb, Vec3) {
    let last = uvec2(grid.nx - 1, grid.nz - 1);
    // Les tuiles du bord s'arrêtent avec la grille.
    let stops = |k: usize| -> Vec<u32> {
        let end = (from[k] + TILE).min(last[k]);
        (from[k]..end).step_by(step as usize).chain([end]).collect()
    };
    let (xs, zs) = (stops(0), stops(1));
    let at = |x: u32, z: u32| {
        let h = grid.heights[(z * grid.nx + x) as usize] - SINK;
        vec3(x as f32 * grid.cell + grid.min[0], h, z as f32 * grid.cell + grid.min[1])
    };
    let origin = at(from.x, from.y);
    let mut points: Vec<Vec3> =
        zs.iter().flat_map(|z| xs.iter().map(|x| at(*x, *z) - origin)).collect();
    let n = xs.len() as u32;
    let mut indices = Vec::new();
    for j in 0..zs.len() as u32 - 1 {
        for i in 0..n - 1 {
            let (a, b, c, d) = (j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i);
            indices.extend([a, d, c, a, c, b]);
        }
    }
    if step > 1 {
        let rows = zs.len() as u32;
        let mut edge: Vec<(u32, u32)> = Vec::new();
        edge.extend(
            (0..n - 1).flat_map(|i| [(i, i + 1), ((rows - 1) * n + i, (rows - 1) * n + i + 1)]),
        );
        edge.extend(
            (0..rows - 1)
                .flat_map(|j| [(j * n, (j + 1) * n), (j * n + n - 1, (j + 1) * n + n - 1)]),
        );
        for (a, b) in edge {
            let low = points.len() as u32;
            let down = [points[a as usize], points[b as usize]].map(|p| p - Vec3::Y * SKIRT);
            points.extend(down);
            // Dans les deux sens : visible d'où que vienne le soleil.
            indices.extend([a, b, low, b, low + 1, low, a, low, b, b, low, low + 1]);
        }
    }
    let aabb = Aabb::enclosing(points.iter().copied()).unwrap_or_default();
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]; points.len()])
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, points)
        .with_inserted_indices(Indices::U32(indices));
    (mesh, aabb, origin)
}

/// En deçà (m), talus et fossés : c'est l'ombre d'une colline qui change la lumière d'un lieu.
pub const HILLS: f32 = 12.0;

/// Vrai si, au-delà de `start` mètres, le relief cache au point `p` la direction `sun`.
pub fn hidden(grid: &TerrainGrid, p: Vec3, sun: Vec3, start: f32) -> bool {
    // Pas de `is_consistent` ici : il relit toute la grille, et on passe à chaque image.
    let sound = grid.nx >= 2 && grid.heights.len() == grid.nx as usize * grid.nz as usize;
    if sun.y <= 0.0 || !sound {
        return false;
    }
    let mut t = start;
    while t < 4_000.0 {
        let q = p + sun * t;
        if !grid.contains(q.x, q.z) {
            return false;
        }
        if grid.height(q.x, q.z) > q.y {
            return true;
        }
        t += 4.0 + 0.03 * t;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plaine barrée par une crête nord-sud de 60 m, à x = 400.
    fn ridge() -> TerrainGrid {
        TerrainGrid::from_fn([0.0, 0.0], 4.0, 201, 101, |x, _| {
            (60.0 - 0.5 * (x - 400.0).abs()).max(0.0)
        })
    }

    #[test]
    fn a_ridge_hides_a_low_sun_only() {
        let grid = ridge();
        let p = vec3(200.0, 1.0, 200.0);
        let sun = |deg: f32| vec3(deg.to_radians().cos(), deg.to_radians().sin(), 0.0);
        assert!(hidden(&grid, p, sun(11.0), HILLS));
        assert!(!hidden(&grid, p, sun(40.0), HILLS));
        // Dos à la crête, le soleil bas éclaire.
        assert!(!hidden(&grid, p, sun(169.0), HILLS));
    }

    #[test]
    fn the_whole_relief_stays_cheap() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let count = |m: &Mesh| m.indices().map_or(0, |i| i.len() / 3);
        let total: usize = tiles(&world).iter().map(|t| count(&t.0)).sum();
        println!("{total} triangles");
        assert!((10_000..350_000).contains(&total), "{total} triangles");
    }

    #[test]
    fn faces_point_up_and_stay_under_the_ground() {
        let grid = ridge();
        for step in [1, COARSE] {
            let (mesh, _, origin) = tile(&grid, uvec2(64, 0), step);
            let points = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
            let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
            let t: Vec<Vec3> = indices[..3].iter().map(|k| points[*k as usize].into()).collect();
            assert!((t[1] - t[0]).cross(t[2] - t[0]).y > 0.0);
            for p in points {
                let q = Vec3::from(*p) + origin;
                assert!(q.y < grid.height(q.x, q.z));
            }
        }
    }
}
