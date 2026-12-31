use track_core::*;

/// Village de contrôle : bâtiments, haies, murs, bois, champs, rivière, lacet serré.
pub fn village() -> TrackProject {
    let mut p = TrackProject::new("village", LatLon::new(45.87, 3.035));
    let proj = p.projection();
    let ll = |q: &[[f32; 2]]| q.iter().map(|q| proj.to_latlon(*q)).collect::<Vec<_>>();
    let pts = [
        [-330.0, 120.0],
        [-240.0, 100.0],
        [-150.0, 40.0],
        [-60.0, 20.0],
        [40.0, 30.0],
        [130.0, 5.0],
        [215.0, -10.0],
        [235.0, -26.0],
        [214.0, -42.0],
        [130.0, -50.0],
        [40.0, -80.0],
        [-40.0, -150.0],
        [-20.0, -240.0],
        [90.0, -290.0],
        [240.0, -300.0],
    ];
    p.points = ll(&pts).into_iter().map(SplinePoint::new).collect();
    p.points[9].surface = Some(SurfaceType::Gravel);
    p.points[11].surface = Some(SurfaceType::Dirt);
    p.biome.shoulder = ShoulderKind::Ditch;
    p.terrain = Some(TerrainGrid::from_fn([-900.0, -900.0], 20.0, 91, 91, |x, z| {
        880.0
            + 0.13 * z
            + 16.0 * (x * 0.008).sin() * (z * 0.006).cos()
            + 60.0 * (-((x - 500.0).powi(2) + (z + 500.0).powi(2)) / 60000.0).exp()
    }));
    let mut add = |kind, q: &[[f32; 2]]| {
        let osm_id = p.features.len() as i64 + 1;
        p.features.push(MapFeature { osm_id, kind, geometry: ll(q), name: None });
    };
    let rect = |x: f32, z: f32, w: f32, d: f32, a: f32| -> Vec<[f32; 2]> {
        let (s, c) = a.sin_cos();
        [(-w, -d), (w, -d), (w, d), (-w, d)]
            .map(|(u, v)| [x + (u * c - v * s) * 0.5, z + (u * s + v * c) * 0.5])
            .to_vec()
    };
    let house = |height, roof| FeatureKind::Building {
        height,
        roof,
        kind: track_core::BuildingKind::default(),
        wall_color: None,
        roof_color: None,
    };
    add(house(6.0, RoofKind::Gabled), &rect(-100.0, 10.0, 14.0, 9.0, -0.3));
    add(house(5.5, RoofKind::Hipped), &rect(-72.0, 38.0, 12.0, 10.0, -0.2));
    add(house(7.0, RoofKind::Gabled), &rect(-45.0, 4.0, 9.0, 13.0, 0.0));
    add(house(6.0, RoofKind::Gabled), &rect(-20.0, 42.0, 16.0, 8.0, 0.1));
    add(house(8.0, RoofKind::Flat), &rect(20.0, 52.0, 18.0, 12.0, 0.1));
    add(
        house(6.0, RoofKind::Gabled),
        &[[20.0, -4.0], [38.0, -6.0], [39.0, 4.0], [31.0, 5.0], [30.0, 13.0], [22.0, 14.0]],
    );
    add(
        FeatureKind::Road { width: 4.5, surface: SurfaceType::Asphalt },
        &[
            [-20.0, 200.0],
            [0.0, 120.0],
            [2.0, 26.0],
            [-5.0, -30.0],
            [-90.0, -90.0],
            [-300.0, -120.0],
        ],
    );
    add(
        FeatureKind::Road { width: 3.0, surface: SurfaceType::Dirt },
        &[[-190.0, 71.0], [-200.0, 0.0], [-280.0, -40.0]],
    );
    // La spéciale emprunte cette route.
    add(FeatureKind::Road { width: 6.0, surface: SurfaceType::Asphalt }, &pts[0..6]);
    add(FeatureKind::Hedge, &[[-140.0, 25.0], [-125.0, -25.0], [-60.0, -40.0]]);
    add(FeatureKind::Wall { height: 1.4 }, &[[-118.0, 38.0], [-95.0, 32.0], [-90.0, 60.0]]);
    add(
        FeatureKind::Forest { leaf: LeafKind::Mixed },
        &[[60.0, 40.0], [220.0, 20.0], [330.0, 60.0], [300.0, 220.0], [90.0, 200.0]],
    );
    add(
        FeatureKind::Forest { leaf: LeafKind::Needleleaved },
        &[[-120.0, -190.0], [20.0, -200.0], [60.0, -400.0], [-160.0, -380.0]],
    );
    add(FeatureKind::Field, &[[-300.0, 130.0], [-170.0, 75.0], [-140.0, 190.0], [-280.0, 230.0]]);
    add(FeatureKind::Meadow, &[[60.0, -110.0], [200.0, -90.0], [220.0, -240.0], [70.0, -250.0]]);
    add(
        FeatureKind::Water,
        &[[120.0, -130.0], [160.0, -120.0], [180.0, -160.0], [140.0, -190.0], [110.0, -165.0]],
    );
    add(
        FeatureKind::Stream { width: 3.0 },
        &[[140.0, -190.0], [100.0, -130.0], [90.0, -20.0], [80.0, 90.0], [60.0, 260.0]],
    );
    add(FeatureKind::Tree, &[[-30.0, -12.0]]);
    let prop =
        |kind, x, z| PlacedProp { kind, pos: proj.to_latlon([x, z]), yaw_deg: 30.0, scale: 1.0 };
    p.props = vec![
        prop(PropKind::HayBale, -146.0, 47.0),
        prop(PropKind::HayBale, -144.0, 47.5),
        prop(PropKind::TireStack, 240.0, -26.0),
        prop(PropKind::RoadSign, 195.0, 3.0),
        prop(PropKind::Rock, -60.0, 28.0),
        prop(PropKind::Tree, -155.0, 60.0),
    ];
    p
}
