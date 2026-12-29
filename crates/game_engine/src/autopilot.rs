//! Pilote automatique : profil de vitesse et poursuite d'un point de l'axe.

use crate::vehicle::{Controls, Vehicle, WHEELBASE, max_steer};
use track_core::Centerline;

/// Vitesse maximale recherchée (m/s).
const TOP_SPEED: f32 = 42.0;
/// Part de l'adhérence exploitée : garde une marge pour rester sur la chaussée.
const MARGIN: f32 = 0.62;

#[derive(Debug, Clone)]
pub struct Autopilot {
    /// Vitesse cible par échantillon de l'axe.
    speeds: Vec<f32>,
    stuck: f32,
    backing: f32,
}

impl Autopilot {
    pub fn new(line: &Centerline) -> Self {
        let n = line.samples.len();
        let mut speeds: Vec<f32> = line
            .samples
            .iter()
            .map(|s| {
                let grip = MARGIN * 9.81 * s.surface.grip();
                (grip / s.curvature.abs().max(1e-4)).sqrt().min(TOP_SPEED)
            })
            .collect();
        let turns = if line.closed { 2 } else { 1 };
        for k in (0..n * turns - 1).rev() {
            let (i, q) = (k % n, (k + 1) % n);
            let brake = MARGIN * 7.5 * line.samples[i].surface.grip();
            speeds[i] = speeds[i].min((speeds[q].powi(2) + 2.0 * brake * line.step).sqrt());
        }
        Self { speeds, stuck: 0.0, backing: 0.0 }
    }

    /// Vitesse visée à cette abscisse (m/s).
    pub fn target(&self, line: &Centerline, distance: f32) -> f32 {
        let i = (distance.max(0.0) / line.step) as usize;
        let n = self.speeds.len();
        self.speeds[if line.closed { i % n } else { i.min(n - 1) }]
    }

    pub fn drive(&mut self, car: &Vehicle, line: &Centerline, dt: f32) -> Controls {
        let Some(near) = line.nearest(car.pos.x, car.pos.z, 400.0) else {
            return Controls { handbrake: true, ..Default::default() };
        };
        let v = car.forward_speed();
        let target = line.sample_at(near.distance + 4.5 + 0.42 * v.max(0.0)).pos;
        let to = [target[0] - car.pos.x, target[2] - car.pos.z];
        let fwd = car.forward();
        let cross = fwd.x * to[1] - fwd.z * to[0];
        let alpha = cross.atan2(fwd.x * to[0] + fwd.z * to[1]);
        let gap = to[0].hypot(to[1]).max(1.0);
        let angle = (2.0 * WHEELBASE * alpha.sin() / gap).atan();
        let steer = (angle / max_steer(v.abs())).clamp(-1.0, 1.0);

        // Anticipe d'un temps de réaction ; s'arrête au bout d'une spéciale ouverte.
        let at = ((near.distance + 0.25 * v.max(0.0)) / line.step) as usize;
        let at = if line.closed { at % self.speeds.len() } else { at.min(self.speeds.len() - 1) };
        let mut wanted = self.speeds[at];
        if !line.closed {
            let left = (line.length - near.distance - 4.0).max(0.0);
            wanted = wanted.min((2.0 * 4.0 * left).sqrt());
        }
        if wanted < 0.5 {
            return Controls {
                brake: if v > 0.8 { 0.6 } else { 0.0 },
                handbrake: v < 1.0,
                ..Default::default()
            };
        }

        // Bloqué contre un obstacle : recule un instant en braquant à l'opposé.
        self.stuck = if v.abs() < 0.8 { self.stuck + dt } else { 0.0 };
        if self.stuck > 2.5 {
            (self.stuck, self.backing) = (0.0, 2.2);
        }
        if self.backing > 0.0 {
            self.backing -= dt;
            return Controls { brake: 0.8, steer: -steer, ..Default::default() };
        }

        let error = wanted - v;
        Controls {
            throttle: (error * 0.35 + 0.12).clamp(0.0, 1.0),
            brake: if v > 0.8 { (-error * 0.30 - 0.15).clamp(0.0, 1.0) } else { 0.0 },
            steer,
            ..Default::default()
        }
    }
}
