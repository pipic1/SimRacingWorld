//! Sol naturel : un seul matériau par monde, qui mélange au pixel herbe, terre, éboulis, roche,
//! cultures, neige et orthophoto (voir `ground.wesl`).

use crate::assets;
use crate::decimate::decimate;
use bevy::asset::embedded_asset;
use bevy::camera::primitives::Aabb;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;
use world_gen::textures::PbrTextures;
use world_gen::{GroundPatch, MaterialId};

pub type GroundMaterial = ExtendedMaterial<StandardMaterial, GroundLayers>;

/// Couches des tableaux de textures, dans l'ordre attendu par le shader. S'y ajoute en dernier la
/// terre des talus, qui n'est pas une matière du monde.
pub const LAYERS: [MaterialId; 6] = [
    MaterialId::Grass,
    MaterialId::Rock,
    MaterialId::Gravel,
    MaterialId::Field,
    MaterialId::Snow,
    MaterialId::Dirt,
];

/// Largeur du fondu entre l'orthophoto et le sol procédural (m).
const PHOTO_FADE: f32 = 70.0;

#[derive(Debug, Clone, Copy, ShaderType, Reflect)]
pub struct GroundParams {
    photo: Vec4,
    options: Vec4,
    open: Vec4,
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct GroundLayers {
    #[uniform(100)]
    params: GroundParams,
    /// Couleur et relief relatif.
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    colors: Handle<Image>,
    /// Normale (xy), rugosité et occlusion.
    #[texture(103, dimension = "2d_array")]
    surfaces: Handle<Image>,
    #[texture(104)]
    #[sampler(105)]
    photo: Option<Handle<Image>>,
    /// Part du ciel visible (voir `openness.rs`).
    #[texture(106)]
    #[sampler(107)]
    open_sky: Handle<Image>,
}

impl MaterialExtension for GroundLayers {
    fn fragment_shader() -> ShaderRef {
        "embedded://game_engine/ground.wesl".into()
    }
}

pub struct GroundPlugin;

impl Plugin for GroundPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "ground.wesl");
        app.add_plugins(MaterialPlugin::<GroundMaterial>::default());
    }
}

/// Tableaux de textures du sol, conservés d'un rechargement à l'autre.
#[derive(Clone)]
pub struct Arrays<T> {
    pub colors: T,
    pub surfaces: T,
}

impl Arrays<Image> {
    /// `sources` suit l'ordre de [`LAYERS`].
    pub fn new(sources: &[PbrTextures], detailed: bool) -> Self {
        // Sans détail, le shader ne lit que les couleurs : une couche unie suffit.
        let flat =
            PbrTextures { size: 1, albedo: vec![0; 4], normal: vec![128; 4], orm: vec![255; 4] };
        let anisotropy = if detailed { 8 } else { 1 };
        Self {
            colors: assets::layers(
                sources.iter().map(|t| (t.size, with_height(t))),
                true,
                anisotropy,
            ),
            surfaces: assets::layers(
                sources
                    .iter()
                    .map(|t| if detailed { t } else { &flat })
                    .map(|t| (t.size, surface(t))),
                false,
                anisotropy,
            ),
        }
    }
}

/// Couleur, et relief relatif en alpha : clarté et occlusion disent ce qui dépasse.
fn with_height(t: &PbrTextures) -> Vec<u8> {
    let light = |p: &[u8]| 0.3 * p[0] as f32 + 0.6 * p[1] as f32 + 0.1 * p[2] as f32;
    let (albedo, orm) = (t.albedo.as_chunks::<4>().0, t.orm.as_chunks::<4>().0);
    let mean = albedo.iter().map(|p| light(p)).sum::<f32>() / albedo.len() as f32;
    albedo
        .iter()
        .zip(orm)
        .flat_map(|(p, o)| {
            let up =
                0.5 + 0.9 * (light(p) / mean.max(1.0) - 1.0) - 0.4 * (1.0 - o[0] as f32 / 255.0);
            [p[0], p[1], p[2], (up.clamp(0.0, 1.0) * 255.0) as u8]
        })
        .collect()
}

fn surface(t: &PbrTextures) -> Vec<u8> {
    let (normal, orm) = (t.normal.as_chunks::<4>().0, t.orm.as_chunks::<4>().0);
    normal.iter().zip(orm).flat_map(|(n, o)| [n[0], n[1], o[1], o[0]]).collect()
}

