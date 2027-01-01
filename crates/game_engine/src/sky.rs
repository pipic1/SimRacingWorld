//! Ciel atmosphérique calculé sur le processeur et cuit en cubemap.
//!
//! Le soleil est fixe pendant une partie : diffusion de Rayleigh et de Mie, nuages,
//! brume, lumière ambiante et exposition sont donc calculés une fois au chargement, à
//! partir d'une même fonction. Le rendu est identique sur toutes les plateformes, y
//! compris sans shader de calcul, et couvre le temps couvert et le brouillard, que
//! l'atmosphère de Bevy ne modélise pas.

use crate::Quality;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};
use half::f16;
use rayon::prelude::*;
use std::f32::consts::PI;
use track_core::{BiomeSettings, LatLon, SunPreset};

/// Éclairement solaire hors atmosphère (lux).
const SOLAR: f32 = 128_000.0;
const EARTH: f32 = 6_360_000.0;
const ATMOSPHERE: f32 = 6_460_000.0;
const RAYLEIGH: Vec3 = Vec3::new(5.8e-6, 13.5e-6, 33.1e-6);
const OZONE: Vec3 = Vec3::new(0.65e-6, 1.88e-6, 0.085e-6);
/// Épaisseur équivalente de la couche de brume au sol (m).
const FOG_LAYER: f32 = 60.0;
/// Exposant et intensité du halo solaire dans la brume.
pub const GLOW_EXPONENT: f32 = 10.0;

/// Unité du fond de ciel (cd/m²) : le disque solaire dépasserait sinon ce que tient un flottant
/// de 16 bits. À rendre par `Skybox::brightness`.
pub const SKY_UNIT: f32 = 1024.0;
/// Luminance du disque solaire pour un éclairement de 1 lux. La vraie vaut deux cents fois plus ;
/// celle-ci suffit à un blanc franc, auquel `film.wesl` reconnaît un soleil dégagé.
const DISK: f32 = 60.0;

/// Pleine lune : éclairement (lux). La vraie en donne 0,25, et l'œil met vingt minutes à s'y
/// faire ; un écran n'a pas ce temps. Vingt fois plus : les reliefs se devinent sans que la nuit
/// passe pour un jour bleu.
const MOON: f32 = 6.0;
/// Luminance du disque lunaire, rapportée à [`DISK`] : franc, sans éblouir.
const MOON_DISK: f32 = 0.2;
/// Fond du ciel nocturne au zénith (cd/m²), relevé dans la même proportion.
const NIGHT_SKY: Vec3 = Vec3::new(0.17, 0.26, 0.50);
/// Hauteur du soleil (degrés) sous laquelle la lune prend le relais de la lumière directe.
const MOONRISE: f32 = -4.0;

/// Exposition (EV à 100 ISO) sous laquelle l'adaptation devient partielle.
const DUSK: f32 = 9.0;

pub struct Sky {
    pub background: Image,
    pub diffuse: Image,
    pub specular: Image,
    /// Direction vers l'astre qui éclaire : le soleil, ou la lune une fois la nuit venue.
    pub sun_dir: Vec3,
    pub sun_color: LinearRgba,
    pub sun_lux: f32,
    pub ev100: f32,
    /// Lumière du soleil sur un sol plat, rapportée à celle du ciel.
    pub sun_share: f32,
    /// Hauteur du soleil (degrés), négative la nuit.
    pub sun_height: f32,
    /// 0 le jour, 1 la nuit noire.
    pub night: f32,
    /// Force de l'éblouissement, de 0 (soleil voilé) à 1.
    pub glare: f32,
    /// Densité de la brume proche, où se dessinent les rayons de soleil.
    pub mist: f32,
    /// Couleur du brouillard, exposition comprise.
    pub fog_color: LinearRgba,
    /// Part de la lumière du soleil renvoyée par la brume face à lui.
    pub fog_glow: f32,
    /// Densité du brouillard exponentiel (1/m).
    pub fog_density: f32,
    pub air: Air,
}

