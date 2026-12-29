//! Fabrique la spéciale de démonstration embarquée dans `track_core` : relief réel
//! téléchargé, route et éléments fictifs dessinés ici.
//!
//! `cargo run -p geo_osm --example bake_demo -- [dossier d'aperçus]`

mod common;

use common::{DISCLAIMER, Outcome, Painter, horizon::Summit};
use std::path::Path;
use track_core::*;

/// Sommets de la route `[x, z]` et rayon de raccordement, du hameau au plateau.
const ROUTE: &[([f32; 2], f32)] = &[
    ([1150.0, -330.0], 0.0),
    ([1010.0, -345.0], 60.0),
    ([900.0, -290.0], 50.0),
    ([800.0, -300.0], 45.0),
    ([690.0, -170.0], 60.0),
    ([600.0, -50.0], 50.0),
    ([470.0, -70.0], 45.0),
    ([385.0, 20.0], 40.0),
    ([265.0, 80.0], 45.0),
    ([240.0, 190.0], 45.0),
    ([110.0, 270.0], 60.0),
    ([20.0, 350.0], 50.0),
    ([5.0, 460.0], 60.0),
    ([-22.0, 545.0], 60.0),
    ([-8.0, 635.0], 50.0),
    ([-32.0, 695.0], 50.0),
    // Épingle à gauche au fond du vallon.
    ([-60.0, 742.0], 15.0),
    ([-48.0, 778.0], 15.0),
    ([75.0, 766.0], 40.0),
    ([170.0, 772.0], 45.0),
    // Balcon à flanc de coteau.
    ([238.0, 850.0], 40.0),
    ([243.0, 985.0], 60.0),
    ([205.0, 1170.0], 60.0),
    ([150.0, 1285.0], 40.0),
    ([30.0, 1315.0], 50.0),
    ([-80.0, 1275.0], 50.0),
    ([-165.0, 1290.0], 35.0),
    ([-240.0, 1205.0], 45.0),
    ([-340.0, 1150.0], 45.0),
    ([-440.0, 1132.0], 60.0),
    // Deux lacets vers le plateau.
    ([-585.0, 1126.0], 15.0),
    ([-590.0, 1166.0], 15.0),
    ([-500.0, 1200.0], 40.0),
    ([-395.0, 1210.0], 15.0),
    ([-385.0, 1252.0], 15.0),
    ([-470.0, 1300.0], 40.0),
    ([-560.0, 1290.0], 50.0),
    // De là, le Puy de Dôme dépasse du plateau.
    ([-650.0, 1345.0], 50.0),
    ([-780.0, 1380.0], 60.0),
    ([-900.0, 1440.0], 0.0),
];

const SUMMITS: &[Summit] = &[
    Summit { name: "Puy de Dôme", pos: LatLon::new(45.7725, 2.9644), altitude: 1465.0 },
    Summit { name: "Puy de Sancy", pos: LatLon::new(45.5283, 2.8142), altitude: 1886.0 },
];

fn main() -> Outcome<()> {
    let origin = LatLon::new(45.870, 3.035);
    let mut p = TrackProject::new("Balcons de la faille de Limagne (démo)", origin);
    p.author = "SimRacingWorld".into();
    p.country = "France".into();
    p.region = "Puy-de-Dôme".into();
    p.description =
        format!("Spéciale de démonstration, au bord de la Chaîne des Puys. {DISCLAIMER}");
    p.seed = 63;
    p.elevation.max_grade_pct = 11.5;
    p.biome.road_width = 5.2;
    p.biome.forest_density = 0.6;
    p.biome.hedge_density = 0.15;
    p.biome.wall_density = 0.25;
    p.biome.sun = SunPreset::Morning;
    common::lay_out(&mut p, ROUTE, 450.0, 10.0)?;

    // Gravier sur le balcon, de la sortie de la première épingle au replat.
    let proj = p.projection();
    for pt in &mut p.points {
        let [x, z] = proj.to_local(pt.pos);
        if (x > 20.0 && z > 740.0) || (x > -30.0 && z > 1200.0) {
            pt.surface = Some(SurfaceType::Gravel);
            pt.width = Some(4.8);
        }
    }
    let line = Centerline::build(&p).ok_or("tracé dégénéré")?;
    decorate(&mut p, &line);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../track_core/assets/demo.rallyproj");
    common::finish(&mut p, &line, &out, &[600.0, 2300.0, line.length], SUMMITS)
}

