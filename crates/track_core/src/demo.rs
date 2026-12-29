use crate::*;

/// Spéciale de démonstration embarquée, disponible sans réseau.
pub fn demo_project() -> TrackProject {
    let mut p = TrackProject::new("Chaîne des Puys (démo)", LatLon::new(45.870, 3.035));
    let proj = p.projection();
    p.country = "France".into();
    p.region = "Puy-de-Dôme".into();
    p.points = (0..24)
        .map(|i| {
            let t = i as f32 / 23.0;
            let x = -900.0 + 1800.0 * t;
            let z = 180.0 * (t * 19.0).sin() + 220.0 * (t * 6.0).cos();
            SplinePoint::new(proj.to_latlon([x, z]))
        })
        .collect();
    p.terrain = Some(TerrainGrid::from_fn([-1300.0, -900.0], 20.0, 131, 91, |x, z| {
        850.0
            + 45.0 * (x * 0.0031).sin() * (z * 0.0037).cos()
            + 12.0 * (x * 0.011 + z * 0.008).sin()
    }));
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_is_valid() {
        let p = demo_project();
        assert!(validate(&p).iter().all(|i| i.severity < Severity::Error), "{:?}", validate(&p));
        let st = TrackStats::compute(&Centerline::build(&p).unwrap());
        assert!(st.length_m > 1500.0 && st.estimated_time_s > 40.0, "{st:?}");
    }
}
