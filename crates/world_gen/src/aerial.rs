//! Décodage de l'imagerie aérienne embarquée et conversion en albédo.
//!
//! Une orthophoto est une image déjà éclairée : soleil, ombres portées, voile bleuté et
//! neige surexposée y sont inscrits. Éclairée une seconde fois par le moteur, elle
//! paraîtrait délavée ; [`albedo`] en retire ce qui tient à la lumière du jour du vol.

use crate::geom::{V3, lerp, smoothstep};
use image::imageops::FilterType;
use rayon::prelude::*;
use track_core::AerialImagery;

pub struct DecodedAerial {
    pub min: [f32; 2],
    pub size: [f32; 2],
    pub texture_size: [u32; 2],
    pub albedo: Vec<u8>,
}

/// Luminance linéaire médiane visée : prairies et sols mêlés.
const MEDIAN: f32 = 0.085;
/// Luminance maximale : une neige ou un toit surexposés restent sous le blanc.
const CEILING: f32 = 0.42;
/// Rayon (m) du voisinage qui sépare l'éclairage de la matière.
const LOCAL: f32 = 30.0;

pub fn decode(imagery: &AerialImagery, max_size: u32) -> Option<DecodedAerial> {
    if !imagery.is_consistent() || max_size < 64 {
        return None;
    }
    let img = image::load_from_memory(&imagery.jpeg).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let img = if w.max(h) > max_size {
        let scale = max_size as f32 / w.max(h) as f32;
        let nw = (w as f32 * scale).round().max(16.0) as u32;
        let nh = (h as f32 * scale).round().max(16.0) as u32;
        image::imageops::resize(&img, nw, nh, FilterType::Triangle)
    } else {
        img
    };
    let (tw, th) = img.dimensions();
    let radius = (LOCAL * tw as f32 / imagery.size[0]).round().clamp(1.0, tw as f32 / 4.0);
    let mut pixels = img.into_raw();
    albedo(&mut pixels, tw as usize, radius as usize);
    Some(DecodedAerial {
        min: imagery.min,
        size: imagery.size,
        texture_size: [tw, th],
        albedo: pixels,
    })
}

pub fn light(c: V3) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Ramène une photo RGBA8 sRGB à un albédo plausible, sur place.
fn albedo(pixels: &mut [u8], width: usize, radius: usize) {
    let decode: [f32; 256] = std::array::from_fn(|v| (v as f32 / 255.0).powf(2.2));
    let linear: Vec<V3> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| [0, 1, 2].map(|k| decode[p[k] as usize]))
        .collect();
    let mut sorted: Vec<f32> = linear.iter().step_by(7).map(|c| light(*c)).collect();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2].max(1e-3);
    let gain = (MEDIAN / median).clamp(0.12, 2.2);
    let around = blur(&blur(&linear, width, radius), width, radius);

    pixels.par_chunks_mut(4).zip(linear).zip(around).for_each(|((out, c), near)| {
        let (near_light, mut l) = (light(near).max(1e-4), light(c).max(1e-5));
        let mut c = c;
        // Ombre portée : nettement plus sombre que ses abords et tirant vers le bleu, faute
        // de soleil. Elle est éclaircie et reprend la teinte alentour.
        let dark = smoothstep(0.55, 0.22, l / near_light);
        let cold = smoothstep(0.95, 1.25, c[2] / c[0].max(1e-4));
        let shadow = dark * lerp(0.35, 1.0, cold);
        let lifted = lerp(l, 0.55 * near_light, shadow);
        c = std::array::from_fn(|k| lerp(c[k] / l, near[k] / near_light, 0.8 * shadow) * lifted);
        // Versants inégalement éclairés : la clarté large est rapprochée de la médiane.
        let even = (median / near_light).powf(0.35).clamp(0.6, 1.6);
        c = c.map(|v| v * gain * even);
        l = light(c).max(1e-5);

        // Dominante magenta : aucun sol naturel n'a moins de vert que de rouge et de bleu.
        let lack = (c[0].min(c[2]) - c[1]).max(0.0);
        c = [c[0] - 0.6 * lack, c[1] + 0.7 * lack, c[2] - 0.9 * lack];
        // Le voile de l'air bleuit les gris.
        let veil = (c[2] - c[0].max(c[1])).max(0.0);
        c[2] -= 0.7 * veil;
        // Le voile affadit aussi les teintes : saturation rehaussée, puis bornée ; clartés comprimées vers le plafond.
        let now = light(c).max(1e-5);
        let chroma = c.iter().map(|v| (v / now - 1.0).abs()).fold(0.0, f32::max);
        let keep = (0.75 / chroma.max(1e-3)).min(1.5);
        let knee = 0.18;
        let target =
            if l > knee { knee + (CEILING - knee) * (1.0 - (-(l - knee) / 0.3).exp()) } else { l };
        for k in 0..3 {
            let v = target * (1.0 + (c[k] / now - 1.0) * keep);
            out[k] = (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8;
        }
    });
}

