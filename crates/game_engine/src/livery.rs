//! Livrée fictive de la voiture : rouge vif, blanc et noir, filets jaunes. Tout est peint ici,
//! joints de tôle, grilles et ombres des recoins compris.
//!
//! La texture carrée se partage en quatre bandes : tour de caisse (moitié avant puis moitié
//! arrière, déroulées), dessus, et flancs de l'habitacle.

use crate::assets::{Mips, with_mips};
use crate::bodywork::{self as body, ARCH, DECK, Face, HUB_Y, axle_z, ease};
use crate::shape::sample;
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

const SIDE: usize = 2048;
/// Hauteurs couvertes par les bandes du tour de caisse, puis de l'habitacle.
const LOW: (f32, f32) = (-0.30, 0.50);
const HIGH: (f32, f32) = (0.30, 1.00);

const RED: Vec3 = Vec3::new(0.68, 0.006, 0.010);
const WHITE: Vec3 = Vec3::new(0.94, 0.94, 0.93);
const BLACK: Vec3 = Vec3::new(0.070, 0.071, 0.078);
const YELLOW: Vec3 = Vec3::new(1.0, 0.72, 0.03);
const SEAM: Vec3 = Vec3::new(0.012, 0.010, 0.010);

/// Coordonnées de texture d'un point de la coque.
pub fn hull_uv(face: Face, s: f32, p: Vec3, back: bool) -> Vec2 {
    match face {
        Face::Around => {
            let half = 0.5 * body::length();
            let v = 0.25 * (LOW.1 - p.y) / (LOW.1 - LOW.0);
            if back { vec2(s / half - 1.0, 0.25 + v) } else { vec2(s / half, v) }
        }
        Face::Top => top_uv(p),
    }
}

pub fn top_uv(p: Vec3) -> Vec2 {
    vec2((p.z + 2.1) / 4.2, 0.5 + 0.25 * p.x.abs().min(0.998))
}

pub fn cabin_uv(p: Vec3) -> Vec2 {
    vec2((p.z + 2.1) / 4.2, 0.75 + 0.25 * (HIGH.1 - p.y) / (HIGH.1 - HIGH.0))
}

/// Couleur, occlusion et rugosité d'un point.
#[derive(Clone, Copy)]
struct Coat {
    color: Vec3,
    open: f32,
    rough: f32,
}

impl Coat {
    fn lay(&mut self, color: Vec3, share: f32) {
        self.color = self.color.lerp(color, share);
    }

    /// Plastique mat ou trou : couleur, rugosité et ciel visible.
    fn hole(&mut self, color: Vec3, open: f32, share: f32) {
        self.lay(color, share);
        self.open = self.open.lerp(open, share);
        self.rough = self.rough.lerp(0.75, share);
    }
}

/// Bord adouci sur deux millimètres.
fn step(d: f32) -> f32 {
    (d / 0.0022 + 0.5).clamp(0.0, 1.0)
}

fn line(d: f32, w: f32) -> f32 {
    step(w - d.abs())
}

/// Trois éclats blancs inclinés, de l'aile arrière au montant du toit.
fn slashes(coat: &mut Coat, z: f32, y: f32) {
    let q = z - 0.62 * y;
    let band = |a: f32, b: f32| step(q - a).min(step(b - q));
    coat.lay(WHITE, band(0.78, 1.06));
    coat.lay(YELLOW, band(1.085, 1.115));
    coat.lay(WHITE, band(1.14, 1.24));
}

