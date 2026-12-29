//! Chronométrage d'une spéciale ou d'un circuit.

use track_core::Centerline;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Avant le franchissement du départ.
    Ready,
    Running,
    /// Arrivée franchie (spéciale ouverte).
    Finished,
}

#[derive(Debug, Clone)]
pub struct Race {
    pub phase: Phase,
    /// Temps courant, ou final une fois l'arrivée franchie.
    pub time: f32,
    pub best: Option<f32>,
    pub last: Option<f32>,
    pub laps: u32,
    /// Position le long de l'axe, en mètres.
    pub distance: f32,
    /// Distance parcourue depuis la ligne de départ.
    done: f32,
    start: f32,
    length: f32,
    closed: bool,
}

/// Au-delà, le point de l'axe le plus proche a sauté sur une autre portion de route.
const JUMP: f32 = 40.0;

impl Race {
    /// `start` et `finish` : distances des lignes le long de l'axe.
    pub fn new(line: &Centerline, start: f32, finish: f32) -> Self {
        let length = if line.closed { line.length } else { (finish - start).max(1.0) };
        Self {
            phase: Phase::Ready,
            time: 0.0,
            best: None,
            last: None,
            laps: 0,
            distance: start,
            done: 0.0,
            start,
            length,
            closed: line.closed,
        }
    }

    /// Avancement de 0 à 1.
    pub fn progress(&self) -> f32 {
        (self.done / self.length).clamp(0.0, 1.0)
    }

    /// Place la voiture ailleurs sur le tracé sans compter de franchissement.
    pub fn relocate(&mut self, distance: f32) {
        self.distance = distance;
        if self.phase == Phase::Running && !self.closed {
            self.done = distance - self.start;
        }
    }

    pub fn update(&mut self, distance: f32, dt: f32) {
        let mut delta = distance - self.distance;
        if self.closed {
            delta -= (delta / self.length).round() * self.length;
        }
        let before = self.distance - self.start;
        self.distance = distance;
        let after = if self.closed {
            let side = before - (before / self.length).round() * self.length;
            if self.phase == Phase::Running { self.done + delta } else { side + delta }
        } else {
            distance - self.start
        };
        if self.phase == Phase::Running {
            self.time += dt;
        }
        if delta.abs() > JUMP {
            return;
        }
        match self.phase {
            Phase::Ready if after >= 0.0 && after - delta < 0.0 => {
                self.phase = Phase::Running;
                self.time = 0.0;
                self.done = after;
            }
            Phase::Running if after >= self.length => {
                self.last = Some(self.time);
                self.best = Some(self.best.map_or(self.time, |b| b.min(self.time)));
                self.laps += 1;
                if self.closed {
                    self.done = after - self.length;
                    self.time = 0.0;
                } else {
                    self.done = self.length;
                    self.phase = Phase::Finished;
                }
            }
            Phase::Running => self.done = after,
            _ => {}
        }
    }
}

/// `m:ss.cc`
pub fn format_time(seconds: f32) -> String {
    let cents = (seconds.max(0.0) * 100.0).round() as u64;
    format!("{}:{:02}.{:02}", cents / 6000, cents / 100 % 60, cents % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use track_core::{LatLon, SplinePoint, TrackProject};

    fn line(closed: bool) -> Centerline {
        let mut p = TrackProject::new("t", LatLon::new(45.0, 3.0));
        let proj = p.projection();
        p.points = [[0.0, 0.0], [200.0, 0.0], [200.0, 200.0], [0.0, 200.0]]
            .map(|xz| SplinePoint::new(proj.to_latlon(xz)))
            .to_vec();
        p.closed = closed;
        Centerline::build(&p).unwrap()
    }

    #[test]
    fn open_stage_runs_from_start_to_finish() {
        let l = line(false);
        let mut r = Race::new(&l, 10.0, 400.0);
        r.relocate(2.0);
        for i in 0..=400 {
            r.update(2.0 + i as f32, 0.1);
        }
        assert_eq!(r.phase, Phase::Finished);
        assert!((r.best.unwrap() - 39.0).abs() < 0.2, "{:?}", r.best);
        let t = r.time;
        r.update(401.0, 0.1);
        assert_eq!(r.time, t);
    }

    #[test]
    fn closed_track_counts_laps_but_not_back_and_forth() {
        let l = line(true);
        let mut r = Race::new(&l, 0.0, 0.0);
        r.relocate(l.length - 5.0);
        let mut drive = |from: f32, to: f32| {
            let n = ((to - from).abs() / 2.0).ceil() as i32;
            for i in 1..=n {
                r.update((from + (to - from) * i as f32 / n as f32).rem_euclid(l.length), 0.1);
            }
            r.laps
        };
        assert_eq!(drive(-5.0, 20.0), 0);
        assert_eq!(drive(20.0, -10.0), 0);
        assert_eq!(drive(-10.0, 10.0), 0, "un aller-retour sur la ligne n'est pas un tour");
        assert_eq!(drive(10.0, l.length + 2.0), 1);
        assert_eq!(drive(2.0, l.length + 2.0), 2);
    }

    #[test]
    fn time_is_rounded_consistently() {
        assert_eq!(format_time(59.999), "1:00.00");
        assert_eq!(format_time(83.456), "1:23.46");
    }
}
