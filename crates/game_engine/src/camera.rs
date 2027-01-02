//! Caméras de jeu.

use crate::Quality;
use crate::clouds::CloudMask;
use crate::exposure::Daylight;
use crate::film::Film;
use crate::scene::Sun;
use crate::settings::Settings;
use crate::stage::{Stage, Tick};
use bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening;
use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::camera::Hdr;
use bevy::core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::{FogVolume, ShadowFilteringMethod, VolumetricFog};
use bevy::pbr::{
    ContactShadows, ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel,
};
use bevy::post_process::bloom::Bloom;
use bevy::post_process::motion_blur::MotionBlur;
use bevy::prelude::*;
use bevy::render::camera::{MipBias, TemporalJitter};
use bevy::render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection};
use track_core::SurfaceType;

/// Renforcement du piqué après le TAA (0 à 1) ; au-delà de 0,5, les feuillages grésillent.
const SHARPEN: f32 = 0.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CameraKind {
    /// Poursuite dynamique.
    Chase,
    /// Yeux du pilote, dans l'habitacle.
    Cockpit,
    /// Au-dessus du capot.
    Hood,
    /// Pare-chocs avant.
    Bumper,
    /// Vue haute, pour inspecter le décor.
    Aerial,
}

/// État de la caméra, indépendant de l'entité Bevy pour pouvoir être simulé hors rendu.
#[derive(Resource)]
pub struct CameraRig {
    kind: CameraKind,
    transform: Transform,
    fov: f32,
    /// Prochain pas sans amorti : premier affichage ou téléportation.
    snap: bool,
    last_car: Vec3,
    /// Azimut de visée imposé, au lieu de l'axe de la voiture.
    pub aim: Option<f32>,
    /// Regard demandé au stick droit : gauche-droite et bas-haut, de −1 à 1.
    pub look: Vec2,
    /// Le même, amorti.
    gaze: Vec2,
    /// Décentrage (m) et roulis (rad) du moment, ajoutés à la vue sans toucher à son amorti.
    lean: Vec2,
    /// Amplitude et horloge des secousses.
    shake: f32,
    clock: f32,
}

#[derive(Component)]
pub struct GameCamera;

/// Volume de brume qui accompagne la caméra.
#[derive(Component)]
struct Veil;

pub struct CameraPlugin {
    pub kind: CameraKind,
}

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(CameraRig::new(self.kind))
            .add_systems(Startup, spawn)
            .add_systems(Update, (follow, veil).chain().in_set(Tick::Show));
    }
}

impl CameraKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chase => "Poursuite",
            Self::Cockpit => "Pilote",
            Self::Hood => "Capot",
            Self::Bumper => "Pare-chocs",
            Self::Aerial => "Aérienne",
        }
    }
}

impl CameraRig {
    pub fn new(kind: CameraKind) -> Self {
        Self {
            kind,
            transform: Transform::IDENTITY,
            fov: 1.0,
            snap: true,
            last_car: Vec3::ZERO,
            aim: None,
            look: Vec2::ZERO,
            gaze: Vec2::ZERO,
            lean: Vec2::ZERO,
            shake: 0.0,
            clock: 0.0,
        }
    }

    pub fn kind(&self) -> CameraKind {
        self.kind
    }

    pub fn transform(&self) -> Transform {
        self.transform
    }

    pub fn fov(&self) -> f32 {
        self.fov
    }

    /// Reprend la voiture sans balayage, après une caméra libre.
    pub fn recenter(&mut self) {
        self.snap = true;
    }

    pub fn next_kind(&mut self) {
        self.kind = match self.kind {
            CameraKind::Chase => CameraKind::Cockpit,
            CameraKind::Cockpit => CameraKind::Hood,
            CameraKind::Hood => CameraKind::Bumper,
            CameraKind::Bumper => CameraKind::Aerial,
            CameraKind::Aerial => CameraKind::Chase,
        };
        self.snap = true;
    }

    /// Vue embarquée : la carrosserie masquerait l'image.
    pub fn is_onboard(&self) -> bool {
        self.kind == CameraKind::Bumper
    }

