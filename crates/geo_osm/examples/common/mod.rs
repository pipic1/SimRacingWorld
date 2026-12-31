//! Outils communs aux fabriques de spéciales : relief réel, route et décor fictifs.

pub mod horizon;
mod preview;

use geo_osm::{Config, Rect, elevation, snap};
use std::{error::Error, path::Path};
use track_core::*;

pub type Outcome<T> = Result<T, Box<dyn Error>>;

pub const DISCLAIMER: &str = "Le relief et les sommets à l'horizon sont réels (Terrain Tiles) ; \
    la route, les bâtiments, la végétation et les autres éléments sont fictifs et ne \
    proviennent pas d'OpenStreetMap.";

/// Pose la route sur le relief réel téléchargé autour d'elle.
pub fn lay_out(
    p: &mut TrackProject,
    route: &[([f32; 2], f32)],
    margin: f32,
    cell: f32,
) -> Outcome<()> {
    let proj = p.projection();
    p.points = snap::control_points(&fillet(route))
        .into_iter()
        .map(|xz| SplinePoint::new(proj.to_latlon(xz)))
        .collect();
    p.points.iter_mut().for_each(|pt| round(&mut pt.pos));

    let cfg = Config::default();
    let area = Rect::around_track(p, margin).ok_or("tracé vide")?;
    let terrain = elevation::fetch_terrain(&cfg, p.origin, &area, cell, &|_| {})?;
    if let Some(w) = terrain.warning {
        return Err(w.into());
    }
    p.terrain = Some(terrain.grid);
    p.panorama = Some(elevation::fetch_panorama(&cfg, p.origin, &area, &|_| {})?);
    p.attributions = vec![
        terrain.attribution.to_owned(),
        "Route, bâtiments, végétation et cours d'eau : éléments fictifs créés pour \
         SimRacingWorld, non issus d'OpenStreetMap"
            .into(),
    ];
    Ok(())
}

/// Contrôle, enregistre, puis dessine la carte et le tour d'horizon dans `argv[1]`.
pub fn finish(
    p: &mut TrackProject,
    line: &Centerline,
    out: &Path,
    views: &[f32],
    summits: &[horizon::Summit],
) -> Outcome<()> {
    p.props.iter_mut().for_each(|prop| round(&mut prop.pos));
    p.features.iter_mut().flat_map(|f| &mut f.geometry).for_each(round);
    report(p, line);
    p.save(out, ProjectFormat::Binary)?;
    println!("{} : {} octets", out.display(), std::fs::metadata(out)?.len());

    let scenery = horizon::Horizon::new(p).ok_or("relief ou panorama absent")?;
    let eyes: Vec<_> = views.iter().map(|d| scenery.eye(line.sample_at(*d).pos)).collect();
    for (d, eye) in views.iter().zip(&eyes) {
        for s in summits {
            println!("vue à {d:.0} m : {}", scenery.sight(eye, s));
        }
    }
    if let Some(dir) = std::env::args().nth(1).map(std::path::PathBuf::from) {
        std::fs::create_dir_all(&dir)?;
        preview::map(p, line).save(dir.join("carte.png"))?;
        preview::skylines(&scenery, &eyes, summits).save(dir.join("horizon.png"))?;
    }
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
        let unit = |x: f32, z: f32| [x / x.hypot(z), z / x.hypot(z)];
        let (u, v) = (unit(bx - ax, bz - az), unit(cx - bx, cz - bz));
        let turn = (u[0] * v[1] - u[1] * v[0]).atan2(u[0] * v[0] + u[1] * v[1]);
        // Le raccordement n'occupe pas plus de la moitié de chaque segment.
        let half = (bx - ax).hypot(bz - az).min((cx - bx).hypot(cz - bz)) * 0.5;
        let radius = w[1].1.min(half / (turn.abs() * 0.5).tan().max(1e-3));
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

pub struct Painter<'a> {
    pub project: &'a mut TrackProject,
    pub line: &'a Centerline,
}

impl Painter<'_> {
    pub fn add(&mut self, kind: FeatureKind, pts: &[[f32; 2]]) {
        let proj = self.project.projection();
        // Identifiants négatifs : convention OSM pour les objets absents de la base.
        let osm_id = -(self.project.features.len() as i64) - 1;
        let geometry = pts.iter().map(|p| proj.to_latlon(*p)).collect();
        self.project.features.push(MapFeature { osm_id, kind, geometry, name: None });
    }

    /// Point à `lateral` mètres de l'axe (positif à droite), à la distance `d`.
    pub fn beside(&self, d: f32, lateral: f32) -> [f32; 2] {
        let p = self.line.sample_at(d).offset(lateral);
        [p[0], p[2]]
    }

    /// Haie ou mur parallèle à la route.
    pub fn along(&mut self, kind: FeatureKind, [from, to]: [f32; 2], lateral: f32) {
        let n = ((to - from) / 15.0).ceil();
        let pts: Vec<_> = (0..=n as u32)
            .map(|i| self.beside(from + (to - from) * i as f32 / n, lateral))
            .collect();
        self.add(kind, &pts);
    }

    /// Bâtiment rectangulaire parallèle à la route, façade à `setback` mètres de l'axe.
    pub fn house(
        &mut self,
        d: f32,
        setback: f32,
        [len, depth]: [f32; 2],
        height: f32,
        roof: RoofKind,
    ) {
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
        self.add(
            FeatureKind::Building {
                height,
                roof,
                kind: BuildingKind::default(),
                wall_color: None,
                roof_color: None,
            },
            &ring,
        );
    }

    pub fn prop(&mut self, kind: PropKind, d: f32, lateral: f32, scale: f32) {
        let pos = self.project.projection().to_latlon(self.beside(d, lateral));
        let yaw_deg = self.line.sample_at(d).heading().to_degrees().rem_euclid(360.0);
        self.project.props.push(PlacedProp { kind, pos, yaw_deg, scale });
    }
}

/// Sommet et courbure de chaque virage de rayon inférieur à 20 m.
pub fn hairpins(line: &Centerline) -> Vec<(f32, f32)> {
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
pub fn downhill(t: &TerrainGrid, start: [f32; 2], max_len: f32) -> Vec<[f32; 2]> {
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