fn around(s: f32, at: Vec2, y: f32) -> Coat {
    let (x, z) = (at.x, at.y);
    let back = body::length() - s;
    let mut c = Coat { color: RED, open: 1.0, rough: 0.17 };
    if back > 1.02 {
        slashes(&mut c, z, y);
    }
    // Aile avant : une flèche blanche part de l'optique et meurt sur la portière.
    if (0.95..2.6).contains(&s) {
        let t = (z + 1.45) / 1.30;
        let mid = 0.185 + 0.045 * t;
        let half = 0.030 * (1.0 - t).max(0.0);
        if (0.0..1.0).contains(&t) {
            c.lay(WHITE, step(half - (y - mid).abs()));
        }
    }
    // Bas de caisse noir qui monte vers l'arrière, souligné de jaune.
    let wave = -0.150 + 0.10 * ease(-1.0, 1.0, z) + if s < 0.9 { -0.060 } else { 0.0 };
    c.lay(YELLOW, step(wave + 0.016 - y));
    c.lay(BLACK, step(wave - y));
    // Joints : portes, ailes, boucliers.
    let mut seam = 0.0f32;
    if s > 1.2 && back > 1.2 {
        let bow = 0.05 * (y - 0.1);
        if y > -0.205 {
            for door in [-0.62, 0.40, 1.00] {
                seam = seam.max(line(z - door + bow, 0.0030));
            }
        }
        if (-0.62..1.0).contains(&z) {
            seam = seam.max(line(y + 0.205, 0.0030));
        }
    }
    if s < 1.2 && y < 0.19 {
        seam = seam.max(line(z + 1.655 - 0.25 * y, 0.0025));
    }
    if (0.65..1.4).contains(&back) && y < 0.20 {
        seam = seam.max(line(z - 1.735, 0.0025));
    }
    if back < 0.62 {
        seam = seam.max(line(y - 0.108, 0.0040));
        seam = seam.max(if y > 0.108 { line(back - 0.60, 0.0030) } else { 0.0 });
    }
    // Poignées et trappe à essence.
    for handle in [0.27, 0.87] {
        let d = (vec2(z - handle, y - 0.268).abs() - vec2(0.062, 0.006)).max(Vec2::ZERO).length();
        c.hole(SEAM, 0.35, step(0.009 - d));
        c.lay(BLACK * 1.8, step(0.0035 - d));
    }
    seam = seam.max(line(vec2(z - 1.36, y - 0.325).length() - 0.050, 0.0022));
    c.hole(SEAM, 0.25, seam);
    // Sortie d'air derrière la roue avant.
    let vent =
        (vec2(z + 0.745 - 0.30 * (y - 0.02), y - 0.02).abs() - vec2(0.038, 0.115)).max_element();
    if vent < 0.01 {
        c.hole(SEAM, 0.2, step(-vent));
        c.lay(BLACK * 2.6, step(-vent - 0.004) * step(((y - 0.02) * 150.0).sin() * 0.004));
    }
    // Lèvre noire et ombre du passage de roue.
    let r = vec2(z - axle_z(z), y).distance(vec2(0.0, HUB_Y));
    if x > 0.7 {
        c.hole(BLACK, 0.5, step(ARCH + 0.016 - r));
    }
    // Bandeau noir laqué entre les feux.
    if back < 0.95 {
        let belt = step(y - 0.212).min(step(0.350 - y)) * step(0.43 - back);
        c.lay(BLACK, belt);
        c.lay(BLACK, step(body::taillamp(s, y) + 0.012));
    }
    if s < 1.3 {
        c.lay(BLACK, step(body::headlamp(s, y) + 0.010));
    }
    let glass = body::headlamp(s, y).max(body::taillamp(s, y));
    c.hole(Vec3::new(0.018, 0.018, 0.022), 0.45, step(glass - 0.002));
    // Grilles en nid d'abeille au fond des prises d'air.
    let hole = body::intake(s, y).max(body::outlet(s, y));
    if hole > -0.02 {
        c.lay(BLACK, step(hole + 0.012));
        let cell = vec2(s / 0.020, y / 0.0173);
        let row = cell.y.floor();
        let p = vec2(cell.x + 0.5 * row.rem_euclid(2.0), cell.y);
        let wire = 1.0 - ease(0.36, 0.44, (p - p.floor() - 0.5).length());
        c.hole(BLACK.lerp(SEAM * 0.4, wire), 0.25, step(hole - 0.010));
    }
    c.hole(BLACK, 0.6, step(body::recess(s, y)));
    // Le bas de caisse voit moins de ciel.
    c.open *= 0.45 + 0.55 * ease(-0.30, 0.02, y);
    c
}

