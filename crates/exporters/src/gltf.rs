//! glTF 2.0 binaire (`.glb`), autonome : textures PNG embarquées.
//!
//! Les modèles répétés sont des nœuds partageant un même maillage. L'extension
//! `EXT_mesh_gpu_instancing` serait plus compacte, mais Blender, Unity et Godot ne la
//! lisent pas de base ; un nœud coûte environ 120 octets, négligeables face aux textures.

use crate::{ExportError, ExportOptions, ExportReport, common};
use rayon::prelude::*;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
};
use world_gen::{Marker, MaterialId, MeshData, World};

const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;
const U8: u32 = 5121;
const U16: u32 = 5123;
const U32: u32 = 5125;
const F32: u32 = 5126;
/// Échantillonneurs : répété sur les deux axes, ou borné en `v` (panorama).
const REPEAT: usize = 0;
const REPEAT_U: usize = 1;

/// Exporte le monde en mètres, Y vers le haut, origine du projet conservée.
///
/// `project_name` nomme la scène. Les sources de données (OpenStreetMap, relief) sont
/// ajoutées à `asset.copyright` par [`export_project_glb`].
pub fn export_glb(
    world: &World,
    project_name: &str,
    opts: &ExportOptions,
    path: &Path,
) -> Result<ExportReport, ExportError> {
    write(world, project_name, &[], 1, opts, path)
}

/// Comme [`export_glb`], avec les mentions de source et la graine du projet.
pub fn export_project_glb(
    project: &track_core::TrackProject,
    world: &World,
    opts: &ExportOptions,
    path: &Path,
) -> Result<ExportReport, ExportError> {
    write(world, &project.name, &project.attributions, project.seed, opts, path)
}

