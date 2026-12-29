//! Concurrents fictifs et leurs temps de passage, déduits du temps estimé du tracé.

use crate::race::Race;
use track_core::{Centerline, TrackStats};

pub const PLAYER: &str = "VOUS";

/// Pilotes inventés : toute ressemblance serait fortuite.
const NAMES: [&str; 15] = [
    "É. VALMORIN",
    "J. KESTRELL",
    "M. ORSAVIC",
    "T. LUNDMARR",
    "R. CASTELVI",
    "P. BREVOND",
    "N. HALDRIK",
    "S. MORAVEN",
    "L. TAVERNOUX",
    "D. FENWYCK",
    "K. RISTOLAN",
    "G. MARCHETTO",
    "O. QUELVEN",
    "I. ZANDEROV",
    "B. ARQUELIN",
];
pub const FIELD: usize = NAMES.len() + 1;

/// Rythme du premier et du dernier, en multiple du temps estimé. L'estimation suppose
/// une exploitation parfaite de l'adhérence : personne ne l'atteint.
const PACE: [f32; 2] = [1.13, 1.42];

#[derive(Debug, Clone)]
struct Rival {
    name: &'static str,
    /// Temps cumulés à chaque intermédiaire, 0 au départ inclus.
    splits: Vec<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Row {
    pub rank: usize,
    pub name: &'static str,
    pub time: f32,
    pub player: bool,
}

#[derive(Debug, Clone)]
pub struct Standings {
    rivals: Vec<Rival>,
    /// Distances des intermédiaires depuis le départ, 0 inclus.
    marks: Vec<f32>,
    /// Temps de référence cumulé, tous les `step` mètres depuis le départ.
    profile: Vec<f32>,
    step: f32,
}

impl Standings {
    /// `start` : abscisse de la ligne de départ ; `seed` : graine du projet.
    pub fn build(line: &Centerline, start: f32, race: &Race, seed: u64) -> Self {
        let step = line.step.max(0.5);
        let n = (race.length() / step).ceil() as usize + 1;
        // Allure plausible : lente dans les courbes, lancée ailleurs.
        let mut speed: Vec<f32> = (0..n)
            .map(|i| {
                let s = line.sample_at(start + i as f32 * step);
                (7.5 * s.surface.grip() / s.curvature.abs().max(1e-4)).sqrt().min(50.0)
            })
            .collect();
        if !line.closed {
            speed[0] = 3.0;
        }
        for i in 1..n {
            speed[i] = speed[i].min((speed[i - 1].powi(2) + 8.0 * step).sqrt());
        }
        for i in (0..n - 1).rev() {
            speed[i] = speed[i].min((speed[i + 1].powi(2) + 13.0 * step).sqrt());
        }
        let mut profile = vec![0.0];
        for i in 1..n {
            profile.push(profile[i - 1] + 2.0 * step / (speed[i - 1] + speed[i]).max(1.0));
        }
        // Le total vient des statistiques du tracé, au prorata de la partie chronométrée.
        let estimated =
            TrackStats::compute(line).estimated_time_s * race.length() / line.length.max(1.0);
        let scale = estimated / profile[n - 1].max(1e-3);
        profile.iter_mut().for_each(|t| *t *= scale);

        let mut marks = vec![0.0];
        marks.extend(race.marks());
        let mut this = Self { rivals: Vec::new(), marks, profile, step };
        let mut rng = Rng(seed ^ 0x9E37_79B9_7F4A_7C15 ^ line.length.to_bits() as u64);
        // Ordre du plateau propre à chaque spéciale.
        let mut names = NAMES;
        for i in (1..names.len()).rev() {
            names.swap(i, (rng.next() * (i + 1) as f32) as usize % (i + 1));
        }
        for (i, name) in names.into_iter().enumerate() {
            let rank = (i as f32 + 0.8 * rng.next()) / names.len() as f32;
            let pace = PACE[0] + (PACE[1] - PACE[0]) * rank.powf(1.3);
            let mut splits = vec![0.0];
            for k in 1..this.marks.len() {
                let sector = this.reference(this.marks[k]) - this.reference(this.marks[k - 1]);
                let form = 1.0 + 0.045 * (rng.next() - 0.5);
                splits.push(splits[k - 1] + sector * pace * form);
            }
            this.rivals.push(Rival { name, splits });
        }
        this
    }

