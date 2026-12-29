//! Lecture de modèles glTF binaires : seules la géométrie et les noms de matériaux
//! sont repris. Normales et UV sont recalculées pour nos textures répétées.
//!
//! Un matériau `slug+…` (ex. `white_paint+vert`) garde en plus sa couleur de base,
//! recopiée en teinte de sommets : autant de coloris sans matériau supplémentaire.

use crate::geom::{V2, V3, cross, dot, normalize, sub};
use crate::{MaterialId, MeshData};
use std::collections::{BTreeMap, HashMap};

/// Deux facettes formant un angle plus ouvert gardent une arête vive (cosinus de 35°).
const CREASE: f32 = 0.819;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlbError {
    Format(String),
    /// Nom qui ne correspond à aucun [`MaterialId::slug`].
    UnknownMaterial(String),
    /// Primitive incomplète, non triangulée ou indices hors bornes.
    BadGeometry,
}

impl std::fmt::Display for GlbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Format(e) => write!(f, "glTF illisible : {e}"),
            Self::UnknownMaterial(m) => write!(f, "matériau inconnu : {m}"),
            Self::BadGeometry => f.write_str("géométrie invalide"),
        }
    }
}

impl std::error::Error for GlbError {}

/// Un maillage par matériau, dans l'ordre de [`MaterialId`].
pub fn load(bytes: &[u8]) -> Result<Vec<(MaterialId, MeshData)>, GlbError> {
    let file = gltf::Gltf::from_slice(bytes).map_err(|e| GlbError::Format(e.to_string()))?;
    let blob = file.blob.as_deref().ok_or(GlbError::BadGeometry)?;
    let scene =
        file.default_scene().or_else(|| file.scenes().next()).ok_or(GlbError::BadGeometry)?;
    let mut soup: BTreeMap<MaterialId, Vec<Face>> = BTreeMap::new();
    let identity = std::array::from_fn(|c| std::array::from_fn(|r| (c == r) as u8 as f32));
    let mut stack: Vec<_> = scene.nodes().map(|n| (n, identity)).collect();
    while let Some((node, parent)) = stack.pop() {
        let world = product(&parent, &node.transform().matrix());
        for primitive in node.mesh().iter().flat_map(|m| m.primitives()) {
            let name = primitive.material().name().unwrap_or_default().to_owned();
            let (slug, tinted) = match name.split_once('+') {
                Some((slug, _)) => (slug, true),
                None => (name.as_str(), false),
            };
            let material = MaterialId::ALL
                .into_iter()
                .find(|m| m.slug() == slug)
                .ok_or_else(|| GlbError::UnknownMaterial(name.clone()))?;
            let [r, g, b, _] = primitive.material().pbr_metallic_roughness().base_color_factor();
            let tint = if tinted { [r, g, b] } else { [1.0; 3] };
            let found = triangles(&primitive, blob, &world)?;
            soup.entry(material).or_default().extend(found.into_iter().map(|t| (t, tint)));
        }
        stack.extend(node.children().map(|n| (n, world)));
    }
    if soup.is_empty() {
        return Err(GlbError::BadGeometry);
    }
    Ok(soup.into_iter().map(|(m, tris)| (m, shade(&tris, m.tile_size()))).collect())
}

/// Triangle et sa teinte linéaire.
type Face = ([V3; 3], V3);

/// Coin partagé : position, normale, plan de projection et teinte arrondis.
type Corner = ([i64; 3], [i32; 3], usize, [u32; 3]);

type Mat4 = [[f32; 4]; 4];

/// Matrices en colonnes.
fn product(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}