fn top(x: f32, z: f32) -> Coat {
    let mut c = Coat { color: RED, open: 1.0, rough: 0.17 };
    // Bande centrale évasée, bordée de noir, du capot au becquet.
    let wide = 0.105 + 0.085 * ease(-2.0, 1.4, z);
    let d = x - wide;
    c.lay(YELLOW, line(d - 0.036, 0.008));
    c.lay(BLACK, step(0.018 - d));
    c.lay(WHITE, step(-d));
    if z < -0.70 {
        // Capot : joint, extracteurs, attaches.
        let hood = (x - 0.655 - 0.02 * (z + 1.9)).max(-1.90 - z);
        c.hole(SEAM, 0.25, line(hood, 0.0032));
        let vent =
            (vec2(x - 0.40 - 0.10 * (z + 1.2), z + 1.18).abs() - vec2(0.105, 0.105)).max_element();
        c.hole(SEAM, 0.15, step(-vent));
        let slat = step(((z + 1.18) * 120.0).sin() * 0.004);
        c.lay(BLACK * 1.8, step(-vent - 0.005) * slat);
        let pin = vec2(x - 0.50, z + 1.80).length();
        c.lay(BLACK, step(0.026 - pin));
        c.lay(WHITE * 0.75, step(0.012 - pin));
        // Auvent sous le pare-brise.
        c.hole(BLACK, 0.45, step(z + 0.90));
    } else if z > 1.30 {
        // Hayon : tour de lunette noir.
        c.lay(BLACK, step(z - 1.34));
        c.lay(RED, step(z - 1.885));
    } else {
        c.lay(BLACK, step(-0.10 - z));
        c.hole(SEAM, 0.4, line(z + 0.10, 0.003));
        // Gouttières du toit.
        c.hole(SEAM, 0.4, line(x - 0.575, 0.004));
    }
    c
}

fn cabin(z: f32, y: f32) -> Coat {
    let mut c = Coat { color: RED, open: 1.0, rough: 0.17 };
    slashes(&mut c, z, y);
    // Montants et cadres de vitres noirs : le toit paraît flotter.
    let belt = sample(&DECK, z) + 0.022;
    let frame = step(y - belt).min(step(0.885 - y)).min(step(1.385 - z));
    c.lay(BLACK, frame);
    c.hole(SEAM, 0.5, line(y - belt, 0.004) * step(1.385 - z));
    for door in [0.41, 1.02] {
        c.hole(SEAM, 0.4, line(z - door, 0.003) * frame);
    }
    c
}

/// Couleur, puis occlusion et rugosité, de toute la carrosserie.
pub fn paint() -> [Image; 2] {
    let band = SIDE / 4;
    let half = 0.5 * body::length();
    // Position du contour, colonne par colonne.
    let rim: Vec<(f32, Vec2)> = (0..2 * SIDE)
        .map(|i| {
            let s = (i as f32 + 0.5) / SIDE as f32 * half;
            (s, body::plan(s))
        })
        .collect();
    let coat = |px: usize, py: usize| {
        let v = ((py % band) as f32 + 0.5) / band as f32;
        let z = (px as f32 + 0.5) / SIDE as f32 * 4.2 - 2.1;
        match py / band {
            row @ (0 | 1) => {
                let (s, at) = rim[row * SIDE + px];
                around(s, at, LOW.1 + (LOW.0 - LOW.1) * v)
            }
            2 => top(v, z),
            _ => cabin(z, HIGH.1 + (HIGH.0 - HIGH.1) * v),
        }
    };
    let mut color = vec![0u8; SIDE * SIDE * 4];
    let mut orm = vec![0u8; SIDE * SIDE * 4];
    // Quatre millions de texels : partagés entre les cœurs.
    let rows = SIDE / 32;
    std::thread::scope(|scope| {
        let jobs = color.chunks_mut(rows * SIDE * 4).zip(orm.chunks_mut(rows * SIDE * 4));
        for (k, (color, orm)) in jobs.enumerate() {
            let coat = &coat;
            scope.spawn(move || {
                let texels =
                    color.as_chunks_mut::<4>().0.iter_mut().zip(orm.as_chunks_mut::<4>().0);
                for (i, (color, orm)) in texels.enumerate() {
                    let c = coat(i % SIDE, k * rows + i / SIDE);
                    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    *color = [byte(c.color.x), byte(c.color.y), byte(c.color.z), 255];
                    *orm = [byte(c.open), byte(c.rough), 0, 255];
                }
            });
        }
    });
    let image = |data, format| {
        let image = Image::new(
            Extent3d { width: SIDE as u32, height: SIDE as u32, depth_or_array_layers: 1 },
            TextureDimension::D2,
            data,
            format,
            RenderAssetUsages::RENDER_WORLD,
        );
        with_mips(image, Mips::Color, false)
    };
    [image(color, TextureFormat::Rgba8UnormSrgb), image(orm, TextureFormat::Rgba8Unorm)]
}