fn write(
    world: &World,
    name: &str,
    attributions: &[String],
    seed: u64,
    opts: &ExportOptions,
    path: &Path,
) -> Result<ExportReport, ExportError> {
    common::check_options(opts)?;
    let selection = common::select_instances(world, opts);
    let mut report = ExportReport::default();

    let mut used = BTreeSet::new();
    for m in &world.meshes {
        if common::check(&m.name, &m.mesh)? {
            used.insert(m.material);
        }
    }
    // Modèles utilisés : (archétype, niveau de détail).
    let mut models = BTreeSet::new();
    for pick in &selection.picks {
        let a = pick.batch.archetype;
        let last = world.archetypes[a].lods.len() - 1;
        if !pick.near.is_empty() {
            models.insert((a, opts.lod.min(last)));
        }
        if !pick.far.is_empty() {
            models.insert((a, last));
        }
    }
    for &(a, lod) in &models {
        let arch = &world.archetypes[a];
        for (material, mesh) in &arch.lods[lod].parts {
            if common::check(&arch.name, mesh)? {
                used.insert(*material);
            }
        }
    }

    let mut b = Builder::default();
    let used: Vec<MaterialId> = used.into_iter().collect();
    let sets: Vec<_> = used
        .par_iter()
        .map(|&m| common::encode_textures(m, opts.texture_size, seed, false))
        .collect::<Result<_, _>>()?;
    for (&material, set) in used.iter().zip(sets) {
        b.add_material(material, set);
    }

    let mut roots = Vec::new();
    let mut group = Vec::new();
    for m in world.meshes.iter().filter(|m| !m.mesh.indices.is_empty()) {
        let mesh = b.add_mesh(&m.name, [(m.material, &m.mesh)]);
        group.push(b.add_node(json!({ "name": m.name, "mesh": mesh, "translation": m.origin })));
        report.meshes += 1;
        report.vertices += m.mesh.positions.len();
        report.triangles += m.mesh.indices.len() / 3;
    }
    if !group.is_empty() {
        roots.push(b.add_node(json!({ "name": "world", "children": group })));
    }

    let mut model_mesh = BTreeMap::new();
    for (a, lod) in models {
        let arch = &world.archetypes[a];
        let parts = arch.lods[lod].parts.iter().filter(|(_, m)| !m.indices.is_empty());
        if parts.clone().next().is_some() {
            let name = format!("{}_lod{lod}", arch.name);
            model_mesh.insert((a, lod), b.add_mesh(&name, parts.clone().map(|(id, m)| (*id, m))));
            report.meshes += 1;
            report.vertices += parts.clone().map(|(_, m)| m.positions.len()).sum::<usize>();
            report.triangles += parts.map(|(_, m)| m.indices.len() / 3).sum::<usize>();
        }
    }
    let mut chunks = Vec::new();
    for (i, pick) in selection.picks.iter().enumerate() {
        let a = pick.batch.archetype;
        let arch = &world.archetypes[a];
        let last = arch.lods.len() - 1;
        let all = pick
            .near
            .iter()
            .map(|n| (n, opts.lod.min(last)))
            .chain(pick.far.iter().map(|n| (n, last)));
        let mut children = Vec::new();
        for (k, (inst, lod)) in all.enumerate() {
            let Some(&mesh) = model_mesh.get(&(a, lod)) else { continue };
            let (s, c) = (inst.yaw * 0.5).sin_cos();
            children.push(b.add_node(json!({
                "name": format!("{}_{i}_{k}", arch.name),
                "mesh": mesh,
                // Relatif à la case : garde la précision et des nombres courts.
                "translation": rounded(sub(inst.pos, pick.batch.center)),
                "rotation": [0.0, s, 0.0, c],
                "scale": [inst.scale, inst.scale, inst.scale],
            })));
        }
        if children.is_empty() {
            continue;
        }
        report.instances += children.len();
        chunks.push(b.add_node(json!({
            "name": format!("{}_{i}", arch.name),
            "translation": pick.batch.center,
            "children": children,
        })));
    }
    if !chunks.is_empty() {
        roots.push(b.add_node(json!({ "name": "instances", "children": chunks })));
    }

    if let Some(aerial) = common::aerial(world)? {
        let png = common::encode_aerial(aerial, opts.texture_size)?;
        let albedo = b.add_texture("aerial_albedo".into(), &png, 33071);
        let material = push(
            &mut b.materials,
            json!({
                "name": "aerial",
                "pbrMetallicRoughness": {
                    "baseColorTexture": { "index": albedo },
                    "metallicFactor": 0.0,
                    "roughnessFactor": 0.94,
                },
            }),
        );
        let mut nodes = Vec::new();
        for m in &aerial.meshes {
            if m.mesh.indices.is_empty() {
                continue;
            }
            let primitive = b.add_primitive(material, &m.mesh);
            let mesh = push(&mut b.meshes, json!({ "name": m.name, "primitives": [primitive] }));
            nodes
                .push(b.add_node(json!({ "name": m.name, "mesh": mesh, "translation": m.origin })));
            report.meshes += 1;
            report.vertices += m.mesh.positions.len();
            report.triangles += m.mesh.indices.len() / 3;
        }
        roots.push(b.add_node(json!({ "name": "aerial", "children": nodes })));
    }

    if let Some(backdrop) = common::backdrop(world, opts)? {
        let pngs = common::encode_backdrop(backdrop, opts.texture_size, false)?;
        let material = b.add_backdrop_material(&pngs);
        let mut sectors = Vec::new();
        for (i, s) in backdrop.sectors.iter().enumerate() {
            if s.mesh.indices.is_empty() {
                continue;
            }
            let name = format!("backdrop_{i}");
            let primitive = b.add_primitive(material, &s.mesh);
            let mesh = push(&mut b.meshes, json!({ "name": name, "primitives": [primitive] }));
            sectors
                .push(b.add_node(json!({ "name": name, "mesh": mesh, "translation": s.origin })));
            report.meshes += 1;
            report.vertices += s.mesh.positions.len();
            report.triangles += s.mesh.indices.len() / 3;
        }
        roots.push(b.add_node(json!({ "name": "backdrop", "children": sectors })));
    }

    let mk = &world.markers;
    let markers: Vec<usize> = [
        ("start", &mk.start),
        ("pit", &mk.pit),
        ("start_line_left", &mk.start_line[0]),
        ("start_line_right", &mk.start_line[1]),
        ("finish_line_left", &mk.finish_line[0]),
        ("finish_line_right", &mk.finish_line[1]),
    ]
    .into_iter()
    .map(|(name, m)| b.add_marker(name, m))
    .collect();
    roots.push(b.add_node(json!({ "name": "markers", "children": markers })));

    report.warnings.extend(selection.warning());
    let bytes = b.finish(name, attributions, &roots)?;
    common::write_atomic(path, &bytes)?;
    report.bytes = bytes.len() as u64;
    report.files.push(path.into());
    Ok(report)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

/// Au millimètre.
fn rounded(p: [f32; 3]) -> [f64; 3] {
    p.map(|v| (v as f64 * 1000.0).round() / 1000.0)
}

#[derive(Default)]
struct Builder {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    materials: Vec<Value>,
    material_index: HashMap<MaterialId, usize>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
}

impl Builder {
    fn add_view(&mut self, bytes: &[u8], target: Option<u32>) -> usize {
        // Toute vue commence sur un multiple de 4 : exigé par les accesseurs.
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let mut view =
            json!({ "buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len() });
        if let Some(t) = target {
            view["target"] = t.into();
        }
        self.bin.extend_from_slice(bytes);
        push(&mut self.views, view)
    }

    fn add_accessor(&mut self, view: usize, component: u32, kind: &str, count: usize) -> usize {
        push(
            &mut self.accessors,
            json!({ "bufferView": view, "componentType": component, "type": kind, "count": count }),
        )
    }

    fn add_floats<const N: usize>(&mut self, data: &[[f32; N]], kind: &str) -> usize {
        let bytes: Vec<u8> = data.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
        let view = self.add_view(&bytes, Some(ARRAY_BUFFER));
        self.add_accessor(view, F32, kind, data.len())
    }

    fn add_texture(&mut self, name: String, png: &[u8], sampler: usize) -> usize {
        let view = self.add_view(png, None);
        let image = push(
            &mut self.images,
            json!({ "name": name, "bufferView": view, "mimeType": "image/png" }),
        );
        push(&mut self.textures, json!({ "sampler": sampler, "source": image }))
    }

    fn add_material(&mut self, id: MaterialId, set: common::PngSet) {
        let slug = id.slug();
        let albedo = self.add_texture(format!("{slug}_albedo"), &set.albedo, REPEAT);
        let normal = self.add_texture(format!("{slug}_normal"), &set.normal, REPEAT);
        let orm = self.add_texture(format!("{slug}_orm"), &set.orm, REPEAT);
        let mut m = json!({
            "name": slug,
            "pbrMetallicRoughness": {
                "baseColorTexture": { "index": albedo },
                "metallicRoughnessTexture": { "index": orm },
            },
            "normalTexture": { "index": normal },
            "occlusionTexture": { "index": orm },
        });
        if id.is_foliage() {
            m["alphaMode"] = "MASK".into();
            m["alphaCutoff"] = 0.5.into();
            m["doubleSided"] = true.into();
        }
        let index = push(&mut self.materials, m);
        self.material_index.insert(id, index);
    }

    fn add_backdrop_material(&mut self, pngs: &common::BackdropPngs) -> usize {
        let albedo = self.add_texture("backdrop_albedo".into(), &pngs.albedo, REPEAT_U);
        let normal = self.add_texture("backdrop_normal".into(), &pngs.normal, REPEAT_U);
        push(
            &mut self.materials,
            json!({
                "name": "backdrop",
                "pbrMetallicRoughness": {
                    "baseColorTexture": { "index": albedo },
                    "metallicFactor": 0.0,
                    "roughnessFactor": 1.0,
                },
                "normalTexture": { "index": normal },
            }),
        )
    }

    fn add_mesh<'a>(
        &mut self,
        name: &str,
        parts: impl IntoIterator<Item = (MaterialId, &'a MeshData)>,
    ) -> usize {
        let primitives: Vec<Value> = parts
            .into_iter()
            .map(|(id, m)| self.add_primitive(self.material_index[&id], m))
            .collect();
        push(&mut self.meshes, json!({ "name": name, "primitives": primitives }))
    }

    fn add_primitive(&mut self, material: usize, m: &MeshData) -> Value {
        let position = self.add_floats(&m.positions, "VEC3");
        let bound = |f: fn(f32, f32) -> f32, init| {
            m.positions.iter().fold([init; 3], |a, p| std::array::from_fn(|i| f(a[i], p[i])))
        };
        self.accessors[position]["min"] = json!(bound(f32::min, f32::INFINITY));
        self.accessors[position]["max"] = json!(bound(f32::max, f32::NEG_INFINITY));
        let normals: Vec<_> = m.normals.iter().map(|&n| common::unit(n)).collect();
        let mut attributes = json!({
            "POSITION": position,
            "NORMAL": self.add_floats(&normals, "VEC3"),
            "TEXCOORD_0": self.add_floats(&m.uvs, "VEC2"),
        });
        if !m.colors.is_empty() {
            let bytes: Vec<u8> = m
                .colors
                .iter()
                .flatten()
                .map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)
                .collect();
            let view = self.add_view(&bytes, Some(ARRAY_BUFFER));
            let accessor = self.add_accessor(view, U8, "VEC4", m.colors.len());
            self.accessors[accessor]["normalized"] = true.into();
            attributes["COLOR_0"] = accessor.into();
        }
        // 65535 est réservé (reprise de primitive).
        let (bytes, component): (Vec<u8>, _) = if m.positions.len() <= 65_535 {
            (m.indices.iter().flat_map(|&i| (i as u16).to_le_bytes()).collect(), U16)
        } else {
            (m.indices.iter().flat_map(|i| i.to_le_bytes()).collect(), U32)
        };
        let view = self.add_view(&bytes, Some(ELEMENT_ARRAY_BUFFER));
        let indices = self.add_accessor(view, component, "SCALAR", m.indices.len());
        json!({
            "attributes": attributes, "indices": indices, "material": material,
        })
    }

    /// Repère vide orienté, +Z vers l'avant.
    fn add_marker(&mut self, name: &str, m: &Marker) -> usize {
        let (s, c) = ((std::f32::consts::PI - m.heading) * 0.5).sin_cos();
        self.add_node(json!({ "name": name, "translation": m.pos, "rotation": [0.0, s, 0.0, c] }))
    }

    fn add_node(&mut self, node: Value) -> usize {
        push(&mut self.nodes, node)
    }

    fn finish(
        mut self,
        name: &str,
        attributions: &[String],
        roots: &[usize],
    ) -> Result<Vec<u8>, ExportError> {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let mut asset = json!({ "version": "2.0", "generator": "SimRacingWorld" });
        if !attributions.is_empty() {
            asset["copyright"] = attributions.join(" ; ").into();
        }
        let mut root = json!({
            "asset": asset,
            "scene": 0,
            "scenes": [{ "name": name, "nodes": roots }],
            "nodes": self.nodes,
        });
        // La norme interdit les tableaux vides.
        for (key, list) in [
            ("meshes", self.meshes),
            ("materials", self.materials),
            ("textures", self.textures),
            ("images", self.images),
            ("accessors", self.accessors),
            ("bufferViews", self.views),
        ] {
            if !list.is_empty() {
                root[key] = list.into();
            }
        }
        if !self.bin.is_empty() {
            root["buffers"] = json!([{ "byteLength": self.bin.len() }]);
        }
        if root.get("textures").is_some() {
            // Trilinéaires, dans l'ordre de REPEAT et REPEAT_U.
            root["samplers"] = json!([
                { "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497 },
                { "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 33071 },
            ]);
        }
        let mut text = serde_json::to_vec(&root)?;
        text.resize(text.len().next_multiple_of(4), b' ');

        let total = 12 + 8 + text.len() + if self.bin.is_empty() { 0 } else { 8 + self.bin.len() };
        let total32 = u32::try_from(total).map_err(|_| ExportError::TooLarge)?;
        let mut out = Vec::with_capacity(total);
        out.extend(b"glTF");
        out.extend(2u32.to_le_bytes());
        out.extend(total32.to_le_bytes());
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(b"JSON");
        out.extend(text);
        if !self.bin.is_empty() {
            out.extend((self.bin.len() as u32).to_le_bytes());
            out.extend(b"BIN\0");
            out.extend(self.bin);
        }
        Ok(out)
    }
}

fn push(list: &mut Vec<Value>, v: Value) -> usize {
    list.push(v);
    list.len() - 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_world::{self, TempDir};

    fn export(opts: &ExportOptions) -> (ExportReport, Vec<u8>) {
        let (project, world) = test_world::build(false);
        let tmp = TempDir::new("glb");
        let path = tmp.0.join("a.glb");
        let report = export_project_glb(&project, &world, opts, &path).unwrap();
        (report, std::fs::read(path).unwrap())
    }

    #[test]
    fn glb_passes_strict_validation_and_round_trips() {
        let opts = ExportOptions { texture_size: 16, ..Default::default() };
        let (report, bytes) = export(&opts);
        let (doc, buffers, images) = ::gltf::import_slice(&bytes).expect("glTF valide");
        let (_, world) = test_world::build(false);

        assert!(doc.as_json().asset.copyright.as_ref().unwrap().contains("OpenStreetMap"));
        // Trois images par matériau, deux pour le panorama.
        assert_eq!(images.len(), 3 * doc.materials().count() - 1);
        assert_eq!(doc.nodes().filter(|n| n.mesh().is_some()).count(), world.meshes.len() + 62);
        assert_eq!(doc.meshes().count(), world.meshes.len() + 4);
        assert_eq!(report.instances, 60);

        for v in doc.accessors() {
            assert_eq!((v.offset() + v.view().unwrap().offset()) % 4, 0);
        }
        for mesh in doc.meshes() {
            for prim in mesh.primitives() {
                let r = prim.reader(|b| Some(&buffers[b.index()]));
                let pos: Vec<_> = r.read_positions().unwrap().collect();
                let indices: Vec<_> = r.read_indices().unwrap().into_u32().collect();
                assert!(!indices.is_empty() && indices.iter().all(|&i| (i as usize) < pos.len()));
                let bb = prim.bounding_box();
                assert!(pos.iter().all(|p| (0..3).all(|k| bb.min[k] <= p[k] && p[k] <= bb.max[k])));
                for n in r.read_normals().unwrap() {
                    assert!((n.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1e-4);
                }
            }
        }
        let leaves = doc.materials().find(|m| m.name() == Some("leaves")).unwrap();
        assert_eq!(leaves.alpha_mode(), ::gltf::material::AlphaMode::Mask);
        assert!(leaves.double_sided());

        // Une instance retrouve sa position monde à travers la hiérarchie.
        let tree = &world.batches[0].instances[0];
        let chunk = doc.nodes().find(|n| n.name() == Some("tree_0")).unwrap();
        let c = chunk.transform().decomposed().0;
        assert!(chunk.children().any(|n| {
            let p = n.transform().decomposed().0;
            (0..3).all(|k| (c[k] + p[k] - tree.pos[k]).abs() < 2e-3)
        }));
    }

    #[test]
    fn backdrop_has_its_own_material_and_can_be_left_out() {
        let opts = ExportOptions { texture_size: 16, ..Default::default() };
        let (_, bytes) = export(&opts);
        let (doc, _, images) = ::gltf::import_slice(&bytes).unwrap();
        let root = doc.nodes().find(|n| n.name() == Some("backdrop")).unwrap();
        assert_eq!(root.children().count(), 2);
        let material = doc.materials().find(|m| m.name() == Some("backdrop")).unwrap();
        let texture = material.pbr_metallic_roughness().base_color_texture().unwrap().texture();
        use ::gltf::texture::WrappingMode::{ClampToEdge, Repeat};
        assert_eq!((texture.sampler().wrap_s(), texture.sampler().wrap_t()), (Repeat, ClampToEdge));
        // Source de 256 × 64 réduite à quatre fois la taille demandée, proportions gardées.
        let image = &images[texture.source().index()];
        assert_eq!((image.width, image.height), (64, 16));

        let (_, bytes) = export(&ExportOptions { include_backdrop: false, ..opts });
        let (doc, ..) = ::gltf::import_slice(&bytes).unwrap();
        assert!(doc.materials().all(|m| m.name() != Some("backdrop")));
    }

    #[test]
    fn options_limit_instances_and_reject_bad_texture_sizes() {
        let capped =
            ExportOptions { texture_size: 16, max_instances: Some(7), ..Default::default() };
        let (report, _) = export(&capped);
        assert_eq!(report.instances, 7);
        assert_eq!(report.warnings.len(), 1);

        let (_, world) = test_world::build(false);
        let bad = ExportOptions { texture_size: 100, ..Default::default() };
        let path = std::env::temp_dir().join("jamais.glb");
        assert!(matches!(export_glb(&world, "x", &bad, &path), Err(ExportError::TextureSize(100))));
        assert!(!path.exists());
    }

    #[test]
    fn incoherent_mesh_is_an_error() {
        let (_, mut world) = test_world::build(false);
        world.meshes[0].mesh.indices[0] = u32::MAX;
        let path = std::env::temp_dir().join("jamais.glb");
        let e = export_glb(&world, "x", &ExportOptions::default(), &path).unwrap_err();
        assert!(matches!(e, ExportError::InvalidMesh(_)), "{e}");
    }
}