fn triangles(
    primitive: &gltf::Primitive,
    blob: &[u8],
    world: &Mat4,
) -> Result<Vec<[V3; 3]>, GlbError> {
    if primitive.mode() != gltf::mesh::Mode::Triangles {
        return Err(GlbError::BadGeometry);
    }
    let reader = primitive.reader(|b| (b.index() == 0).then_some(blob));
    let points: Vec<V3> = reader
        .read_positions()
        .ok_or(GlbError::BadGeometry)?
        .map(|p| {
            std::array::from_fn(|r| (0..3).map(|k| world[k][r] * p[k]).sum::<f32>() + world[3][r])
        })
        .collect();
    if points.iter().flatten().any(|v| !v.is_finite()) {
        return Err(GlbError::BadGeometry);
    }
    let indices: Vec<u32> = match reader.read_indices() {
        Some(i) => i.into_u32().collect(),
        None => (0..points.len() as u32).collect(),
    };
    let axis = |c: usize| [world[c][0], world[c][1], world[c][2]];
    // Une symétrie inverse le sens de parcours.
    let mirrored = dot(cross(axis(0), axis(1)), axis(2)) < 0.0;
    let mut out = Vec::with_capacity(indices.len() / 3);
    for t in indices.chunks(3) {
        let [a, b, c] = t else { return Err(GlbError::BadGeometry) };
        let at = |i: &u32| points.get(*i as usize).copied().ok_or(GlbError::BadGeometry);
        let (a, b, c) = (at(a)?, at(b)?, at(c)?);
        let n = cross(sub(b, a), sub(c, a));
        // Les triangles dégénérés n'ont pas de normale.
        if dot(n, n) > 1e-16 {
            out.push(if mirrored { [a, c, b] } else { [a, b, c] });
        }
    }
    Ok(out)
}