/// Air et brume : tout ce qui se voit entre l'œil et l'infini.
pub struct Air {
    /// Direction du soleil, sous l'horizon la nuit : il colore le ciel.
    sun: Vec3,
    /// Direction et éclairement de la lumière directe, soleil ou lune.
    key: Vec3,
    key_lux: Vec3,
    /// Part de la lumière que l'atmosphère se renvoie, 1 en plein jour.
    bounced: f32,
    night: f32,
    mie: f32,
    overcast: bool,
    fog_density: f32,
    fog: Vec3,
    fog_glow: f32,
    ground: Vec3,
    cloud_cover: f32,
    cloud_light: Vec3,
    cloud_shade: Vec3,
    seed: u32,
}

pub fn bake(biome: &BiomeSettings, place: LatLon, seed: u64, quality: Quality) -> Sky {
    let mut m = Air::new(biome, place, seed);
    let mean = |m: &Air, dirs: &mut dyn Iterator<Item = Vec3>| {
        let (sum, n) = dirs.fold((Vec3::ZERO, 0.0), |(s, n), d| (s + m.clear(d), n + 1.0));
        sum / n
    };

    // Éclairement horizontal du ciel, puis rebond du sol et couleur de la brume.
    let mut sky_lux = Vec3::ZERO;
    let (rings, sectors) = (12, 24);
    for r in 0..rings {
        let sin = (r as f32 + 0.5) / rings as f32;
        for s in 0..sectors {
            let az = (s as f32 + 0.5) / sectors as f32 * 2.0 * PI;
            let cos = (1.0 - sin * sin).sqrt();
            let d = Vec3::new(cos * az.cos(), sin, cos * az.sin());
            sky_lux += m.clear(d) * sin * 2.0 * PI / (rings * sectors) as f32;
        }
    }
    let ground_lux = sky_lux + m.key_lux * m.key.y;
    m.ground = Vec3::new(0.18, 0.20, 0.17) * ground_lux / PI;
    m.fog = mean(
        &m,
        &mut (0..32).map(|i| {
            let az = i as f32 / 32.0 * 2.0 * PI;
            Vec3::new(az.cos(), 0.07, az.sin()).normalize()
        }),
    );
    // La diffusion simple jaunit les longs trajets ; de jour, la brume d'Auvergne/montagne
    // est bleu-ardoise lumineux pour détacher les dômes et crêtes.
    let grey = m.fog.element_sum() / 3.0;
    // Soleil bas : elle garde au contraire sa couleur chaude.
    let day = ((m.sun.y - 0.16) / 0.22).clamp(0.0, 1.0);
    // Une fois le soleil couché, l'ombre de la Terre les bleuit de nouveau.
    let blue_hour = 0.6 * smooth(0.04, -0.07, m.sun.y);
    m.fog = m.fog.lerp(Vec3::new(0.74, 0.90, 1.24) * grey, 0.05 + 0.85 * day.max(blue_hour));
    let ambient = sky_lux / PI;
    m.cloud_shade = ambient * 0.9 + m.key_lux * 0.05;
    m.cloud_light = ambient * 0.9 + m.key_lux * 0.30;

    // Exposition : un gris moyen éclairé par la scène tombe au milieu de la courbe.
    let luma = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    // Sol et façades reçoivent en moyenne d'autant moins de soleil direct qu'il est bas.
    let reference = luma(sky_lux) + (0.22 + 0.5 * m.key.y) * luma(m.key_lux);
    let bias = match biome.sun {
        SunPreset::GoldenHour => -0.4,
        SunPreset::Overcast => -0.3,
        SunPreset::Morning | SunPreset::Noon | SunPreset::Clock { .. } => -0.35,
    };
    let ev100 = (reference / (1.2 * PI)).log2() - 0.6 - bias;
    // Au crépuscule, l'œil ne rattrape qu'une partie de la lumière perdue : la nuit reste
    // sombre, et les phares y dominent.
    let ev100 = if ev100 < DUSK { DUSK - (DUSK - ev100) * 0.55 } else { ev100 };
    let exposure = (-ev100).exp2() / 1.2;

    let face = match quality {
        Quality::Low => 256,
        Quality::Medium => 512,
        Quality::High | Quality::Ultra => 1024,
    };
    let background = cubemap(&[render(face, |d| m.radiance(d, true) / SKY_UNIT)]);

    // Éclairage ambiant : le disque solaire est exclu, la lumière directe s'en charge.
    let source = render(16, |d| m.radiance(d, false));
    let specular: Vec<_> = (0..6)
        .map(|level| {
            let size = 64 >> level;
            if level == 0 {
                render(size, |d| m.radiance(d, false))
            } else {
                // Lobe de Phong équivalent à la rugosité du niveau.
                let alpha = (level as f32 / 5.0).powi(2);
                let power = 2.0 / (alpha * alpha).max(1e-4);
                render(size, |d| blur(&source, d, |c| c.powf(power.min(300.0)) * c))
            }
        })
        .collect();
    let diffuse = render(16, |d| blur(&source, d, |c| c));

    let sun_lux = m.key_lux.max_element();
    let tint = m.key_lux / sun_lux.max(1e-3);
    let fog = m.fog * exposure;
    Sky {
        background,
        diffuse: cubemap(&[diffuse]),
        specular: cubemap(&specular),
        sun_dir: m.key,
        sun_height: m.sun.y.clamp(-1.0, 1.0).asin().to_degrees(),
        night: m.night,
        sun_color: LinearRgba::rgb(tint.x, tint.y, tint.z),
        sun_lux,
        ev100,
        sun_share: luma(m.key_lux) * m.key.y / luma(sky_lux).max(1.0) * (1.0 - m.night),
        glare: if m.overcast {
            0.0
        } else {
            let up = m.sun.y.asin().to_degrees();
            (-3.0 * biome.fog.clamp(0.0, 1.0).powi(2)).exp() * ((up + 0.5) / 1.5).clamp(0.0, 1.0)
        },
        // L'humidité du matin et du soir ; à midi l'air est sec, et un voile blanchirait tout.
        mist: 0.0010
            + 0.0030 * (1.0 - (m.sun.y - 0.2) / 0.5).clamp(0.0, 1.0)
            + 0.0100 * biome.fog.clamp(0.0, 1.0).powi(2),
        fog_color: LinearRgba::rgb(fog.x, fog.y, fog.z),
        fog_glow: m.fog_glow,
        fog_density: m.fog_density,
        air: m,
    }
}

