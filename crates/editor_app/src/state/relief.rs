//! Fond de carte hors ligne : relief ombré, courbes de niveau et éléments OSM du projet,
//! dessinés par tuiles à la résolution demandée.

use super::document::GeoData;
use super::tiles::Pixels;
use super::view::{from_mercator, mercator};
use std::sync::Arc;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};
use track_core::{FeatureKind, LatLon, LeafKind, Projection, TerrainGrid};

/// Données d'un projet préparées pour le dessin.
pub struct Scene {
    pub id: u64,
    geo: Arc<GeoData>,
    proj: Projection,
    range: [f32; 2],
    shapes: Vec<Shape>,
}

struct Shape {
    kind: FeatureKind,
    points: Vec<[f64; 2]>,
    min: [f64; 2],
    max: [f64; 2],
}

struct Tint {
    /// Basses → hautes terres.
    land: [[f32; 3]; 4],
    outside: [f32; 3],
    contour: [f32; 3],
    contour_alpha: f32,
    /// Force de l'ombrage, puis ses bornes.
    contrast: f32,
    shade: [f32; 2],
    broadleaf: [u8; 4],
    needle: [u8; 4],
    field: [u8; 4],
    meadow: [u8; 4],
    water: [u8; 4],
    building: [u8; 4],
    road: [u8; 4],
    track: [u8; 4],
    hedge: [u8; 4],
    wall: [u8; 4],
}

const DARK: Tint = Tint {
    land: [[46., 58., 55.], [56., 66., 58.], [74., 74., 64.], [92., 87., 78.]],
    outside: [34., 39., 43.],
    contour: [222., 206., 176.],
    contour_alpha: 0.16,
    contrast: 1.0,
    shade: [0.62, 1.32],
    broadleaf: [74, 104, 74, 150],
    needle: [50, 84, 72, 170],
    field: [104, 96, 68, 90],
    meadow: [84, 104, 72, 80],
    water: [62, 96, 118, 255],
    building: [158, 146, 134, 230],
    road: [148, 148, 146, 170],
    track: [140, 126, 104, 130],
    hedge: [92, 128, 84, 210],
    wall: [150, 144, 134, 190],
};

const LIGHT: Tint = Tint {
    land: [[214., 224., 208.], [226., 230., 212.], [237., 230., 212.], [243., 238., 228.]],
    outside: [232., 235., 236.],
    contour: [140., 104., 66.],
    contour_alpha: 0.34,
    contrast: 0.6,
    shade: [0.80, 1.05],
    broadleaf: [150, 186, 138, 140],
    needle: [118, 164, 132, 150],
    field: [226, 208, 152, 100],
    meadow: [190, 214, 156, 110],
    water: [150, 192, 214, 255],
    building: [146, 130, 118, 235],
    road: [255, 255, 255, 230],
    track: [176, 152, 118, 190],
    hedge: [104, 146, 92, 220],
    wall: [120, 112, 104, 200],
};

impl Scene {
    pub fn new(id: u64, origin: LatLon, geo: Arc<GeoData>) -> Self {
        let range = geo.terrain.as_ref().map_or([0.0, 1.0], |t| {
            t.heights
                .iter()
                .fold([f32::INFINITY, f32::NEG_INFINITY], |[lo, hi], h| [lo.min(*h), hi.max(*h)])
        });
        let shapes = geo
            .features
            .iter()
            .filter(|f| f.geometry.len() >= f.kind.min_points())
            .map(|f| {
                let points: Vec<_> = f.geometry.iter().map(|p| mercator(*p)).collect();
                let (mut min, mut max) = (points[0], points[0]);
                for p in &points {
                    for i in 0..2 {
                        min[i] = min[i].min(p[i]);
                        max[i] = max[i].max(p[i]);
                    }
                }
                Shape { kind: f.kind, points, min, max }
            })
            .collect();
        Self { id, proj: Projection::new(origin), geo, range, shapes }
    }

