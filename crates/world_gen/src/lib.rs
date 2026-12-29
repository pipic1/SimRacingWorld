//! Génération procédurale : transforme un [`TrackProject`] en monde 3D indépendant
//! du moteur de rendu. Déterministe : même projet, même résultat.
//!
//! Repère : voir `track_core` (x = est, y = haut, z = sud, mètres). Les triangles
//! sont orientés dans le sens antihoraire vus de l'extérieur (glTF, Bevy).
//!
//! Échelle des UV : une unité = une répétition de texture, soit
//! [`MaterialId::tile_size`] mètres. Sur la chaussée, `u` est l'écart à l'axe et `v`
//! l'abscisse ; au sol, `u` et `v` suivent `x` et `z`.

mod geom;
mod ground;
mod noise;
mod path;
mod relief;
mod road;
mod terrain;
pub mod textures;
mod types;

pub use ground::GroundIndex;
pub use types::*;

use geom::{MeshBank, Polygon};
use path::{Path, Section};
use relief::Relief;
use track_core::{Centerline, FeatureKind, SurfaceType, TrackProject};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GenError {
    /// Tracé trop court ou dégénéré (voir `track_core::validate`).
    InvalidTrack,
}

impl std::fmt::Display for GenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("tracé invalide : pas assez de points distincts")
    }
}

impl std::error::Error for GenError {}

/// Génère le monde complet (coûteux : à appeler hors du thread d'interface).
pub fn generate(project: &TrackProject) -> Result<World, GenError> {
    let line = Centerline::build(project).ok_or(GenError::InvalidTrack)?;
    if line.samples.iter().any(|s| s.pos.iter().any(|v| !v.is_finite())) {
        return Err(GenError::InvalidTrack);
    }
    let biome = &project.biome;
    let section = Section::new(biome.shoulder, biome.shoulder_width);
    let relief = Relief::new(project, Path::main(&line, section));
    let cover = land_cover(project);

    let leaves = terrain::build(&relief, &cover);
    let mut bank = MeshBank::default();
    terrain::mesh(&relief, &cover, &leaves, &mut bank);
    let overview = terrain::overview(&leaves);

    let mut triangles = Vec::new();
    let tint = terrain::Tint::everywhere(&relief, &cover);
    let paving =
        road::Paving { relief: &relief, shoulder: biome.shoulder, tint: &|p| tint.grass(p) };
    paving.main(&mut bank, &mut triangles);
    let ground_index = GroundIndex::new(leaves, triangles);

    let mut world = World {
        markers: Markers::EMPTY,
        line,
        meshes: bank.into_meshes(),
        archetypes: Vec::new(),
        batches: Vec::new(),
        colliders: Vec::new(),
        terrain: Heightfield { grid: overview },
        shoulder_width: section.shoulder,
        shoulder_surface: road::shoulder_surface(biome.shoulder),
        ground_index,
    };
    world.markers = world.place_markers();
    Ok(world)
}

fn land_cover(project: &TrackProject) -> terrain::LandCover {
    let proj = project.projection();
    let mut cover = terrain::LandCover::default();
    for f in &project.features {
        let list = match f.kind {
            FeatureKind::Field => &mut cover.fields,
            FeatureKind::Meadow => &mut cover.meadows,
            FeatureKind::Forest { .. } => &mut cover.forests,
            _ => continue,
        };
        list.extend(Polygon::new(f.geometry.iter().map(|p| proj.to_local(*p))));
    }
    cover
}

impl World {
    /// Surface visible la plus haute à la verticale d'un point : route, accotement ou
    /// terrain, au millimètre près des maillages `PhysicsClass::Ground`. Défini
    /// partout (hors du monde généré, le bord est prolongé) et jamais `NaN`.
    pub fn ground(&self, x: f32, z: f32) -> GroundHit {
        let x = if x.is_finite() { x } else { 0.0 };
        let z = if z.is_finite() { z } else { 0.0 };
        self.ground_index.hit(x, z).unwrap_or_else(|| {
            let g = &self.terrain.grid;
            let usable = g.nx >= 2 && g.nz >= 2 && g.heights.len() == (g.nx * g.nz) as usize;
            GroundHit {
                height: if usable { g.height(x, z) } else { 0.0 },
                normal: [0.0, 1.0, 0.0],
                surface: SurfaceType::Grass,
            }
        })
    }

    /// Abscisse de la ligne de départ, où démarre le chronomètre.
    pub fn start_distance(&self) -> f32 {
        if self.line.closed { 0.0 } else { (self.line.length * 0.05).min(8.0) }
    }

    /// Abscisse de l'arrivée. Une spéciale ouverte garde une zone de freinage après
    /// la ligne ; un circuit se boucle à sa longueur totale.
    pub fn finish_distance(&self) -> f32 {
        let len = self.line.length;
        if self.line.closed { len } else { len - (len * 0.1).min(30.0) }
    }

    fn marker(&self, distance: f32, lateral: f32) -> Marker {
        let s = self.line.sample_at(distance);
        // Hors du tracé ouvert, prolongement en ligne droite (dégagements).
        let over = if self.line.closed { 0.0 } else { distance - s.distance };
        let x = s.pos[0] + s.right[0] * lateral + s.forward[0] * over;
        let z = s.pos[2] + s.right[1] * lateral + s.forward[1] * over;
        Marker { pos: [x, self.ground(x, z).height, z], heading: s.heading() }
    }

    fn place_markers(&self) -> Markers {
        let line = |d: f32| {
            let half = self.line.sample_at(d).width * 0.5;
            [self.marker(d, -half), self.marker(d, half)]
        };
        let start = self.start_distance();
        Markers {
            start: self.marker(start - 6.0, 0.0),
            pit: self.marker(start - 20.0, 0.0),
            start_line: line(start),
            finish_line: if self.line.closed { line(start) } else { line(self.finish_distance()) },
        }
    }
}