impl Air {
    fn new(biome: &BiomeSettings, place: LatLon, seed: u64) -> Self {
        let (azimuth, height) = biome.sun.sun_angles_deg(place);
        let toward = |azimuth: f32, height: f32| {
            let ((east, north), (up, flat)) =
                (azimuth.to_radians().sin_cos(), height.to_radians().sin_cos());
            Vec3::new(east * flat, up, -north * flat)
        };
        let sun = toward(azimuth, height);
        // La lune est toujours pleine, donc à l'opposé du soleil, et jamais rasante : les
        // vallées seraient entièrement noires.
        let moonlit = height < MOONRISE;
        let key = if moonlit {
            toward(azimuth + 180.0, (-height).clamp(28.0, 62.0))
        } else {
            // Posé sur l'horizon, il n'éclaire pas le décor par-dessous.
            toward(azimuth, height.max(1.0))
        };
        let fog = biome.fog.clamp(0.0, 1.0);
        let overcast = biome.sun == SunPreset::Overcast;
        let mie = 6.0e-6 + 30.0e-6 * fog;
        // Visibilité au sol de 40 km par air clair à 150 m, contraste de 5 % (Koschmieder).
        let visibility = 40_000.0 * (150.0f32 / 40_000.0).powf(fog);
        let mut model = Self {
            sun,
            key,
            key_lux: Vec3::ZERO,
            bounced: bounced(height),
            night: smooth(-3.0, -9.0, height),
            mie,
            overcast,
            fog_density: 3.0 / visibility,
            fog: Vec3::ZERO,
            fog_glow: if overcast { 0.0 } else { 0.18 },
            ground: Vec3::ZERO,
            cloud_cover: match biome.sun {
                SunPreset::Morning => 0.42,
                SunPreset::Noon => 0.38,
                SunPreset::GoldenHour => 0.42,
                SunPreset::Overcast => 1.0,
                SunPreset::Clock { .. } => 0.40,
            },
            cloud_light: Vec3::ZERO,
            cloud_shade: Vec3::ZERO,
            seed: (seed ^ (seed >> 32)) as u32,
        };
        let through = model.transmittance(Vec3::new(0.0, EARTH + 800.0, 0.0), sun);
        // Le brouillard dense voile le soleil ; un ciel couvert ne laisse qu'une lueur.
        let veil = (-0.9 * fog * fog).exp();
        model.key_lux = if moonlit {
            MOON * Vec3::new(0.78, 0.90, 1.0) * veil * smooth(MOONRISE, MOONRISE - 4.0, height)
        } else {
            // Le disque passe sous l'horizon entre +0,3° et −0,9°, réfraction comprise.
            let above = smooth(-0.9, 0.3, height);
            SOLAR * through * veil * above * if overcast { 0.035 } else { 1.0 }
        };
        model
    }

