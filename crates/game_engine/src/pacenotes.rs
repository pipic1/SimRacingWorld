//! Notes de copilote générées automatiquement depuis la courbure et le profil.

use track_core::{Centerline, SurfaceType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Hairpin,
    One,
    Two,
    Three,
    Four,
    Five,
    Six,
    /// Bosse hors virage.
    Crest,
    /// Changement de revêtement.
    Surface(SurfaceType),
}

impl Grade {
    /// Chiffre du copilote, pour les virages gradués.
    pub fn number(self) -> Option<u8> {
        match self {
            Self::One => Some(1),
            Self::Two => Some(2),
            Self::Three => Some(3),
            Self::Four => Some(4),
            Self::Five => Some(5),
            Self::Six => Some(6),
            Self::Hairpin | Self::Crest | Self::Surface(_) => None,
        }
    }

    /// Angle de la flèche affichée (degrés).
    pub fn turn(self) -> f32 {
        match self {
            Self::Hairpin => 180.0,
            Self::One => 135.0,
            Self::Two => 112.0,
            Self::Three => 88.0,
            Self::Four => 68.0,
            Self::Five => 48.0,
            Self::Six => 28.0,
            Self::Crest | Self::Surface(_) => 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    pub start: f32,
    pub apex: f32,
    pub end: f32,
    pub right: bool,
    pub grade: Grade,
    pub tightens: bool,
    pub long: bool,
    pub over_crest: bool,
}

impl Note {
    /// « 5 GAUCHE », « ÉPINGLE », « BOSSE », « GRAVIER »…
    pub fn label(&self) -> String {
        match (self.grade, self.grade.number()) {
            (_, Some(n)) => format!("{n} {}", if self.right { "DROITE" } else { "GAUCHE" }),
            (Grade::Surface(s), _) => s.label().to_uppercase(),
            (Grade::Crest, _) => "BOSSE".into(),
            _ => "ÉPINGLE".into(),
        }
    }

    /// Précisions : « long », « serre », « sur bosse ».
    pub fn detail(&self) -> String {
        [(self.long, "long"), (self.tightens, "serre"), (self.over_crest, "bosse")]
            .into_iter()
            .filter_map(|(on, word)| on.then_some(word))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

/// Prochaine note, sa distance, et la suivante.
#[derive(Debug, Clone, PartialEq)]
pub struct Callout {
    pub primary: Note,
    pub distance: f32,
    pub then: Option<Note>,
}

#[derive(Debug, Clone, Default)]
pub struct Pacenotes {
    pub notes: Vec<Note>,
}

impl Pacenotes {
    pub fn build(line: &Centerline) -> Self {
        let samples = &line.samples;
        let n = samples.len();
        if n < 4 || line.length < 20.0 {
            return Self::default();
        }
        // Courbure lissée sur ~12 m (fenêtre glissante).
        let smooth: Vec<f32> = (0..n)
            .map(|i| {
                let mut sum = 0.0;
                let mut weight = 0.0;
                for off in -2isize..=2 {
                    let k = if line.closed {
                        (i as isize + off).rem_euclid(n as isize) as usize
                    } else {
                        (i as isize + off).clamp(0, n as isize - 1) as usize
                    };
                    let w = match off.abs() {
                        0 => 0.4,
                        1 => 0.2,
                        _ => 0.1,
                    };
                    sum += samples[k].curvature * w;
                    weight += w;
                }
                sum / weight
            })
            .collect();

        // Détecte les bosses / crêtes convexes.
        let crest_at = |i: usize| {
            let (a, b) = (i.saturating_sub(3), (i + 3).min(n - 1));
            let mid = &samples[i];
            let da = (mid.distance - samples[a].distance).max(1.0);
            let db = (samples[b].distance - mid.distance).max(1.0);
            let slope_in = (mid.pos[1] - samples[a].pos[1]) / da;
            let slope_out = (samples[b].pos[1] - mid.pos[1]) / db;
            slope_in - slope_out > 0.08
        };

        const MIN_CURV: f32 = 1.0 / 260.0;
        let mut notes = Vec::new();
        let mut i = 0;
        while i < n {
            if smooth[i].abs() < MIN_CURV {
                i += 1;
                continue;
            }
            let sign = smooth[i].signum();
            let start_i = i;
            let mut end_i = i;
            let mut peak = smooth[i].abs();
            let mut apex_i = i;
            let mut crest = crest_at(i);
            while end_i + 1 < n
                && smooth[end_i + 1].abs() >= MIN_CURV * 0.7
                && smooth[end_i + 1].signum() == sign
            {
                end_i += 1;
                let k = smooth[end_i].abs();
                if k > peak {
                    peak = k;
                    apex_i = end_i;
                }
                crest |= crest_at(end_i);
            }
            let span = samples[end_i].distance - samples[start_i].distance;
            if span >= 6.0 || peak > 1.0 / 45.0 {
                let first_half =
                    smooth[start_i..=apex_i].iter().map(|v| v.abs()).fold(0.0f32, f32::max);
                let second_half =
                    smooth[apex_i..=end_i].iter().map(|v| v.abs()).fold(0.0f32, f32::max);
                let tightens = span > 20.0
                    && apex_i > start_i + (end_i - start_i) / 2
                    && second_half > first_half * 1.45;
                notes.push(Note {
                    start: samples[start_i].distance,
                    apex: samples[apex_i].distance,
                    end: samples[end_i].distance,
                    right: sign > 0.0,
                    grade: classify(peak),
                    tightens,
                    long: span > 70.0,
                    over_crest: crest,
                });
            }
            i = end_i + 1;
        }
        // Bosses et changements de revêtement, là où aucun virage ne les annonce déjà.
        let busy =
            |notes: &[Note], d: f32| notes.iter().any(|v| d >= v.start - 25.0 && d <= v.end + 25.0);
        let bends = notes.len();
        let mark = |d: f32, grade: Grade| Note {
            start: d,
            apex: d,
            end: d,
            right: false,
            grade,
            tightens: false,
            long: false,
            over_crest: false,
        };
        for i in 1..n {
            let d = samples[i].distance;
            if samples[i].surface != samples[i - 1].surface {
                notes.push(mark(d, Grade::Surface(samples[i].surface)));
            } else if crest_at(i) && !busy(&notes[..bends], d) && !busy(&notes[bends..], d) {
                notes.push(mark(d, Grade::Crest));
            }
        }
        notes.sort_by(|a, b| a.start.total_cmp(&b.start));
        Self { notes }
    }

    /// Une note reste annoncée jusqu'à son point de corde, puis laisse place à la suivante.
    pub fn callout(&self, distance: f32, closed: bool, length: f32) -> Option<Callout> {
        const REACH: f32 = 400.0;
        let first = self.notes.iter().position(|n| n.apex > distance);
        let wrap = closed.then_some(0).filter(|_| !self.notes.is_empty());
        let i = first.or(wrap)?;
        let primary = self.notes[i];
        let lap = if first.is_none() { length } else { 0.0 };
        let gap = (primary.start + lap - distance).max(0.0);
        if gap > REACH {
            return None;
        }
        let then = match self.notes.get(i + 1) {
            Some(n) => Some((n, 0.0)),
            None => wrap.and_then(|_| self.notes.first()).map(|n| (n, length)),
        };
        let then = then.filter(|(n, lap)| n.start + lap - primary.end < REACH).map(|(n, _)| *n);
        Some(Callout { primary, distance: gap, then: then.filter(|n| *n != primary) })
    }
}

fn classify(curvature: f32) -> Grade {
    let radius = 1.0 / curvature.max(1e-5);
    match radius {
        r if r < 20.0 => Grade::Hairpin,
        r if r < 32.0 => Grade::One,
        r if r < 48.0 => Grade::Two,
        r if r < 75.0 => Grade::Three,
        r if r < 115.0 => Grade::Four,
        r if r < 175.0 => Grade::Five,
        _ => Grade::Six,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use track_core::{LatLon, SplinePoint, TrackProject};

    #[test]
    fn detects_right_hairpin_and_formats_french_labels() {
        let mut p = TrackProject::new("epingle", LatLon::new(45.0, 6.0));
        let proj = p.projection();
        // Ligne droite puis épingle serrée à droite.
        let pts = [[0.0, 0.0], [0.0, -120.0], [16.0, -134.0], [32.0, -120.0], [32.0, -20.0]];
        p.points = pts.map(|xz| SplinePoint::new(proj.to_latlon(xz))).to_vec();
        let line = Centerline::build(&p).unwrap();
        let notes = Pacenotes::build(&line);
        let call = notes.callout(40.0, false, line.length).expect("note attendue");
        assert!(call.primary.right, "{call:?}");
        assert!(matches!(call.primary.grade, Grade::Hairpin | Grade::One), "{call:?}");
        assert!(call.distance > 20.0 && call.distance < 100.0, "{call:?}");
        assert_eq!(notes.callout(line.length, false, line.length), None);

        let sample = Note {
            start: 100.0,
            apex: 120.0,
            end: 150.0,
            right: false,
            grade: Grade::Three,
            tightens: true,
            long: false,
            over_crest: true,
        };
        assert_eq!((sample.label(), sample.detail()), ("3 GAUCHE".into(), "serre · bosse".into()));
    }

    #[test]
    fn announces_surface_changes() {
        let mut p = TrackProject::new("mixte", LatLon::new(45.0, 6.0));
        let proj = p.projection();
        p.points = [0.0, -100.0, -200.0, -300.0]
            .map(|z| SplinePoint::new(proj.to_latlon([0.0, z])))
            .to_vec();
        p.points[2].surface = Some(SurfaceType::Gravel);
        p.points[3].surface = Some(SurfaceType::Gravel);
        let line = Centerline::build(&p).unwrap();
        let call = Pacenotes::build(&line).callout(10.0, false, line.length).unwrap();
        assert_eq!(call.primary.grade, Grade::Surface(SurfaceType::Gravel));
        assert_eq!(call.primary.label(), "GRAVIER");
    }
}
