//! Menu de pause, ses pages, et bandeau d'arrivée.
//!
//! Une page est une liste d'[`Action`] : clavier, manette, souris et tactile passent tous
//! par la même sélection, puis par [`Deck::activate`] ou [`Deck::change`].

mod photo;
mod telemetry;

pub use photo::Photo;

use crate::Quality;
use crate::audio::AudioMute;
use crate::camera::{CameraRig, GameCamera};
use crate::hud::glyph::{Glyph, Shape};
use crate::hud::kit::*;
use crate::loading::{Daylight, Loader};
use crate::input::{Device, Driver, KeyNames};
use crate::race::{Phase, format_clock, format_time};
use crate::settings::{Act, HudLevel, Settings, key_allowed, pad_allowed, pad_label};
use crate::stage::{AutoDrive, Frozen, Stage};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui::UiScale;
use track_core::SunPreset;

pub const CAR_NAME: &str = "ALTIOR R1 HYBRIDE";
/// Celui peint sur les portières.
pub const CAR_NUMBER: u32 = 28;

/// Jeu figé par le menu de pause.
#[derive(Resource, Default, Clone, Copy)]
pub struct Paused(pub bool);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Page {
    #[default]
    #[value(name = "pause")]
    Main,
    Options,
    #[value(name = "heure")]
    Daylight,
    #[value(name = "affichage")]
    Display,
    #[value(name = "commandes")]
    Controls,
    Photo,
    Telemetry,
    #[value(name = "quitter")]
    Quit,
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Resume,
    Restart,
    Open(Page),
    Master,
    Engine,
    Effects,
    Sound,
    Quality,
    Occlusion,
    Volumetrics,
    Blur,
    Tone,
    Particles,
    Shadows,
    Fullscreen,
    Vsync,
    Brightness,
    Fov,
    Hud,
    Line,
    Camera,
    Gearbox,
    Autopilot,
    Bind(Act),
    Sensitivity,
    Deadzone,
    ResetControls,
    Hour,
    Date,
    Relight,
    Shoot,
    Back,
    Exit,
}

/// Page ouverte et ligne choisie.
#[derive(Resource, Default)]
pub struct Focus {
    page: Page,
    index: usize,
    /// Action qui attend sa nouvelle touche.
    capture: Option<Act>,
    /// Page à reconstruire.
    stale: bool,
}

impl Focus {
    pub fn open(&mut self, page: Page) {
        // De retour au menu, la ligne d'où l'on vient reste choisie.
        let from = Action::Open(self.page);
        self.index = rows(page).iter().position(|a| *a == from).unwrap_or(0);
        self.page = page;
        self.capture = None;
        self.stale = true;
    }
}

/// Heure et date choisies, pas encore appliquées.
#[derive(Resource)]
struct Dial {
    /// 0 : celle de la spéciale ; 1 : l'heure qu'il est ; puis de demi-heure en demi-heure.
    step: usize,
    /// Mois, compté depuis 0.
    month: usize,
}

impl Default for Dial {
    fn default() -> Self {
        Self { step: 0, month: 5 }
    }
}

impl Dial {
    const STEPS: usize = 2 + 48;
    /// Solstices et équinoxes tombent vers le 21.
    const DAY: u16 = 21;

    fn minute(&self) -> Option<u16> {
        // La première heure proposée est 6 h.
        self.step.checked_sub(2).map(|k| ((k + 12) % 48) as u16 * 30)
    }

    fn hour(&self) -> String {
        match (self.step, self.minute()) {
            (0, _) => "Celle de la spéciale".into(),
            (_, Some(m)) => format!("{:02}:{:02}", m / 60, m % 60),
            _ => "Maintenant".into(),
        }
    }

    fn date(&self) -> String {
        const MONTHS: [&str; 12] = [
            "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août",
            "septembre", "octobre", "novembre", "décembre",
        ];
        format!("{} {}", Self::DAY, MONTHS[self.month])
    }

    fn daylight(&self) -> Daylight {
        let day = track_core::sun::day_of(self.month as u16 + 1, Self::DAY);
        match (self.step, self.minute()) {
            (0, _) => Daylight::Project,
            (_, Some(minute)) => Daylight::Fixed(SunPreset::Clock { day, minute }),
            _ => Daylight::Now,
        }
    }
}

/// Intentions de navigation de l'image courante.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
struct Press {
    vertical: i32,
    horizontal: i32,
    ok: bool,
    back: bool,
    restart: bool,
}

#[derive(Component)]
struct Root;

/// Contenu détruit et recréé à chaque changement de page.
#[derive(Component)]
struct Sheet;

#[derive(Component, Clone, Copy)]
struct Line(usize);

#[derive(Component, Clone, Copy, PartialEq)]
enum Cell {
    Label(usize),
    Value(usize),
}

#[derive(Component, Clone, Copy)]
struct Pointer(usize);

#[derive(Component)]
struct FinishBanner;

#[derive(Component)]
struct FinishText;

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Paused>()
            .init_resource::<Focus>()
            .init_resource::<Press>()
            .init_resource::<Dial>()
            .init_resource::<Photo>()
            .init_resource::<photo::Saved>()
            .add_systems(Startup, spawn)
            .add_systems(
                Update,
                (gather, navigate, photo::fly, photo::capture, build, dress, finish, apply_quality)
                    .chain(),
            );
    }
}

