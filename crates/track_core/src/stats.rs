use crate::{Centerline, SurfaceType};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackStats {
    pub length_m: f32,
    pub climb_m: f32,
    pub descent_m: f32,
    pub min_altitude_m: f32,
    pub max_altitude_m: f32,
    pub max_grade_pct: f32,
    pub min_radius_m: f32,
    pub left_turns: u32,
    pub right_turns: u32,
    /// Virages de rayon inférieur à 20 m.
    pub hairpins: u32,
    /// Longueur par revêtement, dans l'ordre de [`SurfaceType::ALL`].
    pub surface_m: [f32; 4],
    /// Estimation à partir d'un profil de vitesse limité par l'adhérence.
    pub estimated_time_s: f32,
}

impl TrackStats {
    pub fn compute(line: &Centerline) -> Self {
        let mut st = Self {
            length_m: line.length,
            min_altitude_m: f32::INFINITY,
            max_altitude_m: f32::NEG_INFINITY,
            min_radius_m: f32::INFINITY,
            ..Default::default()
        };
        let n = line.samples.len();
        for i in 0..line.segment_count() {
            let (a, b) = (&line.samples[i], &line.samples[(i + 1) % n]);
            let dh = b.pos[1] - a.pos[1];
            st.climb_m += dh.max(0.0);
            st.descent_m += (-dh).max(0.0);
            let k = SurfaceType::ALL.iter().position(|s| *s == a.surface).unwrap_or(0);
            st.surface_m[k] += line.step;
        }
        // Un virage = tronçon continu de même signe sous 120 m de rayon.
        let (mut sign, mut peak) = (0i32, 0.0f32);
        let mut close = |sign: i32, peak: f32| {
            match sign {
                1 => st.right_turns += 1,
                -1 => st.left_turns += 1,
                _ => {}
            }
            if sign != 0 && peak > 1.0 / 20.0 {
                st.hairpins += 1;
            }
        };
        for s in &line.samples {
            let cur = if s.curvature.abs() > 1.0 / 120.0 { s.curvature.signum() as i32 } else { 0 };
            if cur != sign {
                close(sign, peak);
                (sign, peak) = (cur, 0.0);
            }
            peak = peak.max(s.curvature.abs());
        }
        close(sign, peak);
        for s in &line.samples {
            st.min_altitude_m = st.min_altitude_m.min(s.pos[1]);
            st.max_altitude_m = st.max_altitude_m.max(s.pos[1]);
            st.max_grade_pct = st.max_grade_pct.max(s.grade.abs() * 100.0);
            st.min_radius_m = st.min_radius_m.min(1.0 / s.curvature.abs().max(1e-6));
        }
        st.estimated_time_s = estimate_time(line);
        st
    }
}

fn estimate_time(line: &Centerline) -> f32 {
    const TOP: f32 = 50.0;
    let mut v: Vec<f32> = line
        .samples
        .iter()
        .map(|s| (0.85 * 9.81 * s.surface.grip() / s.curvature.abs().max(1e-4)).sqrt().min(TOP))
        .collect();
    if !line.closed {
        v[0] = 0.0;
    }
    for i in 1..v.len() {
        let acc = 5.0 * line.samples[i].surface.grip();
        v[i] = v[i].min((v[i - 1].powi(2) + 2.0 * acc * line.step).sqrt());
    }
    for i in (0..v.len() - 1).rev() {
        let brake = 8.0 * line.samples[i].surface.grip();
        v[i] = v[i].min((v[i + 1].powi(2) + 2.0 * brake * line.step).sqrt());
    }
    (0..line.segment_count())
        .map(|i| 2.0 * line.step / (v[i] + v[(i + 1) % v.len()]).max(1.0))
        .sum()
}
