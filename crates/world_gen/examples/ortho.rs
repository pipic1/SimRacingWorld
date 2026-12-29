//! Ajoute à un projet une orthophoto synthétique, aux défauts des vraies : délavée,
//! ombres portées bleues, neige surexposée, taches magenta.
//!
//! `cargo run --release -p world_gen --example ortho -- <entrée.rallyproj> <sortie.rallyproj>`

use image::{Rgb, RgbImage};
use track_core::{AerialImagery, Centerline, ProjectFormat, TrackProject};

fn hash(x: i32, y: i32, seed: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ (seed as u32).wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

fn noise(x: f32, y: f32, seed: i32) -> f32 {
    let (ix, iy) = (x.floor(), y.floor());
    let (u, v) = (x - ix, y - iy);
    let (u, v) = (u * u * (3.0 - 2.0 * u), v * v * (3.0 - 2.0 * v));
    let at = |i, j| hash(ix as i32 + i, iy as i32 + j, seed);
    let a = at(0, 0) + (at(1, 0) - at(0, 0)) * u;
    let b = at(0, 1) + (at(1, 1) - at(0, 1)) * u;
    a + (b - a) * v
}

fn fbm(x: f32, y: f32, seed: i32) -> f32 {
    (0..5)
        .map(|o| noise(x * 2f32.powi(o), y * 2f32.powi(o), seed + o) * 0.5f32.powi(o))
        .sum::<f32>()
        / 1.94
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = &args[..] else { panic!("ortho <entrée> <sortie>") };
    let mut project = TrackProject::load(input).expect("projet lisible");
    let line = Centerline::build(&project).expect("tracé valide");
    let bound = |k: usize, f: fn(f32, f32) -> f32, from: f32| {
        line.samples.iter().map(|s| s.pos[k]).fold(from, f)
    };
    let min = [bound(0, f32::min, f32::MAX) - 250.0, bound(2, f32::min, f32::MAX) - 250.0];
    let max = [bound(0, f32::max, f32::MIN) + 250.0, bound(2, f32::max, f32::MIN) + 250.0];
    let size = [max[0] - min[0], max[1] - min[1]];
    let scale = 2048.0 / size[0].max(size[1]);
    let dimensions = size.map(|s| (s * scale) as u32);
    let mut img = RgbImage::from_fn(dimensions[0], dimensions[1], |i, j| {
        let (x, y) = (min[0] + i as f32 / scale, min[1] + j as f32 / scale);
        let (broad, fine) = (fbm(x / 160.0, y / 160.0, 1), fbm(x / 9.0, y / 9.0, 9));
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
            std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t.clamp(0.0, 1.0))
        };
        let mut c = mix([168.0, 182.0, 142.0], [206.0, 200.0, 178.0], (broad - 0.4) * 5.0);
        let grove = fbm(x / 45.0, y / 45.0, 21);
        c = mix(c, [96.0, 112.0, 92.0], (grove - 0.56) * 30.0);
        // Ombre des bosquets, décalée vers le nord-ouest.
        let cast = fbm((x + 7.0) / 45.0, (y + 7.0) / 45.0, 21);
        if cast > 0.58 && grove < 0.57 {
            c = [58.0, 70.0, 92.0];
        }
        c = mix(c, [250.0, 251.0, 255.0], (fbm(x / 70.0, y / 70.0, 33) - 0.62) * 20.0);
        c = mix(c, [196.0, 158.0, 200.0], (fbm(x / 28.0, y / 28.0, 41) - 0.66) * 14.0);
        Rgb(c.map(|v| (v * (0.82 + 0.36 * fine)).clamp(0.0, 255.0) as u8))
    });
    // La chaussée réelle, légèrement décalée comme sur le terrain.
    for s in &line.samples {
        let [cx, cy] = [(s.pos[0] - min[0] + 1.5) * scale, (s.pos[2] - min[1]) * scale];
        let r = (0.5 * s.width * scale).max(1.0);
        for j in (cy - r) as i64..=(cy + r) as i64 {
            for i in (cx - r) as i64..=(cx + r) as i64 {
                if i >= 0 && j >= 0 && (i as u32) < dimensions[0] && (j as u32) < dimensions[1] {
                    img.put_pixel(i as u32, j as u32, Rgb([176, 174, 178]));
                }
            }
        }
    }
    let mut jpeg = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut jpeg), image::ImageFormat::Jpeg).unwrap();
    project.imagery = Some(AerialImagery { min, size, dimensions, jpeg });
    project.save(output, ProjectFormat::Binary).expect("projet écrit");
}
