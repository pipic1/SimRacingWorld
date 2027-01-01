//! Vue d'ensemble aérienne (image satellite + relief 3D) à l'issue de la génération du monde,
//! en alternance avec des survols de drone des points remarquables (`flyover.rs`), puis
//! plongée et fondu fluides vers la caméra 3D sur la ligne de départ au clic sur
//! « Commencer la course ».

use crate::Quality;
use crate::camera::{CameraRig, GameCamera};
use crate::flyover::{self, Flight};
use crate::hud::kit::*;
use crate::pacenotes::Pacenotes;
use crate::settings::Settings;
use crate::stage::{Stage, Tick};
use bevy::light::VolumetricFog;
use bevy::prelude::*;
use track_core::SurfaceType;
use world_gen::World as RallyWorld;

/// Durée de la plongée / fondu vers la caméra 3D de course (s).
const TRANSITION_SECS: f32 = 1.85;
/// Facteur d'allègement de la brume en vue haute pour garder satellite + relief nets.
const OVERVIEW_FOG_SCALE: f32 = 0.14;
/// Le même au ras des arbres : l'air garde de la profondeur.
const LOW_FOG_SCALE: f32 = 0.55;
/// Durée de la vue d'ensemble entre deux tournées de survols (s).
const WIDE_SECS: f32 = 9.0;
/// Fondu au noir de part et d'autre d'un changement de plan (s).
const FADE: f32 = 0.45;
/// Fondu au noir quand la course est lancée depuis un survol (s).
const LEAVE_SECS: f32 = 0.35;
/// Hauteur des bandes noires pendant les survols (% de la fenêtre).
const BARS: f32 = 7.5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IntroPhase {
    /// Monde encore en cours de génération.
    Waiting,
    /// Vue haute satellite + relief et survols, en attente du clic « Commencer la course ».
    Overview,
    /// Fondu au noir d'un survol, parfois à des kilomètres du départ (`0.0..=1.0`).
    Leaving { t: f32 },
    /// Plongée et fondu progressif vers la caméra 3D de conduite (`0.0..=1.0`).
    Transition { t: f32 },
    /// Course active.
    Done,
}

#[derive(Resource)]
pub struct Intro {
    pub enabled: bool,
    pub phase: IntroPhase,
    pub has_satellite: bool,
    center: Vec3,
    orbit_radius: f32,
    orbit_height: f32,
    orbit_angle: f32,
    from_cam: Transform,
    from_fov: f32,
    /// Point visé au début de la plongée.
    from_focus: Vec3,
    /// La plongée sort du noir.
    from_black: bool,
    base_fog: Option<FogFalloff>,
    tour: Vec<Flight>,
    /// Plan en cours : 0 = vue d'ensemble, puis les survols de `tour`.
    view: usize,
    /// Temps écoulé dans ce plan (s).
    clock: f32,
    /// La première vue d'ensemble s'ouvre sans fondu.
    opened: bool,
    /// Capture d'image : tournée figée à cet instant (s).
    hold: Option<f32>,
}

