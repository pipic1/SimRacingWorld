//! Partie en cours : monde chargé, voiture, chronomètre.

use crate::autopilot::Autopilot;
use crate::collision::ColliderGrid;
use crate::input::Driver;
use crate::menu::Paused;
use crate::pacenotes::Pacenotes;
use crate::race::Race;
use crate::splits::Standings;
use crate::telemetry::Telemetry;
use crate::vehicle::{Controls, Vehicle};
use bevy::prelude::*;
use std::sync::Arc;
use track_core::{LatLon, SunPreset, TrackProject};
use world_gen::World as RallyWorld;

/// Existe dès que le premier monde est chargé.
#[derive(Resource)]
pub struct Stage {
    pub world: Arc<RallyWorld>,
    pub obstacles: ColliderGrid,
    pub car: Vehicle,
    pub race: Race,
    pub pacenotes: Pacenotes,
    pub headlight_lumens: f32,
    pub name: String,
    pub region: String,
    pub sun: SunPreset,
    /// Sinus de la hauteur du soleil, négatif la nuit.
    pub sun_height: f32,
    /// Lieu de la spéciale, pour la saison.
    place: LatLon,
    pub standings: Standings,
    pub telemetry: Telemetry,
    /// Sources des données, texte complet.
    pub attributions: String,
    /// Les mêmes en une ligne courte.
    pub credits: String,
    pub pilot: Autopilot,
    /// Dernières commandes appliquées, pour l'affichage.
    pub controls: Controls,
    /// Tampon réutilisé par la détection d'obstacles (évite une allocation par image).
    near_buf: Vec<world_gen::Collider>,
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
            .insert_resource(Time::<Fixed>::from_hz(120.0))
            .configure_sets(
                Update,
                (Tick::Input, Tick::Drive, Tick::Show).chain().run_if(resource_exists::<Stage>),
            )
            .add_systems(FixedUpdate, drive.run_if(resource_exists::<Stage>));
    }
}

/// Puissance des phares selon la hauteur du soleil (degrés). La nuit, rampe de projecteurs des
/// spéciales nocturnes : eux seuls montrent la route.
fn beam(height: f32) -> f32 {
    const AT: [(f32, f32); 5] =
        [(40.0, 0.0), (22.0, 140_000.0), (11.0, 450_000.0), (0.0, 700_000.0), (-8.0, NIGHT_BEAM)];
    match AT.iter().position(|p| height >= p.0) {
        Some(0) => 0.0,
        Some(k) => {
            let (high, low) = (AT[k - 1], AT[k]);
            low.1 + (high.1 - low.1) * (height - low.0) / (high.0 - low.0)
        }
        None => NIGHT_BEAM,
    }
}

pub const NIGHT_BEAM: f32 = 1_700_000.0;