    pub fn render(&self, z: u8, x: u32, y: u32, px: u32, dark: bool) -> Pixels {
        let tint = if dark { &DARK } else { &LIGHT };
        let n = px as usize;
        let world = 0.5f64.powi(z as i32);
        let origin = [x as f64 * world, y as f64 * world];
        let per_px = world / px as f64;
        let lat = from_mercator([0.5, origin[1] + world * 0.5]).lat.to_radians();
        let meters = 40_075_016.7 * lat.cos() * per_px;

        let Some(mut map) = Pixmap::new(px, px) else { return Pixels::default() };
        // Altitudes avec un pixel de marge pour les pentes ; NaN hors emprise.
        let heights = self.geo.terrain.as_ref().map(|t| self.heights(t, origin, per_px, n));
        self.paint_land(&mut map, tint, heights.as_deref(), n);
        let canvas = Canvas { origin, per_px, meters, px: px as f64 };
        for pass in 0..2 {
            for s in &self.shapes {
                if area_pass(s.kind) == (pass == 0) && canvas.sees(s) {
                    canvas.draw(&mut map, s, tint);
                }
            }
            if let (0, Some(h)) = (pass, &heights) {
                relief(&mut map, tint, h, n, meters as f32);
            }
        }
        Pixels { size: [px, px], rgba: map.take() }
    }

    fn heights(&self, t: &TerrainGrid, origin: [f64; 2], per_px: f64, n: usize) -> Vec<f32> {
        let local = |i: usize, j: usize| {
            let at = |k: usize, o: f64| o + (k as f64 - 0.5) * per_px;
            self.proj.to_local(from_mercator([at(i, origin[0]), at(j, origin[1])]))
        };
        // Longitude et latitude sont indépendantes : une évaluation par colonne et par ligne.
        let xs: Vec<f32> = (0..n + 2).map(|i| local(i, 0)[0]).collect();
        let zs: Vec<f32> = (0..n + 2).map(|j| local(0, j)[1]).collect();
        zs.iter().flat_map(|z| xs.iter().map(move |x| smooth_height(t, *x, *z))).collect()
    }

    fn paint_land(&self, map: &mut Pixmap, tint: &Tint, heights: Option<&[f32]>, n: usize) {
        let [lo, hi] = self.range;
        // Un relief presque plat garde une teinte unie.
        let span = (hi - lo).max(60.0);
        for (i, px) in map.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let h = heights.map_or(f32::NAN, |h| h[(i / n + 1) * (n + 2) + i % n + 1]);
            let c = if h.is_nan() {
                tint.outside
            } else {
                let t = ((h - lo) / span * 3.0).clamp(0.0, 2.999);
                let (k, f) = (t as usize, t.fract());
                std::array::from_fn(|c| {
                    tint.land[k][c] + (tint.land[k + 1][c] - tint.land[k][c]) * f
                })
            };
            *px = [c[0] as u8, c[1] as u8, c[2] as u8, 255];
        }
    }
}

/// Relief ombré et courbes de niveau, appliqués par-dessus les surfaces.
fn relief(map: &mut Pixmap, tint: &Tint, h: &[f32], n: usize, meters: f32) {
    let interval = contour_interval(meters);
    let w = n + 2;
    for (i, px) in map.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let k = (i / n + 1) * w + i % n + 1;
        let (dx, dz) = ((h[k + 1] - h[k - 1]) * 0.5, (h[k + w] - h[k - w]) * 0.5);
        if !(dx + dz).is_finite() || h[k].is_nan() {
            continue;
        }
        // Soleil au nord-ouest, convention cartographique ; relief légèrement accentué.
        let (sx, sz) = (dx / meters * 1.6, dz / meters * 1.6);
        let light = (0.72 + 0.49 * sx + 0.49 * sz) / (1.0 + sx * sx + sz * sz).sqrt() / 0.72;
        let light = (1.0 + (light - 1.0) * tint.contrast).clamp(tint.shade[0], tint.shade[1]);

        let slope = dx.hypot(dz);
        let mut line = 0.0;
        // Ni sur un plat (courbe indéfinie), ni quand les courbes se toucheraient.
        if slope > interval * 0.002 {
            for (step, half, alpha) in [(interval, 0.35, 1.0), (interval * 5.0, 0.7, 1.7)] {
                let q = h[k] / step;
                let away = (q - q.round()).abs() * step / slope;
                let crowd = (1.6 - slope * 5.0 / step).clamp(0.0, 1.0);
                let a = (half + 0.5 - away).clamp(0.0, 1.0) * alpha * crowd;
                line = f32::max(line, a);
            }
        }
        let a = line * tint.contour_alpha;
        for c in 0..3 {
            let v = (px[c] as f32 * light).min(255.0);
            px[c] = (v + (tint.contour[c] - v) * a).round() as u8;
        }
    }
}