impl Intro {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            phase: if enabled { IntroPhase::Waiting } else { IntroPhase::Done },
            has_satellite: false,
            center: Vec3::ZERO,
            orbit_radius: 360.0,
            orbit_height: 420.0,
            orbit_angle: 0.0,
            from_cam: Transform::IDENTITY,
            from_fov: 44.0f32.to_radians(),
            from_focus: Vec3::ZERO,
            from_black: false,
            base_fog: None,
            tour: Vec::new(),
            view: 0,
            clock: 0.0,
            opened: false,
            hold: None,
        }
    }

    /// `true` tant que l'overview ou la plongée d'entrée contrôle la caméra et bloque le départ.
    pub fn is_blocking(&self) -> bool {
        self.is_aloft() || self.is_transition()
    }

    /// La caméra est en l'air, loin de la voiture.
    pub fn is_aloft(&self) -> bool {
        matches!(self.phase, IntroPhase::Overview | IntroPhase::Leaving { .. })
    }

    pub fn is_overview(&self) -> bool {
        matches!(self.phase, IntroPhase::Overview)
    }

    pub fn is_transition(&self) -> bool {
        matches!(self.phase, IntroPhase::Transition { .. })
    }

    /// Survol en cours, `None` pendant la vue d'ensemble.
    fn flight(&self) -> Option<&Flight> {
        self.view.checked_sub(1).and_then(|k| self.tour.get(k))
    }

    /// Durée du plan en cours ; sans survol, la vue d'ensemble ne finit jamais.
    fn secs(&self) -> f32 {
        match self.flight() {
            Some(f) => f.secs,
            None if self.tour.is_empty() => f32::INFINITY,
            None => WIDE_SECS,
        }
    }

    fn advance(&mut self, dt: f32) {
        self.clock += dt;
        while self.clock >= self.secs() {
            self.clock -= self.secs();
            self.view = (self.view + 1) % (self.tour.len() + 1);
            self.opened = true;
        }
    }

    /// Passe au plan suivant, par le même fondu.
    fn skip(&mut self) {
        let end = self.secs() - FADE;
        if end.is_finite() && (FADE..end).contains(&self.clock) {
            self.clock = end;
        }
    }

    /// Opacité du noir entre deux plans.
    fn black(&self) -> f32 {
        let open = if self.view == 0 && !self.opened { 0.0 } else { 1.0 - self.clock / FADE };
        open.max(1.0 - (self.secs() - self.clock) / FADE).clamp(0.0, 1.0)
    }

    /// Entre en vue aérienne à l'issue de la génération.
    pub fn start_overview(&mut self, world: &RallyWorld, notes: &Pacenotes, has_satellite: bool) {
        if !self.enabled {
            self.phase = IntroPhase::Done;
            return;
        }
        self.base_fog = None;
        self.phase = IntroPhase::Overview;
        self.frame(world, notes, has_satellite);
    }

    /// Calcule le cadrage aérien à partir de la boîte englobante du tracé généré, et les survols.
    pub fn frame(&mut self, world: &RallyWorld, notes: &Pacenotes, has_satellite: bool) {
        let samples = &world.line.samples;
        let (mut min_x, mut max_x) = (f32::MAX, f32::MIN);
        let (mut min_z, mut max_z) = (f32::MAX, f32::MIN);
        let (mut sum_y, mut max_y) = (0.0f32, f32::MIN);
        if samples.is_empty() {
            let p = world.markers.start.pos;
            (min_x, max_x, min_z, max_z, sum_y, max_y) = (p[0], p[0], p[2], p[2], p[1], p[1]);
        } else {
            for s in samples {
                min_x = min_x.min(s.pos[0]);
                max_x = max_x.max(s.pos[0]);
                min_z = min_z.min(s.pos[2]);
                max_z = max_z.max(s.pos[2]);
                sum_y += s.pos[1];
                max_y = max_y.max(s.pos[1]);
            }
            sum_y /= samples.len() as f32;
        }
        let center = vec3(0.5 * (min_x + max_x), sum_y, 0.5 * (min_z + max_z));
        let span = (max_x - min_x).hypot(max_z - min_z).clamp(240.0, 2200.0);
        let relief_span = (max_y - sum_y).max(0.0);
        let start = Vec3::from(world.markers.start.pos);
        let to_start = vec2(start.x - center.x, start.z - center.z);
        let base_angle = if to_start.length_squared() > 1.0 {
            to_start.y.atan2(to_start.x) + 0.35
        } else {
            0.6
        };
        self.center = center;
        self.orbit_height = (span * 0.66).clamp(230.0, 1250.0) + 0.55 * relief_span;
        self.orbit_radius = (span * 0.44).clamp(140.0, 820.0);
        self.orbit_angle = base_angle;
        self.has_satellite = has_satellite;
        self.tour = flyover::plan(world, notes);
        (self.view, self.clock, self.opened) = (0, 0.0, false);
        if let Some(t) = self.hold {
            self.advance(t);
        }
    }

    pub fn begin_race(&mut self, current_cam: Transform, current_fov: f32) {
        if !self.is_overview() {
            return;
        }
        if self.view == 0 {
            self.from_cam = current_cam;
            self.from_fov = current_fov;
            self.from_focus = self.center;
            self.from_black = false;
            self.phase = IntroPhase::Transition { t: 0.0 };
        } else {
            self.phase = IntroPhase::Leaving { t: 0.0 };
        }
    }

    /// Plongée depuis un point proche du départ : traverser toute la spéciale en deux
    /// secondes raserait le relief à une vitesse illisible.
    fn dive_from_start(&mut self, stage: &Stage) {
        let car = stage.car.visual_pos();
        let s = stage.world.line.sample_at(stage.race.distance);
        let mut eye = car - vec3(s.forward[0], 0.0, s.forward[1]) * 130.0 + Vec3::Y * 90.0;
        eye.y = eye.y.max(stage.world.ground(eye.x, eye.z).height + 45.0);
        self.from_cam = Transform::from_translation(eye).looking_at(car, Vec3::Y);
        self.from_fov = 44.0f32.to_radians();
        self.from_focus = car;
        self.from_black = true;
        self.phase = IntroPhase::Transition { t: 0.0 };
    }
}