    pub fn update(&mut self, dt: f32, stage: &Stage) {
        let car = &stage.car;
        let pos = car.visual_pos();
        // Une téléportation (replacement, nouveau monde) ne doit pas être balayée.
        let snap = std::mem::take(&mut self.snap) || pos.distance(self.last_car) > 15.0;
        self.last_car = pos;
        let blend = |rate: f32| if snap { 1.0 } else { 1.0 - (-rate * dt).exp() };
        let speed = car.vel.length();
        let up = car.rot * Vec3::Y;
        let fwd = match self.aim {
            Some(a) => Vec3::new(a.sin(), 0.0, -a.cos()),
            None => car.forward(),
        };

        // La turbine qui charge élargit un peu le champ.
        let rush = 3.0 * car.turbo() * (speed / 30.0).min(1.0);
        // Accélération latérale et angle de dérive : décale la caméra pour montrer le profil 3/4.
        let lateral = (car.ang_vel.y * car.forward_speed()).clamp(-14.0, 14.0);
        let drift = if speed > 4.0 { (car.vel.dot(car.rot * Vec3::X) / speed).clamp(-1.0, 1.0) } else { 0.0 };
        let lean = vec2(
            (-0.085 * lateral - 0.55 * drift).clamp(-1.05, 1.05),
            (0.0032 * lateral).clamp(-2.5f32.to_radians(), 2.5f32.to_radians()),
        );
        self.lean = self.lean.lerp(lean, blend(4.2));
        let rough = car.wheels.iter().filter(|w| w.grounded).map(|w| match w.surface {
            SurfaceType::Asphalt => 0.28,
            SurfaceType::Grass => 0.85,
            SurfaceType::Gravel | SurfaceType::Dirt => 1.15,
        });
        let slip_jolt = (car.wheels.iter().map(|w| w.slip_speed).sum::<f32>() * 0.0003).min(0.008);
        // Le regard suit le stick et revient de lui-même dans l'axe.
        self.gaze = self.gaze.lerp(self.look.clamp_length_max(1.0), blend(7.0));
        self.shake = 0.015 * rough.sum::<f32>() / 4.0 * (speed / 35.0).min(1.0) + slip_jolt;
        self.clock = (self.clock + dt) % 1000.0;

        let target_fov: f32 = rush
            + match self.kind {
                CameraKind::Chase => 56.0 + 16.0 * (speed / 48.0).min(1.0),
                CameraKind::Hood | CameraKind::Bumper => 58.0 + 10.0 * (speed / 48.0).min(1.0),
                CameraKind::Cockpit => 68.0 + 6.0 * (speed / 48.0).min(1.0),
                CameraKind::Aerial => 45.0,
            };
        self.fov += (target_fov.to_radians() - self.fov) * blend(4.5);

        self.transform = match self.kind {
            CameraKind::Cockpit => {
                // La tête encaisse les efforts et le regard cherche la corde.
                let sway = vec3(-0.0022 * lateral, 0.0, 0.0);
                let apex = Quat::from_rotation_y(-0.22 * car.steer_angle);
                Transform::from_translation(pos + car.rot * (crate::cockpit::EYE + sway))
                    .looking_to(car.rot * apex * vec3(0.0, -0.10, -1.0), up)
            }
            CameraKind::Hood => Transform::from_translation(pos + car.rot * vec3(0.0, 0.60, -0.45))
                .looking_to(fwd - 0.05 * up, up),
            CameraKind::Bumper => {
                Transform::from_translation(pos + car.rot * vec3(0.0, 0.02, -2.05))
                    .looking_to(fwd + 0.02 * up, up)
            }
            CameraKind::Aerial => {
                let flat = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::NEG_Z);
                let eye = pos - flat * 55.0 + Vec3::Y * 38.0;
                let eye = self.transform.translation.lerp(eye, blend(3.0));
                Transform::from_translation(eye).looking_at(pos + flat * 25.0, Vec3::Y)
            }
            CameraKind::Chase => {
                // Entre l'axe de la voiture et sa trajectoire : le profil 3/4 en glisse ressort.
                let heading = if speed > 3.0 && car.forward_speed() > 0.0 && self.aim.is_none() {
                    fwd.lerp(car.vel / speed, 0.55)
                } else {
                    fwd
                };
                let flat = Vec3::new(heading.x, 0.0, heading.z).normalize_or(Vec3::NEG_Z);
                let current = self.transform.forward();
                let current = Vec3::new(current.x, 0.0, current.z).normalize_or(flat);
                let dir = current.lerp(flat, blend(5.0)).normalize_or(flat);
                let back = 5.35 + 0.026 * speed;
                let slope = fwd.y.clamp(-0.4, 0.4);
                let mut eye = pos - dir * back + Vec3::Y * (1.52 - 0.75 * slope * back);
                let lag = blend(11.0);
                eye.y = self.transform.translation.y + (eye.y - self.transform.translation.y) * lag;
                // Marge au-dessus du sol sur tout le trajet caméra-voiture.
                for k in 0..4 {
                    let p = eye.lerp(pos, k as f32 * 0.2);
                    let ground = stage.world.ground(p.x, p.z).height + 0.55;
                    eye.y += (ground - p.y).max(0.0);
                }
                Transform::from_translation(eye)
                    .looking_at(pos + Vec3::Y * 0.58 + dir * 2.4, Vec3::Y)
            }
        };
    }
}

