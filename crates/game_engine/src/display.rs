//! Fenêtre : plein écran et synchronisation verticale, depuis les réglages ou par F11.

use crate::settings::Settings;
use bevy::prelude::*;
use bevy::window::{MonitorSelection, PresentMode, PrimaryWindow, WindowMode};

/// Mode de fenêtre et cadence d'affichage voulus par le joueur. Plein écran sans bordure : il
/// garde la définition du bureau et n'empêche pas de changer d'application.
pub fn wanted(settings: &Settings) -> (WindowMode, PresentMode) {
    (
        if settings.fullscreen {
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        } else {
            WindowMode::Windowed
        },
        if settings.vsync { PresentMode::AutoVsync } else { PresentMode::AutoNoVsync },
    )
}

fn toggle(keys: Res<ButtonInput<KeyCode>>, mut settings: ResMut<Settings>) {
    if keys.just_pressed(KeyCode::F11) {
        settings.fullscreen ^= true;
        settings.save();
    }
}

fn apply(settings: Res<Settings>, mut window: Single<&mut Window, With<PrimaryWindow>>) {
    let (mode, present) = wanted(&settings);
    if window.mode != mode {
        window.mode = mode;
    }
    if window.present_mode != present {
        window.present_mode = present;
    }
}

pub struct DisplayPlugin;

impl Plugin for DisplayPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (toggle, apply.run_if(resource_changed::<Settings>)).chain());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f11_toggles_fullscreen() {
        let mut app = App::new();
        app.init_resource::<Settings>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins(DisplayPlugin);
        let window = app.world_mut().spawn((Window::default(), PrimaryWindow)).id();
        let mut full = |press: bool| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            if press {
                keys.press(KeyCode::F11);
            }
            app.update();
            app.world().get::<Window>(window).unwrap().mode != WindowMode::Windowed
        };
        assert_eq!([full(false), full(true), full(false), full(true)], [false, true, true, false]);
    }
}