    /// Luminance reçue d'une direction, nuages compris et soleil exclu (cd/m²).
    pub fn light_from(&self, dir: Vec3) -> Vec3 {
        self.radiance(dir, false)
    }

    /// Épaisseur optique traversée depuis `p` vers l'extérieur de l'atmosphère.
    fn transmittance(&self, p: Vec3, dir: Vec3) -> Vec3 {
        let b = p.dot(dir);
        // Ombre de la Terre, au bord adouci : elle monte dans le ciel après le coucher.
        let clearance = if b < 0.0 { (p.length_squared() - b * b).sqrt() - EARTH } else { 1e4 };
        let risen = ((clearance + 2_000.0) / 4_000.0).clamp(0.0, 1.0);
        if risen == 0.0 {
            return Vec3::ZERO;
        }
        let reach = -b + (b * b - p.length_squared() + ATMOSPHERE * ATMOSPHERE).max(0.0).sqrt();
        let steps = 10;
        let mut depth = Vec3::ZERO;
        for i in 0..steps {
            // Pas resserrés près du sol, où l'air est dense.
            let (a, b) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
            let t = reach * (0.5 * (a + b)).powi(2);
            depth += self.extinction((p + dir * t).length() - EARTH) * reach * (b * b - a * a);
        }
        (-depth).exp() * risen
    }

    fn extinction(&self, height: f32) -> Vec3 {
        let h = height.max(0.0);
        let ozone = (1.0 - (h - 25_000.0).abs() / 15_000.0).max(0.0);
        RAYLEIGH * (-h / 8_000.0).exp()
            + Vec3::splat(self.mie * 1.1 * (-h / 1_200.0).exp())
            + OZONE * ozone
    }

    /// Luminance du ciel sans nuage ni brume locale (cd/m²).
    fn clear(&self, dir: Vec3) -> Vec3 {
        let up = dir.y.max(0.0);
        if self.overcast {
            // Ciel couvert normalisé CIE.
            return Vec3::new(0.95, 0.99, 1.06) * 5_200.0 * (1.0 + 2.0 * up) / 3.0;
        }
        let dir = Vec3::new(dir.x, up.max(0.012), dir.z).normalize();
        let origin = Vec3::new(0.0, EARTH + 800.0, 0.0);
        let b = origin.dot(dir);
        let reach =
            -b + (b * b - origin.length_squared() + ATMOSPHERE * ATMOSPHERE).max(0.0).sqrt();
        let c = dir.dot(self.sun);
        let phase_r = 3.0 / (16.0 * PI) * (1.0 + c * c);
        let g = 0.76f32;
        let phase_m = 3.0 / (8.0 * PI) * (1.0 - g * g) * (1.0 + c * c)
            / ((2.0 + g * g) * (1.0 + g * g - 2.0 * g * c).powf(1.5));
        let steps = 20;
        let (mut depth, mut light) = (Vec3::ZERO, Vec3::ZERO);
        for i in 0..steps {
            let (a, b) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
            let ds = reach * (b * b - a * a);
            let p = origin + dir * reach * (0.5 * (a + b)).powi(2);
            let h = p.length() - EARTH;
            let here = self.extinction(h) * ds;
            let seen = (-(depth + 0.5 * here)).exp();
            depth += here;
            let sun = self.transmittance(p, self.sun);
            let rayleigh = RAYLEIGH * (-h / 8_000.0).exp();
            let mie = self.mie * (-h / 1_200.0).exp();
            // Terme isotrope : approche la diffusion multiple, sans laquelle l'horizon
            // opposé au soleil est trop sombre.
            let bounced = (rayleigh + Vec3::splat(mie))
                * (sun * 0.55 + Vec3::new(0.09, 0.12, 0.17) * self.bounced)
                / (4.0 * PI);
            light += seen * ds * (sun * (rayleigh * phase_r + mie * phase_m) + bounced);
        }
        // L'horizon nocturne est plus clair que le zénith : on y traverse plus d'air.
        SOLAR * light + NIGHT_SKY * (1.0 + 1.2 * (1.0 - up).powi(4))
    }