impl CameraRig {
    /// La vue à afficher : le regard du pilote et, en poursuite, un décentrage vers
    /// l'intérieur du virage, du roulis et des secousses.
    pub fn view(&self, stage: &Stage) -> Transform {
        let mut view = self.transform;
        let t = self.clock * std::f32::consts::TAU;
        let jolt = vec2(
            (t * 13.0).sin() + 0.6 * (t * 23.0).sin(),
            (t * 17.0).sin() + 0.6 * (t * 29.0).sin(),
        ) * (self.shake / 1.6);
        let Vec2 { x, y } = self.gaze;
        match self.kind {
            CameraKind::Chase => {
                view.translation += view.right() * (self.lean.x + jolt.x) + view.up() * jolt.y;
                view.rotate_local_z(self.lean.y);
                if self.gaze.length() > 1e-3 {
                    // Tour complet de la voiture, un peu de plongée vers le haut.
                    let center = self.last_car + Vec3::Y * 0.5;
                    let turn = Quat::from_rotation_y(-x * 3.0);
                    let arm = turn * (view.translation - center);
                    let side = Vec3::Y.cross(arm).normalize_or(Vec3::X);
                    let rise = Quat::from_axis_angle(side, (-0.75 * y).clamp(-0.75, 0.16));
                    view.translation = center + rise * arm;
                    let ground = stage.world.ground(view.translation.x, view.translation.z).height;
                    view.translation.y = view.translation.y.max(ground + 0.5);
                    view.rotation = rise * turn * view.rotation;
                }
            }
            CameraKind::Cockpit | CameraKind::Hood | CameraKind::Bumper => {
                // La tête tourne avant de se lever : l'horizon ne bascule pas.
                view.rotate_local_y(-x * if self.kind == CameraKind::Cockpit { 2.0 } else { 3.0 });
                view.rotate_local_x(0.6 * y);
                view.translation += view.up() * (0.35 * jolt.y);
            }
            CameraKind::Aerial => {}
        }
        view
    }
}

fn spawn(mut commands: Commands, quality: Res<Quality>, settings: Res<Settings>) {
    let mut camera = commands.spawn((
        GameCamera,
        crate::umbra::eye_layers(),
        Camera3d::default(),
        Hdr,
        Projection::Perspective(PerspectiveProjection { near: 0.08, far: 150_000.0, ..default() }),
    ));
    dress(&mut camera, *quality, &settings);
    commands.spawn((
        Veil,
        // L'air diffuse la lumière bien plus qu'il ne l'absorbe.
        // Densité et éclairement : voir `veil`.
        FogVolume { density_factor: 0.0, absorption: 0.05, ..default() },
        Transform::from_scale(vec3(180.0, 44.0, 180.0)),
    ));
}