fn rows(page: Page) -> Vec<Action> {
    use Action as A;
    match page {
        Page::Main => vec![
            A::Resume,
            A::Restart,
            A::Open(Page::Daylight),
            A::Open(Page::Options),
            A::Open(Page::Controls),
            A::Open(Page::Photo),
            A::Open(Page::Telemetry),
            A::Open(Page::Quit),
        ],
        Page::Options => vec![
            A::Open(Page::Display),
            A::Master,
            A::Engine,
            A::Effects,
            A::Sound,
            A::Hud,
            A::Line,
            A::Camera,
            A::Gearbox,
            A::Autopilot,
            A::Back,
        ],
        Page::Display => vec![
            A::Fullscreen,
            A::Vsync,
            A::Quality,
            A::Tone,
            A::Brightness,
            A::Fov,
            A::Shadows,
            A::Occlusion,
            A::Volumetrics,
            A::Blur,
            A::Particles,
            A::Back,
        ],
        Page::Controls => Act::ALL
            .map(A::Bind)
            .into_iter()
            .chain([A::Sensitivity, A::Deadzone, A::ResetControls, A::Back])
            .collect(),
        Page::Daylight => vec![A::Hour, A::Date, A::Relight, A::Back],
        Page::Photo => Vec::new(),
        Page::Telemetry => vec![A::Back],
        Page::Quit => vec![A::Exit, A::Back],
    }
}

fn label(action: Action) -> &'static str {
    match action {
        Action::Resume => "REPRENDRE",
        Action::Restart => "RECOMMENCER LA SPÉCIALE",
        Action::Open(Page::Options) => "OPTIONS ET AUDIO",
        Action::Open(Page::Daylight) => "HEURE ET LUMIÈRE",
        Action::Open(Page::Display) => "AFFICHAGE ET GRAPHISMES",
        Action::Open(Page::Controls) => "COMMANDES ET CALIBRATION",
        Action::Open(Page::Photo) => "MODE PHOTO",
        Action::Open(Page::Telemetry) => "TÉLÉMÉTRIE ET CLASSEMENT",
        Action::Open(Page::Quit) => "ABANDONNER / QUITTER",
        Action::Open(Page::Main) | Action::Back => "RETOUR",
        Action::Master => "Volume général",
        Action::Engine => "Volume moteur",
        Action::Effects => "Volume pneus, vent, chocs",
        Action::Sound => "Son",
        Action::Quality => "Qualité graphique",
        Action::Occlusion => "Occlusion ambiante",
        Action::Volumetrics => "Brume volumétrique",
        Action::Blur => "Flou de mouvement",
        Action::Fullscreen => "Plein écran (F11)",
        Action::Vsync => "Synchro verticale",
        Action::Brightness => "Luminosité",
        Action::Fov => "Champ de vision",
        Action::Tone => "Rendu HDR",
        Action::Particles => "Poussière et gravillons",
        Action::Shadows => "Ombres du soleil",
        Action::Hud => "Affichage",
        Action::Line => "Trajectoire au sol",
        Action::Camera => "Caméra",
        Action::Gearbox => "Boîte de vitesses",
        Action::Autopilot => "Pilote automatique",
        Action::Bind(act) => act.label(),
        Action::Sensitivity => "Sensibilité de direction",
        Action::Deadzone => "Zone morte du stick",
        Action::ResetControls => "Rétablir les commandes",
        Action::Hour => "Heure",
        Action::Date => "Date",
        Action::Relight => "APPLIQUER",
        Action::Shoot => "PHOTO",
        Action::Exit => "OUI, QUITTER LE JEU",
    }
}

/// Tout ce qu'une ligne du menu peut lire ou modifier.
#[derive(SystemParam)]
struct Deck<'w> {
    focus: ResMut<'w, Focus>,
    paused: ResMut<'w, Paused>,
    photo: ResMut<'w, Photo>,
    settings: ResMut<'w, Settings>,
    driver: ResMut<'w, Driver>,
    rig: ResMut<'w, CameraRig>,
    auto: ResMut<'w, AutoDrive>,
    mute: ResMut<'w, AudioMute>,
    names: Res<'w, KeyNames>,
    stage: Option<ResMut<'w, Stage>>,
    dial: ResMut<'w, Dial>,
    loader: Option<Res<'w, Loader>>,
}

