//! Clavier, manette et commandes tactiles.
//!
//! Les touches sont repérées par leur position physique : `KeyW/A/S/D` désigne ZQSD sur
//! un clavier AZERTY et WASD sur un QWERTY, sans réglage. Elles se réassignent dans le
//! menu ; les flèches restent toujours actives.

use crate::camera::CameraRig;
use crate::menu::Paused;
use crate::settings::{Act, Settings, key_label};
use crate::stage::{Frozen, Stage, Tick};
use crate::vehicle::Controls;
use bevy::input::gamepad::{GamepadRumbleIntensity, GamepadRumbleRequest};
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use std::time::Duration;
use track_core::SurfaceType;

/// Intentions du pilote accumulées depuis la dernière étape de simulation.
#[derive(Resource, Default)]
pub struct Driver {
    controls: Controls,
    pub reset: bool,
    pub pause: bool,
    pub mute: bool,
    pub restart: bool,
}

/// Dernier périphérique utilisé : adapte les aides à l'écran.
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    #[default]
    Keyboard,
    Pad,
    Touch,
}

/// Commandes tactiles affichées : l'affichage leur laisse la place.
#[derive(Resource, Default)]
pub struct TouchUi {
    pub shown: bool,
    /// Les afficher sans attendre un contact.
    pub force: bool,
}

/// Racine des boutons tactiles, masquée avec les menus.
#[derive(Component)]
struct TouchRoot;

impl Driver {
    pub fn take_controls(&mut self) -> Controls {
        let c = self.controls;
        self.controls.shift_up = false;
        self.controls.shift_down = false;
        self.controls.boost = false;
        c
    }

    pub fn set_manual(&mut self, manual: bool) {
        self.controls.manual = manual;
    }

    pub fn is_manual(&self) -> bool {
        self.controls.manual
    }
}

/// Ce qui est gravé sur chaque touche, appris à la frappe : la position physique ne dit
/// pas si le clavier est AZERTY ou QWERTY.
#[derive(Resource, Default)]
pub struct KeyNames(HashMap<KeyCode, String>);

impl KeyNames {
    pub fn label(&self, key: KeyCode) -> &str {
        self.0.get(&key).map_or_else(|| key_label(key), String::as_str)
    }
}

fn learn(mut events: MessageReader<KeyboardInput>, mut names: ResMut<KeyNames>) {
    for event in events.read() {
        if let Key::Character(c) = &event.logical_key
            && !c.trim().is_empty()
            && names.0.get(&event.key_code).is_none_or(|n| *n != c.to_uppercase())
        {
            names.0.insert(event.key_code, c.to_uppercase());
        }
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TouchButton {
    Left,
    Right,
    Gas,
    Brake,
    Handbrake,
    Boost,
    Camera,
    Reset,
    Pause,
}

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Driver>()
            .init_resource::<Device>()
            .init_resource::<TouchUi>()
            .init_resource::<KeyNames>()
            .add_systems(PreUpdate, (detect, learn).after(bevy::input::InputSystems))
            .add_systems(Update, (spawn_touch_ui, read).chain().in_set(Tick::Input))
            .add_systems(Update, rumble.in_set(Tick::Show))
            .add_systems(Update, global_keys);
    }
}

fn detect(
    mut device: ResMut<Device>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    touches: Res<Touches>,
    pads: Query<&Gamepad>,
) {
    let pad = pads.iter().any(|p| {
        p.get_just_pressed().next().is_some()
            || p.left_stick().length().max(p.dpad().length()) > 0.5
    });
    let now = if touches.any_just_pressed() {
        Device::Touch
    } else if pad {
        Device::Pad
    } else if keys.get_just_pressed().next().is_some() || mouse.get_just_pressed().next().is_some()
    {
        Device::Keyboard
    } else {
        return;
    };
    device.set_if_neq(now);
}

/// Touches globales actives même en pause.
fn global_keys(
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    paused: Res<Paused>,
    intro: Res<crate::intro::Intro>,
    mut settings: ResMut<Settings>,
    mut driver: ResMut<Driver>,
) {
    if intro.is_blocking() {
        return;
    }
    // `BrowserBack` est le bouton Retour d'Android.
    if keys.any_just_pressed([KeyCode::Escape, KeyCode::BrowserBack])
        || pads.iter().any(|p| p.just_pressed(GamepadButton::Start))
    {
        driver.pause = true;
    }
    // En pause, les touches servent à naviguer ou à être réassignées.
    if paused.0 {
        return;
    }
    let tapped = |act: Act| {
        keys.just_pressed(settings.key(act))
            || settings.pad(act).is_some_and(|b| pads.iter().any(|p| p.just_pressed(b)))
    };
    let (mute, line, hud) = (tapped(Act::Mute), tapped(Act::Line), tapped(Act::Hud));
    if mute {
        driver.mute = true;
    }
    if line {
        settings.line = !settings.line;
        settings.save();
    }
    if hud {
        settings.hud = settings.hud.next();
        settings.save();
    }
    if keys.just_pressed(KeyCode::Enter) {
        driver.restart = true;
    }
}

