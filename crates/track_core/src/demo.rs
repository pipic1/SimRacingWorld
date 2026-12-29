use crate::*;

/// Produit par `cargo run -p geo_osm --example bake_demo`.
const DEMO: &[u8] = include_bytes!("../assets/demo.rallyproj");

/// Spéciale de démonstration embarquée, disponible sans réseau : relief réel de la
/// faille de Limagne, route et éléments fictifs.
pub fn demo_project() -> TrackProject {
    TrackProject::from_bytes(DEMO).expect("démo embarquée illisible : relancer bake_demo")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Échoue aussi si le schéma change sans que la démo soit refabriquée.
    #[test]
    fn embedded_demo_matches_the_schema_and_its_specification() {
        assert!(DEMO.len() < 1_500_000);
        let p = demo_project();
        assert_eq!(p.schema_version, SCHEMA_VERSION);
        assert_eq!(validate(&p), []);

        let line = Centerline::build(&p).unwrap();
        let st = TrackStats::compute(&line);
        assert!((3000.0..5000.0).contains(&st.length_m), "{st:?}");
        assert!(st.max_grade_pct < 12.0 && st.min_radius_m > 9.0 && st.hairpins >= 2, "{st:?}");
        assert!(st.surface_m[1] > 500.0, "tronçon en gravier absent : {st:?}");

        for a in &line.samples {
            for b in line.samples.iter().filter(|b| b.distance > a.distance + 90.0) {
                let gap = (a.pos[0] - b.pos[0]).hypot(a.pos[2] - b.pos[2]);
                assert!(gap > 25.0, "{} et {} m trop proches", a.distance, b.distance);
            }
        }
    }

    #[test]
    fn demo_features_are_fictional_and_clear_of_the_road() {
        let p = demo_project();
        let proj = p.projection();
        let line = Centerline::build(&p).unwrap();
        assert!(p.attributions.iter().any(|a| a.contains("EU-DEM")));
        assert!(p.description.contains("fictifs"));
        for f in &p.features {
            assert!(f.osm_id < 0 && f.geometry.len() >= f.kind.min_points());
            if let FeatureKind::Building { .. } = f.kind {
                for g in &f.geometry {
                    let [x, z] = proj.to_local(*g);
                    assert!(line.nearest(x, z, 6.0).is_none(), "{} sur la route", f.osm_id);
                }
            }
        }
    }
}
