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
    /// Temps cumulés aux intermédiaires du run courant ; le dernier est l'arrivée.
    pub splits: Vec<Option<f32>>,
    /// Meilleurs temps cumulés de chaque secteur.
    pub best_splits: Vec<Option<f32>>,
    /// Dernier secteur franchi : `(indice, temps cumulé, écart vs record)`.
    pub last_split: Option<(usize, f32, Option<f32>)>,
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
            splits: vec![None; sectors(length)],
            best_splits: vec![None; sectors(length)],
            last_split: None,
            distance: start,
            done: 0.0,
            start,
            length,
            closed: line.closed,
        }
    }

    /// Remet le chronomètre à zéro tout en conservant les records.
    pub fn restart(&mut self, distance: f32) {
        self.phase = Phase::Ready;
        self.time = 0.0;
        self.done = 0.0;
        self.splits.fill(None);
        self.last_split = None;
        self.distance = distance;
    }

    /// Avancement de 0 à 1.
    pub fn progress(&self) -> f32 {
        (self.done / self.length).clamp(0.0, 1.0)
    }

    /// Mètres parcourus depuis la ligne de départ.
    pub fn done(&self) -> f32 {
        self.done.clamp(0.0, self.length)
    }

    pub fn length(&self) -> f32 {
        self.length
    }

    /// Distances des intermédiaires depuis le départ, arrivée comprise.
    pub fn marks(&self) -> impl Iterator<Item = f32> + '_ {
        let n = self.splits.len();
        (1..=n).map(move |k| self.length * k as f32 / n as f32)
    }

    /// Abscisse sur l'axe d'un point situé à `done` mètres du départ.
    pub fn along(&self, done: f32) -> f32 {
        if self.closed { (self.start + done).rem_euclid(self.length) } else { self.start + done }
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
                self.splits.fill(None);
                self.last_split = None;
            }
            Phase::Running if after >= self.length => {
                self.record_split(self.splits.len() - 1);
                self.last = Some(self.time);
                self.best = Some(self.best.map_or(self.time, |b| b.min(self.time)));
                self.laps += 1;
                if self.closed {
                    self.done = after - self.length;
                    self.time = 0.0;
                    self.splits.fill(None);
                } else {
                    self.done = self.length;
                    self.phase = Phase::Finished;
                }
            }
            Phase::Running => {
                self.done = after;
                for k in 0..self.splits.len() - 1 {
                    let mark = self.length * (k + 1) as f32 / self.splits.len() as f32;
                    if after >= mark && self.splits[k].is_none() {
                        self.record_split(k);
                    }
                }
            }
            _ => {}
        }
    }

    fn record_split(&mut self, k: usize) {
        let now = self.time;
        let delta = self.best_splits[k].map(|b| now - b);
        self.splits[k] = Some(now);
        self.best_splits[k] = Some(self.best_splits[k].map_or(now, |b| b.min(now)));
        self.last_split = Some((k, now, delta));
    }
}

/// Un intermédiaire par kilomètre environ, de trois à cinq.
fn sectors(length: f32) -> usize {
    ((length / 1_000.0).round() as usize).clamp(3, 5)
}

/// `mm:ss.cc`, à largeur constante.
pub fn format_clock(seconds: f32) -> String {
    let cents = (seconds.max(0.0) * 100.0).round() as u64;
    format!("{:02}:{:02}.{:02}", cents / 6000, cents / 100 % 60, cents % 100)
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

    #[test]
    fn sector_splits_report_negative_delta_on_faster_run() {
        let l = line(false);
        let mut r = Race::new(&l, 10.0, 310.0);
        r.relocate(2.0);
        for i in 0..=320 {
            r.update(2.0 + i as f32, 0.2);
        }
        assert!(r.splits.iter().all(Option::is_some), "{:?}", r.splits);
        assert!(r.best_splits[0].unwrap() < r.best_splits[1].unwrap());
        assert!(r.best_splits[1].unwrap() < r.best_splits[2].unwrap());

        r.restart(2.0);
        for i in 0..=320 {
            r.update(2.0 + i as f32, 0.1);
        }
        let (sector, _, delta) = r.last_split.unwrap();
        assert_eq!(sector, 2);
        assert!(delta.unwrap() < -10.0, "delta attendu négatif : {delta:?}");
    }
}