#[allow(clippy::too_many_arguments)]
fn read(
    paused: Res<Paused>,
    settings: Res<Settings>,
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    touches: Res<Touches>,
    mut buttons: Query<(&TouchButton, &ComputedNode, &UiGlobalTransform, &mut BackgroundColor)>,
    window: Single<&Window>,
    mut driver: ResMut<Driver>,
    mut rig: ResMut<CameraRig>,
) {
    if paused.0 {
        return;
    }
    let held = |act: Act, arrow: Option<KeyCode>| {
        (keys.pressed(settings.key(act)) || arrow.is_some_and(|k| keys.pressed(k))) as i8 as f32
    };
    let sharp = settings.sensitivity;
    let mut steer = (held(Act::Right, Some(KeyCode::ArrowRight))
        - held(Act::Left, Some(KeyCode::ArrowLeft)))
        * sharp;
    let mut gas = held(Act::Throttle, Some(KeyCode::ArrowUp));
    let mut brake = held(Act::Brake, Some(KeyCode::ArrowDown));
    let mut handbrake = keys.pressed(settings.key(Act::Handbrake));

    let mut look = Vec2::ZERO;
    for pad in &pads {
        // Stick droit : regarder autour de soi.
        let stick = pad.right_stick();
        let far = stick.length();
        let reach = ((far - settings.deadzone) / (1.0 - settings.deadzone)).clamp(0.0, 1.0);
        look += stick.normalize_or_zero() * reach.powf(1.3);
        let get = |act| settings.pad(act).and_then(|b| pad.get(b)).unwrap_or(0.0);
        let x = pad.left_stick().x;
        // Zone morte puis réponse progressive autour du centre.
        let dead = settings.deadzone;
        let x = ((x.abs() - dead) / (1.0 - dead)).clamp(0.0, 1.0).powf(1.4).copysign(x)
            + get(Act::Right)
            - get(Act::Left);
        if x != 0.0 {
            steer = x * sharp;
        }
        gas = gas.max(get(Act::Throttle));
        brake = brake.max(get(Act::Brake));
        handbrake |= get(Act::Handbrake) > 0.5;
    }
    rig.look = look;
    let tap = |act: Act| {
        keys.just_pressed(settings.key(act))
            || settings.pad(act).is_some_and(|b| pads.iter().any(|p| p.just_pressed(b)))
    };
    let (up, down, manual) = (tap(Act::ShiftUp), tap(Act::ShiftDown), tap(Act::Gearbox));
    let (mut camera, mut reset, mut boost) = (tap(Act::Camera), tap(Act::Reset), tap(Act::Boost));

    let scale = window.scale_factor();
    for (button, node, at, mut color) in &mut buttons {
        let hit = |p: Vec2| node.contains_point(*at, p * scale);
        let held = touches.iter().any(|t| hit(t.position()));
        let tapped = touches.iter_just_pressed().any(|t| hit(t.position()));
        let wanted = Color::srgba(1.0, 1.0, 1.0, if held { 0.38 } else { 0.14 });
        if color.0 != wanted {
            color.0 = wanted;
        }
        match button {
            TouchButton::Left if held => steer = -sharp,
            TouchButton::Right if held => steer = sharp,
            TouchButton::Gas if held => gas = 1.0,
            TouchButton::Brake if held => brake = 1.0,
            TouchButton::Handbrake => handbrake |= held,
            TouchButton::Boost => boost |= tapped,
            TouchButton::Camera => camera |= tapped,
            TouchButton::Reset => reset |= tapped,
            TouchButton::Pause => driver.pause |= tapped,
            _ => {}
        }
    }

    let c = &mut driver.controls;
    (c.throttle, c.brake, c.steer, c.handbrake) = (gas, brake, steer.clamp(-1.0, 1.0), handbrake);
    c.shift_up |= up;
    c.shift_down |= down;
    c.boost |= boost;
    c.manual ^= manual;
    driver.reset |= reset;
    if camera {
        rig.next_kind();
    }
}

