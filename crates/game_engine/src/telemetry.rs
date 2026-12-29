//! Enregistrement du run courant, échantillonné à la distance.

use crate::race::{Phase, Race};
use crate::vehicle::{Controls, Vehicle};

/// Pas de base (m), doublé dès que la mémoire se remplit.
const STEP: f32 = 4.0;
const MAX: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// Mètres depuis la ligne de départ.
    pub distance: f32,
    /// km/h.
    pub speed: f32,
    pub throttle: f32,
    pub brake: f32,
}

#[derive(Debug, Clone)]
pub struct Telemetry {
    pub samples: Vec<Sample>,
    step: f32,
    laps: u32,
}

impl Default for Telemetry {
    fn default() -> Self {
        Self { samples: Vec::new(), step: STEP, laps: 0 }
    }
}

impl Telemetry {
    pub fn record(&mut self, race: &Race, car: &Vehicle, controls: &Controls) {
        if race.phase == Phase::Ready || race.laps != self.laps {
            let laps = race.laps;
            // À l'arrivée d'une spéciale, le tracé reste consultable.
            if race.phase != Phase::Finished {
                *self = Self::default();
            }
            self.laps = laps;
        }
        if race.phase != Phase::Running {
            return;
        }
        let distance = race.done();
        if self.samples.last().is_some_and(|s| distance < s.distance + self.step) {
            return;
        }
        self.samples.push(Sample {
            distance,
            speed: car.forward_speed().abs() * 3.6,
            throttle: controls.throttle,
            brake: controls.brake,
        });
        if self.samples.len() > MAX {
            let mut keep = false;
            self.samples.retain(|_| {
                keep = !keep;
                keep
            });
            self.step *= 2.0;
        }
    }
}
