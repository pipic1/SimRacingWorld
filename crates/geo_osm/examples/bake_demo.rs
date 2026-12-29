//! Fabrique la spéciale de démonstration embarquée dans `track_core` : relief réel
//! téléchargé, route et éléments fictifs dessinés ici.
//!
//! `cargo run -p geo_osm --example bake_demo -- [aperçu.png]`

use geo_osm::{Config, Rect, elevation, snap};
use image::{Rgb, RgbImage};
use std::error::Error;
use track_core::*;

const ORIGIN: LatLon = LatLon::new(45.870, 3.035);
const MARGIN_M: f32 = 450.0;
const CELL_M: f32 = 10.0;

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
    ([-650.0, 1310.0], 45.0),
    ([-770.0, 1250.0], 0.0),
];

fn main() -> Result<(), Box<dyn Error>> {
    let mut p = TrackProject::new("Balcons de la faille de Limagne (démo)", ORIGIN);
    p.author = "SimRacingWorld".into();
    p.country = "France".into();
    p.region = "Puy-de-Dôme".into();
    p.description = "Spéciale de démonstration, au bord de la Chaîne des Puys. Le relief est \
        réel (Terrain Tiles) ; la route, le hameau, la végétation et les autres éléments sont \
        fictifs et ne proviennent pas d'OpenStreetMap."
        .into();
    p.seed = 63;
    p.elevation.max_grade_pct = 11.5;
    p.biome.road_width = 5.2;
    p.biome.forest_density = 0.6;
    p.biome.hedge_density = 0.15;
    p.biome.wall_density = 0.25;
    p.biome.sun = SunPreset::Morning;

    let proj = p.projection();
    p.points = snap::control_points(&fillet(ROUTE))
        .into_iter()
        .map(|xz| SplinePoint::new(proj.to_latlon(xz)))
        .collect();

    let area = Rect::around_track(&p, MARGIN_M).ok_or("tracé vide")?;
    let terrain = elevation::fetch_terrain(&Config::default(), ORIGIN, &area, CELL_M, &|_| {})?;
    if let Some(w) = terrain.warning {
        return Err(w.into());
    }
    p.terrain = Some(terrain.grid);
    p.attributions = vec![
        terrain.attribution.to_owned(),
        "Route, bâtiments, végétation et cours d'eau : éléments fictifs créés pour \
         SimRacingWorld, non issus d'OpenStreetMap"
            .into(),
    ];

    // Gravier sur le balcon, de la sortie de la première épingle au replat.
    for pt in &mut p.points {
        let [x, z] = proj.to_local(pt.pos);
        if (x > 20.0 && z > 740.0) || (x > -30.0 && z > 1200.0) {
            pt.surface = Some(SurfaceType::Gravel);
            pt.width = Some(4.8);
        }
    }

    p.points.iter_mut().for_each(|pt| round(&mut pt.pos));
    let line = Centerline::build(&p).ok_or("tracé dégénéré")?;
    decorate(&mut p, &line);
    p.props.iter_mut().for_each(|prop| round(&mut prop.pos));
    p.features.iter_mut().flat_map(|f| &mut f.geometry).for_each(round);
    report(&p, &line);
    if let Some(path) = std::env::args().nth(1) {
        preview(&p, &line).save(path)?;
    }
    let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../track_core/assets/demo.rallyproj");
    p.save(out, ProjectFormat::Binary)?;
    println!("{out} : {} octets", std::fs::metadata(out)?.len());
    Ok(())
}

/// Précision native d'OSM (1 cm) : le passage par JSON reste alors exact.
fn round(p: &mut LatLon) {
    p.lat = (p.lat * 1e7).round() / 1e7;
    p.lon = (p.lon * 1e7).round() / 1e7;
}

/// Raccorde les segments par des arcs de cercle échantillonnés tous les 2 m environ.
fn fillet(route: &[([f32; 2], f32)]) -> Vec<[f32; 2]> {
    let mut out = vec![route[0].0];
    for w in route.windows(3) {
        let ([ax, az], [bx, bz], [cx, cz]) = (w[0].0, w[1].0, w[2].0);
        let radius = w[1].1;
        let unit = |x: f32, z: f32| [x / x.hypot(z), z / x.hypot(z)];
        let (u, v) = (unit(bx - ax, bz - az), unit(cx - bx, cz - bz));
        let turn = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]);
        let tangent = radius * (turn.abs() * 0.5).tan();
        let start = [bx - u[0] * tangent, bz - u[1] * tangent];
        let steps = (radius * turn.abs() / 2.0).ceil().max(1.0);
        for i in 0..=steps as u32 {
            let a = turn * i as f32 / steps;
            // Corde depuis l'entrée du virage, tournée de la moitié de l'angle parcouru.
            let chord = 2.0 * radius * (a.abs() * 0.5).sin();
            let (s, c) = (a * 0.5).sin_cos();
            out.push([
                start[0] + chord * (u[0] * c - u[1] * s),
                start[1] + chord * (u[0] * s + u[1] * c),
            ]);
        }
    }
    out.push(route[route.len() - 1].0);
    out
}