/// Effets d'image de chaque niveau de qualité.
pub fn dress(camera: &mut EntityCommands, quality: Quality, settings: &Settings) {
    if settings.aces {
        // ACES : creuse subtilement les ombres par gain multiplicatif (jamais de `lift < 0`
        // ni `contrast > 1` qui écrasent la forêt dans le noir pur).
        let global = ColorGradingGlobal {
            exposure: crate::exposure::OPEN,
            temperature: crate::exposure::WARM[0],
            tint: crate::exposure::TINT,
            post_saturation: 1.04,
            ..default()
        };
        let grading = ColorGrading {
            global,
            shadows: ColorGradingSection { gamma: 1.08, gain: 0.90, ..default() },
            midtones: ColorGradingSection { gamma: 1.10, gain: 1.00, ..default() },
            highlights: ColorGradingSection { gamma: 1.08, gain: 1.04, ..default() },
        };
        camera.insert((Tonemapping::AcesFitted, grading));
    } else {
        // AgX : dynamique filmique avec noirs profonds dans les murets/châssis et sous-bois lisibles.
        let global = ColorGradingGlobal {
            exposure: crate::exposure::OPEN_AGX,
            temperature: crate::exposure::WARM[1],
            tint: crate::exposure::TINT,
            post_saturation: 1.18,
            ..default()
        };
        let grading = ColorGrading {
            global,
            shadows: ColorGradingSection { gamma: 1.00, gain: 0.93, ..default() },
            midtones: ColorGradingSection { gamma: 1.02, gain: 1.00, ..default() },
            highlights: ColorGradingSection { gamma: 1.00, gain: 1.04, ..default() },
        };
        camera.insert((Tonemapping::AgX, grading));
    }
    // Le SSAO et l'anticrénelage temporel excluent le MSAA.
    camera.insert(Msaa::Off);
    // Retirés puis remis selon le niveau : sans TAA, la gigue ferait trembler l'image.
    camera.remove::<(TemporalAntiAliasing, TemporalJitter, MipBias, ScreenSpaceAmbientOcclusion)>();
    camera.remove::<(ContactShadows, VolumetricFog, Bloom, MotionBlur, Film)>();
    camera.remove::<ContrastAdaptiveSharpening>();
    camera.remove::<(DepthPrepass, NormalPrepass, MotionVectorPrepass)>();
    if quality == Quality::Low {
        camera.insert(ShadowFilteringMethod::Hardware2x2);
        return;
    }
    let bloom = Bloom { intensity: 0.11, low_frequency_boost: 0.55, ..Bloom::NATURAL };
    // `Temporal` : ombres à pénombre variable de `shadow.rs`.
    let shadows = if quality >= Quality::High {
        ShadowFilteringMethod::Temporal
    } else {
        ShadowFilteringMethod::default()
    };
    camera.insert((bloom, shadows, TemporalAntiAliasing::default()));
    // Rend aux pierres, aux tuiles et au grain de la route le piqué que le TAA adoucit.
    camera.insert(ContrastAdaptiveSharpening { sharpening_strength: SHARPEN, ..default() });
    camera.insert(Film::subtle());
    if settings.blur {
        let samples = if quality >= Quality::High { 6 } else { 4 };
        camera.insert(MotionBlur { shutter_angle: 0.25, samples });
    }
    let high = quality >= Quality::High;
    let ultra = quality == Quality::Ultra;
    if settings.occlusion {
        let quality_level = if ultra {
            ScreenSpaceAmbientOcclusionQualityLevel::High
        } else {
            ScreenSpaceAmbientOcclusionQualityLevel::Medium
        };
        camera.insert(ScreenSpaceAmbientOcclusion { quality_level, ..default() });
        if high {
            camera.insert(ContactShadows::default());
        }
    }
    if high && settings.volumetrics {
        camera.insert(shafts(quality));
    }
}

