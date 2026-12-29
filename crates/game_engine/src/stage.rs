//! Partie en cours : monde chargé, voiture, chronomètre.

use crate::autopilot::Autopilot;
use crate::collision::ColliderGrid;
use crate::input::Driver;
use crate::race::Race;
use crate::vehicle::{Controls, Vehicle};
use bevy::prelude::*;
use std::sync::Arc;
use track_core::SunPreset;
use world_gen::World as RallyWorld;

/// Existe dès que le premier monde est chargé.
#[derive(Resource)]
pub struct Stage {
    pub world: Arc<RallyWorld>,
    pub obstacles: ColliderGrid,
    pub car: Vehicle,
    pub race: Race,
    pub name: String,
    pub attributions: Vec<String>,
    pub sun: SunPreset,
    pub pilot: Autopilot,
    /// Dernières commandes appliquées, pour l'affichage.
    pub controls: Controls,
}

/// Active le pilote automatique.
#[derive(Resource, Clone, Copy)]
pub struct AutoDrive(pub bool);

/// Fige la simulation (capture d'image).
#[derive(Resource, Default)]
pub struct Frozen(pub bool);

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum Tick {
    Input,
    Drive,
    Show,
}

pub struct StagePlugin {
    pub autopilot: bool,
}

impl Plugin for StagePlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(AutoDrive(self.autopilot))
            .init_resource::<Frozen>()
            .configure_sets(
                Update,
                (Tick::Input, Tick::Drive, Tick::Show)
                    .chain()
                    .run_if(resource_exists::<Stage>),
            )
            .add_systems(Update, drive.in_set(Tick::Drive));
    }
}

impl Stage {
    pub fn new(world: Arc<RallyWorld>, name: String, attributions: Vec<String>) -> Self {
        let start = world.markers.start;
        let car = Vehicle::spawn(&*world, start.pos[0], start.pos[2], start.heading);
        let gate = middle(&world.markers.start_line);
        let along = |p: [f32; 2], or: f32| {
            world.line.nearest(p[0], p[1], 50.0).map_or(or, |n| n.distance)
        };
        let gate = along(gate, 0.0);
        let mut race = Race::new(&world.line, gate, world.finish_distance());
        race.relocate(along([start.pos[0], start.pos[2]], gate));
        Self {
            obstacles: ColliderGrid::new(&world.colliders),
            pilot: Autopilot::new(&world.line),
            world,
            car,
            race,
            name,
            attributions,
            sun: SunPreset::default(),
            controls: Controls::default(),
        }
    }

    /// Reprend la position de la voiture d'une version précédente du monde, si elle
    /// est encore près de la route.
    pub fn resume(&mut self, old: &Self) {
        let p = old.car.pos;
        let Some(near) = self.world.line.nearest(p.x, p.z, 25.0) else { return };
        let fwd = old.car.forward();
        self.car = Vehicle::spawn(&*self.world, p.x, p.z, fwd.x.atan2(-fwd.z));
        self.race.relocate(near.distance);
    }

    /// Replace la voiture à l'arrêt, sur l'axe, dans le sens de la course.
    pub fn place(&mut self, distance: f32) {
        let s = self.world.line.sample_at(distance);
        self.car = Vehicle::spawn(&*self.world, s.pos[0], s.pos[2], s.heading());
        self.race.relocate(s.distance);
    }

    pub fn reset_to_road(&mut self) {
        let p = self.car.pos;
        let distance = self.world.line.nearest(p.x, p.z, 500.0).map(|n| n.distance);
        self.place(distance.unwrap_or(self.race.distance));
    }

    pub fn autopilot(&mut self, dt: f32) -> Controls {
        self.pilot.drive(&self.car, &self.world.line, dt)
    }

    pub fn advance(&mut self, dt: f32, controls: Controls) {
        self.controls = controls;
        self.car.advance(dt, &controls, &*self.world, &self.obstacles);
        let p = self.car.pos;
        if let Some(near) = self.world.line.nearest(p.x, p.z, 60.0) {
            self.race.update(near.distance, dt);
        }
        if p.y < self.world.ground(p.x, p.z).height - 15.0 {
            self.reset_to_road();
        }
    }
}

fn middle(gate: &[world_gen::Marker; 2]) -> [f32; 2] {
    let [a, b] = gate.map(|m| m.pos);
    [0.5 * (a[0] + b[0]), 0.5 * (a[2] + b[2])]
}

fn drive(
    time: Res<Time>,
    auto: Res<AutoDrive>,
    frozen: Res<Frozen>,
    mut driver: ResMut<Driver>,
    mut stage: ResMut<Stage>,
) {
    if frozen.0 {
        return;
    }
    if std::mem::take(&mut driver.reset) {
        stage.reset_to_road();
    }
    let dt = time.delta_secs().min(0.1);
    // Le pilote automatique rend la main dès que le joueur touche aux commandes.
    let input = driver.take_controls();
    let idle = input.throttle < 0.05 && input.brake < 0.05 && !input.handbrake;
    let controls = if auto.0 && idle { stage.autopilot(dt) } else { input };
    stage.advance(dt, controls);
}