impl Deck<'_> {
    fn value(&self, action: Action) -> Option<String> {
        let percent = |v: f32| format!("{:.0} %", v * 100.0);
        let yes = |v: bool| if v { "Oui" } else { "Non" }.to_owned();
        let s = &*self.settings;
        Some(match action {
            Action::Master => percent(s.master),
            Action::Engine => percent(s.engine),
            Action::Effects => percent(s.effects),
            Action::Sound => if self.mute.0 { "Coupé" } else { "Actif" }.into(),
            Action::Quality => match s.quality {
                Quality::Low => "Basse",
                Quality::Medium => "Moyenne",
                Quality::High => "Haute",
                Quality::Ultra => "Ultra",
            }
            .into(),
            Action::Occlusion => yes(s.occlusion),
            Action::Volumetrics => yes(s.volumetrics),
            Action::Blur => yes(s.blur),
            Action::Particles => yes(s.particles),
            Action::Shadows => yes(s.shadows),
            Action::Tone => if s.aces { "ACES, contrasté" } else { "AgX, doux" }.into(),
            Action::Fullscreen => yes(s.fullscreen),
            Action::Vsync => yes(s.vsync),
            Action::Brightness => format!("{:+.1}", s.brightness),
            Action::Fov => format!("{:+.0}°", s.fov),
            Action::Hud => s.hud.label().into(),
            Action::Line => yes(s.line),
            Action::Camera => self.rig.kind().label().into(),
            Action::Gearbox => {
                if self.driver.is_manual() { "Manuelle" } else { "Automatique" }.into()
            }
            Action::Autopilot => yes(self.auto.0),
            Action::Sensitivity => percent(s.sensitivity),
            Action::Deadzone => percent(s.deadzone),
            Action::Hour => self.dial.hour(),
            Action::Date => self.dial.date(),
            Action::Bind(act) if self.focus.capture == Some(act) => "Appuyez…".into(),
            Action::Bind(act) => {
                format!("{}  /  {}", self.names.label(s.key(act)), pad_label(s.pad(act)))
            }
            _ => return None,
        })
    }

    /// Gauche ou droite sur une ligne à valeur.
    fn change(&mut self, action: Action, dir: i32) {
        let slide = |v: &mut f32, step: f32, lo: f32, hi: f32| {
            *v = (((*v / step).round() + dir as f32) * step).clamp(lo, hi);
        };
        let cycle = |i: usize, n: usize| (i as i32 + dir).rem_euclid(n as i32) as usize;
        match action {
            Action::Master => slide(&mut self.settings.master, 0.1, 0.0, 1.0),
            Action::Engine => slide(&mut self.settings.engine, 0.1, 0.0, 1.0),
            Action::Effects => slide(&mut self.settings.effects, 0.1, 0.0, 1.0),
            Action::Sensitivity => slide(&mut self.settings.sensitivity, 0.05, 0.5, 1.5),
            Action::Deadzone => slide(&mut self.settings.deadzone, 0.02, 0.0, 0.4),
            Action::Quality => {
                const ALL: [Quality; 4] =
                    [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra];
                self.settings.quality = ALL[cycle(self.settings.quality as usize, ALL.len())];
            }
            Action::Hud => {
                self.settings.hud =
                    HudLevel::ALL[cycle(self.settings.hud as usize, HudLevel::ALL.len())];
            }
            Action::Hour => self.dial.step = cycle(self.dial.step, Dial::STEPS),
            Action::Date => self.dial.month = cycle(self.dial.month, 12),
            Action::Line => self.settings.line ^= true,
            Action::Occlusion => self.settings.occlusion ^= true,
            Action::Volumetrics => self.settings.volumetrics ^= true,
            Action::Blur => self.settings.blur ^= true,
            Action::Tone => self.settings.aces ^= true,
            Action::Particles => self.settings.particles ^= true,
            Action::Shadows => self.settings.shadows ^= true,
            Action::Fullscreen => self.settings.fullscreen ^= true,
            Action::Vsync => self.settings.vsync ^= true,
            Action::Brightness => slide(&mut self.settings.brightness, 0.1, -1.0, 1.0),
            Action::Fov => slide(&mut self.settings.fov, 5.0, -10.0, 20.0),
            Action::Sound => self.mute.0 ^= true,
            Action::Autopilot => self.auto.0 ^= true,
            Action::Gearbox => {
                let manual = !self.driver.is_manual();
                self.driver.set_manual(manual);
            }
            Action::Camera => {
                if dir < 0 {
                    // Cinq vues : quatre pas en avant valent un pas en arrière.
                    (0..3).for_each(|_| self.rig.next_kind());
                }
                self.rig.next_kind();
            }
            _ => return,
        }
        self.settings.save();
    }

    /// Renvoie `true` pour fermer le moteur.
    fn activate(&mut self, action: Action, camera: &Transform) -> bool {
        match action {
            Action::Resume => self.paused.0 = false,
            Action::Restart => {
                if let Some(stage) = self.stage.as_mut() {
                    stage.restart();
                }
                self.paused.0 = false;
            }
            Action::Open(page) => {
                self.focus.open(page);
                if page == Page::Photo {
                    self.photo.open(camera);
                }
            }
            Action::Bind(act) => self.focus.capture = Some(act),
            Action::ResetControls => {
                self.settings.reset_controls();
                self.settings.save();
            }
            Action::Relight => {
                if let Some(loader) = &self.loader {
                    loader.relight(self.dial.daylight());
                }
                self.paused.0 = false;
            }
            Action::Shoot => self.photo.shoot(),
            Action::Back => self.back(),
            Action::Exit => return true,
            _ => self.change(action, 1),
        }
        false
    }

    fn back(&mut self) {
        if self.photo.active {
            photo::close(&mut self.photo, &mut self.rig, &mut self.focus);
        } else if self.focus.page == Page::Main {
            self.paused.0 = false;
        } else {
            let parent = if self.focus.page == Page::Display { Page::Options } else { Page::Main };
            self.focus.open(parent);
        }
    }
}