    fn reference(&self, distance: f32) -> f32 {
        let x = (distance / self.step).clamp(0.0, (self.profile.len() - 1) as f32);
        let i = (x as usize).min(self.profile.len().saturating_sub(2));
        let next = self.profile.get(i + 1).copied().unwrap_or(self.profile[i]);
        self.profile[i] + (next - self.profile[i]) * (x - i as f32)
    }

    fn time_at(&self, rival: &Rival, distance: f32) -> f32 {
        let last = self.marks.len() - 1;
        let k = self.marks.iter().skip(1).position(|m| distance <= *m).unwrap_or(last - 1) + 1;
        let (a, b) = (self.reference(self.marks[k - 1]), self.reference(self.marks[k]));
        let t = ((self.reference(distance) - a) / (b - a).max(1e-3)).clamp(0.0, 1.0);
        rival.splits[k - 1] + (rival.splits[k] - rival.splits[k - 1]) * t
    }

    /// Meilleur temps adverse à cette distance du départ.
    pub fn leader(&self, distance: f32) -> f32 {
        self.rivals.iter().map(|r| self.time_at(r, distance)).fold(f32::INFINITY, f32::min)
    }

    pub fn position(&self, distance: f32, time: f32) -> usize {
        1 + self.rivals.iter().filter(|r| self.time_at(r, distance) < time).count()
    }

    /// Classement complet à cette distance, joueur compris.
    pub fn table(&self, distance: f32, time: f32) -> Vec<Row> {
        let mut rows: Vec<Row> = self
            .rivals
            .iter()
            .map(|r| Row { rank: 0, name: r.name, time: self.time_at(r, distance), player: false })
            .collect();
        rows.push(Row { rank: 0, name: PLAYER, time, player: true });
        rows.sort_by(|a, b| a.time.total_cmp(&b.time).then(b.player.cmp(&a.player)));
        rows.iter_mut().enumerate().for_each(|(i, r)| r.rank = i + 1);
        rows
    }

    /// Écart du joueur à la tête, à l'intermédiaire `k`.
    pub fn split_delta(&self, race: &Race, k: usize) -> Option<f32> {
        Some(race.splits.get(k).copied().flatten()? - self.leader(self.marks[k + 1]))
    }

    /// Temps gagné (négatif) ou perdu sur la tête dans le seul secteur `k`.
    pub fn sector_delta(&self, race: &Race, k: usize) -> Option<f32> {
        let before = if k == 0 { 0.0 } else { self.split_delta(race, k - 1)? };
        Some(self.split_delta(race, k)? - before)
    }
}

struct Rng(u64);

impl Rng {
    /// SplitMix64, ramené dans [0, 1[.
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rivals_are_deterministic_ordered_and_beatable() {
        let line = Centerline::build(&track_core::demo_project()).unwrap();
        let race = Race::new(&line, 0.0, line.length);
        let a = Standings::build(&line, 0.0, &race, 7);
        let b = Standings::build(&line, 0.0, &race, 7);
        let end = race.length();
        assert_eq!(a.table(end, 60.0), b.table(end, 60.0));
        assert_eq!(a.table(end, 60.0).len(), FIELD);
        let best = a.leader(end);
        let estimated = TrackStats::compute(&line).estimated_time_s;
        assert!((1.05..1.3).contains(&(best / estimated)), "{best} / {estimated}");
        assert_eq!(a.position(end, best - 0.1), 1);
        assert_eq!(a.position(end, best * 2.0), FIELD);
        let mut last = 0.0;
        for i in 1..50 {
            let t = a.leader(end * i as f32 / 49.0);
            assert!(t >= last, "temps décroissant");
            last = t;
        }
        let c = Standings::build(&line, 0.0, &race, 8);
        assert_ne!(a.table(end, 60.0), c.table(end, 60.0));
    }
}
