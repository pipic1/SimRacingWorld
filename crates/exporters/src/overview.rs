//! Vues de dessus du tracé : aperçu, silhouette et minicarte d'Assetto Corsa.

use world_gen::World;

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Correspondance monde → image : `pixel = (monde + offset) / scale`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Framing {
    pub offset: [f32; 2],
    /// Mètres par pixel.
    pub scale: f32,
}

impl Framing {
    fn pixel(&self, p: [f32; 3]) -> [f32; 2] {
        [(p[0] + self.offset[0]) / self.scale, (p[2] + self.offset[1]) / self.scale]
    }
}

fn bounds(world: &World) -> ([f32; 2], [f32; 2]) {
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for s in &world.line.samples {
        for (k, v) in [s.pos[0], s.pos[2]].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    (lo, hi)
}

/// Cadre le tracé, centré, dans une image de taille imposée.
fn fit(world: &World, [w, h]: [u32; 2], margin: f32) -> Framing {
    let (lo, hi) = bounds(world);
    let size = [w as f32, h as f32];
    let scale = (0..2).map(|k| (hi[k] - lo[k]) / (size[k] - 2.0 * margin)).fold(0.05, f32::max);
    let offset = std::array::from_fn(|k| 0.5 * size[k] * scale - 0.5 * (lo[k] + hi[k]));
    Framing { offset, scale }
}

/// Minicarte à 1 m par pixel, réduite si elle dépasse `max_side`.
pub fn map(world: &World, margin: f32, max_side: f32) -> (Image, Framing) {
    let (lo, hi) = bounds(world);
    let extent = [hi[0] - lo[0], hi[1] - lo[1]];
    let scale = (extent[0].max(extent[1]) / (max_side - 2.0 * margin)).max(1.0);
    let side = |e: f32| (e / scale + 2.0 * margin).ceil() as u32;
    let mut img = Image::new(side(extent[0]), side(extent[1]));
    let f = Framing { offset: lo.map(|v| margin * scale - v), scale };
    img.stroke(world, f, 5.0, [255; 3]);
    (img, f)
}

pub fn outline(world: &World, size: [u32; 2]) -> Image {
    let mut img = Image::new(size[0], size[1]);
    img.stroke(world, fit(world, size, 12.0), 3.0, [255; 3]);
    img
}

/// Relief ombré sous le tracé.
pub fn preview(world: &World, size: [u32; 2]) -> Image {
    let mut img = Image::new(size[0], size[1]);
    let f = fit(world, size, 16.0);
    let grid = &world.terrain.grid;
    let d = f.scale.max(grid.cell);
    for y in 0..size[1] {
        for x in 0..size[0] {
            let wx = (x as f32 + 0.5) * f.scale - f.offset[0];
            let wz = (y as f32 + 0.5) * f.scale - f.offset[1];
            let dx = (grid.height(wx + d, wz) - grid.height(wx - d, wz)) / (2.0 * d);
            let dz = (grid.height(wx, wz + d) - grid.height(wx, wz - d)) / (2.0 * d);
            // Lumière du nord-ouest, relief accentué.
            let light = (0.75 + 1.5 * (dx + dz)).clamp(0.35, 1.25);
            let i = 4 * (y * size[0] + x) as usize;
            for (k, c) in [82.0, 104.0, 62.0].into_iter().enumerate() {
                img.rgba[i + k] = (c * light) as u8;
            }
            img.rgba[i + 3] = 255;
        }
    }
    img.stroke(world, f, 5.0, [28, 30, 34]);
    img.stroke(world, f, 2.5, [250, 246, 235]);
    img
}

impl Image {
    fn new(width: u32, height: u32) -> Self {
        Self { width, height, rgba: vec![0; 4 * (width * height) as usize] }
    }

    /// Trace l'axe de la route, anticrénelé, par distance au segment.
    fn stroke(&mut self, world: &World, f: Framing, width: f32, color: [u8; 3]) {
        let line = &world.line;
        let mut cover = vec![0.0f32; (self.width * self.height) as usize];
        let r = width * 0.5;
        for i in 0..line.segment_count() {
            let a = f.pixel(line.samples[i].pos);
            let b = f.pixel(line.samples[(i + 1) % line.samples.len()].pos);
            let range = |k: usize, size: u32| {
                let lo = (a[k].min(b[k]) - r - 1.0).max(0.0) as u32;
                let hi = (a[k].max(b[k]) + r + 1.0).max(0.0) as u32;
                lo..(hi + 1).min(size)
            };
            let d = [b[0] - a[0], b[1] - a[1]];
            let len2 = (d[0] * d[0] + d[1] * d[1]).max(1e-9);
            for y in range(1, self.height) {
                for x in range(0, self.width) {
                    let q = [x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]];
                    let t = ((q[0] * d[0] + q[1] * d[1]) / len2).clamp(0.0, 1.0);
                    let gap = (q[0] - d[0] * t).hypot(q[1] - d[1] * t);
                    let c = &mut cover[(y * self.width + x) as usize];
                    *c = c.max((r + 0.5 - gap).clamp(0.0, 1.0));
                }
            }
        }
        for (px, c) in self.rgba.as_chunks_mut::<4>().0.iter_mut().zip(cover) {
            if c <= 0.0 {
                continue;
            }
            let under = px[3] as f32 / 255.0 * (1.0 - c);
            let alpha = c + under;
            for k in 0..3 {
                px[k] = ((color[k] as f32 * c + px[k] as f32 * under) / alpha).round() as u8;
            }
            px[3] = (alpha * 255.0).round() as u8;
        }
    }
}