pub fn material(
    arrays: &Arrays<Handle<Image>>,
    photo: Option<(Handle<Image>, [f32; 2], [f32; 2])>,
    (open_sky, open): (Handle<Image>, Vec4),
    detailed: bool,
) -> GroundMaterial {
    let (min, size) = photo.as_ref().map_or(([0.0; 2], [1.0; 2]), |(_, min, size)| (*min, *size));
    let fade = PHOTO_FADE.min(0.2 * size[0].min(size[1]));
    ExtendedMaterial {
        base: StandardMaterial { reflectance: 0.3, ..default() },
        extension: GroundLayers {
            params: GroundParams {
                photo: Vec4::new(min[0], min[1], 1.0 / size[0], 1.0 / size[1]),
                options: Vec4::new(
                    if photo.is_some() { 1.0 } else { 0.0 },
                    if detailed { 1.0 } else { 0.0 },
                    fade,
                    0.0,
                ),
                open,
            },
            open_sky,
            colors: arrays.colors.clone(),
            surfaces: arrays.surfaces.clone(),
            photo: photo.map(|p| p.0),
        },
    }
}

/// Niveaux du sol : écart toléré (m) et distance du centre de la case (m) où chacun prend le
/// relais. L'écart reste sous le pixel : le passage se fait sans fondu, donc sans surcoût.
const LEVELS: [(f32, f32); 2] = [(0.15, 210.0), (0.45, 480.0)];
/// Sous ce nombre de triangles, une case ne vaut pas un second maillage.
const WORTH: usize = 2_500;

/// Case de sol à une finesse donnée.
pub struct Piece {
    pub mesh: Mesh,
    /// Commune à tous les niveaux d'une case : ils se relaient exactement à la même distance.
    pub aabb: Aabb,
    pub origin: Vec3,
    /// Distances entre lesquelles elle sert ; absentes si elle n'a qu'un niveau.
    pub range: Option<(f32, f32)>,
}

/// Une case et ses versions allégées pour le lointain.
pub fn pieces(patch: GroundPatch) -> Vec<Piece> {
    // Les bords de route portent un profil en travers qui ne se simplifie pas.
    let verge = patch.weights.first().is_some_and(|w| w[0] < -1.0);
    let mut levels = vec![(0.0, patch)];
    if !verge && levels[0].1.indices.len() / 3 >= WORTH {
        for (tolerance, from) in LEVELS {
            if let Some(light) = decimate(&levels[levels.len() - 1].1, tolerance) {
                levels.push((from, light));
            }
        }
    }
    let starts: Vec<f32> = levels.iter().map(|l| l.0).collect();
    let mut shared = None;
    levels
        .into_iter()
        .enumerate()
        .map(|(k, (from, patch))| {
            let (mesh, aabb, origin) = mesh(patch);
            let far = starts.get(k + 1).copied().unwrap_or(1e6);
            let range = (starts.len() > 1).then_some((from, far));
            Piece { mesh, aabb: *shared.get_or_insert(aabb), origin, range }
        })
        .collect()
}

fn mesh(patch: GroundPatch) -> (Mesh, Aabb, Vec3) {
    let aabb = Aabb::enclosing(patch.positions.iter().map(|p| Vec3::from(*p))).unwrap_or_default();
    let pair = |a: usize| patch.weights.iter().map(|w| [w[a], w[a + 1]]).collect::<Vec<_>>();
    let mesh =
        Mesh::new(PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::RENDER_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, pair(0))
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, pair(2))
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, patch.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, patch.normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, patch.tints)
            .with_inserted_indices(Indices::U32(patch.indices));
    (mesh, aabb, patch.origin.into())
}

#[cfg(test)]
mod tests {
    /// La terre du bord de route est écrite deux fois : un écart ferait réapparaître la couture.
    #[test]
    fn verge_soil_is_the_same_on_both_sides() {
        let shared = |text: &'static str| {
            let text = text.split_once("// <bas-cote>").expect("début").1;
            text.split_once("// </bas-cote>").expect("fin").0
        };
        let (road, ground) = (include_str!("tarmac.wesl"), include_str!("ground.wesl"));
        assert_eq!(shared(road), shared(ground));
        let function = |text: &'static str, name: &str| {
            let text = &text[text.find(name).expect("fonction")..];
            &text[..text.find("\n}").expect("fin de fonction")]
        };
        for name in ["fn hash(", "fn aggregate("] {
            assert_eq!(function(road, name), function(ground, name));
        }
    }
}