    /// Perspective aérienne vers un point lointain : part de sa lumière qui parvient à
    /// l'œil, par canal, et lumière ajoutée par l'air (cd/m²).
    ///
    /// La brume du premier plan forme une couche mince à l'altitude de la route : elle
    /// noie le pied des montagnes mais laisse passer les sommets, que seule la diffusion
    /// de l'air pur bleuit avec la distance.
    pub fn haze(&self, eye: Vec3, point: Vec3) -> (Vec3, Vec3) {
        let to = point - eye;
        let distance = to.length().max(1.0);
        let dir = to / distance;
        let rise = (to.y.abs() / FOG_LAYER).max(1e-3);
        let altitude_thin =
            if self.fog_density < 0.002 { (-eye.y.max(0.0) / 1_200.0).exp() } else { 1.0 };
        let fog_path = distance * (1.0 - (-rise).exp()) / rise * altitude_thin;
        let clear_of_fog = (-self.fog_density * fog_path).exp();
        let height = eye.y.max(800.0) + 0.5 * to.y.max(0.0);
        let air = RAYLEIGH * (-height / 8_000.0).exp()
            + Vec3::splat(self.mie * 0.35 * (-height / 1_200.0).exp());
        let through = (-air * distance).exp();
        let airlight = self.clear(dir) * (Vec3::ONE - through);
        let glow = dir.dot(self.key).max(0.0).powf(GLOW_EXPONENT) * self.fog_glow;
        let fog = self.fog + self.key_lux * glow;
        (through * clear_of_fog, airlight * clear_of_fog + fog * (1.0 - clear_of_fog))
    }

    fn radiance(&self, dir: Vec3, background: bool) -> Vec3 {
        let mut c = if dir.y > 0.0 {
            let mut c = self.clear(dir);
            if self.overcast {
                let p = Vec2::new(dir.x, dir.z) / (dir.y + 0.12);
                let shade = fbm(p * 1.3, self.seed) * 0.55 + fbm(p * 4.0, self.seed + 9) * 0.25;
                c *= 0.62 + 0.95 * shade;
            } else {
                let (cloud, alpha) = self.cloud(dir);
                c = c.lerp(cloud, alpha);
                if background {
                    // Disque élargi à 0,6° et couronne, adoucis par la définition.
                    let angle = dir.dot(self.key).clamp(-1.0, 1.0).acos().to_degrees();
                    let disk = 1.0 - ((angle - 0.25) / 0.25).clamp(0.0, 1.0);
                    // Couronne serrée, puis large auréole que la brume sèche étale autour.
                    let halo = 0.25 * (-angle * 1.8).exp() + 0.03 * (-angle * 0.25).exp();
                    let disk = disk * DISK * if self.night > 0.0 { MOON_DISK } else { 1.0 };
                    c += self.key_lux * (disk + halo) * (1.0 - 0.9 * alpha);
                    if self.night > 0.0 {
                        c += self.stars(dir) * self.night * (1.0 - alpha);
                    }
                }
            }
            c
        } else {
            self.ground
        };
        // Même brume que sur le décor : l'horizon se raccorde aux lointains.
        let path = if dir.y > 0.0 { FOG_LAYER / dir.y.max(0.004) } else { 2_500.0 };
        let haze = 1.0 - (-self.fog_density * path).exp();
        let glow = dir.dot(self.key).max(0.0).powf(GLOW_EXPONENT) * self.fog_glow;
        c = c.lerp(self.fog + self.key_lux * glow, haze);
        c
    }