/// Tracé des lettres de la livrée, dans une case de 4 × 6.
fn strokes(letter: char) -> &'static [&'static [(f32, f32)]] {
    match letter {
        '2' => &[&[(0., 6.), (4., 6.), (4., 3.), (0., 3.), (0., 0.), (4., 0.)]],
        '8' => &[&[(0., 0.), (0., 6.), (4., 6.), (4., 0.), (0., 0.)], &[(0., 3.), (4., 3.)]],
        'A' => &[&[(0., 0.), (0., 4.5), (1.5, 6.), (4., 6.), (4., 0.)], &[(0., 2.5), (4., 2.5)]],
        'C' => &[&[(4., 6.), (0., 6.), (0., 0.), (4., 0.)]],
        'D' => &[&[(0., 0.), (0., 6.), (2.8, 6.), (4., 4.8), (4., 1.2), (2.8, 0.), (0., 0.)]],
        'E' => &[&[(4., 6.), (0., 6.), (0., 0.), (4., 0.)], &[(0., 3.), (3.4, 3.)]],
        'G' => &[&[(4., 6.), (0., 6.), (0., 0.), (4., 0.), (4., 3.), (2.2, 3.)]],
        'I' => &[&[(2., 0.), (2., 6.)]],
        'L' => &[&[(0., 6.), (0., 0.), (4., 0.)]],
        'M' => &[&[(0., 0.), (0., 6.), (2., 3.), (4., 6.), (4., 0.)]],
        'N' => &[&[(0., 0.), (0., 6.), (4., 0.), (4., 6.)]],
        'O' => &[&[(0., 0.), (0., 6.), (4., 6.), (4., 0.), (0., 0.)]],
        'R' => &[&[(0., 0.), (0., 6.), (4., 6.), (4., 2.8), (0., 2.8)], &[(1.8, 2.8), (4., 0.)]],
        'S' => &[&[(4., 6.), (0., 6.), (0., 3.), (4., 3.), (4., 0.), (0., 0.)]],
        'W' => &[&[(0., 6.), (0., 0.), (2., 3.), (4., 0.), (4., 6.)]],
        'Y' => &[&[(0., 6.), (2., 3.), (4., 6.)], &[(2., 3.), (2., 0.)]],
        _ => &[],
    }
}

