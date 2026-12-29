//! Fabrique `examples/alpes.rallyproj` : montée fictive vers le col du Galibier, sur
//! le relief réel, face à la Meije et aux Écrins.
//!
//! `cargo run -p geo_osm --example bake_alpes -- [dossier d'aperçus]`

mod common;

use common::{DISCLAIMER, Outcome, Painter, horizon::Summit};
use std::path::Path;
use track_core::*;

/// Sommets de la route `[x, z]` et rayon de raccordement. Issus d'une recherche de
/// chemin sur le relief (pente et virages pénalisés), puis simplifiés à la main.
const ROUTE: &[([f32; 2], f32)] = &[
    ([-60.0, 200.0], 0.0),
    ([-220.0, 200.0], 40.0),
    ([-278.0, 171.0], 20.0),
    ([-258.0, 131.0], 20.0),
    ([-200.0, 140.0], 40.0),
    ([360.0, 140.0], 60.0),
    ([440.0, 95.0], 60.0),
    ([560.0, -45.0], 60.0),
    ([700.0, -115.0], 50.0),
    ([762.0, -118.0], 20.0),
    ([762.0, -160.0], 20.0),
    ([700.0, -180.0], 40.0),
    ([380.0, -180.0], 40.0),
    ([318.0, -150.0], 20.0),
    ([300.0, -190.0], 20.0),
    ([360.0, -220.0], 40.0),
    ([480.0, -222.0], 60.0),
    ([640.0, -300.0], 60.0),
    ([720.0, -355.0], 60.0),
    ([840.0, -358.0], 40.0),
    ([898.0, -330.0], 20.0),
    ([918.0, -371.0], 20.0),
    ([740.0, -540.0], 80.0),
    ([500.0, -760.0], 60.0),
    ([442.0, -789.0], 20.0),
    ([462.0, -829.0], 20.0),
    ([540.0, -820.0], 30.0),
    ([720.0, -820.0], 60.0),
    ([920.0, -722.0], 60.0),
    ([1000.0, -715.0], 60.0),
    ([1240.0, -600.0], 60.0),
    ([1340.0, -495.0], 50.0),
    ([1389.0, -422.0], 20.0),
    ([1429.0, -442.0], 20.0),
    ([1370.0, -530.0], 50.0),
    ([1220.0, -700.0], 60.0),
    ([1180.0, -780.0], 60.0),
    ([1100.0, -860.0], 60.0),
    ([1020.0, -1000.0], 60.0),
    ([840.0, -1100.0], 60.0),
    ([750.0, -1200.0], 60.0),
    ([540.0, -1420.0], 80.0),
    ([380.0, -1500.0], 60.0),
    // Sur la crête du col, le Mont Blanc apparaît au nord.
    ([325.0, -1550.0], 50.0),
    ([255.0, -1582.0], 50.0),
    ([190.0, -1600.0], 0.0),
];

const SUMMITS: &[Summit] = &[
    Summit { name: "La Meije", pos: LatLon::new(45.0047, 6.3086), altitude: 3983.0 },
    Summit { name: "Barre des Écrins", pos: LatLon::new(44.9219, 6.3600), altitude: 4102.0 },
    Summit { name: "Aiguilles d'Arves", pos: LatLon::new(45.1233, 6.3375), altitude: 3514.0 },
    Summit { name: "Grande Casse", pos: LatLon::new(45.4047, 6.8270), altitude: 3855.0 },
    Summit { name: "Mont Viso", pos: LatLon::new(44.6674, 7.0909), altitude: 3841.0 },
    Summit { name: "Mont Blanc", pos: LatLon::new(45.8328, 6.8650), altitude: 4808.0 },
];

fn main() -> Outcome<()> {
    let mut p = TrackProject::new("Lacets du Galibier", LatLon::new(45.050, 6.405));
    p.author = "SimRacingWorld".into();
    p.country = "France".into();
    p.region = "Hautes-Alpes".into();
    p.description =
        format!("Montée au col du Galibier, face à la Meije et aux Écrins. {DISCLAIMER}");
    p.seed = 2642;
    p.elevation.max_grade_pct = 11.8;
    p.biome.road_width = 5.4;
    p.biome.shoulder = ShoulderKind::Gravel;
    p.biome.forest_density = 0.45;
    p.biome.broadleaf_ratio = 0.0;
    p.biome.undergrowth_density = 0.25;
    p.biome.hedge_density = 0.0;
    p.biome.wall_density = 0.1;
    p.biome.dryness = 0.35;
    p.biome.sun = SunPreset::Morning;
    p.biome.snow_line = 2850.0;
    p.biome.fog = 0.04;
    common::lay_out(&mut p, ROUTE, 800.0, 9.0)?;
    let line = Centerline::build(&p).ok_or("tracé dégénéré")?;
    decorate(&mut p, &line);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/alpes.rallyproj");
    common::finish(&mut p, &line, &out, &[30.0, 3000.0, line.length], SUMMITS)
}