    /// Étoiles (cd/m²) : une direction sur mille en porte une, peu d'entre elles brillantes.
    fn stars(&self, dir: Vec3) -> Vec3 {
        // Cases de même taille partout, projetées sur la face dominante d'un cube.
        let a = dir.abs();
        let (face, p) = if a.y >= a.x && a.y >= a.z {
            (0, Vec2::new(dir.x, dir.z) / a.y)
        } else if a.x >= a.z {
            (1 + i32::from(dir.x > 0.0), Vec2::new(dir.y, dir.z) / a.x)
        } else {
            (3 + i32::from(dir.z > 0.0), Vec2::new(dir.x, dir.y) / a.z)
        };
        let q = (p + 1.0) * 220.0;
        let cell = q.floor();
        let (x, y) = (cell.x as i32 + face * 1_000, cell.y as i32);
        let luck = hash(x, y, self.seed + 77);
        if luck > 0.006 {
            return Vec3::ZERO;
        }
        let at = Vec2::new(hash(x, y, self.seed + 78), hash(x, y, self.seed + 79)) * 0.6 + 0.2;
        let spot = (1.0 - (q - cell).distance(at) / 0.32).max(0.0);
        let bright = 0.5 + 14.0 * hash(x, y, self.seed + 80).powi(6);
        let warm = hash(x, y, self.seed + 81);
        let tint = Vec3::new(0.80, 0.90, 1.0).lerp(Vec3::new(1.0, 0.88, 0.72), warm * warm);
        // L'air épais de l'horizon les éteint.
        tint * bright * spot * (dir.y * 5.0).min(1.0)
    }

    /// Couleur et opacité des nuages : cumulus éclairés par le soleil sous un voile de
    /// cirrus étirés.
    fn cloud(&self, dir: Vec3) -> (Vec3, f32) {
        let fade = (dir.y * 9.0).min(1.0);
        let flat = Vec2::new(dir.x, dir.z);
        // Cirrus : filaments étirés par le vent, minces et blancs.
        let q = flat / (dir.y + 0.16);
        let curl = fbm(q * 0.8, self.seed + 40) - 0.5;
        let streak = fbm(
            Vec2::new(q.x * 0.9 + q.y * 0.5 + curl, (q.y * 0.9 - q.x * 0.5) * 4.5 + 2.0 * curl),
            self.seed + 47,
        );
        let veil = ((streak - 0.47) * 2.6).clamp(0.0, 1.0) * 0.38 * fade;
        let high = self.cloud_light * 1.05;

        let p = flat / (dir.y + 0.06) * 1.1;
        let warp = Vec2::new(
            fbm_of(p * 1.7, self.seed + 21, 3) - 0.5,
            fbm_of(p * 1.7, self.seed + 27, 3) - 0.5,
        );
        let threshold = 1.0 - self.cloud_cover;
        let body = |p: Vec2| (fbm_of(p, self.seed, 4) - threshold) * 3.6;
        // Bourgeonnements : le bord est rongé, le cœur reste plein.
        let puff = fbm(p * 5.5 + warp * 2.0, self.seed + 5) - 0.5;
        let at = p + warp * 0.22;
        let here = (body(at) + 1.3 * puff).clamp(0.0, 1.0);
        if here <= 0.0 {
            return (high, veil);
        }
        // Épaisseur traversée vers le soleil : flancs clairs, dessous gris.
        let step = Vec2::new(self.key.x, self.key.z).normalize_or_zero() * 0.07;
        let toward: f32 =
            (1..=3).map(|k| (body(at + step * k as f32) + 0.6 * puff).clamp(0.0, 1.0)).sum();
        let through = (-0.75 * toward - 0.55 * here).exp();
        // Contre-jour : le bord des nuages s'illumine vers le soleil.
        let rim = dir.dot(self.key).max(0.0).powi(12) * (1.0 - here) * 0.5;
        let lit = self.cloud_shade.lerp(self.cloud_light, (1.7 * through).min(1.0))
            + self.key_lux * rim * 0.3;
        let low = (here * here * (3.0 - 2.0 * here) * 1.25).min(0.95) * fade;
        let alpha = low + veil * (1.0 - low);
        ((lit * low + high * veil * (1.0 - low)) / alpha.max(1e-4), alpha)
    }
}