/// Encre d'un texte centré en `at`, de hauteur `h` ; `p` en mètres, Y vers le haut.
fn text(words: &str, p: Vec2, at: Vec2, h: f32, bold: f32) -> f32 {
    let unit = h / 6.0;
    let advance = 5.8;
    let count = words.chars().count() as f32;
    let q = (p - at) / unit + vec2(0.5 * (count * advance - (advance - 4.0)), 3.0);
    // Chiffres et lettres légèrement inclinés.
    let q = vec2(q.x - 0.14 * (q.y - 3.0), q.y);
    if !(-1.5..7.5).contains(&q.y) {
        return 0.0;
    }
    let mut d = f32::MAX;
    let cell = (q.x / advance).floor();
    for k in [cell - 1.0, cell, cell + 1.0] {
        let Some(letter) = (k >= 0.0).then(|| words.chars().nth(k as usize)).flatten() else {
            continue;
        };
        let q = q - vec2(k * advance, 0.0);
        for path in strokes(letter) {
            for w in path.windows(2) {
                let (a, b) = (Vec2::from(w[0]), Vec2::from(w[1]));
                let t = ((q - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                d = d.min(q.distance(a + (b - a) * t));
            }
        }
    }
    (((bold - d) * unit) / 0.0012 + 0.5).clamp(0.0, 1.0)
}

/// Autocollants : plaque de portière, plaque d'immatriculation, bandeau. Taille en mètres.
#[derive(Clone, Copy)]
pub enum Sticker {
    Door,
    Tag,
    Banner,
}

impl Sticker {
    pub fn size(self) -> Vec2 {
        match self {
            Self::Door => vec2(0.56, 0.33),
            Self::Tag => vec2(0.46, 0.10),
            Self::Banner => vec2(1.04, 0.075),
        }
    }

    /// Haut et bas de la bande occupée dans la texture.
    fn rows(self) -> (f32, f32) {
        match self {
            Self::Door => (0.0, 0.5),
            Self::Tag => (0.5, 0.75),
            Self::Banner => (0.75, 1.0),
        }
    }

    /// Coordonnées de texture d'un point, de 0 à 1 vers la droite et vers le bas.
    pub fn uv(self, at: Vec2) -> Vec2 {
        let (a, b) = self.rows();
        vec2(at.x.clamp(0.002, 0.998), a + (b - a) * at.y.clamp(0.01, 0.99))
    }

    fn ink(self, p: Vec2) -> Vec3 {
        let size = self.size();
        let edge = (p.abs() - 0.5 * size).max_element();
        match self {
            Self::Door => {
                let mut c = WHITE;
                c = c.lerp(BLACK, text("28", p, vec2(0.0, -0.030), 0.195, 0.82));
                c = c.lerp(BLACK, step(p.y - 0.100));
                c = c.lerp(YELLOW, line(p.y - 0.100, 0.003));
                c = c.lerp(WHITE, text("SIMRACINGWORLD", p, vec2(0.0, 0.130), 0.028, 0.62));
                c.lerp(BLACK, step(edge + 0.007))
            }
            Self::Tag => {
                let mut c = WHITE;
                c = c.lerp(BLACK, text("SRW 28", p, Vec2::ZERO, 0.058, 0.62));
                c = c.lerp(Vec3::new(0.03, 0.12, 0.55), step(p.x.abs() - 0.195));
                c.lerp(BLACK, step(edge + 0.004))
            }
            Self::Banner => BLACK.lerp(WHITE, text("SIMRACINGWORLD", p, Vec2::ZERO, 0.046, 0.70)),
        }
    }
}

/// Planche des autocollants ; à part de la livrée, dont les flancs sont en miroir.
pub fn stickers() -> Image {
    const N: usize = 1024;
    let mut data = Vec::with_capacity(N * N * 4);
    for i in 0..N * N {
        let (u, v) = (((i % N) as f32 + 0.5) / N as f32, ((i / N) as f32 + 0.5) / N as f32);
        let kind = [Sticker::Door, Sticker::Tag, Sticker::Banner]
            .into_iter()
            .find(|k| v < k.rows().1)
            .unwrap_or(Sticker::Banner);
        let (a, b) = kind.rows();
        let p = vec2(u - 0.5, 0.5 - (v - a) / (b - a)) * kind.size();
        let c = (kind.ink(p) * 255.0).round();
        data.extend([c.x as u8, c.y as u8, c.z as u8, 255]);
    }
    let image = Image::new(
        Extent3d { width: N as u32, height: N as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    with_mips(image, Mips::Color, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La voiture doit rester vive et contrastée : jamais grise dans son ensemble.
    #[test]
    fn livery_is_vivid() {
        let [color, _] = paint();
        let data = &color.data.as_ref().unwrap()[..SIDE * SIDE * 4];
        let (mut vivid, mut dull) = (0usize, 0usize);
        for c in data.as_chunks::<4>().0 {
            let (low, high) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
            vivid += (high - low > 120) as usize;
            // Gris moyens : ni noir, ni blanc, ni couleur.
            dull += (high - low < 40 && (60..190).contains(&high)) as usize;
        }
        let share = |n: usize| n as f32 / (SIDE * SIDE) as f32;
        assert!(share(vivid) > 0.40, "couleur sur {:.2}", share(vivid));
        assert!(share(dull) < 0.03, "gris sur {:.2}", share(dull));
    }
}