fn decorate(p: &mut TrackProject, line: &Centerline) {
    use FeatureKind::*;
    let terrain = p.terrain.clone();
    let mut w = Painter { project: p, line };

    // Chalets d'alpage près du départ, refuge près du col.
    for (d, setback, size, height, roof) in [
        (50.0, 11.0, [12.0, 9.0], 6.0, RoofKind::Gabled),
        (75.0, 14.0, [10.0, 8.0], 5.4, RoofKind::Gabled),
        (95.0, -11.0, [16.0, 9.0], 6.4, RoofKind::Gabled),
        (line.length - 110.0, 13.0, [18.0, 10.0], 7.5, RoofKind::Gabled),
    ] {
        w.house(d, setback, size, height, roof);
    }

    // Mélèzes et pins cembro sous 2 250 m environ, alpages au-dessus.
    for (leaf, ring) in [
        (
            LeafKind::Needleleaved,
            vec![
                [330.0, 230.0],
                [560.0, 130.0],
                [700.0, 60.0],
                [900.0, 60.0],
                [1200.0, 190.0],
                [1450.0, 380.0],
                [1400.0, 700.0],
                [1000.0, 760.0],
                [650.0, 700.0],
                [380.0, 480.0],
            ],
        ),
        (
            LeafKind::Needleleaved,
            vec![
                [-700.0, 60.0],
                [-480.0, 40.0],
                [-340.0, 120.0],
                [-330.0, 260.0],
                [-150.0, 330.0],
                [120.0, 380.0],
                [150.0, 620.0],
                [-60.0, 720.0],
                [-420.0, 560.0],
                [-650.0, 330.0],
            ],
        ),
        (
            LeafKind::Needleleaved,
            vec![[-120.0, 90.0], [150.0, 85.0], [300.0, 90.0], [260.0, -40.0], [60.0, -60.0]],
        ),
    ] {
        w.add(Forest { leaf }, &ring);
    }
    for ring in [
        vec![[330.0, 60.0], [480.0, -40.0], [620.0, -150.0], [340.0, -120.0], [280.0, -20.0]],
        vec![[380.0, -260.0], [560.0, -300.0], [780.0, -420.0], [560.0, -640.0], [350.0, -600.0]],
        vec![
            [520.0, -860.0],
            [900.0, -780.0],
            [1080.0, -800.0],
            [800.0, -1080.0],
            [560.0, -1200.0],
        ],
        vec![[960.0, -640.0], [820.0, -540.0], [960.0, -380.0], [1300.0, -420.0], [1200.0, -580.0]],
        vec![[840.0, -260.0], [1050.0, -280.0], [1250.0, -150.0], [1100.0, 60.0], [820.0, -20.0]],
        vec![
            [-800.0, -260.0],
            [-300.0, -220.0],
            [180.0, -260.0],
            [100.0, -520.0],
            [-600.0, -560.0],
        ],
    ] {
        w.add(Meadow, &ring);
    }

    // Torrent dans le talweg, à l'écart de la route.
    if let Some(t) = &terrain {
        let stream = common::downhill(t, [470.0, 330.0], 1100.0);
        w.add(Stream { width: 2.5 }, &stream);
    }
    w.along(Wall { height: 0.9 }, [115.0, 180.0], 5.5);
    w.along(Wall { height: 0.8 }, [line.length - 420.0, line.length - 180.0], -5.5);
    let junction = w.beside(0.0, 0.0);
    w.add(
        Road { width: 3.0, surface: SurfaceType::Gravel },
        &[junction, [120.0, 215.0], [230.0, 270.0], [310.0, 420.0], [290.0, 620.0], [320.0, 800.0]],
    );

    let end = line.length;
    w.prop(PropKind::StartArch, 12.0, 0.0, 1.0);
    w.prop(PropKind::StartArch, end - 12.0, 0.0, 1.0);
    for (d, side) in [(8.0, 1.0), (8.0, -1.0), (end - 8.0, 1.0), (end - 8.0, -1.0)] {
        w.prop(PropKind::TireStack, d, side * 4.6, 1.0);
    }
    for (apex, sharp) in common::hairpins(line) {
        let outside = -sharp.signum();
        w.prop(PropKind::RoadSign, apex - 75.0, 4.4, 1.0);
        for k in -2..=2 {
            w.prop(PropKind::HayBale, apex + k as f32 * 6.0, outside * 4.8, 1.0);
        }
    }
    // Éboulis au bord de la partie haute.
    for k in 0..9 {
        let d = end * 0.55 + k as f32 * 260.0;
        if d < end - 60.0 {
            let side = if k % 2 == 0 { 1.0 } else { -1.0 };
            w.prop(PropKind::Rock, d, side * (6.0 + (k % 3) as f32), 0.7 + 0.3 * (k % 4) as f32);
        }
    }
}
