//! Les sommets connus doivent apparaître à leur vraie place depuis les spéciales livrées.

#[path = "../examples/common/horizon.rs"]
mod horizon;

use horizon::{Horizon, Summit};
use track_core::{Centerline, LatLon, TrackProject, TrackStats, demo_project, validate};

/// Le relief source lisse les arêtes ; l'écart toléré couvre ses 100 à 200 m manquants.
fn assert_in_place(p: &TrackProject, summit: Summit, max_loss_m: f32) {
    let line = Centerline::build(p).unwrap();
    let scenery = Horizon::new(p).unwrap();
    let eye = scenery.eye(line.samples.last().unwrap().pos);
    let s = scenery.sight(&eye, &summit);
    assert!(s.visible, "{s}");
    assert!(
        (summit.altitude - max_loss_m..summit.altitude + 20.0).contains(&s.found_altitude),
        "{s}"
    );
    // La crête la plus haute du secteur est bien ce sommet, à la largeur d'une arête près
    // (celle de la Meije culmine presque à la même hauteur sur plusieurs centaines de mètres).
    let (top, azimuth) = (-20..=20)
        .map(|k| s.azimuth_deg + k as f32 * 0.1)
        .map(|az| (scenery.ray(&eye, az).map(|p| p.angle_deg).fold(-90.0, f32::max), az))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap();
    assert!((top - s.expected_deg).abs() < 0.8, "crête à {top}° : {s}");
    assert!((azimuth - s.azimuth_deg).abs() < 2.0, "crête à l'azimut {azimuth}° : {s}");
}

#[test]
fn puy_de_dome_rises_above_the_demo_finish() {
    let p = demo_project();
    let summit =
        Summit { name: "Puy de Dôme", pos: LatLon::new(45.7725, 2.9644), altitude: 1465.0 };
    assert_in_place(&p, summit, 60.0);
}

#[test]
fn alpine_example_is_valid_and_shows_the_meije_and_mont_blanc() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/alpes.rallyproj");
    let p = TrackProject::load(path).unwrap();
    assert!(validate(&p).is_empty(), "{:?}", validate(&p));
    assert!(p.description.contains("fictifs") && p.features.iter().all(|f| f.osm_id < 0));
    let st = TrackStats::compute(&Centerline::build(&p).unwrap());
    assert!((4000.0..6050.0).contains(&st.length_m) && st.hairpins >= 4, "{st:?}");
    assert!(st.max_grade_pct < 12.0 && st.min_radius_m > 9.0, "{st:?}");

    let meije = Summit { name: "La Meije", pos: LatLon::new(45.0047, 6.3086), altitude: 3983.0 };
    assert_in_place(&p, meije, 200.0);
    let blanc = Summit { name: "Mont Blanc", pos: LatLon::new(45.8328, 6.8650), altitude: 4808.0 };
    assert_in_place(&p, blanc, 120.0);
}

/// Le premier anneau est dans le relief détaillé et se raccorde à lui.
#[test]
fn panorama_joins_the_detailed_terrain() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/alpes.rallyproj");
    for p in [demo_project(), TrackProject::load(path).unwrap()] {
        let (pano, terrain) = (p.panorama.as_ref().unwrap(), p.terrain.as_ref().unwrap());
        for az in 0..pano.azimuths {
            let [x, z] = pano.position(0, az);
            assert!(terrain.contains(x, z));
            let gap = (pano.height(0, az) - terrain.height(x, z)).abs();
            assert!(gap < 12.0, "{} : {gap} m à l'azimut {az}", p.name);
        }
    }
}