/// Équidistance « ronde » adaptée à l'échelle.
fn contour_interval(meters_per_px: f32) -> f32 {
    [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0]
        .into_iter()
        .find(|s| *s >= meters_per_px * 2.5)
        .unwrap_or(500.0)
}

/// Interpolation Catmull-Rom : évite les facettes du bilinéaire sous l'ombrage.
fn smooth_height(t: &TerrainGrid, x: f32, z: f32) -> f32 {
    if !t.contains(x, z) {
        return f32::NAN;
    }
    let (fx, fz) = ((x - t.min[0]) / t.cell, (z - t.min[1]) / t.cell);
    let (ix, iz) = (fx.floor(), fz.floor());
    let weights = |f: f32| {
        let (f2, f3) = (f * f, f * f * f);
        [
            0.5 * (-f3 + 2.0 * f2 - f),
            0.5 * (3.0 * f3 - 5.0 * f2 + 2.0),
            0.5 * (-3.0 * f3 + 4.0 * f2 + f),
            0.5 * (f3 - f2),
        ]
    };
    let (wx, wz) = (weights(fx - ix), weights(fz - iz));
    let clamp = |v: i64, n: u32| v.clamp(0, n as i64 - 1) as usize;
    let mut sum = 0.0;
    for (j, wz) in wz.iter().enumerate() {
        let row = clamp(iz as i64 + j as i64 - 1, t.nz) * t.nx as usize;
        for (i, wx) in wx.iter().enumerate() {
            sum += wz * wx * t.heights[row + clamp(ix as i64 + i as i64 - 1, t.nx)];
        }
    }
    sum
}

/// Surfaces naturelles sous l'ombrage ; bâtiments, routes et lignes au-dessus.
fn area_pass(kind: FeatureKind) -> bool {
    use FeatureKind::*;
    matches!(kind, Forest { .. } | Field | Meadow | Water | Parking | Residential)
}

struct Canvas {
    origin: [f64; 2],
    per_px: f64,
    meters: f64,
    px: f64,
}

impl Canvas {
    fn sees(&self, s: &Shape) -> bool {
        let pad = 24.0 * self.per_px;
        let far = |i: usize| self.origin[i] + self.px * self.per_px + pad;
        (0..2).all(|i| s.max[i] >= self.origin[i] - pad && s.min[i] <= far(i))
    }