struct Painter<'a> {
    project: &'a mut TrackProject,
    line: &'a Centerline,
}

impl Painter<'_> {
    fn add(&mut self, kind: FeatureKind, pts: &[[f32; 2]]) {
        let proj = self.project.projection();
        // Identifiants négatifs : convention OSM pour les objets absents de la base.
        let osm_id = -(self.project.features.len() as i64) - 1;
        let geometry = pts.iter().map(|p| proj.to_latlon(*p)).collect();
        self.project.features.push(MapFeature { osm_id, kind, geometry });
    }

    /// Point à `lateral` mètres de l'axe (positif à droite), à la distance `d`.
    fn beside(&self, d: f32, lateral: f32) -> [f32; 2] {
        let p = self.line.sample_at(d).offset(lateral);
        [p[0], p[2]]
    }

    /// Haie ou mur parallèle à la route.
    fn along(&mut self, kind: FeatureKind, [from, to]: [f32; 2], lateral: f32) {
        let n = ((to - from) / 15.0).ceil();
        let pts: Vec<_> = (0..=n as u32)
            .map(|i| self.beside(from + (to - from) * i as f32 / n, lateral))
            .collect();
        self.add(kind, &pts);
    }

    /// Bâtiment rectangulaire parallèle à la route, façade à `setback` mètres de l'axe.
    fn house(&mut self, d: f32, setback: f32, [len, depth]: [f32; 2], height: f32, roof: RoofKind) {
        let s = self.line.sample_at(d);
        let side = setback.signum();
        let corner = |along: f32, away: f32| {
            let lateral = setback + side * away;
            [
                s.pos[0] + s.forward[0] * along + s.right[0] * lateral,
                s.pos[2] + s.forward[1] * along + s.right[1] * lateral,
            ]
        };
        let h = len * 0.5;
        let ring = [corner(-h, 0.0), corner(h, 0.0), corner(h, depth), corner(-h, depth)];
        self.add(FeatureKind::Building { height, roof }, &ring);
    }

    fn prop(&mut self, kind: PropKind, d: f32, lateral: f32, scale: f32) {
        let pos = self.project.projection().to_latlon(self.beside(d, lateral));
        let yaw_deg = self.line.sample_at(d).heading().to_degrees().rem_euclid(360.0);
        self.project.props.push(PlacedProp { kind, pos, yaw_deg, scale });
    }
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
        [[-700.0, 1380.0], [-420.0, 1370.0], [-440.0, 1540.0], [-690.0, 1550.0]],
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
        let stream = downhill(t, [455.0, 690.0], 900.0);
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
    for (apex, sharp) in hairpins(line) {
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

/// Sommet et courbure de chaque virage de rayon inférieur à 20 m.
fn hairpins(line: &Centerline) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    for s in line.samples.iter().filter(|s| s.curvature.abs() > 1.0 / 20.0) {
        match out.last_mut() {
            Some(last) if s.distance - last.0 < 60.0 => {
                if s.curvature.abs() > last.1.abs() {
                    *last = (s.distance, s.curvature);
                }
            }
            _ => out.push((s.distance, s.curvature)),
        }
    }
    out
}

/// Descente du gradient, limitée à `max_len` mètres.
fn downhill(t: &TerrainGrid, start: [f32; 2], max_len: f32) -> Vec<[f32; 2]> {
    const STEP: f32 = 12.0;
    let mut pts = vec![start];
    let mut dir = [0.0f32; 2];
    let [mut x, mut z] = start;
    while pts.len() as f32 * STEP < max_len {
        let r = 25.0;
        let g = [t.height(x - r, z) - t.height(x + r, z), t.height(x, z - r) - t.height(x, z + r)];
        // Un peu d'inertie lisse le cours.
        dir = [dir[0] * 0.6 + g[0], dir[1] * 0.6 + g[1]];
        let n = dir[0].hypot(dir[1]);
        x += dir[0] / n * STEP;
        z += dir[1] / n * STEP;
        if n < 1e-3 || !t.contains(x, z) {
            break;
        }
        pts.push([x, z]);
    }
    pts
}

fn report(p: &TrackProject, line: &Centerline) {
    println!("{:#?}", TrackStats::compute(line));
    println!("{} points, {:?}", p.points.len(), validate(p));
    println!("épingles : {:?}", hairpins(line));
    for part in line.samples.chunks(50) {
        let depth = |s: &TrackSample| s.pos[1] - p.terrain_height(s.pos[0], s.pos[2]);
        let (low, high) =
            part.iter().map(depth).fold((0.0f32, 0.0f32), |(l, h), d| (l.min(d), h.max(d)));
        let grade = part.iter().map(|s| s.grade.abs()).fold(0.0, f32::max) * 100.0;
        println!(
            "{:5.0} m : déblai {low:5.1} m, remblai {high:4.1} m, pente maximale {grade:4.1} %",
            part[0].distance
        );
    }
    let mut closest = (f32::INFINITY, 0.0, 0.0);
    for a in &line.samples {
        for b in line.samples.iter().filter(|b| b.distance > a.distance + 90.0) {
            let gap = (a.pos[0] - b.pos[0]).hypot(a.pos[2] - b.pos[2]);
            if gap < closest.0 {
                closest = (gap, a.distance, b.distance);
            }
        }
    }
    println!("tronçons non adjacents les plus proches : {closest:?}");
    let proj = p.projection();
    for f in p.features.iter().filter(|f| !matches!(f.kind, FeatureKind::Road { .. })) {
        for w in f.geometry.windows(2) {
            let (a, b) = (proj.to_local(w[0]), proj.to_local(w[1]));
            let near = (0..=20)
                .filter_map(|i| {
                    let t = i as f32 / 20.0;
                    line.nearest(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, 4.0)
                })
                .next();
            if let Some(n) = near
                && !f.kind.is_area() | matches!(f.kind, FeatureKind::Building { .. })
            {
                println!("{} {:?} touche la route à {:.0} m", f.osm_id, f.kind, n.distance);
                break;
            }
        }
    }
}

