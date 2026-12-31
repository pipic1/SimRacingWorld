//! Tôle froissée : petites bosses d'usage présentes dès le départ, puis enfoncements là où
//! la voiture a tapé.

use crate::stage::{Stage, Tick};
use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::mesh::VertexAttributeValues;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

/// Enfoncement dans le repère de la voiture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dent {
    pub at: Vec3,
    /// Sens dans lequel la tôle est poussée.
    pub push: Vec3,
    pub radius: f32,
    pub depth: f32,
}

/// Nombre maximal d'enfoncements ; au-delà, le plus léger est oublié.
const MOST: usize = 16;
/// Creux le plus profond (m) et force des plis de la tôle.
const DEEPEST: f32 = 0.20;
const CREASE: f32 = 0.30;

impl Dent {
    /// Choc à `speed` m/s ; rien sous un simple frottement.
    pub fn from_impact(at: Vec3, push: Vec3, speed: f32) -> Option<Self> {
        let hard = speed - 2.0;
        (hard > 0.0).then(|| Self {
            at,
            push,
            radius: (0.28 + 0.022 * hard).min(0.60),
            depth: (0.025 + 0.017 * hard).min(DEEPEST),
        })
    }

    /// Ajoute un choc ; retaper au même endroit creuse la bosse déjà là.
    pub fn add(self, list: &mut Vec<Self>) {
        if let Some(old) =
            list.iter_mut().find(|d| d.at.distance(self.at) < 0.22 && d.push.dot(self.push) > 0.7)
        {
            old.depth = old.depth.max(self.depth).max((old.depth + 0.4 * self.depth).min(DEEPEST));
            old.radius = old.radius.max(self.radius);
            return;
        }
        if list.len() == MOST
            && let Some(k) = (0..MOST).min_by(|a, b| list[*a].depth.total_cmp(&list[*b].depth))
        {
            list.swap_remove(k);
        }
        list.push(self);
    }

    /// Enfoncement en `p` et son gradient. `crease` : plis de tôle dans le creux.
    fn field(&self, p: Vec3, crease: f32) -> (f32, Vec3) {
        let d = p - self.at;
        let r2 = self.radius * self.radius;
        let t = 1.0 - d.length_squared() / r2;
        if t <= 0.0 {
            return (0.0, Vec3::ZERO);
        }
        let (h, dh) = (self.depth * t * t, d * (-4.0 * self.depth * t / r2));
        // Deux familles de plis croisés, propres à chaque choc.
        let phase = self.at.dot(vec3(31.0, 17.0, 23.0));
        let (k1, k2) = (vec3(9.0, 23.0, 17.0), vec3(-13.0, 15.0, -26.0));
        let (s1, c1) = (p.dot(k1) + phase).sin_cos();
        let (s2, c2) = (p.dot(k2) + 1.7 * phase).sin_cos();
        let fold = 1.0 + crease * (s1 + s2);
        (h * fold, dh * fold + (k1 * c1 + k2 * c2) * (h * crease))
    }
}

/// Bosses d'usage, à peine visibles : portes, ailes et pare-chocs d'une voiture bien entretenue.
fn worn() -> impl Iterator<Item = Dent> {
    const SPOTS: [[f32; 5]; 14] = [
        // côté, hauteur, longueur, rayon, creux
        [-0.86, 0.16, -0.52, 0.17, 0.011],
        [-0.86, -0.02, 0.28, 0.22, 0.013],
        [-0.88, 0.22, 0.74, 0.13, 0.008],
        [-0.88, 0.28, -1.62, 0.15, 0.010],
        [-0.84, 0.10, 1.72, 0.19, 0.014],
        [0.86, 0.08, -0.30, 0.20, 0.012],
        [0.86, 0.24, 0.42, 0.14, 0.009],
        [0.86, -0.04, 0.62, 0.16, 0.011],
        [0.88, 0.20, -1.66, 0.18, 0.013],
        [0.86, 0.26, 1.60, 0.15, 0.010],
        [-0.46, 0.05, 1.95, 0.24, 0.018],
        [0.38, 0.18, 1.95, 0.18, 0.012],
        [0.52, 0.08, -2.02, 0.22, 0.016],
        [-0.30, 0.44, -1.45, 0.20, 0.007],
    ];
    SPOTS.iter().map(|[x, y, z, radius, depth]| {
        let push = if z.abs() > 1.9 {
            vec3(0.0, 0.0, -z.signum())
        } else if x.abs() < 0.6 {
            Vec3::NEG_Y
        } else {
            vec3(-x.signum(), 0.0, 0.0)
        };
        Dent { at: vec3(*x, *y, *z), push, radius: *radius, depth: 0.35 * depth }
    })
}