#[derive(Component)]
struct IntroOverlay;

#[derive(Component)]
struct IntroVeil;

#[derive(Component)]
struct StartButton;

#[derive(Component, Clone, Copy, PartialEq)]
enum InfoText {
    Badge,
    Title,
    Subtitle,
    Meta,
    Place,
    Flight,
    Detail,
}

/// Habillage propre à la vue d'ensemble ou aux survols.
#[derive(Component, Clone, Copy, PartialEq)]
enum Dress {
    Wide,
    Flight,
}

pub struct IntroPlugin {
    pub enabled: bool,
    /// Capture d'image : tournée figée à cet instant (s).
    pub hold: Option<f32>,
}

impl Plugin for IntroPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Intro { hold: self.hold, ..Intro::new(self.enabled) })
            .add_systems(Startup, spawn_ui)
            .add_systems(
                Update,
                (
                    handle_input.before(Tick::Show),
                    animate.in_set(Tick::Show).after(crate::camera::follow),
                    draw_route.in_set(Tick::Show).after(animate),
                    sync_ui.after(animate),
                )
                    .run_if(resource_exists::<Stage>),
            );
    }
}

fn spawn_ui(mut commands: Commands, kit: Res<Kit>) {
    // Voile de transition : léger à mi-plongée, noir entre deux plans.
    commands.spawn((
        IntroVeil,
        Visibility::Hidden,
        BackgroundColor(Color::srgba(0.05, 0.07, 0.10, 0.0)),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100.0),
            height: percent(100.0),
            ..default()
        },
        GlobalZIndex(18),
    ));

    // Bandeau de briefing en bas, laissant toute la vue satellite + relief dégagée au-dessus.
    commands
        .spawn((
            IntroOverlay,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexEnd,
                ..default()
            },
            GlobalZIndex(20),
        ))
        .with_children(|root| {
            flight_dress(root, &kit);
            let card = Node {
                width: px(780.0),
                padding: UiRect::axes(px(26.0), px(20.0)),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: px(24.0),
                border_radius: BorderRadius::all(px(10.0)),
                ..default()
            };
            root.spawn((
                Dress::Wide,
                BackgroundColor(Color::srgba(11.0 / 255.0, 16.0 / 255.0, 24.0 / 255.0, 0.90)),
                BorderColor::all(Color::srgba(0.85, 0.90, 0.96, 0.12)),
                BoxShadow::new(
                    Color::srgba(0.0, 0.0, 0.0, 0.55),
                    px(0.0),
                    px(8.0),
                    px(0.0),
                    px(22.0),
                ),
                Node {
                    border: UiRect::all(px(1.0)),
                    margin: UiRect::bottom(px(40.0)),
                    ..card
                },
            ))
            .with_children(|bar| {
                bar.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4.0),
                    flex_shrink: 1.0,
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|col| {
                    col.spawn((
                        InfoText::Badge,
                        kit.bold("VUE SATELLITE & RELIEF", 11.0, ORANGE),
                    ));
                    col.spawn((InfoText::Title, kit.bold("", 22.0, INK)));
                    col.spawn((InfoText::Subtitle, kit.text("", 13.0, DIM)));
                    col.spawn((InfoText::Meta, kit.text("", 12.0, FAINT)));
                });

                start_button(bar, &kit);
            });
        });
}

