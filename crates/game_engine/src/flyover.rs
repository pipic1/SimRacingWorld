//! Survols de la spéciale avant le départ : une suite de plans de drone calculés une fois,
//! du départ à l'arrivée, sur les courbes et les points remarquables.

use crate::pacenotes::{Grade, Note, Pacenotes};
use bevy::prelude::*;
use std::f32::consts::{PI, TAU};
use track_core::Centerline;
use world_gen::World as RallyWorld;

/// Images clés par seconde de plan.
const RATE: f32 = 4.0;
/// Hauteur libre sous le drone : les plus grands arbres passent dessous.
const CLEAR: f32 = 30.0;
/// Hauteur libre le long de la visée, pour qu'aucune crête ne cache la route.
const SIGHT: f32 = 6.0;
/// Nombre maximal de plans entre le départ et l'arrivée.
const STOPS: usize = 8;

/// Un plan : trajectoire de l'appareil et de son point de mire, à cadence régulière.
#[derive(Debug, Clone)]
pub struct Flight {
    pub title: String,
    pub detail: String,
    pub secs: f32,
    /// Champ vertical (radians).
    pub fov: f32,
    /// Tronçon montré, le long du tracé.
    pub span: [f32; 2],
    eyes: Vec<Vec3>,
    looks: Vec<Vec3>,
}

impl Flight {
    /// Appareil et point de mire, `t` secondes après le début du plan.
    pub fn at(&self, t: f32) -> (Vec3, Vec3) {
        let f = (t / self.secs).clamp(0.0, 1.0) * (self.eyes.len() - 1) as f32;
        (along(&self.eyes, f), along(&self.looks, f))
    }
}