/// Déplace les sommets et redresse les normales d'après la pente de l'enfoncement.
fn press(mesh: &mut Mesh, dents: &[Dent], crease: f32) {
    let (mut points, mut normals) =
        match (mesh.attribute(Mesh::ATTRIBUTE_POSITION), mesh.attribute(Mesh::ATTRIBUTE_NORMAL)) {
            (
                Some(VertexAttributeValues::Float32x3(p)),
                Some(VertexAttributeValues::Float32x3(n)),
            ) => (p.clone(), n.clone()),
            _ => return,
        };
    // Peinture éraflée au fond des chocs, par stries ; les bosses d'usage la laissent intacte.
    if crease > 0.0
        && let Some(VertexAttributeValues::Float32x4(colors)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
    {
        for (color, point) in colors.iter_mut().zip(&points) {
            let p = Vec3::from(*point);
            for dent in dents {
                let worn = dent.field(p, 0.0).0 / dent.depth;
                let streak = 0.5 + 0.5 * (p.y * 95.0 + 3.0 * (p.z * 7.0).sin()).sin();
                let bare = ((worn - 0.30) * 2.2).clamp(0.0, 1.0) * (0.35 + 0.65 * streak);
                let tone = Vec3::ONE.lerp(vec3(0.30, 0.29, 0.28), 0.85 * bare);
                (color[0], color[1], color[2]) =
                    (color[0] * tone.x, color[1] * tone.y, color[2] * tone.z);
            }
        }
    }
    for (point, normal) in points.iter_mut().zip(&mut normals) {
        let p = Vec3::from(*point);
        let (mut moved, mut n) = (p, Vec3::from(*normal));
        for dent in dents {
            let (h, slope) = dent.field(p, crease);
            if h > 0.0 {
                moved += dent.push * h;
                n = n * (1.0 + dent.push.dot(slope)) - slope * dent.push.dot(n);
            }
        }
        *point = moved.into();
        *normal = n.normalize_or(Vec3::from(*normal)).into();
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, points);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
}

/// Tôle d'une voiture qui a vécu.
pub fn used(mut mesh: Mesh) -> Mesh {
    press(&mut mesh, &worn().collect::<Vec<_>>(), 0.0);
    // Teinte neutre, que les chocs viendront érafler.
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; mesh.count_vertices()]);
    mesh
}

/// Pièce de carrosserie déformable, posée dans le repère de la voiture.
#[derive(Component)]
pub struct Panel;

pub struct DentsPlugin;

impl Plugin for DentsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, crumple.in_set(Tick::Show).run_if(resource_exists::<Stage>));
    }
}

fn crumple(
    stage: Res<Stage>,
    panels: Query<&Mesh3d, With<Panel>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut intact: Local<HashMap<AssetId<Mesh>, Mesh>>,
    mut shown: Local<Vec<Dent>>,
) {
    if *shown == stage.car.dents {
        return;
    }
    shown.clone_from(&stage.car.dents);
    for panel in &panels {
        let id = panel.id();
        if !intact.contains_key(&id) {
            let Some(mesh) = meshes.get(id) else { continue };
            if !mesh.asset_usage.contains(RenderAssetUsages::MAIN_WORLD) {
                continue;
            }
            intact.insert(id, mesh.clone());
        }
    }
    // Plusieurs calques partagent un maillage : chacun n'est refait qu'une fois.
    for (id, base) in intact.iter() {
        let mut mesh = base.clone();
        press(&mut mesh, &shown, CREASE);
        if let Err(e) = meshes.insert(*id, mesh) {
            warn!("bosse non affichée : {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normals_follow_the_pressed_metal() {
        let dent = Dent { at: Vec3::ZERO, push: Vec3::NEG_Y, radius: 0.5, depth: 0.1 };
        let lift = |x: f32, z: f32| -dent.field(vec3(x, 0.0, z), 0.16).0;
        let mut mesh = Plane3d::new(Vec3::Y, Vec2::splat(0.6)).mesh().subdivisions(8).build();
        press(&mut mesh, &[dent], 0.16);
        let points = mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap();
        let normals = mesh.attribute(Mesh::ATTRIBUTE_NORMAL).unwrap().as_float3().unwrap();
        assert!(points.iter().any(|p| p[1] < -0.08), "la tôle ne s'enfonce pas");
        for (p, n) in points.iter().zip(normals) {
            let e = 1e-3;
            let dx = (lift(p[0] + e, p[2]) - lift(p[0] - e, p[2])) / (2.0 * e);
            let dz = (lift(p[0], p[2] + e) - lift(p[0], p[2] - e)) / (2.0 * e);
            let expected = vec3(-dx, 1.0, -dz).normalize();
            assert!(expected.distance(Vec3::from(*n)) < 0.02, "{expected} contre {n:?}");
        }
    }

    #[test]
    fn hits_add_up_without_growing_forever() {
        let mut list = Vec::new();
        assert!(Dent::from_impact(Vec3::X, Vec3::NEG_X, 1.0).is_none(), "simple frottement");
        for k in 0..60 {
            let at = vec3(0.8, 0.0, k as f32 * 0.3);
            Dent::from_impact(at, Vec3::NEG_X, 12.0).unwrap().add(&mut list);
        }
        assert_eq!(list.len(), MOST);
        for _ in 0..50 {
            list[0].add(&mut list);
        }
        assert!(list.len() == MOST && list.iter().all(|d| d.depth <= DEEPEST));
    }
}