/// Lisse les surfaces courbes, garde les arêtes vives et projette les UV en boîte.
fn shade(tris: &[Face], tile: f32) -> MeshData {
    // Dixième de millimètre : rassemble les coins confondus.
    let weld = |p: V3| p.map(|v| (v * 1e4).round() as i64);
    let faces: Vec<V3> =
        tris.iter().map(|(t, _)| cross(sub(t[1], t[0]), sub(t[2], t[0]))).collect();
    let mut around: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    for (f, (t, _)) in tris.iter().enumerate() {
        for p in t {
            around.entry(weld(*p)).or_default().push(f);
        }
    }
    let mut mesh = MeshData::default();
    let mut known: HashMap<Corner, u32> = HashMap::new();
    let tinted = tris.iter().any(|(_, c)| *c != [1.0; 3]);
    for ((t, tint), face) in tris.iter().zip(&faces) {
        let flat = normalize(*face);
        let a = flat.map(f32::abs);
        let side = if a[1] >= a[0] && a[1] >= a[2] {
            1
        } else if a[0] >= a[2] {
            0
        } else {
            2
        };
        for p in t {
            let cell = weld(*p);
            let mut sum = [0.0; 3];
            for f in &around[&cell] {
                // Pondération par l'aire.
                if dot(normalize(faces[*f]), flat) > CREASE {
                    sum = crate::geom::add(sum, faces[*f]);
                }
            }
            let n = normalize(sum);
            let key = (cell, n.map(|v| (v * 1e3).round() as i32), side, tint.map(f32::to_bits));
            let i = *known.entry(key).or_insert_with(|| {
                let uv: V2 = match side {
                    0 => [p[2] / tile, -p[1] / tile],
                    1 => [p[0] / tile, p[2] / tile],
                    _ => [p[0] / tile, -p[1] / tile],
                };
                mesh.positions.push(*p);
                mesh.normals.push(n);
                mesh.uvs.push(uv);
                if tinted {
                    mesh.colors.push([tint[0], tint[1], tint[2], 1.0]);
                }
                mesh.positions.len() as u32 - 1
            });
            mesh.indices.push(i);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GLB minimal : une primitive nommée, posée par un nœud à la matrice donnée.
    fn glb(points: &[V3], indices: &[u16], material: &str, matrix: &str) -> Vec<u8> {
        let mut bin: Vec<u8> = points.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let split = bin.len();
        bin.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        bin.resize(bin.len().next_multiple_of(4), 0);
        let total = bin.len();
        let bound = |f: fn(f32, f32) -> f32, s: f32| -> V3 {
            std::array::from_fn(|k| points.iter().map(|p| p[k]).fold(s, f))
        };
        let (min, max) = (bound(f32::min, f32::MAX), bound(f32::max, f32::MIN));
        let mut json = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"mesh":0,"matrix":{matrix}}}],"materials":[{{"name":"{material}"}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
            "accessors":[
            {{"bufferView":0,"componentType":5126,"count":{},"type":"VEC3","min":{min:?},"max":{max:?}}},
            {{"bufferView":1,"componentType":5123,"count":{},"type":"SCALAR"}}],
            "bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{split}}},
            {{"buffer":0,"byteOffset":{split},"byteLength":{}}}],
            "buffers":[{{"byteLength":{total}}}]}}"#,
            points.len(),
            indices.len(),
            indices.len() * 2
        );
        while json.len() % 4 != 0 {
            json.push(' ');
        }
        let word = |v: usize| (v as u32).to_le_bytes();
        let mut out = b"glTF".to_vec();
        out.extend(word(2));
        out.extend(word(28 + json.len() + total));
        out.extend(word(json.len()));
        out.extend(b"JSON");
        out.extend(json.bytes());
        out.extend(word(total));
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }

    /// Prisme vertical à `n` pans de rayon 1, haut de 2 m.
    fn prism(n: u16) -> (Vec<V3>, Vec<u16>) {
        let mut points = vec![[0.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let mut indices = Vec::new();
        for k in 0..n {
            let (s, c) = (k as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
            points.extend([[c, 0.0, s], [c, 2.0, s]]);
            let (a, b) = (2 + 2 * k, 2 + 2 * ((k + 1) % n));
            indices.extend([a, a + 1, b + 1, a, b + 1, b, 0, a, b, 1, b + 1, a + 1]);
        }
        (points, indices)
    }

    const IDENTITY: &str = "[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";
    const MIRROR: &str = "[-1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]";

    #[test]
    fn curves_are_smooth_and_edges_sharp() {
        let (points, indices) = prism(24);
        for matrix in [IDENTITY, MIRROR] {
            let parts = load(&glb(&points, &indices, "dry_stone", matrix)).unwrap();
            let [(MaterialId::DryStone, m)] = &parts[..] else { panic!("{parts:?}") };
            assert_eq!(m.indices.len(), indices.len());
            for (p, n) in m.positions.iter().zip(&m.normals) {
                assert!((dot(*n, *n) - 1.0).abs() < 1e-4);
                // Couvercles plats, flancs radiaux : l'arête du bord n'est pas adoucie.
                let radial = n[0] * p[0] + n[2] * p[2];
                assert!(n[1].abs() > 0.999 || (n[1].abs() < 1e-3 && radial > 0.98), "{p:?} {n:?}");
            }
            for t in m.indices.chunks(3) {
                let [a, b, c] = std::array::from_fn(|k| m.positions[t[k] as usize]);
                let n = cross(sub(b, a), sub(c, a));
                assert!(dot(n, m.normals[t[0] as usize]) > 0.0, "triangle retourné");
            }
            // 2 m de haut, texture de 2 m : une répétition.
            let v = m.uvs.iter().map(|uv| uv[1]);
            assert!((v.clone().fold(f32::MIN, f32::max) - 0.5).abs() < 1e-4);
            assert!((v.fold(f32::MAX, f32::min) + 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn suffixed_materials_keep_their_colour() {
        let (points, indices) = prism(5);
        let parts = load(&glb(&points, &indices, "white_paint+test", IDENTITY)).unwrap();
        assert_eq!(parts[0].0, MaterialId::WhitePaint);
        // Couleur de base absente du fichier : blanc, donc aucune teinte.
        assert!(parts[0].1.colors.is_empty());
    }

    #[test]
    fn bad_files_are_refused() {
        let (points, mut indices) = prism(5);
        let unknown = load(&glb(&points, &indices, "chrome", IDENTITY));
        assert_eq!(unknown, Err(GlbError::UnknownMaterial("chrome".into())));
        indices[3] = 999;
        assert_eq!(load(&glb(&points, &indices, "metal", IDENTITY)), Err(GlbError::BadGeometry));
        assert!(matches!(load(b"glTF"), Err(GlbError::Format(_))));
    }
}