/// Traduit clavier et manette en intentions, avec répétition des directions.
fn gather(
    time: Res<Time<Real>>,
    paused: Res<Paused>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    mut press: ResMut<Press>,
    mut held: Local<(IVec2, f32)>,
) {
    *press = Press::default();
    if !paused.0 {
        held.0 = IVec2::ZERO;
        return;
    }
    let mut dir = IVec2::new(
        keys.any_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) as i32
            - keys.any_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) as i32,
        keys.any_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) as i32
            - keys.any_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) as i32,
    );
    press.ok = keys.any_just_pressed([KeyCode::Enter, KeyCode::NumpadEnter, KeyCode::Space]);
    press.back = keys.just_pressed(KeyCode::Backspace);
    press.restart = keys.just_pressed(KeyCode::KeyR);
    for pad in &pads {
        let v = pad.left_stick() + pad.dpad();
        if v.length() > 0.55 {
            let along = v.x.abs() > v.y.abs();
            dir = if along {
                IVec2::new(v.x.signum() as i32, 0)
            } else {
                IVec2::new(0, -v.y.signum() as i32)
            };
        }
        press.ok |= pad.just_pressed(GamepadButton::South);
        press.back |= pad.just_pressed(GamepadButton::East);
        press.restart |= pad.just_pressed(GamepadButton::West);
    }
    let now = time.elapsed_secs();
    let fresh = dir != held.0;
    if dir != IVec2::ZERO && (fresh || now >= held.1) {
        (press.horizontal, press.vertical) = (dir.x, dir.y);
        held.1 = now + if fresh { 0.40 } else { 0.11 };
    }
    held.0 = dir;
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn navigate(
    mut deck: Deck,
    press: Res<Press>,
    frozen: Res<Frozen>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    window: Single<&Window>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    camera: Single<&Transform, With<GameCamera>>,
    lines: Query<(Option<&Line>, &Action, &ComputedNode, &UiGlobalTransform)>,
    mut last_cursor: Local<Option<Vec2>>,
    mut exit: MessageWriter<AppExit>,
) {
    if std::mem::take(&mut deck.driver.mute) {
        deck.mute.0 ^= true;
    }
    let pause = std::mem::take(&mut deck.driver.pause);
    let restart = std::mem::take(&mut deck.driver.restart);
    if !deck.paused.0 {
        if frozen.0 {
            return;
        }
        if pause {
            deck.paused.0 = true;
            deck.focus.page = Page::Main;
            deck.focus.open(Page::Main);
        } else if restart
            && let Some(stage) = deck.stage.as_mut()
            && stage.race.phase == Phase::Finished
        {
            stage.restart();
        }
        return;
    }

    // En attente d'une touche : rien d'autre n'est interprété.
    if let Some(act) = deck.focus.capture {
        let key = keys.get_just_pressed().copied().find(|k| key_allowed(*k));
        let button = pads.iter().flat_map(|p| p.get_just_pressed()).copied();
        let button = button.into_iter().find(|b| pad_allowed(*b));
        if let Some(key) = key {
            deck.settings.bind_key(act, key);
        } else if let Some(button) = button {
            deck.settings.bind_pad(act, button);
        } else if !pause && !mouse.any_just_pressed([MouseButton::Left, MouseButton::Right]) {
            return;
        }
        deck.settings.save();
        deck.focus.capture = None;
        return;
    }

    let mut quit = false;
    if pause || press.back {
        deck.back();
        return;
    }
    let rows = rows(deck.focus.page);
    if press.restart && matches!(deck.focus.page, Page::Main) {
        quit |= deck.activate(Action::Restart, &camera);
    } else if photo::press_active(&deck.paused, &deck.photo, &press) {
        quit |= deck.activate(Action::Shoot, &camera);
    } else if !rows.is_empty() {
        let n = rows.len() as i32;
        if press.vertical != 0 {
            deck.focus.index = (deck.focus.index as i32 + press.vertical).rem_euclid(n) as usize;
        }
        let action = rows[deck.focus.index.min(rows.len() - 1)];
        if press.horizontal != 0 {
            deck.change(action, press.horizontal);
        } else if press.ok {
            quit |= deck.activate(action, &camera);
        }
    }

    // Pointeur : le survol choisit, l'appui active.
    let scale = window.scale_factor();
    let cursor = window.cursor_position().map(|p| p * scale);
    let moved = cursor != *last_cursor;
    *last_cursor = cursor;
    let clicked = mouse.just_pressed(MouseButton::Left);
    let tap = touches.iter_just_pressed().next().map(|t| t.position() * scale);
    let page = deck.focus.page;
    for (line, action, node, at) in &lines {
        let over = |p: Vec2| node.contains_point(*at, p);
        let hit = tap.filter(|p| over(*p)).or(cursor.filter(|p| clicked && over(*p)));
        if let Some(line) = line
            && (hit.is_some() || (moved && cursor.is_some_and(over)))
            && deck.focus.index != line.0
        {
            deck.focus.index = line.0;
        }
        let Some(p) = hit else { continue };
        // Sur une valeur, le côté du doigt donne le sens.
        let x = (p.x - at.translation.x) / node.size.x.max(1.0);
        if deck.value(*action).is_some() && !matches!(action, Action::Bind(_)) {
            deck.change(*action, if (0.08..0.29).contains(&x) { -1 } else { 1 });
        } else {
            quit |= deck.activate(*action, &camera);
        }
        // Un appui ne traverse pas vers la page qu'il vient d'ouvrir.
        if deck.focus.page != page || !deck.paused.0 {
            break;
        }
    }
    if quit {
        exit.write(AppExit::Success);
    }
}

