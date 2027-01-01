//! Adaptation de l'exposition : sous une voûte d'arbres, à l'ombre d'une montagne ou d'un nuage,
//! l'image s'éclaircit comme le ferait l'œil ou une caméra, puis revient à la normale en plein
//! soleil ; face à lui, elle se ferme un peu.

use crate::camera::GameCamera;
use crate::clouds::CloudMask;
use crate::scene::Sun;
use crate::settings::Settings;
use crate::stage::{Frozen, Stage, Tick};
use crate::umbra;
use bevy::prelude::*;
use bevy::render::view::ColorGrading;
use std::sync::Arc;
use track_core::SunPreset;
use world_gen::World;

/// Exposition en plein jour (diaphragmes), et ce que gagne une forêt fermée.
pub const OPEN: f32 = 0.38;
pub const OPEN_AGX: f32 = 0.30;
const DEEP: f32 = 1.25;
/// Balance des blancs en plein jour (ACES, AgX), et ce qu'y ajoute un soleil rasant.
pub const WARM: [f32; 2] = [0.015, 0.018];
const DUSK: f32 = 0.022;
/// Équilibre vert-magenta qui va avec.
pub const TINT: f32 = -0.005;
/// Maille de la carte et rayon regardé autour de la voiture (m).
const CELL: f32 = 12.0;
const REACH: f32 = 26.0;
/// Temps d'adaptation (s).
const PACE: f32 = 1.4;

/// Part de la lumière perdue que l'adaptation rattrape : au-delà, l'ombre ne se sent plus.
const REGAIN: f32 = 0.6;
/// Ce que perd l'image face au soleil (diaphragmes).
const DAZZLE: f32 = 0.35;

/// Soleil du monde courant.
#[derive(Resource)]
pub struct Daylight {
    /// Direction vers le soleil, ou vers la lune la nuit.
    pub way: Vec3,
    /// Éclairement du soleil sur un sol plat, rapporté à celui du ciel.
    pub share: f32,
    /// Teinte du soleil, et force de son éblouissement : nulle par temps couvert.
    pub tint: Vec3,
    pub glare: f32,
    /// Densité de la brume où se dessinent les rayons de soleil.
    pub mist: f32,
    /// 0 le jour, 1 la nuit noire.
    pub night: f32,
    /// Le relief projette son ombre à l'image.
    pub relief: bool,
}

/// Diaphragmes rendus quand il ne reste que la part `lit` du soleil.
fn regain(share: f32, lit: f32) -> f32 {
    REGAIN * ((1.0 + share) / (1.0 + share * lit)).log2()
}

/// Ombre des arbres sur la voiture, adoucie dans le temps : 0 en plein ciel, 1 en forêt fermée.
#[derive(Resource, Default)]
pub struct Shade(pub f32);

/// Part du ciel fermée par les houppiers, par maille.
#[derive(Default)]
struct Canopy {
    world: usize,
    min: Vec2,
    size: UVec2,
    cover: Vec<f32>,
}

impl Canopy {
    fn new(world: &World) -> Self {
        let line = || world.line.samples.iter().map(|s| vec2(s.pos[0], s.pos[2]));
        let min = line().fold(Vec2::MAX, Vec2::min) - 2.0 * REACH;
        let max = line().fold(Vec2::MIN, Vec2::max) + 2.0 * REACH;
        let size = ((max - min) / CELL).ceil().max(Vec2::ONE).as_uvec2() + 1;
        let mut cover = vec![0.0f32; (size.x * size.y) as usize];
        let reach = (REACH / CELL).ceil() as i32;
        for batch in &world.batches {
            let model = &world.archetypes[batch.archetype];
            let points = || {
                let parts = model.lods.last().into_iter().flat_map(|l| &l.parts);
                parts.flat_map(|(_, mesh)| &mesh.positions)
            };
            let height = points().map(|p| p[1]).fold(0.0, f32::max);
            let wide = points().map(|p| p[0].hypot(p[2])).fold(0.0, f32::max);
            // Les rameaux dépassent ; la masse du houppier tient dans les deux tiers.
            let crown = 0.66 * wide;
            if height < 6.0 || !model.lods.iter().flat_map(|l| &l.parts).any(|p| p.0.is_foliage()) {
                continue;
            }
            for i in &batch.instances {
                let p = (vec2(i.pos[0], i.pos[2]) - min) / CELL;
                let share = (crown * i.scale / REACH).powi(2) * (height * i.scale / 16.0).min(1.5);
                let at = p.round().as_ivec2();
                for y in -reach..=reach {
                    for x in -reach..=reach {
                        let c = at + ivec2(x, y);
                        let inside = c.cmpge(IVec2::ZERO).all() && c.cmplt(size.as_ivec2()).all();
                        if inside && c.as_vec2().distance(p) * CELL < REACH {
                            cover[(c.y as u32 * size.x + c.x as u32) as usize] += share;
                        }
                    }
                }
            }
        }
        Self { world: 0, min, size, cover }
    }

    /// 0 en plein ciel, 1 sous une voûte fermée.
    fn at(&self, p: Vec2) -> f32 {
        let q = ((p - self.min) / CELL).clamp(Vec2::ZERO, self.size.as_vec2() - 1.0);
        let (i, f) = (q.floor(), q.fract());
        let read = |d: Vec2| {
            let c = (i + d).min(self.size.as_vec2() - 1.0).as_uvec2();
            self.cover[(c.y * self.size.x + c.x) as usize]
        };
        let top = read(Vec2::ZERO).lerp(read(Vec2::X), f.x);
        let sum = top.lerp(read(Vec2::Y).lerp(read(Vec2::ONE), f.x), f.y);
        ((sum - 0.25) / 0.75).clamp(0.0, 1.0)
    }
}