/// Catmull-Rom entre images clés : vitesse continue, aucun à-coup.
fn along(keys: &[Vec3], f: f32) -> Vec3 {
    let last = keys.len() - 1;
    let i = (f as usize).min(last.saturating_sub(1));
    let t = f - i as f32;
    let (b, c) = (keys[i], keys[(i + 1).min(last)]);
    let a = if i == 0 { 2.0 * b - c } else { keys[i - 1] };
    let d = if i + 2 > last { 2.0 * c - b } else { keys[i + 2] };
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

/// Façon de filmer un tronçon.
#[derive(Debug, Clone, Copy)]
enum Move {
    /// Tourne autour du milieu du tronçon, en oblique : à la verticale, les arbres lointains
    /// montrent leurs plans croisés. `least` : éloignement minimal ; `rise` : hauteur
    /// rapportée à l'éloignement, basse pour laisser voir l'horizon.
    Orbit { least: f32, rise: f32 },
    /// Suit la route, `height` au-dessus et `back` en arrière.
    Chase { height: f32, back: f32 },
}

struct Stop {
    title: String,
    detail: String,
    span: [f32; 2],
    secs: f32,
    shot: Move,
}

/// Plans dans l'ordre de la course ; vide si le tracé est trop court pour être survolé.
pub fn plan(world: &RallyWorld, notes: &Pacenotes) -> Vec<Flight> {
    let line = &world.line;
    let (start, finish) = (world.start_distance(), world.finish_distance());
    if line.samples.len() < 8 || finish - start < 250.0 {
        return Vec::new();
    }
    let mut stops = remarkable(world, notes, start, finish);
    let reach = (0.25 * (finish - start)).min(230.0);
    stops.insert(
        0,
        Stop {
            title: "Départ".into(),
            detail: if line.closed {
                format!("tour de {}", km(line.length))
            } else {
                format!("{} à parcourir", km(finish - start))
            },
            span: [start, start + reach],
            secs: 7.5,
            shot: Move::Chase { height: 34.0, back: 70.0 },
        },
    );
    if !line.closed {
        stops.push(Stop {
            title: "Arrivée".into(),
            detail: format!("après {}", km(finish - start)),
            span: [finish - reach, finish],
            secs: 7.5,
            shot: Move::Chase { height: 46.0, back: 75.0 },
        });
    }
    stops.into_iter().map(|s| film(world, s)).collect()
}

fn km(metres: f32) -> String {
    format!("{:.1} km", metres / 1000.0).replace('.', ",")
}

/// Points remarquables, du plus parlant au moins parlant, puis remis dans l'ordre du tracé.
fn remarkable(world: &RallyWorld, notes: &Pacenotes, start: f32, finish: f32) -> Vec<Stop> {
    let line = &world.line;
    let samples = &line.samples;
    let mut found: Vec<Stop> = Vec::new();
    let mut add = |stop: Option<Stop>| {
        let Some(s) = stop else { return };
        let mid = |s: &[f32; 2]| 0.5 * (s[0] + s[1]);
        let apart = |o: &Stop| (mid(&o.span) - mid(&s.span)).abs() > 190.0;
        // Le départ et l'arrivée ont déjà leur plan.
        let free = mid(&s.span) > start + 120.0 && (line.closed || mid(&s.span) < finish - 120.0);
        if found.len() < STOPS && free && found.iter().all(apart) {
            found.push(s);
        }
    };
    let bend = |n: &Note| Stop {
        title: match n.grade {
            Grade::Hairpin => "Épingle",
            Grade::One | Grade::Two => "Virage serré",
            _ => "Grande courbe",
        }
        .into(),
        detail: {
            let side = if n.right { "à droite" } else { "à gauche" };
            [
                (true, side),
                (n.long, "en longueur"),
                (n.tightens, "se resserre"),
                (n.over_crest, "sur une bosse"),
            ]
            .into_iter()
            .filter_map(|(on, word)| on.then_some(word))
            .collect::<Vec<_>>()
            .join("  ·  ")
        },
        span: [n.start, n.end],
        secs: 7.0,
        shot: Move::Orbit { least: 62.0, rise: 1.0 },
    };
    let mut bends: Vec<&Note> = notes.notes.iter().filter(|n| n.grade.turn() > 0.0).collect();
    bends.sort_by(|a, b| b.grade.turn().total_cmp(&a.grade.turn()));

    add(winding(line, notes, start, finish));
    add(bends.first().map(|n| bend(n)));
    // Sommet, s'il y a vraiment du relief.
    let inside = || samples.iter().filter(|s| (start..=finish).contains(&s.distance));
    let low = inside().map(|s| s.pos[1]).fold(f32::MAX, f32::min);
    if let Some(top) = inside().max_by(|a, b| a.pos[1].total_cmp(&b.pos[1]))
        && top.pos[1] - low > 30.0
    {
        add(Some(Stop {
            title: "Point culminant".into(),
            detail: format!("{:.0} m d'altitude", top.pos[1]),
            span: [top.distance - 60.0, top.distance + 60.0],
            secs: 8.0,
            shot: Move::Orbit { least: 130.0, rise: 0.36 },
        }));
    }
    for sign in world.town_signs.iter().filter(|s| !s.exit).take(2) {
        add(line.nearest(sign.pos[0], sign.pos[2], 40.0).map(|n| Stop {
            title: "Traversée de village".into(),
            detail: sign.name.clone(),
            span: [n.distance - 20.0, n.distance + 170.0],
            secs: 7.0,
            shot: Move::Chase { height: 48.0, back: 70.0 },
        }));
    }
    add(straight(line, notes, start, finish));
    for n in &notes.notes {
        if let Grade::Surface(s) = n.grade {
            add(Some(Stop {
                title: "Changement de revêtement".into(),
                detail: s.label().to_lowercase(),
                span: [n.start - 70.0, n.start + 90.0],
                secs: 6.5,
                shot: Move::Chase { height: 34.0, back: 55.0 },
            }));
            break;
        }
    }
    add(bends.iter().skip(1).find(|n| n.grade.turn() >= 88.0).map(|n| bend(n)));
    add(notes.notes.iter().find(|n| n.grade == Grade::Crest).map(|n| Stop {
        title: "Bosse".into(),
        detail: String::new(),
        span: [n.start - 60.0, n.start + 60.0],
        secs: 6.0,
        shot: Move::Chase { height: 32.0, back: 50.0 },
    }));
    // Tracé sans histoire : d'autres virages, pour montrer toute sa longueur.
    bends.iter().skip(1).take(40).for_each(|n| add(Some(bend(n))));
    found.sort_by(|a, b| a.span[0].total_cmp(&b.span[0]));
    found
}

/// Tronçon où la route tourne le plus.
fn winding(line: &Centerline, notes: &Pacenotes, start: f32, finish: f32) -> Option<Stop> {
    let long = (0.3 * (finish - start)).min(380.0);
    let turned = |from: f32| -> f32 {
        line.samples
            .iter()
            .filter(|s| (from..from + long).contains(&s.distance))
            .map(|s| s.curvature.abs() * line.step)
            .sum()
    };
    let steps = ((finish - start - long) / 40.0).max(0.0) as usize;
    let (from, angle) = (0..=steps)
        .map(|k| start + 40.0 * k as f32)
        .map(|d| (d, turned(d)))
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let bends = notes
        .notes
        .iter()
        .filter(|n| n.grade.turn() > 0.0 && (from..from + long).contains(&n.apex))
        .count();
    (angle > 1.6 && bends >= 3).then(|| Stop {
        title: "Enchaînement de virages".into(),
        detail: format!("{bends} virages en {long:.0} m"),
        span: [from, from + long],
        secs: 9.5,
        shot: Move::Orbit { least: 150.0, rise: 1.0 },
    })
}

/// Plus longue portion rapide, sans virage plus serré que « 5 ».
fn straight(line: &Centerline, notes: &Pacenotes, start: f32, finish: f32) -> Option<Stop> {
    let slow = notes.notes.iter().filter(|n| n.grade.turn() > 48.0);
    let mut ends: Vec<[f32; 2]> = slow.map(|n| [n.start, n.end]).collect();
    ends.push([finish, finish]);
    let mut from = start;
    let mut best = [0.0f32; 2];
    for [a, b] in ends {
        if a - from > best[1] - best[0] {
            best = [from, a];
        }
        from = from.max(b);
    }
    let long = best[1] - best[0];
    let drift = line.samples.iter().filter(|s| (best[0]..best[1]).contains(&s.distance));
    let angle: f32 = drift.map(|s| s.curvature.abs() * line.step).sum();
    let mid = 0.5 * (best[0] + best[1]);
    let shown = (0.5 * long).min(160.0);
    (long > 220.0).then(|| Stop {
        title: if angle < 0.35 { "Ligne droite" } else { "Portion rapide" }.into(),
        detail: format!("{:.0} m à fond", 10.0 * (long / 10.0).floor()),
        span: [mid - shown, mid + shown],
        secs: 7.0,
        shot: Move::Chase { height: 30.0, back: 60.0 },
    })
}

fn film(world: &RallyWorld, stop: Stop) -> Flight {
    let line = &world.line;
    let [a, b] = stop.span;
    let keys = (stop.secs * RATE) as usize + 1;
    let at = |k: usize| k as f32 / (keys - 1) as f32;
    let road = |d: f32| -> Vec3 {
        let s = line.sample_at(d);
        // Au-delà des bouts d'une spéciale, la route continue tout droit.
        let over = if line.closed { 0.0 } else { d - d.clamp(0.0, line.length) };
        Vec3::from(s.pos) + vec3(s.forward[0], s.grade, s.forward[1]) * over
    };
    // Route adoucie sur `r` mètres de part et d'autre : le drone coupe les sinuosités.
    let soft = |d: f32, r: f32| -> Vec3 {
        (-6..=6).map(|k| road(d + r * k as f32 / 6.0)).sum::<Vec3>() / 13.0
    };
    let (eyes, looks, fov): (Vec<_>, Vec<_>, f32) = match stop.shot {
        Move::Chase { height, back } => {
            let d = |k: usize| a + (b - a) * at(k);
            let eyes = (0..keys)
                .map(|k| soft(d(k) - back, 45.0) + Vec3::Y * height * (0.8 + 0.4 * at(k)))
                .collect();
            (eyes, (0..keys).map(|k| soft(d(k) + 35.0, 30.0)).collect(), 48.0)
        }
        Move::Orbit { least, rise } => {
            let points: Vec<Vec3> = (0..=12).map(|k| road(a + (b - a) * k as f32 / 12.0)).collect();
            let low = points.iter().copied().reduce(Vec3::min).unwrap_or_default();
            let high = points.iter().copied().reduce(Vec3::max).unwrap_or_default();
            let center = 0.5 * (low + high);
            let size = points.iter().map(|p| p.distance(center)).fold(0.0, f32::max);
            let away = (1.1 * size + 30.0).clamp(least, 260.0);
            let turn = |from: f32, way: f32| -> Vec<Vec3> {
                (0..keys)
                    .map(|k| {
                        let angle = from + way * 0.24 * PI * (at(k) * 2.0 - 1.0);
                        let near = 1.12 - 0.24 * at(k);
                        center + vec3(angle.cos(), rise, angle.sin()) * away * near
                    })
                    .collect()
            };
            let looks = vec![center; keys];
            // Côté le mieux dégagé : celui où le relief oblige le moins à monter.
            let eyes = (0..16)
                .map(|k| turn(k as f32 / 8.0 * TAU, if k < 8 { 1.0 } else { -1.0 }))
                .min_by(|a, b| {
                    let lift = |e: &Vec<Vec3>| lifts(world, e, &looks).iter().sum::<f32>();
                    lift(a).total_cmp(&lift(b))
                })
                .unwrap_or_default();
            (eyes, looks, 46.0)
        }
    };
    // Montée étalée sur une seconde et demie de part et d'autre de l'obstacle.
    let lift = lifts(world, &eyes, &looks);
    let window = |k: usize, r: usize| k.saturating_sub(r)..(k + r + 1).min(keys);
    let wide: Vec<f32> =
        (0..keys).map(|k| lift[window(k, 6)].iter().copied().fold(0.0, f32::max)).collect();
    let eyes = eyes
        .iter()
        .enumerate()
        .map(|(k, e)| {
            let near = &wide[window(k, 6)];
            *e + Vec3::Y * near.iter().sum::<f32>() / near.len() as f32
        })
        .collect();
    Flight {
        title: stop.title,
        detail: stop.detail,
        secs: stop.secs,
        fov: fov.to_radians(),
        span: stop.span,
        eyes,
        looks,
    }
}

/// Montée nécessaire à chaque image clé pour survoler le relief et garder la route en vue.
fn lifts(world: &RallyWorld, eyes: &[Vec3], looks: &[Vec3]) -> Vec<f32> {
    let lift = |(eye, look): (&Vec3, &Vec3)| -> f32 {
        let under = world.ground(eye.x, eye.z).height + CLEAR - eye.y;
        // Loin de la mire seulement : tout près, la visée rase forcément le sol.
        (1..=8).fold(under.max(0.0), |most, k| {
            let t = k as f32 / 10.0;
            let p = eye.lerp(*look, t);
            let short = world.ground(p.x, p.z).height + SIGHT - p.y;
            most.max(short / (1.0 - t))
        })
    };
    eyes.iter().zip(looks).map(lift).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flights() -> (RallyWorld, Vec<Flight>) {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let flights = plan(&world, &Pacenotes::build(&world.line));
        (world, flights)
    }

    #[test]
    fn tour_runs_from_start_to_finish_above_the_ground() {
        let (world, flights) = flights();
        let titles: Vec<_> = flights.iter().map(|f| f.title.as_str()).collect();
        assert!(flights.len() >= 6, "{titles:?}");
        assert_eq!((titles[0], titles[titles.len() - 1]), ("Départ", "Arrivée"));
        assert!(flights.windows(2).all(|w| w[0].span[0] <= w[1].span[0]), "{titles:?}");
        for f in &flights {
            let mut last: Option<(Vec3, Vec3)> = None;
            for k in 0..=(f.secs * 30.0) as usize {
                let (eye, look) = f.at(k as f32 / 30.0);
                let clear = eye.y - world.ground(eye.x, eye.z).height;
                assert!(clear > 18.0, "{} : à {clear:.1} m du sol", f.title);
                // Jamais pile à la verticale : l'image tournerait d'un coup.
                let way = (look - eye).normalize();
                assert!(way.y < -0.1 && way.y > -0.985, "{} : visée {way}", f.title);
                if let Some((eye0, way0)) = last {
                    let speed = eye.distance(eye0) * 30.0;
                    assert!(speed < 75.0, "{} : {speed:.0} m/s", f.title);
                    let spin = way.angle_between(way0).to_degrees() * 30.0;
                    assert!(spin < 40.0, "{} : {spin:.0} °/s", f.title);
                }
                last = Some((eye, way));
            }
        }
    }
}