    fn draw(&self, map: &mut Pixmap, s: &Shape, tint: &Tint) {
        use FeatureKind::*;
        let (color, width, min_width) = match s.kind {
            Forest { leaf: LeafKind::Needleleaved } => (tint.needle, None, 0.0),
            Forest { .. } => (tint.broadleaf, None, 0.0),
            Field => (tint.field, None, 0.0),
            Meadow => (tint.meadow, None, 0.0),
            Water => (tint.water, None, 0.0),
            Building { .. } => (tint.building, None, 0.0),
            Road { width, surface: track_core::SurfaceType::Asphalt } => {
                (tint.road, Some(width), 1.4)
            }
            Road { width, .. } => (tint.track, Some(width), 0.9),
            Stream { width } => (tint.water, Some(width), 1.1),
            Hedge => (tint.hedge, Some(1.5), 0.8),
            Wall { .. } => (tint.wall, Some(0.6), 0.7),
            Fence { .. } => (tint.wall, Some(0.4), 0.6),
            Parking => (tint.road, None, 0.0),
            Residential => (tint.meadow, None, 0.0),
            Railway => (tint.wall, Some(2.2), 1.2),
            StreetLamp | TrafficSignal | StopSign | BusStop | Crossing | UtilityPole => {
                (tint.building, Some(2.5), 1.4)
            }
            Tree => (tint.broadleaf, Some(5.0), 1.5),
            Place => return,
        };
        // Détails illisibles de loin.
        if matches!(
            s.kind,
            Building { .. }
                | Hedge
                | Wall { .. }
                | Fence { .. }
                | StreetLamp
                | TrafficSignal
                | StopSign
                | BusStop
                | Crossing
                | UtilityPole
                | Tree
        ) && self.meters > 6.0
        {
            return;
        }
        let mut path = PathBuilder::new();
        let at = |p: &[f64; 2]| {
            let q = |i: usize| ((p[i] - self.origin[i]) / self.per_px) as f32;
            (q(0), q(1))
        };
        let (x, y) = at(&s.points[0]);
        path.move_to(x, y);
        for p in &s.points[1..] {
            let (x, y) = at(p);
            path.line_to(x, y);
        }
        if s.points.len() == 1 {
            path.line_to(x + 0.01, y);
        }
        if s.kind.is_area() {
            path.close();
        }
        let Some(path) = path.finish() else { return };
        let [r, g, b, a] = color;
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(r, g, b, a));
        match width {
            None => map.fill_path(&path, &paint, FillRule::EvenOdd, Transform::identity(), None),
            Some(w) => {
                let stroke = Stroke {
                    width: ((w as f64 / self.meters) as f32).max(min_width),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                map.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use track_core::MapFeature;

    fn scene(terrain: Option<TerrainGrid>, features: Vec<MapFeature>) -> Scene {
        let geo = GeoData { terrain, features, ..Default::default() };
        Scene::new(1, LatLon::new(45.87, 3.035), Arc::new(geo))
    }

    fn tile_of(p: LatLon, z: u8) -> (u32, u32) {
        let [x, y] = mercator(p);
        let n = f64::from(1u32 << z);
        ((x * n) as u32, (y * n) as u32)
    }

    #[test]
    fn flat_terrain_has_no_contour_and_slopes_do() {
        let o = LatLon::new(45.87, 3.035);
        let (x, y) = tile_of(o, 16);
        let distinct = |s: &Scene| {
            let img = s.render(16, x, y, 128, true);
            let mut c: Vec<_> = img.rgba.as_chunks::<4>().0.to_vec();
            c.sort_unstable();
            c.dedup();
            c.len()
        };
        let grid = |f: fn(f32, f32) -> f32| {
            Some(TerrainGrid::from_fn([-2000.0, -2000.0], 50.0, 81, 81, f))
        };
        assert_eq!(distinct(&scene(grid(|_, _| 800.0), vec![])), 1);
        assert_eq!(distinct(&scene(None, vec![])), 1);
        assert!(distinct(&scene(grid(|x, _| 800.0 + x * 0.1), vec![])) > 5);
    }

    #[test]
    fn embedded_features_are_painted_where_they_are() {
        let o = LatLon::new(45.87, 3.035);
        let proj = Projection::new(o);
        let ring = [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        let lake = MapFeature {
            osm_id: 1,
            kind: FeatureKind::Water,
            geometry: ring.map(|p| proj.to_latlon(p)).to_vec(),
            name: None,
        };
        let s = scene(None, vec![lake]);
        let (x, y) = tile_of(o, 16);
        let img = s.render(16, x, y, 256, true);
        let [mx, my] = mercator(o).map(|v| ((v * 65536.0).fract() * 256.0) as usize);
        let px = &img.rgba[(my * 256 + mx) * 4..][..4];
        assert_eq!(px, DARK.water);
        let count = img.rgba.as_chunks::<4>().0.iter().filter(|p| **p == DARK.water).count();
        assert!(count > 100 && count < 256 * 256, "{count}");
    }
}
