//! Villages : vitres des maisons, puis, à la tombée du jour, fenêtres et lampadaires allumés.
//!
//! Le générateur range les vitres avec l'eau, dont la matière pose des vagues à plat : elles
//! passent ici sur un vrai verre. Aucune matière n'est ajoutée au format d'export.

use crate::assets;
use crate::camera::GameCamera;
use bevy::asset::RenderAssetUsages;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use track_core::SunPreset;
use world_gen::{MeshData, World};

/// Lampadaires qui éclairent vraiment, les plus proches ; les autres ne font que briller.
const ACTIVE: usize = 24;
/// Distance (m) où leur lumière s'éteint, après s'être affaiblie sur le dernier tiers.
const REACH: f32 = 130.0;
/// Flux d'un lampadaire (lm), renforcé dans la même proportion que la lune de `sky.rs`.
const LUMENS: f32 = 90_000.0;
const SODIUM: LinearRgba = LinearRgba::rgb(1.0, 0.62, 0.28);
/// Centre de la lanterne dans le repère du modèle `street_lamp`.
const LANTERN: Vec3 = Vec3::new(0.0, 4.72, 0.90);

/// Éclairage d'une vitre : éteinte, ou l'une des teintes de [`ROOMS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pane {
    Dark,
    Lit(usize),
}

/// Intérieurs : ampoule chaude, lumière plus blanche, abat-jour orangé.
const ROOMS: [LinearRgba; 3] = [
    LinearRgba::rgb(1.0, 0.66, 0.32),
    LinearRgba::rgb(0.90, 0.68, 0.42),
    LinearRgba::rgb(0.90, 0.46, 0.17),
];

/// Ce qui est allumé à cette heure-ci.
#[derive(Debug, Clone, Copy)]
pub struct Evening {
    /// 0 le jour, 1 quand tout l'éclairage public est en route.
    pub lamps: f32,
    /// Part des fenêtres allumées.
    pub homes: f32,
}

impl Evening {
    /// `height` : hauteur du soleil en degrés.
    pub fn new(sun: SunPreset, height: f32) -> Self {
        let lamps = ((1.0 - height) / 4.0).clamp(0.0, 1.0);
        let hour = match sun {
            SunPreset::Clock { minute, .. } => minute as f32 / 60.0,
            _ => 20.0,
        };
        // Le village se couche entre 22 h et 1 h et se réveille vers 6 h.
        let late = if hour < 12.0 { hour + 24.0 } else { hour };
        let asleep = ((late - 22.0) / 3.0).clamp(0.0, 1.0) * ((30.5 - late) / 1.5).clamp(0.0, 1.0);
        Self { lamps, homes: lamps * (0.62 - 0.50 * asleep) }
    }
}

fn draw(x: i32, y: i32, z: i32, salt: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ (z as u32).wrapping_mul(0xC2B2_AE3D)
        ^ salt.wrapping_mul(0x27D4_EB2F);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    (h ^ (h >> 15)) as f32 / u32::MAX as f32
}

/// Vrai pour un maillage d'eau qui vitre en fait des façades.
pub fn is_glazing(name: &str) -> bool {
    name.starts_with("building") || name.starts_with("facade")
}

/// Répartit les vitres d'un maillage selon leur éclairage. Chacune est une facette de quatre
/// sommets qui lui sont propres ; son dépliage est refait pour couvrir un intérieur entier.
pub fn panes(mesh: &MeshData, origin: Vec3, homes: f32) -> Vec<(Pane, MeshData)> {
    let mut out: Vec<(Pane, MeshData)> = Vec::new();
    for tri in mesh.indices.as_chunks::<6>().0 {
        let first = *tri.iter().min().unwrap_or(&0) as usize;
        let last = *tri.iter().max().unwrap_or(&0) as usize;
        let corners: Vec<Vec3> =
            mesh.positions[first..=last].iter().map(|p| Vec3::from(*p)).collect();
        let n = Vec3::from(mesh.normals[first]);
        let center = origin + corners.iter().sum::<Vec3>() / corners.len() as f32;
        let whole = |v: f32, step: f32| (v / step).floor() as i32;
        let cell = |step: f32, salt| {
            draw(whole(center.x, step), whole(center.y, step), whole(center.z, step), salt)
        };
        // Les pièces d'une maison vivent ensemble : certaines maisons sont presque éteintes.
        let house = draw(whole(center.x, 11.0), 0, whole(center.z, 11.0), 1);
        let lit = n.y.abs() < 0.5 && cell(0.4, 2) < homes * (0.35 + 1.3 * house);
        let pane = if lit {
            Pane::Lit((cell(0.4, 3) * ROOMS.len() as f32) as usize % ROOMS.len())
        } else {
            Pane::Dark
        };
        let slot = out.iter().position(|p| p.0 == pane).unwrap_or_else(|| {
            out.push((pane, MeshData::default()));
            out.len() - 1
        });
        let data = &mut out[slot].1;
        let base = data.positions.len() as u32;
        let side = Vec3::Y.cross(n).normalize_or(Vec3::X);
        let up = n.cross(side);
        let span = |axis: Vec3| {
            let all = corners.iter().map(|c| c.dot(axis));
            let (low, high) =
                all.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            (low, (high - low).max(1e-3))
        };
        let (s, t) = (span(side), span(up));
        // Chaque pièce a sa propre clarté.
        let tone = 0.55 + 0.45 * cell(0.4, 4);
        for (k, c) in corners.iter().enumerate() {
            data.positions.push(c.to_array());
            data.normals.push(mesh.normals[first + k]);
            data.uvs.push([(c.dot(side) - s.0) / s.1, 1.0 - (c.dot(up) - t.0) / t.1]);
            data.colors.push([tone, tone, tone, 1.0]);
        }
        data.indices.extend(tri.iter().map(|i| base + i - first as u32));
    }
    out
}

