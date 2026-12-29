//! Décodage de l'imagerie aérienne embarquée pour le drappage sur le terrain.

use image::imageops::FilterType;
use track_core::AerialImagery;

pub struct DecodedAerial {
    pub min: [f32; 2],
    pub size: [f32; 2],
    pub texture_size: [u32; 2],
    pub albedo: Vec<u8>,
}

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
    Some(DecodedAerial {
        min: imagery.min,
        size: imagery.size,
        texture_size: [tw, th],
        albedo: img.into_raw(),
    })
}
