//! Mini-carte : texture calculée une fois par monde, orientée par le shader.

use super::Part;
use crate::Quality;
use crate::ghost::Ghost;
use crate::settings::Settings;
use crate::stage::Stage;
use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use std::sync::Arc;

/// Marge de relief autour du tracé et largeur affichée (m).
const MARGIN: f32 = 260.0;
const VIEW: f32 = 340.0;
/// Au-delà, la distance à la route n'intéresse plus personne.
const FAR: f32 = 40.0;

#[derive(AsBindGroup, Asset, TypePath, Debug, Clone, PartialEq)]
pub struct Map {
    #[uniform(0)]
    car: Vec4,
    #[uniform(0)]
    points: Vec4,
    #[uniform(0)]
    scale: Vec4,
    #[uniform(0)]
    veil: Vec4,
    #[texture(1, sample_type = "float", filterable = false)]
    field: Handle<Image>,
}

impl UiMaterial for Map {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/hud/map.wesl".into()
    }
}

#[derive(Component)]
pub(super) struct MapView {
    world: usize,
    min: Vec2,
}

pub(super) fn spawn(parent: &mut ChildSpawnerCommands) {
    parent.spawn((
        MapView { world: 0, min: Vec2::ZERO },
        Part::Always,
        Node { width: Val::Percent(100.0), flex_grow: 1.0, ..default() },
    ));
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    stage: Option<Res<Stage>>,
    ghost: Res<Ghost>,
    quality: Res<Quality>,
    settings: Res<Settings>,
    mut images: ResMut<Assets<Image>>,
    mut maps: ResMut<Assets<Map>>,
    mut view: Single<(Entity, &mut MapView, Option<&MaterialNode<Map>>)>,
) {
    let Some(stage) = stage else { return };
    let (entity, view, node) = &mut *view;
    let world = Arc::as_ptr(&stage.world) as usize;
    if view.world != world {
        let limit = if *quality == Quality::Low { 512 } else { 1024 };
        let (image, min, cell, interval) = survey(&stage.world, limit);
        (view.world, view.min) = (world, min);
        let width = stage.world.line.samples.first().map_or(6.0, |s| s.width);
        let map = Map {
            car: Vec4::ZERO,
            points: Vec4::splat(-1.0),
            scale: Vec4::new(cell, VIEW, interval, width),
            veil: Vec4::splat(settings.hud.veil()),
            field: images.add(image),
        };
        commands.entity(*entity).insert(MaterialNode(maps.add(map)));
        return;
    }
    let Some(mut map) = node.and_then(|n| maps.get_mut(&n.0)) else { return };
    let texel = |p: Vec3| (Vec2::new(p.x, p.z) - view.min) / map.scale.x;
    let car = &stage.car;
    let fwd = car.forward();
    let heading = fwd.x.atan2(-fwd.z);
    let race = &stage.race;
    let next = race.marks().find(|m| *m > race.done()).unwrap_or(race.length());
    let goal = texel(stage.world.line.sample_at(race.along(next)).pos.into());
    let ghost = ghost.position.map_or(Vec2::splat(-1.0), texel);
    let at = texel(car.visual_pos());
    let wanted = Vec4::new(at.x, at.y, heading.cos(), heading.sin());
    let points = Vec4::new(goal.x, goal.y, ghost.x, ghost.y);
    let veil = Vec4::splat(settings.hud.veil());
    if map.car != wanted || map.points != points || map.veil != veil {
        map.veil = veil;
        map.car = wanted;
        map.points = points;
    }
}

/// Altitude et distance à la route sur une grille couvrant le tracé.
/// Renvoie l'image, son origine, sa maille et l'équidistance des courbes.
fn survey(world: &world_gen::World, limit: u32) -> (Image, Vec2, f32, f32) {
    let line = &world.line;
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for s in &line.samples {
        let p = Vec2::new(s.pos[0], s.pos[2]);
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let (lo, hi) = (lo - MARGIN, hi + MARGIN);
    let span = hi - lo;
    let cell = (span.max_element() / limit as f32).max(2.0);
    let (nx, ny) = ((span.x / cell).ceil() as usize, (span.y / cell).ceil() as usize);

    let grid = &world.terrain.grid;
    let usable = grid.is_consistent();
    let mut field = vec![[0.0f32, FAR]; nx * ny];
    for (i, texel) in field.iter_mut().enumerate() {
        if usable {
            let (x, y) = ((i % nx) as f32 + 0.5, (i / nx) as f32 + 0.5);
            texel[0] = grid.height(lo.x + x * cell, lo.y + y * cell);
        }
    }
    let n = line.samples.len();
    for i in 0..line.segment_count() {
        let [a, b] = [i, (i + 1) % n].map(|k| {
            let p = line.samples[k].pos;
            (Vec2::new(p[0], p[2]) - lo) / cell - 0.5
        });
        let reach = FAR / cell;
        let from = (a.min(b) - reach).floor().max(Vec2::ZERO).as_usizevec2();
        let to = (a.max(b) + reach).ceil().max(Vec2::ZERO).as_usizevec2();
        let d = b - a;
        for y in from.y..=to.y.min(ny - 1) {
            for x in from.x..=to.x.min(nx - 1) {
                let p = Vec2::new(x as f32, y as f32) - a;
                let t = (p.dot(d) / d.length_squared().max(1e-6)).clamp(0.0, 1.0);
                let away = p.distance(d * t) * cell;
                let texel = &mut field[y * nx + x][1];
                *texel = texel.min(away);
            }
        }
    }
    // Équidistance selon la pente moyenne : ni aplat en montagne, ni vide en plaine.
    let mut slope = 0.0;
    for y in 1..ny {
        for x in 1..nx {
            let h = field[y * nx + x][0];
            let (dx, dy) = (h - field[y * nx + x - 1][0], h - field[(y - 1) * nx + x][0]);
            slope += dx.hypot(dy);
        }
    }
    slope /= (nx * ny) as f32 * cell;
    let interval = match slope {
        s if s < 0.04 => 1.0,
        s if s < 0.09 => 2.0,
        s if s < 0.25 => 5.0,
        s if s < 0.60 => 10.0,
        _ => 20.0,
    };
    let data = field.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let image = Image::new(
        Extent3d { width: nx as u32, height: ny as u32, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rg32Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    (image, lo, cell, interval)
}