/// Lumière que se renvoie l'atmosphère selon la hauteur du soleil (degrés). Elle tient jusqu'au
/// coucher, puis perd un facteur dix tous les deux ou trois degrés. C'est elle qui garde le haut du
/// ciel bleu au crépuscule : sans elle, l'ozone le fait virer au mauve.
fn bounced(height: f32) -> f32 {
    const AT: [(f32, f32); 7] = [
        (10.0, 0.0),
        (5.0, 0.0),
        (0.0, -0.12),
        (-3.0, -0.65),
        (-6.0, -1.9),
        (-12.0, -4.8),
        (-18.0, -8.0),
    ];
    let Some(k) = AT.iter().position(|p| height >= p.0) else { return 0.0 };
    if k == 0 {
        return 1.0;
    }
    let (high, low) = (AT[k - 1], AT[k]);
    let t = (height - low.0) / (high.0 - low.0);
    10f32.powf(low.1 + (high.1 - low.1) * t)
}

/// Transition douce de 0 en `from` à 1 en `to`, dans un sens ou dans l'autre.
fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Six faces carrées, dans l'ordre des couches d'une cubemap.
struct Cube {
    size: u32,
    texels: Vec<Vec3>,
}

/// Direction monde d'un texel. Bevy inverse Z à l'échantillonnage.
fn texel_dir(size: u32, face: u32, x: u32, y: u32) -> Vec3 {
    let u = 2.0 * (x as f32 + 0.5) / size as f32 - 1.0;
    let v = 2.0 * (y as f32 + 0.5) / size as f32 - 1.0;
    let d = match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    };
    Vec3::new(d.x, d.y, -d.z).normalize()
}

fn dirs(size: u32) -> impl IndexedParallelIterator<Item = Vec3> {
    (0..6 * size * size).into_par_iter().map(move |i| {
        let (face, rest) = (i / (size * size), i % (size * size));
        texel_dir(size, face, rest % size, rest / size)
    })
}

fn render(size: u32, f: impl Fn(Vec3) -> Vec3 + Sync + Send) -> Cube {
    Cube { size, texels: dirs(size).map(f).collect() }
}

/// Moyenne pondérée autour de `n` ; `lobe` reçoit le cosinus de l'écart.
fn blur(source: &Cube, n: Vec3, lobe: impl Fn(f32) -> f32) -> Vec3 {
    let (mut sum, mut total) = (Vec3::ZERO, 0.0);
    let size = source.size;
    for (i, c) in source.texels.iter().enumerate() {
        let i = i as u32;
        let (face, rest) = (i / (size * size), i % (size * size));
        let d = texel_dir(size, face, rest % size, rest / size);
        let cos = d.dot(n);
        if cos > 0.0 {
            // Angle solide du texel, plus petit dans les coins des faces.
            let w = lobe(cos) * d.abs().max_element().powi(3);
            sum += *c * w;
            total += w;
        }
    }
    sum / total.max(1e-9)
}

