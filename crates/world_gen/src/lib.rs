//! Génération procédurale : transforme un [`TrackProject`] en monde 3D indépendant
//! du moteur de rendu. Déterministe : même projet, même résultat.
//!
//! Repère : voir `track_core` (x = est, y = haut, z = sud, mètres). Les triangles
//! sont orientés dans le sens antihoraire vus de l'extérieur (glTF, Bevy).
//!
//! Échelle des UV : une unité = une répétition de texture, soit
//! [`MaterialId::tile_size`] mètres. Sur la chaussée, `u` est l'écart à l'axe et `v`
//! l'abscisse ; au sol, `u` et `v` suivent `x` et `z`.

mod banks;
mod aerial;
mod backdrop;
mod barriers;
mod buildings;
mod cliffs;
mod flora;
mod foliage;
mod gardens;
mod geom;
pub mod glb;
mod ground;
mod hedges;
mod landscape;
mod map;
mod models;
mod noise;
mod parcels;
mod path;
mod props;
mod relief;
mod road;
pub mod road_width;
mod roadside;
mod roots;
mod scanned;
mod scenery;
mod site;
mod structures;
mod survey;
mod terrain;
pub mod textures;
pub mod rocks;
pub mod trees;
mod types;
mod water;

pub use ground::GroundIndex;
pub use road_width::{RoadWidthReport, match_road_widths};
pub use scanned::{bank_soil, rock_face, scanned};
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
    /// Taille maximale (grand côté, en pixels) de l'orthophoto aérienne décodée.
    pub aerial_max_size: u32,
    /// Sol naturel en [`GroundPatch`] pour un rendu qui sait mélanger les textures, au
    /// lieu de maillages découpés par matériau (formats d'échange).
    pub blended_ground: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { backdrop_texture: [4096, 1024], aerial_max_size: 2048, blended_ground: false }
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
    let homes: Vec<_> =
        map.buildings.iter().map(|b| &b.ring).chain(&cover.residential).collect();
    cliffs::plan(&mut relief, &homes);

    let leaves = terrain::build(&relief, cover);
    let decoded_aerial =
        project.imagery.as_ref().and_then(|img| aerial::decode(img, options.aerial_max_size));
    let aerial_bounds = decoded_aerial.as_ref().map(|a| (a.min, a.size));
    let mut bank = MeshBank::default();
    let mut aerial_bank = MeshBank::default();
    let mut ground_patches = if options.blended_ground {
        terrain::patches(&relief, cover, &leaves)
    } else {
        terrain::mesh(&relief, cover, &leaves, aerial_bounds, &mut bank, &mut aerial_bank);
        Vec::new()
    };
    let overview = terrain::overview(&leaves);

    let mut triangles = Vec::new();
    let tint = terrain::Tint::everywhere(&relief, cover);
    let verges = road::Verges::default();
    let paving = road::Paving {
        verges: options.blended_ground.then_some(&verges),
        relief: &relief,
        shoulder: biome.shoulder,
        tint: &|p| tint.grass(p),
    };
    let footprints: Vec<_> = map.buildings.iter().map(|b| &b.ring).collect();
    let towns = road::towns(&relief, &cover.residential, &footprints);
    paving.main(&towns[0], &mut bank, &mut triangles);
    if options.blended_ground {
        road::link(&relief, &leaves, &tint, cover, &verges, &mut triangles);
    }
    for (k, road) in relief.roads.iter().enumerate() {
        // Hauteurs légèrement différentes : pas de scintillement aux carrefours.
        let lift = road::LIFT + 0.012 * (k % 4) as f32;
        paving.side(road, lift, &mut bank, &mut triangles);
    }
    paving.parkings(&map.cover.parkings, &mut bank, &mut triangles);
    paving.sidewalks(&towns, &mut bank, &mut triangles);
    paving.railways(&map.railways, &mut bank);
    paving.crossings(&map.crossings, &mut bank);
    water::build(&relief, &mut bank);
    ground_patches.extend(road::finish(verges));
    let ground_index = GroundIndex::new(leaves, triangles);

    let mut colliders = Vec::new();
    let usable_buildings: Vec<_> =
        map.buildings.iter().filter(|b| buildings::usable(&relief, b)).collect();
    let owned_rings: Vec<_> = usable_buildings.iter().map(|b| &b.ring).collect();
    buildings::build(&usable_buildings, &relief, &ground_index, &mut bank, &mut colliders);
    let mut site = Site::new(&relief, &ground_index, owned_rings);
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
    let lush = flora::lushness(biome);
    let cliffs = cliffs::build(&site, lush, &mut colliders);
    let mut items = Vec::new();
    let mut barriers = Barriers {
        site: &mut site,
        bank: &mut bank,
        colliders: &mut colliders,
        plants: &mut items,
    };
    barriers.mapped(&map.hedges, &map.walls, &cover.residential);
    barriers.mapped_fences(&map.fences, &cover.residential, relief.main.closed);
    gardens::build(&mut barriers, &usable_buildings, &map);
    barriers.roadside(&relief, cover, &towns[0]);
    parcels::build(&mut barriers, &relief, &map);
    items.extend(roadside::mapped_furniture(&mut site, &map));
    items.extend(roadside::furniture(&mut site, start_distance(&line), finish_distance(&line)));
    let mut scenery = scenery::Scenery {
        site: &mut site,
        bank: &mut bank,
        colliders: &mut colliders,
        items: Vec::new(),
        town_signs: Vec::new(),
    };
    scenery.rally_life(start_distance(&line), finish_distance(&line));
    scenery.circuit_furniture();
    scenery.countryside(&map);
    items.append(&mut scenery.items);
    let town_signs = scenery.town_signs;
    let foliage_tint = map.cover.survey.as_ref().map_or([1.0; 3], |s| s.foliage_tint());

    let aerial_terrain = decoded_aerial.and_then(|d| {
        let meshes = aerial_bank.into_meshes();
        (options.blended_ground || !meshes.is_empty()).then_some(AerialTerrain {
            min: d.min,
            size: d.size,
            meshes,
            texture_size: d.texture_size,
            albedo: d.albedo,
        })
    });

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
        aerial: aerial_terrain,
        ground_patches,
        foliage_tint,
        town_signs,
    };
    world.markers = world.place_markers();

    let trees = flora::trees(&site, &map.cover, &map.leaves, &map.trees);
    items.extend(trees);
    items.extend(flora::meadows(&site, &map.cover));
    let mut verges = flora::verges(&site, &map.cover, &towns[0]);
    flora::funnel(&site, &mut verges);
    items.append(&mut verges);
    let mut placed = flora::props(project, &world);
    // Une arche posée à la main au même endroit que celle du chrono ferait doublon.
    let auto = if world.line.closed { 1 } else { 2 };
    let arches: Vec<_> =
        placed[placed.len().saturating_sub(auto)..].iter().map(|p| p.pos).collect();
    let mut left = placed.len();
    placed.retain(|p| {
        left -= 1;
        let near = |a: &[f32; 3]| (a[0] - p.pos[0]).hypot(a[2] - p.pos[2]) < 40.0;
        left < auto || p.model != "start_arch" || !arches.iter().any(near)
    });
    items.append(&mut placed);
    let mut banks = banks::dress(&site, &cliffs, lush);
    banks.retain(|s| !cliffs.covers(&relief.main, [s.item.pos[0], s.item.pos[2]]));
    items.retain(|p| !cliffs.covers(&relief.main, [p.pos[0], p.pos[2]]));
    banks::uncover(&mut items, &banks);
    world.meshes.extend(roots::build(&site, &items, &cliffs).into_meshes());
    let span = span(&world.line.sample_at(world.start_distance()));
    let models = models::library(span);
    let solid = items.iter().chain(banks.iter().map(|s| &s.item));
    flora::colliders(&site, &models, solid, span, &mut world.colliders);
    banks.extend(cliffs.blocks);
    banks.extend(cliffs.tufts);
    world.batches = flora::batches(&models, &items, &banks);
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
