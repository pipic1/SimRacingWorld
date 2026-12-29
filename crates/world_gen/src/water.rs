//! Surfaces d'eau : rubans des ruisseaux et plans d'eau.

use crate::geom::{MeshBank, V2, Vertex, chunk_of};
use crate::relief::Relief;
use crate::terrain::clip;
use crate::{MaterialId, PhysicsClass};

const MAT: MaterialId = MaterialId::Water;

pub fn build(relief: &Relief, bank: &mut MeshBank) {
    let tile = MAT.tile_size();
    let vertex = |x: f32, y: f32, z: f32| Vertex {
        p: [x, y, z],
        n: [0.0, 1.0, 0.0],
        uv: [x / tile, z / tile],
        c: [1.0; 3],
    };
    for s in &relief.streams {
        for w in s.nodes.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            let mid = [(a.pos[0] + b.pos[0]) * 0.5, (a.pos[2] + b.pos[2]) * 0.5];
            let water_y = 0.5 * (a.pos[1] + b.pos[1]);
            // Passage en buse sous les routes à niveau ; visible sous les ponts (> 0,8 m).
            let covered = relief
                .main
                .nearest(mid, 40.0)
                .is_some_and(|h| h.outside < 1.5 && h.node.pos[1] - water_y <= 0.8)
                || relief.roads.iter().any(|r| {
                    r.may_reach(mid, 10.0) && r.nearest(mid, 12.0).is_some_and(|h| h.outside < 0.8)
                })
                || relief
                    .lakes
                    .iter()
                    .any(|l| l.polygon.near(mid, 0.0) && l.polygon.sdf(mid) < 0.0);
            if covered {
                continue;
            }
            let at = |n: &crate::path::Node, l: f32| {
                vertex(n.pos[0] + n.right[0] * l, n.pos[1], n.pos[2] + n.right[1] * l)
            };
            let l = a.half + 0.4;
            bank.mesh("water", MAT, PhysicsClass::Visual, chunk_of(mid[0], mid[1])).push_fan(&[
                at(a, -l),
                at(a, l),
                at(b, l),
                at(b, -l),
            ]);
        }
    }
    const CELL: f32 = 8.0;
    for lake in &relief.lakes {
        let r = |k: usize| {
            let lo = ((lake.polygon.min[k] - 4.0) / CELL).floor() as i32;
            lo..=((lake.polygon.max[k] + 4.0) / CELL).floor() as i32
        };
        for j in r(1) {
            for i in r(0) {
                let c = |a: i32, b: i32| -> V2 { [(i + a) as f32 * CELL, (j + b) as f32 * CELL] };
                for tri in [[c(0, 0), c(0, 1), c(1, 1)], [c(0, 0), c(1, 1), c(1, 0)]] {
                    let mid =
                        tri.iter().fold([0.0; 2], |m, p| [m[0] + p[0] / 3.0, m[1] + p[1] / 3.0]);
                    if relief.main.nearest(mid, 20.0).is_some_and(|h| h.outside < 4.0) {
                        continue;
                    }
                    let inside = tri.map(|p| 1.5 - lake.polygon.sdf(p));
                    let corners = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                    let poly = clip(&corners, inside);
                    if poly.len() < 3 {
                        continue;
                    }
                    let fan: Vec<Vertex> = poly
                        .iter()
                        .map(|w| {
                            let m = |k: usize| (0..3).map(|q| tri[q][k] * w[q]).sum::<f32>();
                            vertex(m(0), lake.level, m(1))
                        })
                        .collect();
                    bank.mesh("water", MAT, PhysicsClass::Visual, chunk_of(mid[0], mid[1]))
                        .push_fan(&fan);
                }
            }
        }
    }
}
