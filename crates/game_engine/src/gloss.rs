//! Reflets de la voiture : une petite caméra posée au-dessus du toit filme le décor, une
//! direction par image, et la peinture comme les vitres reflètent ce qu'elle a vu. C'est aussi
//! ici que vit la matière de l'habitacle, éclairée par ce qui entre des vitres.

use crate::Quality;
use crate::camera::{CameraKind, CameraRig, GameCamera};
use crate::exposure::Shade;
use crate::shadow::ShadowReach;
use crate::stage::{Frozen, Stage, Tick};
use bevy::asset::embedded_asset;
use bevy::camera::{CameraOutputMode, Exposure, Hdr, RenderTarget, Viewport};
use bevy::core_pipeline::Skybox;
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::image::ImageSampler;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType, TextureFormat};
use bevy::shader::ShaderRef;

pub type GlossMaterial = ExtendedMaterial<StandardMaterial, Gloss>;
pub type CabinMaterial = ExtendedMaterial<StandardMaterial, Cabin>;

/// Côté d'une vue du décor (pixels).
const SIDE: u32 = 256;
/// Directions filmées et haut de chaque vue ; `gloss.wesl` suit le même ordre.
const FACES: [(Vec3, Vec3); 5] = [
    (Vec3::X, Vec3::Y),
    (Vec3::NEG_X, Vec3::Y),
    (Vec3::Z, Vec3::Y),
    (Vec3::NEG_Z, Vec3::Y),
    (Vec3::Y, Vec3::NEG_Z),
];
/// Hauteur de la caméra au-dessus du centre de la caisse, et distance sous laquelle elle ne
/// voit rien : la voiture ne se reflète pas elle-même (m).
const ABOVE: f32 = 1.1;
const BLIND: f32 = 2.3;

#[derive(Debug, Clone, Copy, Default, ShaderType, Reflect)]
pub struct GlossParams {
    /// Reflet de face, étalement (texels), force, 1 si la matière est transparente.
    pub coat: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct Gloss {
    #[uniform(100)]
    pub params: GlossParams,
    #[texture(101)]
    #[sampler(102)]
    pub around: Option<Handle<Image>>,
}

impl MaterialExtension for Gloss {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/gloss.wesl".into()
    }
}

#[derive(Debug, Clone, Copy, ShaderType, Reflect)]
pub struct CabinParams {
    pub light: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct Cabin {
    #[uniform(100)]
    pub params: CabinParams,
}

impl Default for Cabin {
    fn default() -> Self {
        Self { params: CabinParams { light: Vec4::ONE } }
    }
}

impl MaterialExtension for Cabin {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/cabin.wesl".into()
    }
}

/// Images du décor autour de la voiture.
pub struct Around(Handle<Image>);

impl Around {
    /// Vernit une matière : `face` = part reflétée de face, `soft` = flou du reflet.
    pub fn coat(&self, base: StandardMaterial, face: f32, soft: f32) -> GlossMaterial {
        let clear = base.alpha_mode == AlphaMode::Blend;
        let coat = vec4(face, soft, 1.0, if clear { 1.0 } else { 0.0 });
        let params = GlossParams { coat };
        ExtendedMaterial { base, extension: Gloss { params, around: Some(self.0.clone()) } }
    }
}

#[derive(Component)]
struct Watcher {
    face: usize,
    wait: u8,
}

/// Crée la caméra des reflets et son image, cinq vues côte à côte.
pub fn spawn(commands: &mut Commands, images: &mut Assets<Image>) -> Around {
    let format = TextureFormat::Rgba16Float;
    let mut film = Image::new_target_texture(SIDE * FACES.len() as u32, SIDE, format, None);
    film.sampler = ImageSampler::linear();
    let film = images.add(film);
    commands.spawn((
        Watcher { face: 0, wait: 0 },
        // À 256 pixels et quelques pour cent de reflet, seules les ombres voisines se devinent.
        ShadowReach(2),
        Camera3d::default(),
        Camera {
            order: -2,
            is_active: false,
            // Les autres vues de l'image restent en place.
            output_mode: CameraOutputMode::Write {
                blend_state: None,
                clear_color: ClearColorConfig::None,
            },
            ..default()
        },
        RenderTarget::Image(film.clone().into()),
        Hdr,
        Msaa::Off,
        (Tonemapping::None, DebandDither::Disabled),
        Projection::Perspective(PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            near: BLIND,
            // Le décor reflété sur la peinture se lit dans les 900 m (le Skybox reste à l'infini).
            far: 900.0,
            ..default()
        }),
    ));
    Around(film)
}