/// Moyenne glissante séparable, bords prolongés.
pub fn blur(source: &[V3], width: usize, radius: usize) -> Vec<V3> {
    let run = |line: &mut dyn Iterator<Item = V3>, n: usize| -> Vec<V3> {
        let mut sums = Vec::with_capacity(n + 1);
        let mut sum = [0.0f64; 3];
        sums.push(sum);
        for c in line {
            sum = std::array::from_fn(|k| sum[k] + c[k] as f64);
            sums.push(sum);
        }
        (0..n)
            .map(|i| {
                let (lo, hi) = (i.saturating_sub(radius), (i + radius + 1).min(n));
                std::array::from_fn(|k| ((sums[hi][k] - sums[lo][k]) / (hi - lo) as f64) as f32)
            })
            .collect()
    };
    let height = source.len() / width;
    let rows: Vec<V3> = source
        .par_chunks(width)
        .flat_map_iter(|row| run(&mut row.iter().copied(), width))
        .collect();
    let columns: Vec<Vec<V3>> = (0..width)
        .into_par_iter()
        .map(|x| run(&mut (0..height).map(|y| rows[y * width + x]), height))
        .collect();
    (0..source.len()).into_par_iter().map(|k| columns[k % width][k / width]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn convert(f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<[u8; 3]> {
        let n = 96;
        let mut px: Vec<u8> = (0..n * n)
            .flat_map(|k| {
                let [r, g, b] = f(k % n, k / n);
                [r, g, b, 255]
            })
            .collect();
        albedo(&mut px, n, 10);
        px.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect()
    }

    #[test]
    fn washed_out_photo_becomes_a_plausible_albedo() {
        // Prairie pâle, tache de neige surexposée, bruit magenta.
        let out = convert(|x, y| match (x, y) {
            (0..30, 0..30) => [252, 252, 255],
            (60..70, 60..70) => [200, 160, 205],
            _ => [190, 200, 175],
        });
        let at = |x: usize, y: usize| out[y * 96 + x];
        let meadow = at(45, 80);
        assert!((60..115).contains(&meadow[1]), "prairie {meadow:?}");
        assert!(at(5, 5)[1] < 180 && at(5, 5)[1] > meadow[1], "neige {:?}", at(5, 5));
        let [r, g, b] = at(65, 65);
        assert!(g as i32 + 4 >= r.min(b) as i32, "magenta {r} {g} {b}");
    }

    #[test]
    fn cast_shadows_are_lifted_towards_their_surroundings() {
        let out = convert(|x, _| if (45..50).contains(&x) { [30, 38, 52] } else { [120, 135, 90] });
        let (shadow, lit) = (out[40 * 96 + 47], out[40 * 96 + 5]);
        assert!(shadow[1] as f32 > 0.6 * lit[1] as f32, "{shadow:?} contre {lit:?}");
        assert!(shadow[2] <= shadow[1], "encore bleue : {shadow:?}");
    }
}