/// Rayons de soleil dans la brume. Sans ambiance : Bevy la compte à rebours, la plus forte sur ce
/// qui touche l'objectif, et tout l'habitacle passait au gris.
pub fn shafts(quality: Quality) -> VolumetricFog {
    // Peu de pas pour contenir le coût, mais décalés d'une image à l'autre de la longueur d'un
    // pas environ : le TAA les fond au lieu de laisser voir des tranches.
    let (step_count, jitter) = if quality == Quality::Ultra { (24, 4.0) } else { (16, 6.0) };
    VolumetricFog { step_count, jitter, ambient_intensity: 0.0, ..default() }
}

fn veil(
    camera: Single<&Transform, (With<GameCamera>, Without<Veil>)>,
    veil: Single<(&mut Transform, &mut FogVolume), With<Veil>>,
    daylight: Option<Res<Daylight>>,
    clouds: Option<Res<CloudMask>>,
    sun: Single<&Transform, (With<Sun>, Without<Veil>)>,
) {
    let (mut place, mut mist) = veil.into_inner();
    place.translation = camera.translation + Vec3::Y * 8.0;
    if let Some(day) = daylight {
        mist.density_factor = day.mist;
        // Bevy n'applique pas l'ombre des nuages à la brume : elle resterait en plein soleil
        // au-dessus d'un décor assombri.
        mist.light_intensity = clouds.map_or(1.0, |c| c.at(&sun, camera.translation));
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn follow(
    mut commands: Commands,
    time: Res<Time>,
    stage: Res<Stage>,
    photo: Res<crate::menu::Photo>,
    intro: Res<crate::intro::Intro>,
    settings: Res<Settings>,
    quality: Res<Quality>,
    mut rig: ResMut<CameraRig>,
    camera: Single<(Entity, &mut Transform, &mut Projection, Option<&VolumetricFog>), With<GameCamera>>,
) {
    // Le mode photo tient la caméra.
    if photo.active {
        return;
    }
    if intro.is_blocking() {
        rig.update(0.0, &stage);
        return;
    }
    rig.update(time.delta_secs(), &stage);
    let (entity, mut transform, mut projection, has_fog) = camera.into_inner();
    *transform = rig.view(&stage);
    if let Projection::Perspective(p) = projection.as_mut() {
        p.fov = rig.fov + settings.fov.to_radians();
    }
    // Coupe le brouillard volumétrique en mode cockpit / pare-chocs (gain GPU en forêt rasante).
    let onboard = matches!(rig.kind(), CameraKind::Cockpit | CameraKind::Bumper);
    let want_fog = *quality >= Quality::High && settings.volumetrics && !onboard;
    if want_fog && has_fog.is_none() {
        commands.entity(entity).insert(shafts(*quality));
    } else if !want_fog && has_fog.is_some() {
        commands.entity(entity).remove::<VolumetricFog>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn right_stick_turns_the_view_and_releases_it() {
        let project = track_core::demo_project();
        let world = Arc::new(world_gen::generate(&project).unwrap());
        let stage = Stage::new(world, &project);
        for kind in [CameraKind::Chase, CameraKind::Cockpit, CameraKind::Hood, CameraKind::Bumper] {
            let mut rig = CameraRig::new(kind);
            let mut settle = |look: Vec2| {
                rig.look = look;
                (0..240).for_each(|_| rig.update(1.0 / 60.0, &stage));
                rig.view(&stage).rotation
            };
            let ahead = settle(Vec2::ZERO);
            let right = settle(Vec2::X);
            assert!(ahead.angle_between(right) > 1.2, "{kind:?} ne tourne pas");
            let up = settle(Vec2::Y);
            assert!(ahead.angle_between(up) > 0.3, "{kind:?} ne se lève pas");
            assert!(ahead.angle_between(settle(Vec2::ZERO)) < 0.05, "{kind:?} ne revient pas");
            // Stick à droite en vue embarquée : on regarde à droite.
            if kind != CameraKind::Chase {
                assert!((right * Vec3::NEG_Z).dot(ahead * Vec3::X) > 0.0);
            }
        }
    }
}
