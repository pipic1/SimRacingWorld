use super::horizon::{Eye, Horizon, Summit};
use image::{Rgb, RgbImage};
use track_core::*;

/// Relief ombré, courbes tous les 10 m, éléments et tracé, à 2 m par pixel.
pub fn map(p: &TrackProject, line: &Centerline) -> RgbImage {
    const M: f32 = 2.0;
    let Some(t) = &p.terrain else { return RgbImage::new(1, 1) };
    let (min, max) = (t.min, t.max());
    let size = |k: usize| ((max[k] - min[k]) / M) as u32;
    let world = |px: u32, py: u32| [min[0] + px as f32 * M, min[1] + py as f32 * M];
    let mut img = RgbImage::from_fn(size(0), size(1), |px, py| {
        let [x, z] = world(px, py);
        let h = t.height(x, z);
        let g = [t.height(x + 10.0, z) - h, t.height(x, z + 10.0) - h];
        let shade = (0.8 + (g[0] + g[1]) * 0.07).clamp(0.25, 1.0);
        let level = |v: f32| (v / 10.0).floor();
        let contour =
            level(h) != level(t.height(x + M, z)) || level(h) != level(t.height(x, z + M));
        let k = if contour { shade * 0.8 } else { shade };
        Rgb([(225.0 * k) as u8, (228.0 * k) as u8, (205.0 * k) as u8])
    });

    let proj = p.projection();
    let pixel = |[x, z]: [f32; 2]| [(x - min[0]) / M, (z - min[1]) / M];
    for f in &p.features {
        let color = match f.kind {
            FeatureKind::Road { .. } => [90, 90, 90],
            FeatureKind::Building { .. } => [170, 40, 30],
            FeatureKind::Hedge => [20, 110, 20],
            FeatureKind::Wall { .. } => [110, 70, 40],
            FeatureKind::Forest { .. } => [40, 120, 50],
            FeatureKind::Field => [215, 180, 70],
            FeatureKind::Meadow => [140, 200, 90],
            FeatureKind::Water | FeatureKind::Stream { .. } => [40, 90, 210],
            FeatureKind::Tree => [0, 80, 0],
            FeatureKind::Parking => [130, 130, 135],
            FeatureKind::Residential => [210, 195, 180],
            FeatureKind::Fence { .. } => [120, 120, 120],
            FeatureKind::Railway => [70, 55, 45],
            FeatureKind::StreetLamp
            | FeatureKind::TrafficSignal
            | FeatureKind::StopSign
            | FeatureKind::BusStop
            | FeatureKind::Crossing
            | FeatureKind::UtilityPole => [230, 190, 40],
            FeatureKind::Place => continue,
        };
        let pts: Vec<_> = f.geometry.iter().map(|g| pixel(proj.to_local(*g))).collect();
        if f.kind.is_area() {
            fill(&mut img, &pts, color);
        } else {
            stroke(&mut img, &pts, 1.5, color);
        }
    }
    for w in line.samples.windows(2) {
        let color = if w[0].surface == SurfaceType::Gravel { [240, 120, 0] } else { [20, 20, 20] };
        stroke(&mut img, &[w[0].pos, w[1].pos].map(|q| pixel([q[0], q[2]])), 1.8, color);
    }
    for prop in &p.props {
        stroke(&mut img, &[pixel(proj.to_local(prop.pos))], 1.8, [200, 0, 200]);
    }
    img
}

fn fill(img: &mut RgbImage, ring: &[[f32; 2]], color: [u8; 3]) {
    for (px, py, out) in img.enumerate_pixels_mut() {
        let (x, y) = (px as f32, py as f32);
        let crossings = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|(a, b)| {
                (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0]
            })
            .count();
        if crossings % 2 == 1 {
            for k in 0..3 {
                out[k] = ((out[k] as u16 + color[k] as u16) / 2) as u8;
            }
        }
    }
}

/// Un bandeau de 360° par point de vue (nord à gauche, 0,1° par pixel) ; les sommets
/// sont marqués à leur position théorique.
pub fn skylines(scenery: &Horizon, eyes: &[Eye], summits: &[Summit]) -> RgbImage {
    const PER_DEG: f32 = 10.0;
    const TOP_DEG: f32 = 26.0;
    const BAND: u32 = 340;
    let mut img = RgbImage::from_pixel(3600, BAND * eyes.len() as u32, Rgb([120, 165, 215]));
    for (band, eye) in eyes.iter().enumerate() {
        let base = band as u32 * BAND;
        let row = |deg: f32| ((TOP_DEG - deg) * PER_DEG).clamp(0.0, BAND as f32 - 1.0) as u32;
        for px in 0..img.width() {
            let mut floor = BAND;
            let mut last: Option<super::horizon::Point> = None;
            for p in scenery.ray(eye, px as f32 / PER_DEG) {
                // Pente vue de face : claire si le versant monte, sombre s'il s'aplatit.
                let slope = last.map_or(0.0, |l| (p.height - l.height) / (p.distance - l.distance));
                let light = 0.45 + 0.5 * slope.clamp(0.0, 1.0);
                let haze = 1.0 - (-p.distance / 60_000.0).exp();
                let rgb = if p.height > 2850.0 {
                    [245.0, 248.0, 255.0]
                } else if p.height > 2300.0 {
                    [165.0, 155.0, 140.0]
                } else {
                    [110.0, 150.0, 80.0]
                };
                let color: [u8; 3] = std::array::from_fn(|k| {
                    (rgb[k] * light * (1.0 - haze) + [120.0, 165.0, 215.0][k] * 0.85 * haze) as u8
                });
                let top = row(p.angle_deg);
                for y in top..floor {
                    img.put_pixel(px, base + y, Rgb(color));
                }
                floor = floor.min(top);
                last = Some(p);
            }
        }
        for s in summits {
            let sight = scenery.sight(eye, s);
            let color = if sight.visible { [220, 0, 0] } else { [90, 90, 90] };
            let x = sight.azimuth_deg * PER_DEG;
            let y = base as f32 + row(sight.expected_deg) as f32;
            stroke(&mut img, &[[x, y - 40.0], [x, y - 4.0]], 1.0, color);
        }
    }
    img
}

/// Trait épais ; un seul point donne une pastille.
fn stroke(img: &mut RgbImage, pts: &[[f32; 2]], radius: f32, color: [u8; 3]) {
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1).min(pts.len() - 1)]);
        let steps = ((a[0] - b[0]).hypot(a[1] - b[1]) * 2.0).ceil().max(1.0);
        for s in 0..=steps as u32 {
            let t = s as f32 / steps;
            let (cx, cy) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            let r = radius.ceil() as i32;
            for (dx, dy) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dy| (dx, dy))) {
                let (x, y) = (cx + dx as f32, cy + dy as f32);
                let inside =
                    x >= 0.0 && y >= 0.0 && x < img.width() as f32 && y < img.height() as f32;
                if (dx * dx + dy * dy) as f32 <= radius * radius && inside {
                    img.put_pixel(x as u32, y as u32, Rgb(color));
                }
            }
        }
    }
}
