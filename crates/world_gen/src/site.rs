//! Emprises déjà occupées : interroge routes, bâtiments, eau et barrières pour
//! savoir où poser le décor.

use crate::GroundIndex;
use crate::geom::{Polygon, V2, seg_dist};
use crate::relief::Relief;
use std::collections::HashMap;

const BIN: f32 = 16.0;

/// Segment épaissi occupé par une barrière.
struct Strip {
    a: V2,
    b: V2,
    radius: f32,
}

pub struct Site<'a> {
    pub relief: &'a Relief<'a>,
    pub ground: &'a GroundIndex,
    buildings: Vec<&'a Polygon>,
    building_bins: HashMap<(i32, i32), Vec<u32>>,
    barriers: HashMap<(i32, i32), Vec<Strip>>,
}

fn cells(min: V2, max: V2, margin: f32) -> impl Iterator<Item = (i32, i32)> {
    let r = move |k: usize| {
        ((min[k] - margin) / BIN).floor() as i32..=((max[k] + margin) / BIN).floor() as i32
    };
    r(1).flat_map(move |z| r(0).map(move |x| (x, z)))
}

fn bin(p: V2) -> (i32, i32) {
    ((p[0] / BIN).floor() as i32, (p[1] / BIN).floor() as i32)
}

impl<'a> Site<'a> {
    pub fn new(
        relief: &'a Relief<'a>,
        ground: &'a GroundIndex,
        buildings: Vec<&'a Polygon>,
    ) -> Self {
        let mut building_bins: HashMap<_, Vec<u32>> = HashMap::new();
        for (k, b) in buildings.iter().enumerate() {
            for c in cells(b.min, b.max, 8.0) {
                building_bins.entry(c).or_default().push(k as u32);
            }
        }
        Self { relief, ground, buildings, building_bins, barriers: HashMap::new() }
    }

    /// Distance hors de l'emprise de la spéciale, plafonnée à 30 m.
    pub fn main_outside(&self, p: V2) -> f32 {
        self.relief.main.nearest(p, 40.0).map_or(30.0, |h| h.outside.min(30.0))
    }

    /// Idem pour les routes secondaires, plafonnée à 10 m.
    pub fn road_outside(&self, p: V2) -> f32 {
        self.relief
            .roads
            .iter()
            .filter(|r| r.may_reach(p, 18.0))
            .filter_map(|r| r.nearest(p, 18.0))
            .map(|h| h.outside)
            .fold(10.0, f32::min)
    }

    /// Distance à la berge des ruisseaux et plans d'eau, négative dans l'eau.
    pub fn stream(&self, p: V2) -> f32 {
        let streams = self
            .relief
            .streams
            .iter()
            .filter(|r| r.may_reach(p, 16.0))
            .filter_map(|r| r.nearest(p, 16.0))
            .map(|h| h.outside)
            .fold(10.0, f32::min);
        self.relief
            .lakes
            .iter()
            .filter(|l| l.polygon.near(p, 10.0))
            .map(|l| l.polygon.sdf(p))
            .fold(streams, f32::min)
    }

    /// Distance au bâtiment le plus proche, plafonnée à 8 m.
    pub fn building(&self, p: V2) -> f32 {
        self.building_bins
            .get(&bin(p))
            .into_iter()
            .flatten()
            .map(|k| self.buildings[*k as usize].sdf(p))
            .fold(8.0, f32::min)
    }

    /// Réserve l'emprise d'une barrière.
    pub fn block(&mut self, a: V2, b: V2, radius: f32) {
        let min = [a[0].min(b[0]), a[1].min(b[1])];
        let max = [a[0].max(b[0]), a[1].max(b[1])];
        for c in cells(min, max, radius + 1.5) {
            self.barriers.entry(c).or_default().push(Strip { a, b, radius });
        }
    }

    /// Distance hors des barrières, plafonnée à 1,5 m.
    pub fn barrier(&self, p: V2) -> f32 {
        self.barriers
            .get(&bin(p))
            .into_iter()
            .flatten()
            .map(|s| seg_dist(p, s.a, s.b).0 - s.radius)
            .fold(1.5, f32::min)
    }
}