/// Tourne la caméra d'un quart à chaque image. En vue pilote elle s'efface une image sur deux
/// devant le rétroviseur.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn look_around(
    mut commands: Commands,
    stage: Res<Stage>,
    rig: Res<CameraRig>,
    quality: Res<Quality>,
    frozen: Res<Frozen>,
    intro: Res<crate::intro::Intro>,
    watcher: Option<Single<(Entity, &mut Watcher, &mut Camera, &mut Transform)>>,
    main: Single<
        (&Skybox, &EnvironmentMapLight, &Exposure, &DistanceFog),
        (With<GameCamera>, Without<Watcher>),
    >,
    dressed: Query<(), (With<GameCamera>, Changed<Skybox>)>,
) {
    let Some(watcher) = watcher else { return };
    let (entity, mut state, mut camera, mut at) = watcher.into_inner();
    if !dressed.is_empty() {
        let (sky, ambient, exposure, fog) = main.into_inner();
        commands.entity(entity).insert((sky.clone(), ambient.clone(), *exposure, fog.clone()));
    }
    // En pare-chocs (carrosserie invisible) ou pendant l'overview haute altitude, pas de capture.
    if intro.is_blocking() || rig.kind() == CameraKind::Bumper {
        camera.is_active = false;
        return;
    }
    // En High, 1 face toutes les 2 images divise par deux le coût GPU des reflets (sauf capture).
    let rest = !frozen.0 && (*quality < Quality::Ultra || rig.kind() == CameraKind::Cockpit);
    let ready = *quality != Quality::Low && state.wait == 0;
    state.wait = if ready && rest { 1 } else { 0 };
    camera.is_active = ready;
    if !ready {
        return;
    }
    state.face = (state.face + 1) % FACES.len();
    let (way, up) = FACES[state.face];
    camera.viewport = Some(Viewport {
        physical_position: uvec2(SIDE * state.face as u32, 0),
        physical_size: UVec2::splat(SIDE),
        ..default()
    });
    let eye = stage.car.visual_pos() + Vec3::Y * ABOVE;
    *at = Transform::from_translation(eye).looking_to(way, up);
}

/// En qualité basse rien n'est filmé : la peinture ne reflète plus que le ciel.
fn strengthen(quality: Res<Quality>, mut materials: ResMut<Assets<GlossMaterial>>) {
    if quality.is_changed() {
        let force = if *quality == Quality::Low { 0.0 } else { 1.0 };
        for (_, material) in materials.iter_mut() {
            material.extension.params.coat.z = force;
        }
    }
}

/// Sous les arbres, l'image s'éclaircit : l'habitacle, lui, reçoit moins de ciel.
fn dim(
    shade: Res<Shade>,
    mut shown: Local<Option<f32>>,
    mut materials: ResMut<Assets<CabinMaterial>>,
) {
    if shown.is_some_and(|s| (s - shade.0).abs() < 0.02) {
        return;
    }
    *shown = Some(shade.0);
    let light = 1.0 - 0.45 * shade.0;
    for (_, material) in materials.iter_mut() {
        material.extension.params.light.x = light;
    }
}

pub struct GlossPlugin;

impl Plugin for GlossPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "gloss.wesl");
        embedded_asset!(app, "cabin.wesl");
        app.add_plugins((
            MaterialPlugin::<GlossMaterial>::default(),
            MaterialPlugin::<CabinMaterial>::default(),
        ))
        .add_systems(Update, (look_around.in_set(Tick::Show), strengthen))
        .add_systems(Update, dim.after(Tick::Show));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le shader déduit la vue et le point visé d'une direction ; la caméra doit s'y accorder.
    #[test]
    fn faces_match_the_shader() {
        for (k, (way, up)) in FACES.into_iter().enumerate() {
            let view = Transform::IDENTITY.looking_to(way, up).rotation.inverse();
            for (a, b) in [(0.0, 0.0), (0.5, 0.2), (-0.3, -0.4)] {
                let right = way.cross(up);
                let d = way + a * right + b * up;
                let v = view * d;
                let screen = vec2(v.x, -v.y) / -v.z;
                let flat = match k {
                    0 => vec2(d.z, -d.y),
                    1 => vec2(-d.z, -d.y),
                    2 => vec2(-d.x, -d.y),
                    3 => vec2(d.x, -d.y),
                    _ => vec2(-d.x, d.z),
                };
                assert!(screen.distance(flat) < 1e-4, "vue {k} : {screen} et {flat}");
            }
        }
    }
}
