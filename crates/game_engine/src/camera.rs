//! Caméras de jeu.

use crate::Quality;
use crate::settings::Settings;
use crate::stage::{Stage, Tick};
use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::camera::Hdr;
use bevy::core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::light::{FogVolume, ShadowFilteringMethod, VolumetricFog};
use bevy::pbr::{
    ContactShadows, ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel,
};
use bevy::post_process::bloom::Bloom;
use bevy::prelude::*;
use bevy::render::camera::{MipBias, TemporalJitter};
use bevy::render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CameraKind {
    /// Poursuite dynamique.
    Chase,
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
        }
    }

    pub fn kind(&self) -> CameraKind {
        self.kind
    }

    pub fn transform(&self) -> Transform {
        self.transform
    }

    /// Reprend la voiture sans balayage, après une caméra libre.
    pub fn recenter(&mut self) {
        self.snap = true;
    }

    pub fn next_kind(&mut self) {
        self.kind = match self.kind {
            CameraKind::Chase => CameraKind::Hood,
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

        let target_fov: f32 = match self.kind {
            CameraKind::Chase => 46.0 + 14.0 * (speed / 50.0).min(1.0),
            CameraKind::Hood | CameraKind::Bumper => 54.0 + 8.0 * (speed / 50.0).min(1.0),
            CameraKind::Aerial => 45.0,
        };
        self.fov += (target_fov.to_radians() - self.fov) * blend(4.0);

        self.transform = match self.kind {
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
                // Entre l'axe de la voiture et sa trajectoire : la glisse reste lisible.
                let heading = if speed > 3.0 && car.forward_speed() > 0.0 && self.aim.is_none() {
                    fwd.lerp(car.vel / speed, 0.45)
                } else {
                    fwd
                };
                let flat = Vec3::new(heading.x, 0.0, heading.z).normalize_or(Vec3::NEG_Z);
                let current = self.transform.forward();
                let current = Vec3::new(current.x, 0.0, current.z).normalize_or(flat);
                let dir = current.lerp(flat, blend(5.5)).normalize_or(flat);
                let back = 6.1 + 0.022 * speed;
                let slope = fwd.y.clamp(-0.4, 0.4);
                let mut eye = pos - dir * back + Vec3::Y * (1.70 - 0.75 * slope * back);
                let lag = blend(12.0);
                eye.y = self.transform.translation.y + (eye.y - self.transform.translation.y) * lag;
                // Marge au-dessus du sol sur tout le trajet caméra-voiture.
                for k in 0..4 {
                    let p = eye.lerp(pos, k as f32 * 0.2);
                    let ground = stage.world.ground(p.x, p.z).height + 0.55;
                    eye.y += (ground - p.y).max(0.0);
                }
                Transform::from_translation(eye)
                    .looking_at(pos + Vec3::Y * 0.55 + dir * 2.0, Vec3::Y)
            }
        };
    }
}

fn spawn(mut commands: Commands, quality: Res<Quality>, settings: Res<Settings>) {
    let mut camera = commands.spawn((
        GameCamera,
        Camera3d::default(),
        Hdr,
        Projection::Perspective(PerspectiveProjection { near: 0.08, far: 150_000.0, ..default() }),
    ));
    dress(&mut camera, *quality, &settings);
    commands.spawn((
        Veil,
        FogVolume { density_factor: 0.006, ..default() },
        Transform::from_scale(vec3(160.0, 40.0, 160.0)),
    ));
}

/// Effets d'image de chaque niveau de qualité.
pub fn dress(camera: &mut EntityCommands, quality: Quality, settings: &Settings) {
    if settings.aces {
        camera.insert((Tonemapping::AcesFitted, ColorGrading::default()));
    } else {
        // AgX seul rend les teintes ternes : un peu de contraste et de saturation.
        let grading = ColorGrading::with_identical_sections(
            ColorGradingGlobal { post_saturation: 1.08, ..default() },
            ColorGradingSection { contrast: 1.08, ..default() },
        );
        camera.insert((Tonemapping::AgX, grading));
    }
    // Le SSAO et l'anticrénelage temporel excluent le MSAA.
    camera.insert(Msaa::Off);
    // Retirés puis remis selon le niveau : sans TAA, la gigue ferait trembler l'image.
    camera.remove::<(TemporalAntiAliasing, TemporalJitter, MipBias, ScreenSpaceAmbientOcclusion)>();
    camera.remove::<(ContactShadows, VolumetricFog, Bloom)>();
    camera.remove::<(DepthPrepass, NormalPrepass, MotionVectorPrepass)>();
    if quality == Quality::Low {
        camera.insert(ShadowFilteringMethod::Hardware2x2);
        return;
    }
    let bloom = Bloom { intensity: 0.08, ..Bloom::NATURAL };
    camera.insert((bloom, ShadowFilteringMethod::default(), TemporalAntiAliasing::default()));
    let high = quality == Quality::High;
    if settings.occlusion {
        let quality_level = if high {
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
        camera.insert(VolumetricFog { step_count: 48, ambient_intensity: 0.05, ..default() });
    }
}

fn veil(
    camera: Single<&Transform, (With<GameCamera>, Without<Veil>)>,
    mut veil: Single<&mut Transform, With<Veil>>,
) {
    veil.translation = camera.translation + Vec3::Y * 8.0;
}

fn follow(
    time: Res<Time>,
    stage: Res<Stage>,
    photo: Res<crate::menu::Photo>,
    mut rig: ResMut<CameraRig>,
    camera: Single<(&mut Transform, &mut Projection), With<GameCamera>>,
) {
    // Le mode photo tient la caméra.
    if photo.active {
        return;
    }
    rig.update(time.delta_secs(), &stage);
    let (mut transform, mut projection) = camera.into_inner();
    *transform = rig.transform;
    if let Projection::Perspective(p) = projection.as_mut() {
        p.fov = rig.fov;
    }
}