fn decorate(p: &mut TrackProject, line: &Centerline) {
    use FeatureKind::*;
    let terrain = p.terrain.clone();
    let mut w = Painter { project: p, line };

    // Hameau.
    const G: RoofKind = RoofKind::Gabled;
    const H: RoofKind = RoofKind::Hipped;
    for (d, setback, size, height, roof) in [
        (232.0, 10.0, [13.0, 9.0], 6.2, G),
        (246.0, -11.0, [11.0, 8.5], 5.8, G),
        (262.0, 9.0, [10.0, 8.0], 6.6, G),
        (276.0, -9.0, [15.0, 9.0], 6.0, H),
        (292.0, 11.0, [12.0, 10.0], 6.4, G),
        (300.0, -10.0, [9.0, 8.0], 5.4, G),
        (318.0, -13.0, [22.0, 11.0], 7.2, G),
        (330.0, 10.0, [11.0, 9.0], 6.0, H),
        (352.0, 12.0, [12.0, 8.0], 5.6, G),
        (372.0, -11.0, [10.0, 8.0], 5.8, G),
        (286.0, 30.0, [8.0, 6.0], 2.8, G),
    ] {
        w.house(d, setback, size, height, roof);
    }

    w.along(Wall { height: 1.0 }, [205.0, 224.0], 5.2);
    w.along(Wall { height: 1.1 }, [300.0, 322.0], 5.2);
    w.along(Wall { height: 0.9 }, [384.0, 470.0], -5.5);
    w.along(Hedge, [60.0, 190.0], 6.5);
    w.along(Hedge, [90.0, 225.0], -6.5);
    w.along(Hedge, [500.0, 620.0], 6.5);
    w.along(Hedge, [820.0, 930.0], -7.0);
    w.along(Wall { height: 1.0 }, [1010.0, 1130.0], 5.5);
    w.along(Wall { height: 1.0 }, [2850.0, 2990.0], -5.5);
    w.along(Hedge, [3520.0, 3640.0], 7.0);

    // Forêts sur les pentes.
    for (leaf, ring) in [
        (
            LeafKind::Mixed,
            vec![
                [60.0, 690.0],
                [130.0, 640.0],
                [260.0, 660.0],
                [350.0, 740.0],
                [430.0, 880.0],
                [470.0, 1050.0],
                [500.0, 1230.0],
                [480.0, 1420.0],
                [330.0, 1520.0],
                [190.0, 1500.0],
                [170.0, 1340.0],
                [215.0, 1190.0],
                [180.0, 1000.0],
                [120.0, 890.0],
                [20.0, 830.0],
            ],
        ),
        (
            LeafKind::Needleleaved,
            vec![
                [-130.0, 420.0],
                [-90.0, 560.0],
                [-95.0, 690.0],
                [-115.0, 800.0],
                [-160.0, 900.0],
                [-230.0, 1010.0],
                [-340.0, 1060.0],
                [-420.0, 980.0],
                [-390.0, 800.0],
                [-400.0, 600.0],
                [-420.0, 420.0],
                [-480.0, 200.0],
                [-380.0, 120.0],
                [-230.0, 240.0],
            ],
        ),
        (
            LeafKind::Broadleaved,
            vec![
                [-240.0, -560.0],
                [-60.0, -380.0],
                [40.0, -290.0],
                [170.0, -330.0],
                [290.0, -470.0],
                [370.0, -640.0],
                [330.0, -760.0],
                [-200.0, -760.0],
            ],
        ),
        (
            LeafKind::Mixed,
            vec![
                [-720.0, 1080.0],
                [-600.0, 1060.0],
                [-460.0, 1090.0],
                [-470.0, 1000.0],
                [-620.0, 940.0],
                [-760.0, 980.0],
            ],
        ),
        (
            LeafKind::Broadleaved,
            vec![[640.0, 60.0], [740.0, 40.0], [770.0, 120.0], [690.0, 170.0], [610.0, 140.0]],
        ),
    ] {
        w.add(Forest { leaf }, &ring);
    }

    // Cultures dans la plaine, prés autour du hameau et sur le plateau.
    for ring in [
        [[420.0, 180.0], [600.0, 200.0], [620.0, 380.0], [400.0, 400.0]],
        [[640.0, 230.0], [860.0, 210.0], [900.0, 420.0], [650.0, 430.0]],
        [[480.0, 440.0], [860.0, 470.0], [830.0, 610.0], [600.0, 620.0]],
        [[880.0, -560.0], [1140.0, -540.0], [1130.0, -390.0], [900.0, -400.0]],
        [[1000.0, -290.0], [1230.0, -280.0], [1180.0, -120.0], [1010.0, -130.0]],
        [[-720.0, 1445.0], [-440.0, 1370.0], [-450.0, 1550.0], [-700.0, 1580.0]],
    ] {
        w.add(Field, &ring);
    }
    for ring in [
        vec![[600.0, -400.0], [760.0, -400.0], [730.0, -270.0], [640.0, -200.0], [580.0, -260.0]],
        vec![[780.0, -200.0], [960.0, -210.0], [940.0, -60.0], [760.0, -90.0]],
        vec![[180.0, -60.0], [340.0, -80.0], [350.0, 0.0], [220.0, 60.0]],
        vec![
            [130.0, 300.0],
            [230.0, 260.0],
            [270.0, 400.0],
            [200.0, 510.0],
            [60.0, 480.0],
            [60.0, 370.0],
        ],
        vec![[-60.0, 1080.0], [70.0, 1040.0], [130.0, 1160.0], [80.0, 1270.0], [-100.0, 1230.0]],
        vec![
            [-370.0, 1290.0],
            [-250.0, 1230.0],
            [-150.0, 1330.0],
            [-240.0, 1470.0],
            [-380.0, 1450.0],
        ],
    ] {
        w.add(Meadow, &ring);
    }

    // Le ruisseau suit la plus forte pente du relief réel.
    if let Some(t) = &terrain {
        let stream = common::downhill(t, [455.0, 690.0], 900.0);
        w.add(Stream { width: 1.8 }, &stream);
    }

    let lane = |width, surface| Road { width, surface };
    let junction = w.beside(505.0, 0.0);
    w.add(
        lane(3.6, SurfaceType::Asphalt),
        &[
            junction,
            [735.0, -60.0],
            [790.0, 30.0],
            [850.0, 150.0],
            [960.0, 260.0],
            [1120.0, 330.0],
            [1400.0, 420.0],
        ],
    );
    let junction = w.beside(2725.0, 0.0);
    w.add(
        lane(2.8, SurfaceType::Dirt),
        &[junction, [40.0, 1390.0], [-10.0, 1480.0], [-30.0, 1600.0], [-20.0, 1700.0]],
    );

    for [x, z] in [[205.0, 20.0], [300.0, -40.0], [820.0, -140.0], [900.0, -110.0], [20.0, 1200.0]]
    {
        w.add(Tree, &[[x, z]]);
    }

    let end = line.length;
    w.prop(PropKind::StartArch, 12.0, 0.0, 1.0);
    w.prop(PropKind::StartArch, end - 12.0, 0.0, 1.0);
    for (d, side) in [(8.0, 1.0), (8.0, -1.0), (end - 8.0, 1.0), (end - 8.0, -1.0)] {
        w.prop(PropKind::TireStack, d, side * 4.6, 1.0);
    }
    for d in [20.0, 24.0, 28.0] {
        w.prop(PropKind::HayBale, d, -5.0, 1.0);
    }
    // Épingles : panneau à l'approche, bottes à l'extérieur du virage.
    for (apex, sharp) in common::hairpins(line) {
        let outside = -sharp.signum();
        w.prop(PropKind::RoadSign, apex - 75.0, 4.4, 1.0);
        for k in -2..=2 {
            w.prop(PropKind::HayBale, apex + k as f32 * 6.0, outside * 4.8, 1.0);
        }
        w.prop(PropKind::TireStack, apex - 20.0, outside * 4.8, 1.0);
    }
    for (d, lateral, scale) in [(1985.0, 5.5, 1.1), (2105.0, 5.8, 0.8), (2290.0, 5.6, 1.3)] {
        w.prop(PropKind::Rock, d, lateral, scale);
    }
}
