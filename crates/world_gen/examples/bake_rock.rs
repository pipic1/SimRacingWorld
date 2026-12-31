//! Allège le bloc scanné dont tout le décor rocheux est fait (`src/rocks.rs`).
//!
//! ```bash
//! cargo run -p world_gen --example bake_rock -- <dossier du glTF> crates/world_gen/assets/models
//! ```
//!
//! Seule la forme est gardée : couleur et grain sont projetés en jeu, à l'échelle du monde.

use serde_json::json;
use std::collections::HashMap;
use std::path::Path;
use world_gen::MeshData;

type V3 = [f32; 3];

/// Triangles de chaque niveau de détail.
const LEVELS: [usize; 4] = [1800, 460, 130, 44];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [source, out] = args.as_slice() else {
        eprintln!("usage : bake_rock <dossier de m.gltf> <sortie>");
        std::process::exit(2);
    };
    let mut mesh = read(Path::new(source));
    settle(&mut mesh.positions, &mesh.indices);
    for (level, target) in LEVELS.iter().enumerate() {
        let bytes: &[u8] = meshopt::typed_to_bytes(&mesh.positions);
        let view = meshopt::VertexDataAdapter::new(bytes, 12, 0).expect("sommets");
        let none = meshopt::SimplifyOptions::None;
        let idx = meshopt::simplify(&mesh.indices, &view, target * 3, 1.0, none, None);
        let mut slots: HashMap<u32, u32> = HashMap::new();
        let mut points: Vec<V3> = Vec::new();
        let idx: Vec<u32> = idx
            .iter()
            .map(|i| {
                *slots.entry(*i).or_insert_with(|| {
                    points.push(mesh.positions[*i as usize]);
                    points.len() as u32 - 1
                })
            })
            .collect();
        let half: V3 =
            std::array::from_fn(|k| points.iter().map(|p| p[k].abs()).fold(0.0, f32::max));
        let path = Path::new(out).join(format!("rock_{level}.glb"));
        std::fs::write(&path, glb(&points, &idx)).expect("écriture");
        println!("{} : {} triangles, demi-côtés {half:.3?}", path.display(), idx.len() / 3);
    }
}

/// Premier maillage du fichier, sommets confondus soudés.
fn read(dir: &Path) -> MeshData {
    let file = gltf::Gltf::open(dir.join("m.gltf")).expect("glTF");
    let buffers: Vec<Vec<u8>> = file
        .buffers()
        .map(|b| match b.source() {
            gltf::buffer::Source::Uri(uri) => std::fs::read(dir.join(uri)).expect("tampon"),
            gltf::buffer::Source::Bin => file.blob.clone().expect("tampon"),
        })
        .collect();
    let node = file.document.nodes().find(|n| n.mesh().is_some()).expect("maillage");
    let mut mesh = MeshData::default();
    let mut weld: HashMap<[i64; 3], u32> = HashMap::new();
    for prim in node.mesh().into_iter().flat_map(|m| m.primitives().collect::<Vec<_>>()) {
        let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d[..]));
        let points: Vec<V3> = reader.read_positions().expect("positions").collect();
        for i in reader.read_indices().expect("indices").into_u32() {
            let p = points[i as usize];
            let k = *weld.entry(p.map(|v| (v * 1e4).round() as i64)).or_insert_with(|| {
                mesh.positions.push(p);
                mesh.positions.len() as u32 - 1
            });
            mesh.indices.push(k);
        }
    }
    mesh
}

/// Centre le bloc, tourne vers +Z sa face verticale la plus franche, rayon horizontal d'un mètre.
fn settle(points: &mut [V3], idx: &[u32]) {
    let faces: Vec<V3> = idx
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            let (u, v): (V3, V3) =
                (std::array::from_fn(|k| b[k] - a[k]), std::array::from_fn(|k| c[k] - a[k]));
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        })
        .collect();
    let front = |turn: f32| -> f32 {
        let (s, c) = turn.sin_cos();
        let share = |n: &V3| {
            let l = n.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-12);
            l * ((c * n[2] - s * n[0]) / l).max(0.0).powi(8)
        };
        faces.iter().map(share).sum()
    };
    let turn = (0..360)
        .map(|d| (d as f32).to_radians())
        .max_by(|a, b| front(*a).total_cmp(&front(*b)))
        .expect("angle");
    let (s, c) = turn.sin_cos();
    points.iter_mut().for_each(|p| *p = [c * p[0] + s * p[2], p[1], c * p[2] - s * p[0]]);
    let edge = |k: usize, f: fn(f32, f32) -> f32, z: f32| points.iter().map(|p| p[k]).fold(z, f);
    let mid: V3 =
        std::array::from_fn(|k| 0.5 * (edge(k, f32::min, f32::MAX) + edge(k, f32::max, f32::MIN)));
    let radius = points.iter().map(|p| (p[0] - mid[0]).hypot(p[2] - mid[2])).fold(0.0, f32::max);
    points.iter_mut().for_each(|p| *p = std::array::from_fn(|k| (p[k] - mid[k]) / radius));
}

fn glb(points: &[V3], idx: &[u32]) -> Vec<u8> {
    let mut bin: Vec<u8> = points.as_flattened().iter().flat_map(|v| v.to_le_bytes()).collect();
    let split = bin.len();
    bin.extend(idx.iter().flat_map(|i| (*i as u16).to_le_bytes()));
    let used = bin.len();
    bin.resize(used.next_multiple_of(4), 0);
    let edge = |f: fn(f32, f32) -> f32, z: f32| -> V3 {
        std::array::from_fn(|k| points.iter().map(|p| p[k]).fold(z, f))
    };
    let doc = json!({
        "asset": {"version": "2.0", "generator": "bake_rock",
            "copyright": "CC0, Poly Haven: namaqualand_boulder_03"},
        "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"name": "rock", "mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}],
        "materials": [{"name": "rock"}],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": points.len(), "type": "VEC3",
                "min": edge(f32::min, f32::MAX), "max": edge(f32::max, f32::MIN)},
            {"bufferView": 1, "componentType": 5123, "count": idx.len(), "type": "SCALAR"}],
        "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": split},
            {"buffer": 0, "byteOffset": split, "byteLength": used - split}],
        "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = doc.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = b"glTF".to_vec();
    out.extend([2, total as u32, text.len() as u32].iter().flat_map(|v| v.to_le_bytes()));
    out.extend(b"JSON");
    out.extend(text);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}