fn start_button(bar: &mut ChildSpawnerCommands, kit: &Kit) {
    bar.spawn(Node {
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: px(6.0),
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|right| {
        right
            .spawn((
                StartButton,
                BackgroundColor(ORANGE),
                BoxShadow::new(
                    Color::srgba(0.965, 0.620, 0.220, 0.28),
                    px(0.0),
                    px(4.0),
                    px(0.0),
                    px(14.0),
                ),
                Node {
                    padding: UiRect::axes(px(26.0), px(14.0)),
                    border_radius: BorderRadius::all(px(6.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
            ))
            .with_child(kit.bold("COMMENCER LA COURSE", 15.0, Color::srgb(0.06, 0.08, 0.11)));
        right.spawn((
            TextShadow { offset: Vec2::ONE, color: Color::srgba(0.0, 0.0, 0.0, 0.8) },
            kit.text("Entrée / Espace  ·  Flèche droite : vue suivante", 11.0, INK),
        ));
    });
}

/// Survols : bandes noires, nom du lieu en bas à gauche, bouton en bas à droite.
fn flight_dress(root: &mut ChildSpawnerCommands, kit: &Kit) {
    let fill = Node { position_type: PositionType::Absolute, width: percent(100.0), ..default() };
    root.spawn((
        Dress::Flight,
        Node {
            height: percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::FlexEnd,
            padding: UiRect::axes(px(40.0), px(0.0)).with_bottom(vh(BARS + 2.5)),
            ..fill.clone()
        },
    ))
    .with_children(|view| {
        for (top, bottom) in [(px(0.0), auto()), (auto(), px(0.0))] {
            let bar = Node { height: vh(BARS), left: px(0.0), top, bottom, ..fill.clone() };
            view.spawn((BackgroundColor(Color::BLACK), bar));
        }
        view.spawn(Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(3.0),
            padding: UiRect::new(px(14.0), px(20.0), px(9.0), px(10.0)),
            border: UiRect::left(px(3.0)),
            ..default()
        })
        .insert((BorderColor::all(ORANGE), BackgroundColor(Color::srgba(0.02, 0.03, 0.05, 0.45))))
        .with_children(|col| {
            col.spawn((InfoText::Place, kit.bold("", 13.0, ORANGE)));
            col.spawn((InfoText::Flight, kit.bold("", 32.0, INK)));
            col.spawn((InfoText::Detail, kit.text("", 16.0, INK)));
        });
        start_button(view, kit);
    });
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn handle_input(
    mut intro: ResMut<Intro>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    pads: Query<&Gamepad>,
    window: Single<&Window>,
    mut button: Query<(&ComputedNode, &UiGlobalTransform, &mut BackgroundColor), With<StartButton>>,
    camera: Single<(&Transform, &Projection), With<GameCamera>>,
) {
    if !intro.is_overview() {
        return;
    }
    let scale = window.scale_factor();
    let cursor = window.cursor_position().map(|p| p * scale);
    let clicked = mouse.just_pressed(MouseButton::Left);
    let tap = touches.iter_just_pressed().next().map(|t| t.position() * scale);
    let mut trigger = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space])
        || pads.iter().any(|p| p.just_pressed(GamepadButton::South));
    // Au doigt, un appui hors du bouton passe au plan suivant.
    let mut next = keys.just_pressed(KeyCode::ArrowRight)
        || pads.iter().any(|p| p.just_pressed(GamepadButton::DPadRight))
        || tap.is_some();
    for (node, at, mut color) in &mut button {
        let hovered = cursor.is_some_and(|p| node.contains_point(*at, p));
        let tapped = tap.is_some_and(|p| node.contains_point(*at, p));
        if tapped || (hovered && clicked) {
            color.0 = HOT;
            trigger = true;
        } else if hovered {
            color.0 = Color::srgb(1.0, 0.72, 0.34);
        } else {
            color.0 = ORANGE;
        }
    }
    if trigger {
        let (transform, projection) = camera.into_inner();
        let fov = match projection {
            Projection::Perspective(p) => p.fov,
            _ => 44.0f32.to_radians(),
        };
        intro.begin_race(*transform, fov);
        next = false;
    }
    if next {
        intro.skip();
    }
}

fn scale_fog(falloff: &FogFalloff, factor: f32) -> FogFalloff {
    match falloff {
        FogFalloff::Exponential { density } => {
            FogFalloff::Exponential { density: density * factor }
        }
        FogFalloff::ExponentialSquared { density } => {
            FogFalloff::ExponentialSquared { density: density * factor }
        }
        other => other.clone(),
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn animate(
    mut commands: Commands,
    time: Res<Time>,
    stage: Res<Stage>,
    settings: Res<Settings>,
    quality: Res<Quality>,
    mut rig: ResMut<CameraRig>,
    mut intro: ResMut<Intro>,
    camera: Single<
        (
            Entity,
            &mut Transform,
            &mut Projection,
            Option<&mut DistanceFog>,
            Option<&VolumetricFog>,
        ),
        With<GameCamera>,
    >,
) {
    if !intro.is_blocking() {
        return;
    }
    let dt = time.delta_secs().min(0.05);
    let (entity, mut transform, mut projection, mut fog, has_volumetric) = camera.into_inner();
    if intro.base_fog.is_none()
        && let Some(fog) = fog.as_deref()
    {
        intro.base_fog = Some(fog.falloff.clone());
    }
    match intro.phase {
        IntroPhase::Overview => {
            if has_volumetric.is_some() {
                commands.entity(entity).remove::<VolumetricFog>();
            }
            if intro.hold.is_none() {
                intro.advance(dt);
            }
            if fly(&intro, &stage, &mut transform, &mut projection, fog.as_deref_mut()) {
                return;
            }
            intro.orbit_angle = (intro.orbit_angle + 0.038 * dt) % std::f32::consts::TAU;
            let mut eye = intro.center
                + vec3(
                    intro.orbit_angle.cos() * intro.orbit_radius,
                    intro.orbit_height,
                    intro.orbit_angle.sin() * intro.orbit_radius,
                );
            let min_y = stage.world.ground(eye.x, eye.z).height + 80.0;
            if eye.y < min_y {
                eye.y = min_y;
            }
            *transform = Transform::from_translation(eye).looking_at(intro.center, Vec3::Y);
            if let Projection::Perspective(p) = projection.as_mut() {
                p.fov = 44.0f32.to_radians();
            }
            if let (Some(fog), Some(base)) = (fog.as_deref_mut(), intro.base_fog.as_ref()) {
                fog.falloff = scale_fog(base, OVERVIEW_FOG_SCALE);
            }
        }
        IntroPhase::Leaving { t } => {
            // Le plan continue sous le fondu, sans passer au suivant.
            intro.clock = (intro.clock + dt).min(intro.secs() - 1e-3);
            fly(&intro, &stage, &mut transform, &mut projection, fog.as_deref_mut());
            let t = t + dt / LEAVE_SECS;
            intro.phase = IntroPhase::Leaving { t };
            // Une image entièrement noire avant de couper.
            if t >= 1.0 + dt / LEAVE_SECS {
                intro.dive_from_start(&stage);
            }
        }
        IntroPhase::Transition { t } => {
            let next_t = (t + dt / TRANSITION_SECS).min(1.0);
            let e = next_t * next_t * (3.0 - 2.0 * next_t);
            let target = rig.view(&stage);
            let target_fov = rig.fov() + settings.fov.to_radians();

            // Plongée en arc doux au-dessus du relief, puis verrouillage sur la caméra de course.
            let mut pos = intro.from_cam.translation.lerp(target.translation, e);
            pos.y += (1.0 - e) * e * 85.0;
            let floor = stage.world.ground(pos.x, pos.z).height + 1.8;
            if pos.y < floor {
                pos.y = floor;
            }
            let focus = intro.from_focus.lerp(stage.car.visual_pos() + Vec3::Y * 0.8, e);
            let look_rot = Transform::from_translation(pos).looking_at(focus, Vec3::Y).rotation;
            let rot = look_rot.slerp(target.rotation, (e * e).clamp(0.0, 1.0));
            *transform = Transform::from_translation(pos).with_rotation(rot);
            if let Projection::Perspective(p) = projection.as_mut() {
                p.fov = intro.from_fov + (target_fov - intro.from_fov) * e;
            }
            if let (Some(fog), Some(base)) = (fog.as_deref_mut(), intro.base_fog.as_ref()) {
                let factor = OVERVIEW_FOG_SCALE + (1.0 - OVERVIEW_FOG_SCALE) * e;
                fog.falloff = scale_fog(base, factor);
            }
            if next_t >= 1.0 {
                if let (Some(fog), Some(base)) = (fog.as_deref_mut(), intro.base_fog.take()) {
                    fog.falloff = base;
                }
                if *quality >= Quality::High && settings.volumetrics {
                    let onboard = matches!(
                        rig.kind(),
                        crate::camera::CameraKind::Cockpit | crate::camera::CameraKind::Bumper
                    );
                    if !onboard && has_volumetric.is_none() {
                        commands.entity(entity).insert(crate::camera::shafts(*quality));
                    }
                }
                intro.phase = IntroPhase::Done;
                rig.recenter();
            } else {
                intro.phase = IntroPhase::Transition { t: next_t };
            }
        }
        IntroPhase::Waiting | IntroPhase::Done => {}
    }
}

/// Place la caméra sur le survol en cours ; `false` pendant la vue d'ensemble.
fn fly(
    intro: &Intro,
    stage: &Stage,
    transform: &mut Transform,
    projection: &mut Projection,
    fog: Option<&mut DistanceFog>,
) -> bool {
    let Some(flight) = intro.flight() else { return false };
    let (eye, look) = flight.at(intro.clock);
    *transform = Transform::from_translation(eye).looking_at(look, Vec3::Y);
    if let Projection::Perspective(p) = projection {
        p.fov = flight.fov;
    }
    if let (Some(fog), Some(base)) = (fog, intro.base_fog.as_ref()) {
        let height = eye.y - stage.world.ground(eye.x, eye.z).height;
        let high = ((height - 60.0) / 340.0).clamp(0.0, 1.0);
        fog.falloff =
            scale_fog(base, LOW_FOG_SCALE + (OVERVIEW_FOG_SCALE - LOW_FOG_SCALE) * high);
    }
    true
}

/// Trace la spéciale en surimpression lumineuse sur le relief pendant la vue satellite.
fn draw_route(intro: Res<Intro>, stage: Res<Stage>, mut gizmos: Gizmos) {
    let alpha = match intro.phase {
        IntroPhase::Overview | IntroPhase::Leaving { .. } => 0.92,
        IntroPhase::Transition { t } => (1.0 - t * 2.4).clamp(0.0, 0.92),
        _ => return,
    };
    if alpha <= 0.01 {
        return;
    }
    let samples = &stage.world.line.samples;
    if samples.len() < 2 {
        return;
    }
    if let Some(flight) = intro.flight() {
        // De près, le tracé au plus fin, appuyé sur le tronçon montré.
        let [a, b] = flight.span;
        for (i, s) in samples.iter().enumerate().skip(1) {
            let off = (a - s.distance).max(s.distance - b).max(0.0);
            let strength = 0.75 * (1.0 - off / 500.0);
            if strength > 0.02 {
                let lift = Vec3::Y * 1.2;
                let color = Color::srgba(0.98, 0.56, 0.16, strength);
                gizmos.line(Vec3::from(samples[i - 1].pos) + lift, Vec3::from(s.pos) + lift, color);
            }
        }
        return;
    }
    let stride = (samples.len() / 240).max(1);
    let points = samples
        .iter()
        .step_by(stride)
        .chain(samples.last())
        .map(|s| Vec3::from(s.pos) + Vec3::Y * 4.0);
    gizmos.linestrip(points, Color::srgba(0.98, 0.56, 0.16, alpha));

    let start = Vec3::from(stage.world.markers.start.pos) + Vec3::Y * 5.0;
    let finish = Vec3::from(stage.world.line.sample_at(stage.world.finish_distance()).pos) + Vec3::Y * 5.0;
    let flat = Isometry3d::new(start, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    gizmos.circle(flat, 14.0, Color::srgba(0.28, 0.88, 0.38, alpha));
    let flat_end = Isometry3d::new(finish, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
    gizmos.circle(flat_end, 14.0, Color::srgba(0.96, 0.97, 0.99, alpha));
}

#[allow(clippy::type_complexity)]
fn sync_ui(
    intro: Res<Intro>,
    stage: Res<Stage>,
    mut overlay: Single<&mut Visibility, (With<IntroOverlay>, Without<IntroVeil>)>,
    mut veil: Single<(&mut Visibility, &mut BackgroundColor), (With<IntroVeil>, Without<IntroOverlay>)>,
    mut texts: Query<(&InfoText, &mut Text, &mut TextColor)>,
    mut dresses: Query<(&Dress, &mut Node)>,
) {
    let show_card = intro.is_aloft();
    overlay.set_if_neq(if show_card { Visibility::Inherited } else { Visibility::Hidden });

    let veil_alpha = match intro.phase {
        IntroPhase::Overview => intro.black(),
        IntroPhase::Leaving { t } => t.max(intro.black()).min(1.0),
        IntroPhase::Transition { t } => {
            let black = if intro.from_black { 1.0 - t * TRANSITION_SECS / 0.6 } else { 0.0 };
            black.max((t * std::f32::consts::PI).sin() * 0.16)
        }
        _ => 0.0,
    };
    veil.0.set_if_neq(if veil_alpha > 0.005 { Visibility::Inherited } else { Visibility::Hidden });
    // Bleu nuit quand il est léger, noir quand il couvre tout.
    let tone = 1.0 - veil_alpha;
    veil.1.0 = Color::srgba(0.05 * tone, 0.07 * tone, 0.10 * tone, veil_alpha);

    if !show_card {
        return;
    }
    let flight = intro.flight();
    for (dress, mut node) in &mut dresses {
        let on = (*dress == Dress::Flight) == flight.is_some();
        let display = if on { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
    if let Some(flight) = flight {
        let (view, count) = (intro.view, intro.tour.len());
        let along = 0.5 * (flight.span[0] + flight.span[1]) - stage.world.start_distance();
        let place = format!("SURVOL {view}/{count}  ·  KM {:.1}", along.max(0.0) / 1000.0);
        let place = place.replace('.', ",");
        for (kind, mut text, mut color) in &mut texts {
            let (value, ink) = match kind {
                InfoText::Place => (place.as_str(), ORANGE),
                InfoText::Flight => (flight.title.as_str(), INK),
                InfoText::Detail => (flight.detail.as_str(), INK),
                _ => continue,
            };
            put(&mut text, value);
            tint(&mut color, ink.with_alpha(1.0 - veil_alpha));
        }
        return;
    }
    let badge = if intro.has_satellite {
        "VUE SATELLITE & RELIEF"
    } else {
        "APERÇU DU RELIEF 3D"
    };
    let title = if stage.name.trim().is_empty() { "Spéciale de rallye" } else { stage.name.as_str() };
    let subtitle = if stage.region.is_empty() {
        "Reconnaissance aérienne avant départ"
    } else {
        stage.region.as_str()
    };
    let meta = stage_summary(&stage);
    for (kind, mut text, _) in &mut texts {
        match kind {
            InfoText::Badge => put(&mut text, badge),
            InfoText::Title => put(&mut text, title),
            InfoText::Subtitle => put(&mut text, subtitle),
            InfoText::Meta => put(&mut text, &meta),
            InfoText::Place | InfoText::Flight | InfoText::Detail => {}
        }
    }
}

fn stage_summary(stage: &Stage) -> String {
    let samples = &stage.world.line.samples;
    let km = stage.world.line.length / 1000.0;
    let (mut gain, mut loss) = (0.0f32, 0.0f32);
    let mut asphalt = 0usize;
    for w in samples.windows(2) {
        let dy = w[1].pos[1] - w[0].pos[1];
        if dy > 0.0 {
            gain += dy;
        } else {
            loss -= dy;
        }
    }
    for s in samples {
        if s.surface == SurfaceType::Asphalt {
            asphalt += 1;
        }
    }
    let surface = if samples.is_empty() {
        "Mixte"
    } else {
        let share = asphalt as f32 / samples.len() as f32;
        if share > 0.85 {
            "Asphalte"
        } else if share < 0.15 {
            "Terre / Gravier"
        } else {
            "Mixte"
        }
    };
    let mut line = format!("{km:.1} km  ·  D+ {gain:.0} m / D− {loss:.0} m  ·  {surface}");
    if !stage.credits.is_empty() {
        line.push_str("  ·  ");
        line.push_str(&stage.credits);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_starts_and_transitions_cleanly() {
        let project = track_core::demo_project();
        let world = world_gen::generate(&project).unwrap();
        let notes = Pacenotes::build(&world.line);
        let mut intro = Intro::new(true);
        assert_eq!(intro.phase, IntroPhase::Waiting);
        assert!(!intro.is_blocking());

        intro.start_overview(&world, &notes, true);
        assert!(intro.is_overview());
        assert!(intro.is_blocking());
        assert!(intro.orbit_height >= 230.0);
        assert!(intro.orbit_radius >= 140.0);

        intro.begin_race(Transform::IDENTITY, 0.8);
        assert!(intro.is_transition());
        assert!(intro.is_blocking());

        let mut disabled = Intro::new(false);
        disabled.start_overview(&world, &notes, false);
        assert_eq!(disabled.phase, IntroPhase::Done);
        assert!(!disabled.is_blocking());

        // La tournée enchaîne tous les survols puis revient à la vue d'ensemble, au noir à
        // chaque coupe.
        let mut tour = Intro::new(true);
        tour.start_overview(&world, &notes, true);
        assert!(tour.black() < 0.01 && !tour.tour.is_empty());
        let mut seen = vec![0];
        for _ in 0..60 * 200 {
            let (view, dark) = (tour.view, tour.black());
            tour.advance(1.0 / 60.0);
            if tour.view != view {
                assert!(dark > 0.9 && tour.black() > 0.9);
                seen.push(tour.view);
            }
        }
        let count = tour.tour.len() + 1;
        assert!(seen.iter().enumerate().all(|(k, v)| *v == k % count) && seen.len() > count);

        // Départ depuis un survol : fondu au noir d'abord.
        while tour.view == 0 {
            tour.advance(0.5);
        }
        tour.begin_race(Transform::IDENTITY, 0.8);
        assert!(tour.is_blocking() && !tour.is_overview() && !tour.is_transition());
        let stage = Stage::new(std::sync::Arc::new(world), &project);
        tour.dive_from_start(&stage);
        assert!(tour.is_transition());
        assert!(tour.from_cam.translation.distance(stage.car.visual_pos()) < 250.0);
    }
}