/// Intérieur vu à travers la vitre : rideaux sur les côtés, plafonnier, pénombre en bas.
fn room() -> Image {
    const SIDE: u32 = 64;
    let texels = (0..SIDE * SIDE).flat_map(|i| {
        let x = (i % SIDE) as f32 / (SIDE - 1) as f32;
        let y = (i / SIDE) as f32 / (SIDE - 1) as f32;
        let lamp = (-((x - 0.5).powi(2) * 5.0 + (y - 0.12).powi(2) * 2.6)).exp();
        // Les rideaux s'écartent un peu vers le bas.
        let edge = (x - 0.5).abs() * 2.0;
        let drape = ((edge - 0.62 - 0.10 * y) / 0.06).clamp(0.0, 1.0);
        let pleat = 0.62 + 0.16 * (x * 78.0).sin();
        let wall = 0.20 + 0.80 * lamp;
        let v = wall + (pleat * (0.35 + 0.5 * lamp) - wall) * drape;
        let byte = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8;
        // La lumière rougit en s'éloignant de l'ampoule.
        [byte(v), byte(v * (0.86 + 0.14 * lamp)), byte(v * (0.72 + 0.28 * lamp)), 255]
    });
    Image::new(
        Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        texels.collect(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Matières des vitres, éteintes puis allumées.
pub struct Glazing {
    dark: Handle<StandardMaterial>,
    lit: [Handle<StandardMaterial>; ROOMS.len()],
}

/// Luminance (cd/m²) qui donne `level` à l'image, quelle que soit l'exposition du moment : au
/// crépuscule comme à minuit, une fenêtre reste une fenêtre allumée.
fn nits(level: f32, ev100: f32) -> f32 {
    level * 1.2 * ev100.exp2()
}

impl Glazing {
    pub fn new(
        evening: Evening,
        ev100: f32,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
    ) -> Self {
        let glass = StandardMaterial {
            base_color: Color::linear_rgb(0.018, 0.022, 0.026),
            perceptual_roughness: 0.09,
            reflectance: 0.5,
            ..default()
        };
        let dark = materials.add(glass.clone());
        if evening.homes <= 0.0 {
            return Self { lit: std::array::from_fn(|_| dark.clone()), dark };
        }
        let room = images.add(room());
        let strength = nits(0.65 * evening.lamps.sqrt(), ev100);
        let lit = ROOMS.map(|tint| {
            materials.add(StandardMaterial {
                emissive: tint * strength,
                emissive_exposure_weight: 1.0,
                emissive_texture: Some(room.clone()),
                ..glass.clone()
            })
        });
        Self { dark, lit }
    }

    pub fn of(&self, pane: Pane) -> Handle<StandardMaterial> {
        match pane {
            Pane::Dark => self.dark.clone(),
            Pane::Lit(k) => self.lit[k].clone(),
        }
    }
}

/// Lanternes du monde courant, et leur état.
#[derive(Resource, Default)]
struct Lanterns {
    places: Vec<Vec3>,
    strength: f32,
    /// Dernière position de la caméra pour laquelle les lumières ont été réparties.
    seen: Option<Vec3>,
}

/// Lumière prêtée à la lanterne la plus proche.
#[derive(Component)]
struct Lantern;

pub struct VillagePlugin;

impl Plugin for VillagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Lanterns>().add_systems(Update, lend);
    }
}

/// Allume les lampadaires du monde qui vient d'arriver.
pub fn light_up(
    commands: &mut Commands,
    root: Entity,
    world: &World,
    evening: Evening,
    ev100: f32,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
) {
    let mut places = Vec::new();
    if evening.lamps > 0.0 {
        // Verre légèrement plus grand que celui du modèle : il le recouvre.
        let shape = ConicalFrustum { radius_top: 0.185, radius_bottom: 0.105, height: 0.33 };
        let glass = meshes.add(shape);
        let glow = materials.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: SODIUM * nits(1.9 * evening.lamps, ev100),
            emissive_exposure_weight: 1.0,
            ..default()
        });
        for batch in &world.batches {
            if world.archetypes[batch.archetype].name != "street_lamp" {
                continue;
            }
            for i in &batch.instances {
                let pose = assets::pose(i);
                let at = pose.transform_point(LANTERN);
                places.push(at);
                commands.spawn((
                    Mesh3d(glass.clone()),
                    MeshMaterial3d(glow.clone()),
                    Transform { translation: at, ..pose },
                    NotShadowCaster,
                    NotShadowReceiver,
                    ChildOf(root),
                ));
            }
        }
    }
    for _ in 0..places.len().min(ACTIVE) {
        commands.spawn((
            Lantern,
            SpotLight {
                color: SODIUM.into(),
                intensity: 0.0,
                range: 17.0,
                radius: 0.1,
                // Cloche ouverte vers le bas.
                inner_angle: 0.45,
                outer_angle: 1.25,
                shadow_maps_enabled: false,
                ..default()
            },
            Visibility::Hidden,
            Transform::default().looking_to(Vec3::NEG_Y, Vec3::X),
            ChildOf(root),
        ));
    }
    commands.insert_resource(Lanterns {
        places,
        strength: LUMENS * evening.lamps,
        seen: None,
    });
}