/// Relief ombré, courbes tous les 10 m, éléments et tracé, à 2 m par pixel.
fn preview(p: &TrackProject, line: &Centerline) -> RgbImage {
    const M: f32 = 2.0;
    let Some(t) = &p.terrain else { return RgbImage::new(1, 1) };
    let (min, max) = (t.min, t.max());
    let size = |k: usize| ((max[k] - min[k]) / M) as u32;
    let world = |px: u32, py: u32| [min[0] + px as f32 * M, min[1] + py as f32 * M];
    let mut img = RgbImage::from_fn(size(0), size(1), |px, py| {
        let [x, z] = world(px, py);
        let h = t.height(x, z);
        let g = [t.height(x + 10.0, z) - h, t.height(x, z + 10.0) - h];
        let shade = (0.8 + (g[0] + g[1]) * 0.07).clamp(0.25, 1.0);
        let level = |v: f32| (v / 10.0).floor();
        let contour =
            level(h) != level(t.height(x + M, z)) || level(h) != level(t.height(x, z + M));
        let k = if contour { shade * 0.8 } else { shade };
        Rgb([(225.0 * k) as u8, (228.0 * k) as u8, (205.0 * k) as u8])
    });

    let proj = p.projection();
    let pixel = |[x, z]: [f32; 2]| [(x - min[0]) / M, (z - min[1]) / M];
    for f in &p.features {
        let color = match f.kind {
            FeatureKind::Road { .. } => [90, 90, 90],
            FeatureKind::Building { .. } => [170, 40, 30],
            FeatureKind::Hedge => [20, 110, 20],
            FeatureKind::Wall { .. } => [110, 70, 40],
            FeatureKind::Forest { .. } => [40, 120, 50],
            FeatureKind::Field => [215, 180, 70],
            FeatureKind::Meadow => [140, 200, 90],
            FeatureKind::Water | FeatureKind::Stream { .. } => [40, 90, 210],
            FeatureKind::Tree => [0, 80, 0],
        };
        let pts: Vec<_> = f.geometry.iter().map(|g| pixel(proj.to_local(*g))).collect();
        if f.kind.is_area() {
            fill(&mut img, &pts, color);
        } else {
            stroke(&mut img, &pts, 1.5, color);
        }
    }
    for w in line.samples.windows(2) {
        let color = if w[0].surface == SurfaceType::Gravel { [240, 120, 0] } else { [20, 20, 20] };
        stroke(&mut img, &[w[0].pos, w[1].pos].map(|q| pixel([q[0], q[2]])), 1.8, color);
    }
    for prop in &p.props {
        stroke(&mut img, &[pixel(proj.to_local(prop.pos))], 1.8, [200, 0, 200]);
    }
    img
}

fn fill(img: &mut RgbImage, ring: &[[f32; 2]], color: [u8; 3]) {
    for (px, py, out) in img.enumerate_pixels_mut() {
        let (x, y) = (px as f32, py as f32);
        let crossings = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .filter(|(a, b)| {
                (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0]
            })
            .count();
        if crossings % 2 == 1 {
            for k in 0..3 {
                out[k] = ((out[k] as u16 + color[k] as u16) / 2) as u8;
            }
        }
    }
}

/// Trait épais ; un seul point donne une pastille.
fn stroke(img: &mut RgbImage, pts: &[[f32; 2]], radius: f32, color: [u8; 3]) {
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1).min(pts.len() - 1)]);
        let steps = ((a[0] - b[0]).hypot(a[1] - b[1]) * 2.0).ceil().max(1.0);
        for s in 0..=steps as u32 {
            let t = s as f32 / steps;
            let (cx, cy) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
            let r = radius.ceil() as i32;
            for (dx, dy) in (-r..=r).flat_map(|dx| (-r..=r).map(move |dy| (dx, dy))) {
                let (x, y) = (cx + dx as f32, cy + dy as f32);
                let inside =
                    x >= 0.0 && y >= 0.0 && x < img.width() as f32 && y < img.height() as f32;
                if (dx * dx + dy * dy) as f32 <= radius * radius && inside {
                    img.put_pixel(x as u32, y as u32, Rgb(color));
                }
            }
        }
    }
}
