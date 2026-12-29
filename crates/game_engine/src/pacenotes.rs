//! Notes de copilote générées automatiquement depuis la courbure et le profil.

use track_core::Centerline;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grade {
    Hairpin,
    One,
    Two,
    Three,
    Four,
    Five,
    Six,
    Crest,
}

impl Grade {
    pub fn badge(self, right: bool) -> &'static str {
        match (self, right) {
            (Self::Crest, _) => "BOS",
            (Self::Hairpin, true) => "ÉP →",
            (Self::Hairpin, false) => "← ÉP",
            (Self::One, true) => "1 →",
            (Self::One, false) => "← 1",
            (Self::Two, true) => "2 →",
            (Self::Two, false) => "← 2",
            (Self::Three, true) => "3 →",
            (Self::Three, false) => "← 3",
            (Self::Four, true) => "4 →",
            (Self::Four, false) => "← 4",
            (Self::Five, true) => "5 →",
            (Self::Five, false) => "← 5",
            (Self::Six, true) => "6 →",
            (Self::Six, false) => "← 6",
        }
    }

    pub fn severity(self) -> u8 {
        match self {
            Self::Hairpin => 0,
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
            Self::Five => 5,
            Self::Six => 6,
            Self::Crest => 7,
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
    pub fn label(&self) -> String {
        let mut s = match (self.grade, self.right) {
            (Grade::Crest, _) => "Bosse".to_owned(),
            (Grade::Hairpin, true) => "Épingle droite".to_owned(),
            (Grade::Hairpin, false) => "Épingle gauche".to_owned(),
            (g, right) => {
                let dir = if right { "Droite" } else { "Gauche" };
                format!("{dir} {}", g.severity())
            }
        };
        if self.long {
            s.push_str(" long");
        }
        if self.tightens {
            s.push_str(" serre");
        }
        if self.over_crest && self.grade != Grade::Crest {
            s.push_str(" sur bosse");
        }
        s
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Callout {
    pub primary: Note,
    pub distance: f32,
    pub then: Option<Note>,
}

impl Callout {
    pub fn text(&self) -> String {
        let d = ((self.distance / 10.0).round() * 10.0).max(0.0) as i32;
        let mut out = if d <= 15 {
            self.primary.label()
        } else {
            format!("{} · {d} m", self.primary.label())
        };
        if let Some(next) = &self.then {
            out.push_str(" puis ");
            out.push_str(&next.label().to_lowercase());
        }
        out
    }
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
        Self { notes }
    }

    pub fn callout(&self, distance: f32, speed: f32, closed: bool, length: f32) -> Option<Callout> {
        let lookahead = (65.0 + speed * 3.5).clamp(75.0, 240.0);
        let ahead = |note: &Note| {
            if closed { (note.start - distance).rem_euclid(length) } else { note.start - distance }
        };
        let mut best: Option<(usize, f32)> = None;
        for (idx, note) in self.notes.iter().enumerate() {
            let d = if !closed && distance > note.start && distance <= note.end {
                0.0
            } else {
                ahead(note)
            };
            if d >= 0.0 && d <= lookahead && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((idx, d));
            }
        }
        let (idx, d) = best?;
        let primary = self.notes[idx];
        let then = self
            .notes
            .get(idx + 1)
            .or_else(|| closed.then(|| self.notes.first()).flatten())
            .filter(|n| **n != primary)
            .copied()
            .filter(|next| {
                let gap = if closed {
                    (next.start - primary.end).rem_euclid(length)
                } else {
                    next.start - primary.end
                };
                (0.0..45.0).contains(&gap)
            });
        Some(Callout { primary, distance: d, then })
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
        let call = notes.callout(40.0, 20.0, false, line.length).expect("note attendue");
        assert!(call.primary.right, "{call:?}");
        assert!(matches!(call.primary.grade, Grade::Hairpin | Grade::One), "{call:?}");
        assert!(call.text().contains("droite"), "{}", call.text());

        let sample = Note {
            start: 100.0,
            apex: 120.0,
            end: 150.0,
            right: false,
            grade: Grade::Three,
            tightens: true,
            long: false,
            over_crest: false,
        };
        assert_eq!(sample.label(), "Gauche 3 serre");
    }
}