/// Place les lumières sur les lanternes les plus proches de la caméra.
fn lend(
    mut lanterns: ResMut<Lanterns>,
    camera: Single<&Transform, (With<GameCamera>, Without<Lantern>)>,
    mut lights: Query<(&mut Transform, &mut SpotLight, &mut Visibility), With<Lantern>>,
) {
    let eye = camera.translation;
    if lights.is_empty() || lanterns.seen.is_some_and(|p| p.distance_squared(eye) < 1.0) {
        return;
    }
    lanterns.seen = Some(eye);
    let mut near: Vec<(f32, Vec3)> = lanterns
        .places
        .iter()
        .map(|p| (p.distance(eye), *p))
        .filter(|(d, _)| *d < REACH)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (k, (mut at, mut light, mut shown)) in lights.iter_mut().enumerate() {
        let Some((distance, place)) = near.get(k) else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        at.translation = *place;
        let fade = ((REACH - distance) / (REACH / 3.0)).clamp(0.0, 1.0);
        light.intensity = lanterns.strength * fade;
        shown.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(hour: u16) -> SunPreset {
        SunPreset::Clock { day: 171, minute: hour * 60 }
    }

    #[test]
    fn homes_follow_the_evening() {
        assert_eq!(Evening::new(SunPreset::Noon, 62.0).homes, 0.0);
        let (ten, three) = (Evening::new(clock(22), -9.0), Evening::new(clock(3), -15.0));
        assert!(ten.homes > 0.5 && three.homes < 0.2 && three.homes > 0.0);
        assert_eq!(three.lamps, 1.0);
    }

    #[test]
    fn panes_are_split_without_loss() {
        let world = world_gen::generate(&track_core::demo_project()).unwrap();
        let (mut all, mut lit, mut count) = (0, 0, 0);
        for m in &world.meshes {
            if m.material != world_gen::MaterialId::Water || !is_glazing(&m.name) {
                continue;
            }
            let parts = panes(&m.mesh, m.origin.into(), 0.6);
            let size = |p: &MeshData| p.indices.len() / 6;
            assert_eq!(parts.iter().map(|p| size(&p.1)).sum::<usize>(), size(&m.mesh));
            for (pane, data) in &parts {
                assert!(data.indices.iter().all(|i| (*i as usize) < data.positions.len()));
                assert!(data.uvs.iter().flatten().all(|v| (-0.01..=1.01).contains(v)));
                all += size(data);
                lit += if *pane == Pane::Dark { 0 } else { size(data) };
            }
            assert!(panes(&m.mesh, m.origin.into(), 0.0).iter().all(|p| p.0 == Pane::Dark));
            count += 1;
        }
        let share = lit as f32 / all as f32;
        assert!(count > 0 && (0.35..0.8).contains(&share), "{count} maillages, {share}");
    }
}
