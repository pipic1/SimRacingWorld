//! Grille spatiale des obstacles du monde.

use std::collections::HashMap;
use world_gen::{Collider, ColliderShape};

const CELL: f32 = 16.0;

#[derive(Debug, Default)]
pub struct ColliderGrid {
    colliders: Vec<Collider>,
    cells: HashMap<(i32, i32), Vec<u32>>,
}

fn key(v: f32) -> i32 {
    (v / CELL).floor() as i32
}

impl ColliderGrid {
    pub fn new(colliders: &[Collider]) -> Self {
        let mut grid = Self::default();
        for c in colliders {
            let (min, max) = bounds(&c.shape);
            if !min.iter().chain(&max).chain(&c.y).all(|v| v.is_finite()) {
                continue;
            }
            let id = grid.colliders.len() as u32;
            grid.colliders.push(*c);
            for gz in key(min[1])..=key(max[1]) {
                for gx in key(min[0])..=key(max[0]) {
                    grid.cells.entry((gx, gz)).or_default().push(id);
                }
            }
        }
        grid
    }

    /// Obstacles dont l'emprise peut toucher le disque donné, chacun une seule fois.
    pub fn near(&self, x: f32, z: f32, radius: f32, out: &mut Vec<Collider>) {
        out.clear();
        let (x0, x1) = (key(x - radius), key(x + radius));
        let (z0, z1) = (key(z - radius), key(z + radius));
        // Un seul passage sur la grille : déduplication par petit tableau sur la pile
        // quand la requête reste modeste, sans allocation tas à chaque image.
        let mut stack_ids = [u32::MAX; 64];
        let mut stack_len = 0usize;
        let mut overflow: Option<Vec<u32>> = None;
        for gz in z0..=z1 {
            for gx in x0..=x1 {
                for &id in self.cells.get(&(gx, gz)).into_iter().flatten() {
                    let seen = if let Some(ref mut vec) = overflow {
                        if vec.contains(&id) {
                            true
                        } else {
                            vec.push(id);
                            false
                        }
                    } else if stack_ids[..stack_len].contains(&id) {
                        true
                    } else if stack_len < stack_ids.len() {
                        stack_ids[stack_len] = id;
                        stack_len += 1;
                        false
                    } else {
                        let mut v = Vec::with_capacity(stack_len + 16);
                        v.extend_from_slice(&stack_ids[..stack_len]);
                        v.push(id);
                        overflow = Some(v);
                        false
                    };
                    if seen {
                        continue;
                    }
                    let c = self.colliders[id as usize];
                    let (min, max) = bounds(&c.shape);
                    if x + radius >= min[0]
                        && x - radius <= max[0]
                        && z + radius >= min[1]
                        && z - radius <= max[1]
                    {
                        out.push(c);
                    }
                }
            }
        }
    }
}

fn bounds(shape: &ColliderShape) -> ([f32; 2], [f32; 2]) {
    match *shape {
        ColliderShape::Circle { center: c, radius: r } => {
            ([c[0] - r, c[1] - r], [c[0] + r, c[1] + r])
        }
        ColliderShape::Capsule { a, b, radius: r } => {
            ([a[0].min(b[0]) - r, a[1].min(b[1]) - r], [a[0].max(b[0]) + r, a[1].max(b[1]) + r])
        }
    }
}

/// Point de l'âme de l'obstacle (centre ou segment) le plus proche, et son rayon.
pub fn closest_core(shape: &ColliderShape, x: f32, z: f32) -> ([f32; 2], f32) {
    match *shape {
        ColliderShape::Circle { center, radius } => (center, radius),
        ColliderShape::Capsule { a, b, radius } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let len2 = (d[0] * d[0] + d[1] * d[1]).max(1e-9);
            let t = (((x - a[0]) * d[0] + (z - a[1]) * d[1]) / len2).clamp(0.0, 1.0);
            ([a[0] + d[0] * t, a[1] + d[1] * t], radius)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_wall_is_found_once_everywhere_along_it() {
        let wall = Collider {
            shape: ColliderShape::Capsule { a: [-100.0, 3.0], b: [100.0, 3.0], radius: 0.3 },
            y: [0.0, 1.0],
            softness: 0.0,
        };
        let grid = ColliderGrid::new(&[wall]);
        let mut out = Vec::new();
        for x in [-99.0, -3.0, 50.0] {
            grid.near(x, 0.0, 20.0, &mut out);
            assert_eq!(out.len(), 1);
        }
        grid.near(0.0, 40.0, 5.0, &mut out);
        assert!(out.is_empty());
    }
}
