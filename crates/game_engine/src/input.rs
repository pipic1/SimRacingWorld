//! Clavier, manette et commandes tactiles.
//!
//! Les touches sont repérées par leur position physique : `KeyW/A/S/D` désigne ZQSD sur
//! un clavier AZERTY et WASD sur un QWERTY, sans réglage. De même la paire
//! « à gauche / à droite de Z » donne A/E ou Q/E pour la boîte.

use crate::camera::CameraRig;
use crate::stage::{Stage, Tick};
use crate::vehicle::Controls;
use bevy::prelude::*;

/// Intentions du pilote accumulées depuis la dernière étape de simulation.
#[derive(Resource, Default)]
pub struct Driver {
    controls: Controls,
    pub reset: bool,
}

impl Driver {
    pub fn take_controls(&mut self) -> Controls {
        let c = self.controls;
        self.controls.shift_up = false;
        self.controls.shift_down = false;
        c
    }
}

#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum TouchButton {
    Left,
    Right,
    Gas,
    Brake,
    Handbrake,
    Camera,
    Reset,
}

pub struct InputPlugin;

impl Plugin for InputPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Driver>()
            .add_systems(Update, (spawn_touch_ui, read).chain().in_set(Tick::Input))
            .add_systems(Update, quit);
    }
}

fn quit(keys: Res<ButtonInput<KeyCode>>, mut exit: MessageWriter<AppExit>) {
    // `BrowserBack` est le bouton Retour d'Android.
    if keys.any_just_pressed([KeyCode::Escape, KeyCode::BrowserBack]) {
        exit.write(AppExit::Success);
    }
}

fn read(
    keys: Res<ButtonInput<KeyCode>>,
    pads: Query<&Gamepad>,
    touches: Res<Touches>,
    mut buttons: Query<(
        &TouchButton,
        &ComputedNode,
        &UiGlobalTransform,
        &mut BackgroundColor,
    )>,
    window: Single<&Window>,
    mut driver: ResMut<Driver>,
    mut rig: ResMut<CameraRig>,
) {
    let axis = |neg: &[KeyCode], pos: &[KeyCode]| {
        keys.any_pressed(pos.iter().copied()) as i8 as f32
            - keys.any_pressed(neg.iter().copied()) as i8 as f32
    };
    let mut steer = axis(&[KeyCode::KeyA, KeyCode::ArrowLeft], &[KeyCode::KeyD, KeyCode::ArrowRight]);
    let mut gas = axis(&[], &[KeyCode::KeyW, KeyCode::ArrowUp]);
    let mut brake = axis(&[], &[KeyCode::KeyS, KeyCode::ArrowDown]);
    let mut handbrake = keys.pressed(KeyCode::Space);
    let mut up = keys.just_pressed(KeyCode::KeyE);
    let mut down = keys.just_pressed(KeyCode::KeyQ);
    let mut manual = keys.just_pressed(KeyCode::KeyT);
    let mut camera = keys.just_pressed(KeyCode::KeyC);
    let mut reset = keys.just_pressed(KeyCode::KeyR);

    for pad in &pads {
        let x = pad.left_stick().x + pad.dpad().x;
        // Zone morte puis réponse progressive autour du centre.
        let x = ((x.abs() - 0.08) / 0.92).clamp(0.0, 1.0).powf(1.4).copysign(x);
        if x != 0.0 {
            steer = x;
        }
        gas = gas.max(pad.get(GamepadButton::RightTrigger2).unwrap_or(0.0));
        brake = brake.max(pad.get(GamepadButton::LeftTrigger2).unwrap_or(0.0));
        handbrake |= pad.pressed(GamepadButton::South);
        up |= pad.just_pressed(GamepadButton::RightTrigger);
        down |= pad.just_pressed(GamepadButton::LeftTrigger);
        manual |= pad.just_pressed(GamepadButton::West);
        camera |= pad.just_pressed(GamepadButton::North);
        reset |= pad.just_pressed(GamepadButton::Select);
    }

    let scale = window.scale_factor();
    for (button, node, at, mut color) in &mut buttons {
        let hit = |p: Vec2| node.contains_point(*at, p * scale);
        let held = touches.iter().any(|t| hit(t.position()));
        let tapped = touches.iter_just_pressed().any(|t| hit(t.position()));
        color.0 = Color::srgba(1.0, 1.0, 1.0, if held { 0.38 } else { 0.14 });
        match button {
            TouchButton::Left if held => steer = -1.0,
            TouchButton::Right if held => steer = 1.0,
            TouchButton::Gas if held => gas = 1.0,
            TouchButton::Brake if held => brake = 1.0,
            TouchButton::Handbrake => handbrake |= held,
            TouchButton::Camera => camera |= tapped,
            TouchButton::Reset => reset |= tapped,
            _ => {}
        }
    }

    let c = &mut driver.controls;
    (c.throttle, c.brake, c.steer, c.handbrake) = (gas, brake, steer.clamp(-1.0, 1.0), handbrake);
    c.shift_up |= up;
    c.shift_down |= down;
    c.manual ^= manual;
    driver.reset |= reset;
    if camera {
        rig.next_kind();
    }
}

/// Boutons à l'écran : d'emblée sur Android, au premier contact ailleurs.
fn spawn_touch_ui(
    mut commands: Commands,
    touches: Res<Touches>,
    stage: Res<Stage>,
    existing: Query<(), With<TouchButton>>,
) {
    let wanted = cfg!(target_os = "android") || touches.any_just_pressed();
    if !wanted || !existing.is_empty() || stage.world.line.length <= 0.0 {
        return;
    }
    // (bouton, libellé, côté droit, marge latérale, marge basse, taille) en % de hauteur.
    let layout = [
        (TouchButton::Left, "<", false, 4.0, 6.0, 24.0),
        (TouchButton::Right, ">", false, 31.0, 6.0, 24.0),
        (TouchButton::Gas, "GAZ", true, 4.0, 6.0, 26.0),
        (TouchButton::Brake, "FREIN", true, 33.0, 6.0, 21.0),
        (TouchButton::Handbrake, "MAIN", true, 5.0, 36.0, 17.0),
        (TouchButton::Camera, "CAM", true, 25.0, 38.0, 12.0),
        (TouchButton::Reset, "RESET", true, 40.0, 38.0, 12.0),
    ];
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
        commands
            .spawn((button, node, BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.14))))
            .with_child((
                Text::new(label),
                TextFont::from_font_size(FontSize::Vh(size * 0.17)),
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.85)),
            ));
    }
}