/// Vibrations manette : chocs, sol meuble, glisse des pneus et passage de rapport.
#[allow(clippy::too_many_arguments)]
fn rumble(
    time: Res<Time>,
    stage: Res<Stage>,
    frozen: Res<Frozen>,
    paused: Res<Paused>,
    pads: Query<Entity, With<Gamepad>>,
    mut writer: MessageWriter<GamepadRumbleRequest>,
    mut acc: Local<f32>,
    mut last_impact: Local<f32>,
    mut impact_pulse: Local<f32>,
    mut last_gear: Local<i8>,
    mut stopped: Local<bool>,
) {
    let dt = time.delta_secs();
    if stage.car.impact < *last_impact {
        *last_impact = 0.0;
    } else if stage.car.impact > *last_impact {
        let strength = ((stage.car.impact - *last_impact) / 12.0).clamp(0.15, 1.0);
        *impact_pulse = impact_pulse.max(strength);
        *last_impact = stage.car.impact;
    }
    *impact_pulse = (*impact_pulse - dt / 0.25).max(0.0);

    if frozen.0 || paused.0 {
        if !*stopped {
            for gamepad in &pads {
                writer.write(GamepadRumbleRequest::Stop { gamepad });
            }
            *stopped = true;
        }
        return;
    }

    *acc += dt;
    if *acc < 0.05 {
        return;
    }
    *acc = 0.0;

    let car = &stage.car;
    let speed = car.vel.length();
    let shift_bump =
        if *last_gear != 0 && car.gear != *last_gear && speed > 5.0 { 0.35 } else { 0.0 };
    *last_gear = car.gear;

    let mut loose = 0.0f32;
    let mut max_slip = 0.0f32;
    for w in &car.wheels {
        if !w.grounded {
            continue;
        }
        let factor = match w.surface {
            SurfaceType::Asphalt => 0.0,
            SurfaceType::Gravel => 1.0,
            SurfaceType::Dirt => 0.85,
            SurfaceType::Grass => 0.6,
        };
        loose += factor * 0.25;
        max_slip = max_slip.max((w.slip_speed - 2.0).max(0.0));
    }
    let loose_roll = loose * (speed / 32.0).clamp(0.0, 1.0);
    let high_rpm = ((car.rpm - 5_800.0) / 1_400.0).clamp(0.0, 1.0);

    let strong_motor = (*impact_pulse + loose_roll * 0.35 + shift_bump).clamp(0.0, 1.0);
    let weak_motor = (max_slip / 14.0 * 0.7 + high_rpm * 0.15).clamp(0.0, 1.0);

    if strong_motor > 0.02 || weak_motor > 0.02 {
        *stopped = false;
        let intensity = GamepadRumbleIntensity { strong_motor, weak_motor };
        for gamepad in &pads {
            writer.write(GamepadRumbleRequest::Stop { gamepad });
            writer.write(GamepadRumbleRequest::Add {
                gamepad,
                intensity,
                duration: Duration::from_millis(85),
            });
        }
    } else if !*stopped {
        for gamepad in &pads {
            writer.write(GamepadRumbleRequest::Stop { gamepad });
        }
        *stopped = true;
    }
}

/// Boutons à l'écran : d'emblée sur Android, au premier contact ailleurs.
fn spawn_touch_ui(
    mut commands: Commands,
    touches: Res<Touches>,
    paused: Res<Paused>,
    mut ui: ResMut<TouchUi>,
    mut root: Query<&mut Visibility, With<TouchRoot>>,
) {
    if let Ok(mut visible) = root.single_mut() {
        visible.set_if_neq(if paused.0 { Visibility::Hidden } else { Visibility::Inherited });
        return;
    }
    if !(cfg!(target_os = "android") || ui.force || touches.any_just_pressed()) || ui.shown {
        return;
    }
    ui.shown = true;
    // (bouton, libellé, côté droit, marge latérale, marge basse, taille) en % de hauteur.
    let layout = [
        (TouchButton::Left, "<", false, 4.0, 6.0, 24.0),
        (TouchButton::Right, ">", false, 31.0, 6.0, 24.0),
        (TouchButton::Boost, "BOOST", false, 5.0, 35.0, 15.0),
        (TouchButton::Pause, "II", false, 25.0, 36.0, 11.0),
        (TouchButton::Gas, "GAZ", true, 4.0, 6.0, 26.0),
        (TouchButton::Brake, "FREIN", true, 33.0, 6.0, 21.0),
        (TouchButton::Handbrake, "MAIN", true, 5.0, 35.0, 15.0),
        (TouchButton::Camera, "CAM", true, 24.0, 36.0, 11.0),
        (TouchButton::Reset, "RESET", true, 38.0, 36.0, 11.0),
    ];
    let full = Node {
        position_type: PositionType::Absolute,
        width: Val::Percent(100.0),
        height: Val::Percent(100.0),
        ..default()
    };
    commands.spawn((TouchRoot, Visibility::Inherited, full)).with_children(|root| {
        for (button, label, right, side, bottom, size) in layout {
            let mut node = Node {
                position_type: PositionType::Absolute,
                bottom: Val::Vh(bottom),
                width: Val::Vh(size),
                height: Val::Vh(size),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Percent(50.0)),
                ..default()
            };
            if right {
                node.right = Val::Vh(side);
            } else {
                node.left = Val::Vh(side);
            }
            root.spawn((button, node, BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.14))))
                .with_child((
                    Text::new(label),
                    TextFont::from_font_size(FontSize::Vh(size * 0.17)),
                    TextColor(Color::srgba(1.0, 1.0, 1.0, 0.85)),
                ));
        }
    });
}