/// Ombre portée : couvert rencontré en remontant vers le soleil, à hauteur de houppier.
fn sheltered(canopy: &Canopy, p: Vec2, sun: Vec3) -> f32 {
    let flat = vec2(sun.x, sun.z);
    let way = flat.normalize_or_zero() / (sun.y / flat.length().max(1e-3)).max(0.2);
    let along = [4.0, 8.0, 13.0].map(|h| canopy.at(p + way * h));
    (1.6 * along.iter().sum::<f32>() / 3.0).min(1.0)
}

fn adapt(
    time: Res<Time>,
    frozen: Res<Frozen>,
    settings: Res<Settings>,
    stage: Option<Res<Stage>>,
    mut canopy: Local<Canopy>,
    mut shade: ResMut<Shade>,
    // Diaphragmes rattrapés à l'ombre, puis éblouissement.
    mut eye: Local<Vec2>,
    camera: Single<(&mut ColorGrading, &Transform), With<GameCamera>>,
    intro: Res<crate::intro::Intro>,
    (daylight, clouds, sun): (
        Option<Res<Daylight>>,
        Option<Res<CloudMask>>,
        Single<&Transform, With<Sun>>,
    ),
) {
    let Some(stage) = stage else { return };
    let (mut grading, view) = camera.into_inner();
    let world = Arc::as_ptr(&stage.world) as usize;
    let fresh = canopy.world != world;
    if fresh {
        *canopy = Canopy { world, ..Canopy::new(&stage.world) };
    }
    // En survol, c'est le lieu filmé qui compte, à découvert ; pas la voiture au départ.
    let aloft = intro.is_aloft();
    let p = if aloft { view.translation } else { stage.car.visual_pos() };
    let base = if settings.aces { OPEN } else { OPEN_AGX };
    let step = if fresh || frozen.0 { 1.0 } else { 1.0 - (-time.delta_secs() / PACE).exp() };
    let at = vec2(p.x, p.z);
    let mut cover = canopy.at(at);
    if let Some(day) = daylight.as_deref().filter(|_| stage.sun != SunPreset::Overcast) {
        cover = cover.max(0.8 * (1.0 - day.night) * sheltered(&canopy, at, day.way));
    }
    if aloft {
        cover = 0.0;
    }
    shade.0 += (cover - shade.0) * step;
    let mut goal = Vec2::ZERO;
    let warm = WARM[usize::from(!settings.aces)];
    let mut dusk = 0.0;
    let mut night = 0.0;
    if let Some(day) = daylight {
        night = day.night;
        // Comme un appareil réglé sur la lumière du jour : le soir reste doré.
        if day.glare > 0.0 {
            // Soleil couché, il ne reste que le ciel, bleu : plus rien de chaud à garder.
            dusk = DUSK * ((0.42 - day.way.y) / 0.2).clamp(0.0, 1.0) * day.glare;
        }
        let roof = p + Vec3::Y;
        let veiled = clouds.map_or(1.0, |c| c.at(&sun, roof));
        let behind = day.relief
            && settings.shadows
            && umbra::hidden(&stage.world.terrain.grid, roof, day.way, umbra::HILLS);
        let lit = if behind { 0.0 } else { veiled };
        // La voûte a déjà fait sa part : les deux ombres ne s'ajoutent pas.
        let open = 1.0 - shade.0;
        let facing = ((view.forward().dot(day.way) - 0.75) / 0.25).clamp(0.0, 1.0);
        let strength = (day.share / 0.8).min(1.0);
        goal =
            vec2(open * regain(day.share, lit), open * lit * strength * DAZZLE * facing * facing);
    }
    *eye = eye.lerp(goal, step);
    // De nuit, ce sont les phares qui éclairent la route : la voûte n'y change rien.
    let deep = DEEP * shade.0 * (1.0 - night);
    let next = base + settings.brightness + deep + eye.x - eye.y;
    if (next - grading.global.exposure).abs() > 1e-4 {
        grading.global.exposure = next;
    }
    if grading.global.temperature != warm + dusk {
        grading.global.temperature = warm + dusk;
        // Le long de la courbe de la lumière du jour, sinon le soir vire au rose.
        grading.global.tint = TINT - dusk;
    }
}

pub struct ExposurePlugin;

impl Plugin for ExposurePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Shade>().add_systems(Update, adapt.after(Tick::Show));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shade_gives_back_only_part_of_the_lost_light() {
        for share in [0.2, 0.9, 5.0] {
            assert_eq!(regain(share, 1.0), 0.0);
            let lost = (1.0f32 + share).log2();
            let back = regain(share, 0.0);
            assert!(back > 0.4 * lost && back < 0.8 * lost, "{back} pour {lost}");
            assert!(regain(share, 0.3) < back);
        }
    }

    #[test]
    fn forest_is_darker_than_open_country() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let canopy = Canopy::new(&world);
        let along = world.line.samples.iter().map(|s| canopy.at(vec2(s.pos[0], s.pos[2])));
        let (low, high) = along.fold((1.0f32, 0.0f32), |(a, b), v| (a.min(v), b.max(v)));
        assert!(low < 0.1 && high > 0.4, "voûte de {low} à {high}");
    }
}