fn spawn(mut commands: Commands, kit: Res<Kit>) {
    commands.spawn((
        Root,
        Visibility::Hidden,
        GlobalZIndex(10),
        // Voile dense : un vrai flou coûterait une passe de rendu.
        BackgroundColor(Color::srgba(0.045, 0.060, 0.085, 0.95)),
        BorderColor::all(EDGE),
        Node {
            position_type: PositionType::Absolute,
            height: percent(100.0),
            border: UiRect::right(px(1.0)),
            ..default()
        },
    ));
    photo::spawn(&mut commands, &kit);

    commands
        .spawn((
            FinishBanner,
            Visibility::Hidden,
            Node {
                position_type: PositionType::Absolute,
                top: percent(20.0),
                width: percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_children(|p| {
            p.spawn(panel(Node { padding: UiRect::axes(px(26.0), px(15.0)), ..default() }))
                .with_children(|b| {
                    b.spawn((FinishText, kit.text("", 18.0, INK)))
                        .insert(TextLayout::justify(Justify::Center));
                });
        });
}

/// Reconstruit la page quand elle change, à partir de la course figée.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn build(
    mut commands: Commands,
    kit: Res<Kit>,
    paused: Res<Paused>,
    photo: Res<Photo>,
    device: Res<Device>,
    stage: Option<Res<Stage>>,
    window: Single<&Window>,
    scale: Res<UiScale>,
    mut focus: ResMut<Focus>,
    mut glyphs: ResMut<Assets<Glyph>>,
    mut images: ResMut<Assets<Image>>,
    mut root: Single<(Entity, &mut Visibility, &mut Node), With<Root>>,
    sheets: Query<Entity, With<Sheet>>,
    mut shown: Local<(bool, Device)>,
) {
    let show = paused.0 && !photo.active;
    root.1.set_if_neq(if show { Visibility::Visible } else { Visibility::Hidden });
    let stale = focus.stale || (show && *shown != (true, *device));
    *shown = (show, *device);
    if !show || !stale {
        return;
    }
    let Some(stage) = stage else { return };
    focus.stale = false;
    let wide = focus.page == Page::Telemetry;
    let width = px(if wide { 1_190.0 } else { 429.0 });
    if root.2.width != width {
        root.2.width = width;
    }
    sheets.iter().for_each(|e| commands.entity(e).despawn());
    let page = focus.page;
    let pixel = scale.0 * window.scale_factor();
    commands.entity(root.0).with_children(|root| {
        root.spawn((
            Sheet,
            Node {
                width: percent(100.0),
                height: percent(100.0),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect {
                    left: px(34.0),
                    right: px(22.0),
                    top: px(24.0),
                    bottom: px(20.0),
                },
                ..default()
            },
        ))
        .with_children(|sheet| {
            sheet.spawn(Node { flex_direction: FlexDirection::Column, ..default() }).with_children(
                |top| {
                    header(top, &kit, &mut glyphs, &stage, page);
                    if wide {
                        telemetry::spawn(top, &kit, &stage, &mut images, pixel);
                        top.spawn(size(1.0, 10.0));
                    }
                    list(top, &kit, &mut glyphs, page);
                    if matches!(page, Page::Main | Page::Quit) {
                        boxes(top, &kit, &stage);
                    }
                },
            );
            footer(sheet, &kit, *device, page);
        });
    });
}

fn header(
    parent: &mut ChildSpawnerCommands,
    kit: &Kit,
    glyphs: &mut Assets<Glyph>,
    stage: &Stage,
    page: Page,
) {
    let race = &stage.race;
    let title = match page {
        Page::Main | Page::Photo => "PAUSE",
        Page::Options => "OPTIONS",
        Page::Daylight => "HEURE",
        Page::Display => "AFFICHAGE",
        Page::Controls => "COMMANDES",
        Page::Telemetry => "TÉLÉMÉTRIE",
        Page::Quit => "QUITTER ?",
    };
    parent.spawn(row(13.0)).with_children(|r| {
        r.spawn((size(24.0, 30.0), MaterialNode(glyphs.add(Glyph::new(Shape::Pause, INK)))));
        r.spawn(kit.bold(title, 38.0, INK));
    });
    parent
        .spawn(Node {
            column_gap: px(9.0),
            overflow: Overflow::clip(),
            margin: UiRect::bottom(px(9.0)),
            ..default()
        })
        .with_children(|r| {
            r.spawn(kit.bold(stage.name.to_uppercase(), 14.5, INK));
            if !stage.region.is_empty() {
                r.spawn(kit.text("|", 14.5, FAINT));
                r.spawn(kit.bold(stage.region.to_uppercase(), 14.5, INK));
            }
        });
    let running = race.phase != Phase::Ready;
    let split = race.splits.iter().position(|s| s.is_none()).map_or(race.splits.len(), |k| k + 1);
    parent.spawn(Node { margin: UiRect::bottom(px(9.0)), ..row(3.0) }).with_children(|r| {
        let mut pair = |name: &str, value: String| {
            r.spawn(kit.text(name, 11.2, FAINT));
            r.spawn(kit.text(value, 11.2, INK));
        };
        pair("PROGRESSION :", format!("{:.0}%", race.progress() * 100.0));
        pair("•  TEMPS :", format_clock(race.time));
        pair("•  SPLIT", format!("{split}/{}", race.splits.len()));
        if running {
            let gap = race.time - stage.standings.leader(race.done());
            let tone = if gap <= 0.0 { GREEN } else { RED };
            r.spawn(kit.text(format!("({gap:+.2}s / P1)"), 11.2, tone));
        }
    });
    parent.spawn(rule());
    parent.spawn(Node { margin: px(9.0).vertical(), ..row(7.0) }).with_child(kit.text(
        format!("{CAR_NAME}  •  N° {CAR_NUMBER}"),
        13.0,
        INK,
    ));
    parent.spawn(rule());
    parent.spawn(size(1.0, 16.0));
}

fn list(parent: &mut ChildSpawnerCommands, kit: &Kit, glyphs: &mut Assets<Glyph>, page: Page) {
    let rows = rows(page);
    let hint = match page {
        Page::Display => "Qualité : textures et distance des détails au prochain lancement.",
        Page::Daylight => "La date ne compte que pour une heure choisie. Chrono conservé.",
        Page::Controls => "Clavier / manette. Entrée, puis la nouvelle touche ou le bouton.",
        Page::Quit => "La spéciale en cours sera abandonnée.",
        _ => "",
    };
    if !hint.is_empty() {
        parent.spawn(kit.text(hint, 11.0, DIM));
        parent.spawn(size(1.0, 8.0));
    }
    // Les pages longues se tassent pour tenir sans défilement.
    let (height, gap, font) = match rows.len() {
        0..=7 => (36.0, 4.5, 14.5),
        8..=12 => (32.0, 4.0, 13.5),
        _ => (23.0, 2.5, 12.0),
    };
    for (i, action) in rows.into_iter().enumerate() {
        parent
            .spawn((
                Line(i),
                action,
                BackgroundColor(PANEL),
                BorderColor::all(EDGE),
                Node {
                    width: px(if page == Page::Telemetry { 200.0 } else { 366.0 }),
                    height: px(height),
                    margin: UiRect::bottom(px(gap)),
                    padding: px(13.0).horizontal(),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::SpaceBetween,
                    border: px(1.5).all(),
                    border_radius: BorderRadius::all(px(5.0)),
                    ..default()
                },
            ))
            .with_children(|l| {
                l.spawn((Cell::Label(i), kit.text(label(action), font, INK)));
                l.spawn(row(8.0)).with_children(|r| {
                    r.spawn((Cell::Value(i), kit.text("", font, INK)));
                    r.spawn((
                        Pointer(i),
                        Visibility::Hidden,
                        size(12.0, 14.0),
                        MaterialNode(
                            glyphs.add(Glyph::new(Shape::Chevron, Color::srgb(0.05, 0.06, 0.09))),
                        ),
                    ));
                });
            });
    }
}

/// Classement autour du joueur, puis pneus et batterie.
fn boxes(parent: &mut ChildSpawnerCommands, kit: &Kit, stage: &Stage) {
    let frame = || Node {
        width: px(366.0),
        margin: UiRect::top(px(9.0)),
        padding: UiRect::axes(px(13.0), px(8.0)),
        flex_direction: FlexDirection::Column,
        row_gap: px(4.0),
        ..default()
    };
    let race = &stage.race;
    parent.spawn(panel(frame())).with_children(|b| {
        b.spawn(kit.text("CLASSEMENT EN DIRECT", 11.5, DIM));
        if race.phase == Phase::Ready {
            b.spawn(kit.text("Disponible après le départ.", 12.5, FAINT));
            return;
        }
        let table = stage.standings.table(race.done(), race.time);
        let me = table.iter().position(|r| r.player).unwrap_or(0);
        let from = me.saturating_sub(1).min(table.len() - 3);
        for r in &table[from..from + 3] {
            let ink = if r.player { ORANGE } else { INK };
            b.spawn(row(8.0)).with_children(|l| {
                l.spawn(kit.text(format!("{}.  {}", r.rank, r.name), 13.0, ink));
                l.spawn((
                    BackgroundColor(ink.with_alpha(0.35)),
                    Node { flex_grow: 1.0, height: px(1.0), ..default() },
                ));
                l.spawn(kit.text(format_clock(r.time), 13.0, ink));
                if r.rank > 1 {
                    let gap = r.time - table[0].time;
                    l.spawn(kit.text(format!("(+{gap:.2}s)"), 13.0, RED));
                }
            });
        }
    });
    let car = &stage.car;
    let tyres = &car.condition.tyres;
    let temp = tyres.iter().map(|t| t.temp).sum::<f32>() / 4.0;
    let wear = 50.0 * (tyres[2].wear + tyres[3].wear);
    parent.spawn(panel(frame())).with_children(|b| {
        b.spawn(row(5.0)).with_children(|l| {
            let ground = car.wheels[0].surface.label().to_uppercase();
            l.spawn(kit.text("PNEUS :", 12.5, DIM));
            l.spawn(kit.text(format!("{ground} ({temp:.0}°C)"), 12.5, INK));
            l.spawn(kit.text("•  USURE ARRIÈRE :", 12.5, DIM));
            l.spawn(kit.text(format!("{wear:.0}%"), 12.5, INK));
        });
        b.spawn(row(5.0)).with_children(|l| {
            l.spawn(kit.text("BATTERIE HYBRIDE :", 12.5, DIM));
            l.spawn(kit.text(format!("{:.0}%", car.condition.battery * 100.0), 12.5, INK));
        });
    });
}

/// Aides du bas, selon le dernier périphérique touché.
fn footer(parent: &mut ChildSpawnerCommands, kit: &Kit, device: Device, page: Page) {
    const BLUES: Color = Color::srgb(0.30, 0.62, 0.95);
    let mut hints: Vec<(&str, Color, &str)> = match device {
        Device::Pad => vec![("A", GREEN, "CHOISIR"), ("B", RED, "RETOUR")],
        Device::Keyboard => vec![("Entrée", GREEN, "CHOISIR"), ("Échap", RED, "RETOUR")],
        Device::Touch => vec![("•", GREEN, "TOUCHER POUR CHOISIR")],
    };
    if page == Page::Main {
        match device {
            Device::Pad => hints.push(("X", BLUES, "RECOMMENCER")),
            Device::Keyboard => hints.push(("R", BLUES, "RECOMMENCER")),
            Device::Touch => {}
        }
    }
    match device {
        Device::Pad => hints.push(("LS", INK, "NAVIGUER")),
        Device::Keyboard => hints.push(("↑↓", INK, "NAVIGUER")),
        Device::Touch => {}
    }
    parent
        .spawn(Node { flex_direction: FlexDirection::Column, row_gap: px(10.0), ..default() })
        .with_children(|f| {
            f.spawn(rule());
            f.spawn(row(13.0)).with_children(|r| {
                for (key, color, text) in hints {
                    r.spawn(row(5.0)).with_children(|h| {
                        h.spawn((
                            BorderColor::all(color),
                            Node {
                                min_width: px(18.0),
                                height: px(18.0),
                                padding: px(4.0).horizontal(),
                                border: px(1.5).all(),
                                border_radius: BorderRadius::all(px(9.0)),
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                ..default()
                            },
                        ))
                        .with_child(kit.bold(key, 10.0, color));
                        h.spawn(kit.text(text, 11.0, INK));
                    });
                }
            });
        });
}

/// Valeurs et mise en évidence de la ligne choisie.
#[allow(clippy::type_complexity)]
fn dress(
    deck: Deck,
    mut lines: Query<(&Line, &mut BackgroundColor, &mut BorderColor)>,
    mut cells: Query<(&Cell, &mut Text, &mut TextColor)>,
    mut pointers: Query<(&Pointer, &mut Visibility)>,
) {
    if !deck.paused.0 || deck.photo.active {
        return;
    }
    let chosen = deck.focus.index;
    for (line, mut back, mut border) in &mut lines {
        let on = line.0 == chosen;
        let (fill, edge) = if on { (Color::WHITE, HOT) } else { (PANEL, EDGE) };
        if back.0 != fill {
            back.0 = fill;
            *border = BorderColor::all(edge);
        }
    }
    let rows = rows(deck.focus.page);
    for (cell, mut text, mut color) in &mut cells {
        let (Cell::Label(i) | Cell::Value(i)) = *cell;
        let dark = Color::srgb(0.05, 0.06, 0.09);
        tint(&mut color, if i == chosen { dark } else { INK });
        if *cell == Cell::Value(i)
            && let Some(action) = rows.get(i)
        {
            let value = deck.value(*action).unwrap_or_default();
            let arrows = i == chosen && !value.is_empty() && !matches!(action, Action::Bind(_));
            let value = if arrows { format!("‹   {value}   ›") } else { value };
            put(&mut text, &value);
        }
    }
    for (pointer, mut visible) in &mut pointers {
        let plain = rows.get(pointer.0).is_some_and(|a| deck.value(*a).is_none());
        let show = pointer.0 == chosen && plain;
        visible.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
    }
}

fn finish(
    paused: Res<Paused>,
    stage: Option<Res<Stage>>,
    mut banner: Single<&mut Visibility, With<FinishBanner>>,
    mut text: Single<&mut Text, With<FinishText>>,
) {
    let done = stage.filter(|s| !paused.0 && s.race.phase == Phase::Finished);
    banner.set_if_neq(if done.is_some() { Visibility::Visible } else { Visibility::Hidden });
    let Some(stage) = done else { return };
    let race = &stage.race;
    let place = stage.standings.position(race.length(), race.time);
    let splits: Vec<String> = (0..race.splits.len())
        .filter_map(|k| race.splits[k].map(|t| format!("S{} {}", k + 1, format_time(t))))
        .collect();
    let best = race.best.map_or_else(String::new, |b| format!(" · Meilleur {}", format_time(b)));
    put(
        &mut text,
        &format!(
            "Arrivée — P{place} en {}{best}\n{}\nEntrée : recommencer · Échap : menu",
            format_time(race.time),
            splits.join("  |  "),
        ),
    );
}

/// Applique la qualité choisie : anticrénelage, halo et ombres changent sur-le-champ.
fn apply_quality(
    mut commands: Commands,
    settings: Res<Settings>,
    mut quality: ResMut<Quality>,
    camera: Single<Entity, With<GameCamera>>,
    mut sun: Query<(Entity, &mut DirectionalLight)>,
    mut applied: Local<Option<[bool; 5]>>,
) {
    let effects =
        [settings.occlusion, settings.volumetrics, settings.blur, settings.aces, settings.shadows];
    // Au premier passage, les réglages enregistrés s'appliquent aussi.
    let changed = applied.replace(effects) != Some(effects);
    if *quality == settings.quality && !changed {
        return;
    }
    *quality = settings.quality;
    crate::camera::dress(&mut commands.entity(*camera), *quality, &settings);
    for (_, mut light) in &mut sun {
        light.shadow_maps_enabled = settings.shadows;
    }
    crate::scene::set_shadows(&mut commands, *quality, sun.iter().map(|(e, _)| e));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::CameraKind;
    use std::sync::Arc;

    fn app() -> App {
        let project = track_core::demo_project();
        let world = Arc::new(world_gen::generate(&project).unwrap());
        let mut app = App::new();
        app.init_resource::<Focus>()
            .init_resource::<Paused>()
            .init_resource::<Photo>()
            .init_resource::<Settings>()
            .init_resource::<Driver>()
            .init_resource::<AudioMute>()
            .init_resource::<KeyNames>()
            .init_resource::<Frozen>()
            .init_resource::<Press>()
            .init_resource::<Dial>()
            .init_resource::<Touches>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .add_message::<AppExit>()
            .insert_resource(AutoDrive(false))
            .insert_resource(CameraRig::new(CameraKind::Chase))
            .insert_resource(Stage::new(world, &project))
            .add_systems(Update, navigate);
        app.world_mut().spawn(Window::default());
        app.world_mut().spawn((GameCamera, Transform::default()));
        app
    }

    fn send(app: &mut App, press: Press) {
        app.insert_resource(press);
        app.update();
        app.insert_resource(Press::default());
    }

    #[test]
    fn every_entry_does_something() {
        let mut app = app();
        app.world_mut().resource_mut::<Driver>().pause = true;
        app.update();
        assert!(app.world().resource::<Paused>().0);
        let ok = Press { ok: true, ..default() };
        // Chaque page s'ouvre depuis le menu et rend la main.
        for (i, action) in rows(Page::Main).into_iter().enumerate() {
            let Action::Open(page) = action else { continue };
            app.world_mut().resource_mut::<Focus>().index = i;
            send(&mut app, ok);
            assert_eq!(app.world().resource::<Focus>().page, page);
            assert_eq!(app.world().resource::<Photo>().active, page == Page::Photo);
            send(&mut app, Press { back: true, ..default() });
            assert_eq!(app.world().resource::<Focus>().page, Page::Main);
            assert_eq!(app.world().resource::<Focus>().index, i);
            assert!(!app.world().resource::<Photo>().active);
        }
        // Les réglages changent bien de valeur dans un sens puis dans l'autre.
        for page in [Page::Options, Page::Daylight, Page::Display, Page::Controls] {
            for (i, action) in rows(page).into_iter().enumerate() {
                let read = |app: &mut App| {
                    app.world_mut().run_system_cached_with(value_of, action).unwrap()
                };
                app.world_mut().resource_mut::<Focus>().open(page);
                app.world_mut().resource_mut::<Focus>().index = i;
                let Some(before) = read(&mut app) else { continue };
                if let Action::Bind(act) = action {
                    send(&mut app, ok);
                    assert_eq!(app.world().resource::<Focus>().capture, Some(act));
                    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Numpad5);
                    app.update();
                    app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset_all();
                    assert_eq!(app.world().resource::<Settings>().key(act), KeyCode::Numpad5);
                    continue;
                }
                send(&mut app, Press { horizontal: -1, ..default() });
                let changed = read(&mut app).unwrap();
                assert_ne!(changed, before, "{action:?}");
                send(&mut app, Press { horizontal: 1, ..default() });
                assert_eq!(read(&mut app).unwrap(), before, "{action:?}");
            }
        }
        app.world_mut().resource_mut::<Focus>().open(Page::Quit);
        send(&mut app, ok);
        assert_eq!(app.world().resource::<Messages<AppExit>>().len(), 1);
        app.world_mut().resource_mut::<Focus>().open(Page::Main);
        app.world_mut().resource_mut::<Focus>().index = 0;
        send(&mut app, ok);
        assert!(!app.world().resource::<Paused>().0);
    }

    fn value_of(In(action): In<Action>, deck: Deck) -> Option<String> {
        deck.value(action)
    }
}
