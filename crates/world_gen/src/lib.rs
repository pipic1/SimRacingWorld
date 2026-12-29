//! Génération procédurale : transforme un [`TrackProject`] en monde 3D indépendant
//! du moteur de rendu. Déterministe : même projet, même résultat.
//!
//! Repère : voir `track_core` (x = est, y = haut, z = sud, mètres). Les triangles
//! sont orientés dans le sens antihoraire vus de l'extérieur (glTF, Bevy).
//!
//! Échelle des UV : une unité = une répétition de texture, soit
//! [`MaterialId::tile_size`] mètres. Sur la chaussée, `u` est l'écart à l'axe et `v`
//! l'abscisse ; au sol, `u` et `v` suivent `x` et `z`.

mod backdrop;
mod barriers;
mod buildings;
mod flora;
mod geom;
pub mod glb;
mod ground;
mod landscape;
mod map;
mod models;
mod noise;
mod path;
mod relief;
mod road;
mod roadside;
mod site;
mod structures;
mod terrain;
pub mod textures;
mod types;
mod water;

pub use ground::GroundIndex;
pub use types::*;

use barriers::Barriers;
use geom::MeshBank;
use map::MapData;
use path::{Path, Section};
use relief::Relief;
use site::Site;
use track_core::{Centerline, SurfaceType, TrackProject, TrackSample};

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
    generate_with(project, &Options::default())
}

/// Compromis entre finesse et mémoire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Largeur et hauteur de la texture des montagnes ; 2048 × 512 suffit sur mobile.
    pub backdrop_texture: [u32; 2],
}

impl Default for Options {
    fn default() -> Self {
        Self { backdrop_texture: [4096, 1024] }
    }
}

pub fn generate_with(project: &TrackProject, options: &Options) -> Result<World, GenError> {
    let line = Centerline::build(project).ok_or(GenError::InvalidTrack)?;
    if line.samples.iter().any(|s| s.pos.iter().any(|v| !v.is_finite())) {
        return Err(GenError::InvalidTrack);
    }
    let biome = &project.biome;
    let section = Section::new(biome.shoulder, biome.shoulder_width);
    let map = MapData::new(project);
    let mut relief = Relief::new(project, Path::main(&line, section));
    map.shape(&mut relief);
    let cover = &map.cover;

    let leaves = terrain::build(&relief, cover);
    let mut bank = MeshBank::default();
    terrain::mesh(&relief, cover, &leaves, &mut bank);
    let overview = terrain::overview(&leaves);

    let mut triangles = Vec::new();
    let tint = terrain::Tint::everywhere(&relief, cover);
    let paving =
        road::Paving { relief: &relief, shoulder: biome.shoulder, tint: &|p| tint.grass(p) };
    paving.main(&mut bank, &mut triangles);
    for (k, road) in relief.roads.iter().enumerate() {
        // Hauteurs légèrement différentes : pas de scintillement aux carrefours.
        let lift = road::LIFT + 0.012 * (k % 4) as f32;
        paving.side(road, lift, &mut bank, &mut triangles);
    }
    water::build(&relief, &mut bank);
    let ground_index = GroundIndex::new(leaves, triangles);

    let mut colliders = Vec::new();
    let houses: Vec<_> =
        map.buildings.into_iter().filter(|b| buildings::usable(&relief, b)).collect();
    buildings::build(&houses, &ground_index, project.seed, &mut bank, &mut colliders);
    let mut site = Site::new(&relief, &ground_index, houses.iter().map(|b| &b.ring).collect());
    // Passage libre des arches : chaussée et accotements. Rien ne pousse sur les pieds.
    let span = |s: &TrackSample| s.width + 2.0 * section.extra() + 1.0;
    for d in [start_distance(&line), finish_distance(&line)] {
        let s = line.sample_at(d);
        for side in [-0.5, 0.5] {
            let [x, _, z] = s.offset(side * (span(&s) + 0.75));
            site.block([x, z], [x, z], 1.3);
        }
    }
    structures::build(&mut site, &relief, &mut bank, &mut colliders);
    let mut items = Vec::new();
    let mut barriers = Barriers {
        site: &mut site,
        bank: &mut bank,
        colliders: &mut colliders,
        plants: &mut items,
    };
    barriers.mapped(&map.hedges, &map.walls);
    barriers.roadside(&relief);
    items.extend(roadside::furniture(&mut site, start_distance(&line), finish_distance(&line)));

    let mut world = World {
        markers: Markers::EMPTY,
        line,
        meshes: bank.into_meshes(),
        archetypes: Vec::new(),
        batches: Vec::new(),
        colliders,
        terrain: Heightfield { grid: overview },
        shoulder_width: section.shoulder,
        shoulder_surface: road::shoulder_surface(biome.shoulder),
        ground_index: ground_index.clone(),
        backdrop: backdrop::build(&relief, options.backdrop_texture),
    };
    world.markers = world.place_markers();

    let trees = flora::trees(&site, &map.cover, &map.leaves, &map.trees);
    items.extend(trees);
    items.extend(flora::verges(&site));
    items.extend(flora::props(project, &world));
    let span = span(&world.line.sample_at(world.start_distance()));
    let models = models::library(span);
    flora::colliders(&site, &models, &items, span, &mut world.colliders);
    world.batches = flora::batches(&models, &items);
    world.archetypes = models.into_iter().map(|m| m.archetype).collect();
    Ok(world)
}

fn start_distance(line: &Centerline) -> f32 {
    if line.closed { 0.0 } else { (line.length * 0.05).min(8.0) }
}

fn finish_distance(line: &Centerline) -> f32 {
    let len = line.length;
    if line.closed { len } else { len - (len * 0.1).min(30.0) }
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
        start_distance(&self.line)
    }

    /// Abscisse de l'arrivée. Une spéciale ouverte garde une zone de freinage après
    /// la ligne ; un circuit se boucle à sa longueur totale.
    pub fn finish_distance(&self) -> f32 {
        finish_distance(&self.line)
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