impl Stage {
    pub fn new(world: Arc<RallyWorld>, project: &TrackProject) -> Self {
        let start = world.markers.start;
        let car = Vehicle::spawn(&*world, start.pos[0], start.pos[2], start.heading);
        let mut race = Race::new(&world.line, world.start_distance(), world.finish_distance());
        let before = world.line.nearest(start.pos[0], start.pos[2], 50.0);
        race.relocate(before.map_or(0.0, |n| n.distance));
        let headlight_lumens = match project.biome.sun {
            SunPreset::GoldenHour | SunPreset::Overcast => 450_000.0,
            SunPreset::Morning => 140_000.0,
            SunPreset::Noon => 0.0,
            SunPreset::Clock { .. } => beam(project.biome.sun.sun_angles_deg(project.origin).1),
        };
        let standings = Standings::build(&world.line, world.start_distance(), &race, project.seed);
        let mut stage = Self {
            obstacles: ColliderGrid::new(&world.colliders),
            pilot: Autopilot::new(&world.line),
            pacenotes: Pacenotes::build(&world.line),
            headlight_lumens,
            world,
            car,
            race,
            name: project.name.clone(),
            region: [&project.region, &project.country]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim())
                .collect::<Vec<_>>()
                .join(", "),
            sun: project.biome.sun,
            sun_height: project.biome.sun.sun_angles_deg(project.origin).1.to_radians().sin(),
            place: project.origin,
            standings,
            telemetry: Telemetry::default(),
            attributions: project.attributions.join("\n"),
            credits: credits(project),
            controls: Controls::default(),
            near_buf: Vec::with_capacity(64),
        };
        stage.car.condition.air = stage.air();
        stage
    }

    /// Température de l'air : heure du jour, puis −6,5 °C par kilomètre d'altitude.
    pub fn air(&self) -> f32 {
        let sea = match self.sun {
            SunPreset::Morning => 13.0,
            SunPreset::Noon => 25.0,
            SunPreset::GoldenHour => 20.0,
            SunPreset::Overcast => 12.0,
            SunPreset::Clock { day, .. } => {
                // Saisons tempérées, inversées au sud ; le minimum tombe fin janvier.
                let year = (day as f32 - 25.0) / 365.0 * std::f32::consts::TAU;
                let season = -year.cos() * self.place.lat.signum() as f32;
                10.0 + 8.0 * season + 8.0 * self.sun_height.max(-0.25)
            }
        };
        sea - 0.0065 * self.car.pos.y
    }

    /// Température du sol, réchauffé par le soleil.
    pub fn road(&self) -> f32 {
        let gain = match self.sun {
            SunPreset::Morning => 3.0,
            SunPreset::Noon => 14.0,
            SunPreset::GoldenHour => 6.0,
            SunPreset::Overcast => 1.0,
            SunPreset::Clock { .. } => 16.0 * self.sun_height.max(-0.08),
        };
        self.air() + gain
    }

    /// Recommence la spéciale depuis le départ en conservant les records.
    pub fn restart(&mut self) {
        let start = self.world.markers.start;
        self.car = Vehicle::spawn(&*self.world, start.pos[0], start.pos[2], start.heading);
        let before = self.world.line.nearest(start.pos[0], start.pos[2], 50.0);
        self.race.restart(before.map_or(0.0, |n| n.distance));
        self.controls = Controls::default();
        self.telemetry = Telemetry::default();
    }

    /// Poursuit la course d'un monde identique dont seule la lumière a changé.
    pub fn keep(&mut self, old: &Self) {
        self.car = old.car.clone();
        self.race = old.race.clone();
        self.telemetry = old.telemetry.clone();
        self.car.condition.air = self.air();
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
        // Replacer la voiture ne la répare pas.
        let condition = self.car.condition.clone();
        self.car = Vehicle::spawn(&*self.world, s.pos[0], s.pos[2], s.heading());
        self.car.condition = condition;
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
        self.car.condition.air = self.air();
        self.car
            .advance_with_buf(dt, &controls, &*self.world, &self.obstacles, &mut self.near_buf);
        let p = self.car.pos;
        if let Some(near) = self.world.line.nearest(p.x, p.z, 60.0) {
            self.race.update(near.distance, dt);
        }
        self.telemetry.record(&self.race, &self.car, &controls);
        if p.y < self.world.ground(p.x, p.z).height - 15.0 {
            self.reset_to_road();
        }
    }
}

/// Relief et données OpenStreetMap, si le projet en contient.
fn credits(project: &TrackProject) -> String {
    let brief = |a: &String| a.split([',', '(', '.']).next().unwrap_or(a).trim().to_owned();
    let mut parts: Vec<String> = project
        .attributions
        .iter()
        .filter(|a| a.starts_with("Relief") || a.starts_with("Imagerie"))
        .map(brief)
        .collect();
    if project.features.iter().any(|f| f.osm_id > 0) {
        parts.push("© OpenStreetMap contributors".into());
    }
    parts.join(" · ")
}

#[allow(clippy::too_many_arguments)]
fn drive(
    time: Res<Time<Fixed>>,
    auto: Res<AutoDrive>,
    frozen: Res<Frozen>,
    paused: Res<Paused>,
    intro: Res<crate::intro::Intro>,
    mut driver: ResMut<Driver>,
    mut stage: ResMut<Stage>,
) {
    if frozen.0 || paused.0 || intro.is_blocking() {
        return;
    }
    if std::mem::take(&mut driver.reset) {
        stage.reset_to_road();
    }
    let dt = time.delta_secs().min(0.05);
    // Le pilote automatique rend la main dès que le joueur touche aux commandes.
    let input = driver.take_controls();
    let idle = input.throttle < 0.05 && input.brake < 0.05 && !input.handbrake;
    let controls = if auto.0 && idle { stage.autopilot(dt) } else { input };
    stage.advance(dt, controls);
}