fn cubemap(levels: &[Cube]) -> Image {
    let size = levels[0].size;
    let mut data = Vec::new();
    for face in 0..6 {
        for level in levels {
            let n = (level.size * level.size) as usize;
            for c in &level.texels[face * n..(face + 1) * n] {
                for v in [c.x, c.y, c.z, 1.0] {
                    data.extend(f16::from_f32(v.min(65_000.0)).to_le_bytes());
                }
            }
        }
    }
    let mut image = Image::new_uninit(
        Extent3d { width: size, height: size, depth_or_array_layers: 6 },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = levels.len() as u32;
    image.data = Some(data);
    image.sampler = ImageSampler::linear();
    image.texture_view_descriptor =
        Some(TextureViewDescriptor { dimension: Some(TextureViewDimension::Cube), ..default() });
    image
}

fn hash(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ seed.wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

fn noise(p: Vec2, seed: u32) -> f32 {
    let cell = p.floor();
    let f = p - cell;
    let f = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let (x, y) = (cell.x as i32, cell.y as i32);
    let at = |dx, dy| hash(x + dx, y + dy, seed);
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * f.x;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * f.x;
    top + (bottom - top) * f.y
}

/// Bruit fractal entre 0 et 1.
fn fbm(p: Vec2, seed: u32) -> f32 {
    fbm_of(p, seed, 5)
}

fn fbm_of(p: Vec2, seed: u32, octaves: u32) -> f32 {
    let (mut p, mut amplitude, mut sum, mut total) = (p, 0.5, 0.0, 0.0);
    for octave in 0..octaves {
        sum += amplitude * noise(p, seed.wrapping_add(octave * 131));
        total += amplitude;
        amplitude *= 0.5;
        p = Vec2::new(p.x * 1.62 - p.y * 1.18, p.x * 1.18 + p.y * 1.62);
    }
    sum / total
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: LatLon = LatLon::new(45.78, 3.08);

    #[test]
    fn light_fades_smoothly_from_day_to_night() {
        let at = |minute| {
            let sun = SunPreset::Clock { day: 171, minute };
            bake(&BiomeSettings { sun, ..default() }, HOME, 3, Quality::Low)
        };
        // De 20 h à minuit un soir de juin, par quarts d'heure.
        let evening: Vec<_> = (80..96).map(|q| at(q * 15)).collect();
        for pair in evening.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            assert!(b.ev100 < a.ev100 + 0.25 && b.ev100 > a.ev100 - 2.2, "{} {}", a.ev100, b.ev100);
            assert!(b.night >= a.night && b.sun_dir.y > 0.0);
            for v in [b.fog_color.red, b.fog_color.green, b.fog_color.blue] {
                assert!((0.001..6.0).contains(&v), "brume {:?}", b.fog_color);
            }
        }
        let (first, last) = (&evening[0], &evening[15]);
        assert!(first.night == 0.0 && first.ev100 > 11.0, "{}", first.ev100);
        assert!(last.night == 1.0 && (2.5..5.5).contains(&last.ev100), "{}", last.ev100);
        // La lune éclaire, froide, sans éblouir ni relever l'exposition à l'ombre.
        assert!(last.sun_lux > 3.0 && last.sun_color.blue > last.sun_color.red);
        assert!(last.glare == 0.0 && last.sun_share == 0.0);
        // À midi, l'heure réelle vaut l'ambiance toute faite.
        let noon = bake(&BiomeSettings { sun: SunPreset::Noon, ..default() }, HOME, 3, Quality::Low);
        assert!((at(13 * 60 + 50).ev100 - noon.ev100).abs() < 0.4);
    }

    #[test]
    fn every_preset_gives_sane_light() {
        for sun in SunPreset::ALL {
            for fog in [0.0, 1.0] {
                let sky = bake(&BiomeSettings { sun, fog, ..default() }, HOME, 3, Quality::Low);
                assert!((9.0..16.5).contains(&sky.ev100), "{sun:?} : EV {}", sky.ev100);
                assert!(sky.sun_dir.is_normalized());
                let f = sky.fog_color;
                for v in [f.red, f.green, f.blue] {
                    assert!((0.05..6.0).contains(&v), "{sun:?} brouillard {f:?}");
                }
            }
        }
        let lux = |sun| bake(&BiomeSettings { sun, ..default() }, HOME, 3, Quality::Low);
        let (noon, golden) = (lux(SunPreset::Noon), lux(SunPreset::GoldenHour));
        assert!(noon.sun_lux > golden.sun_lux);
        assert!(golden.sun_color.blue < 0.6 * golden.sun_color.red);
    }

    #[test]
    fn distant_summits_are_blue_when_clear_and_gone_in_fog() {
        let summit = Vec3::new(30_000.0, 2_400.0, -25_000.0);
        let through = |fog| {
            let biome = BiomeSettings { sun: SunPreset::Noon, fog, ..default() };
            bake(&biome, HOME, 1, Quality::Low).air.haze(Vec3::ZERO, summit)
        };
        for fog in [0.0, 0.2] {
            let (seen, added) = through(fog);
            assert!(seen.x > 0.4 && seen.z < seen.x, "brume {fog} : {seen}");
            assert!(added.z > added.x);
        }
        assert!(through(0.9).0.max_element() < 0.02);
    }
}
