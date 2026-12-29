//! Encodeur FBX binaire 7.4 minimal : maillages, repères vides, matériaux et textures.

use crate::{ExportError, common::unit};
use flate2::{Compression, write::ZlibEncoder};
use rayon::prelude::*;
use std::io::Write;
use world_gen::MeshData;

const VERSION: u32 = 7400;
/// Identifiant, date et pied de fichier sont liés par une somme de contrôle du SDK :
/// ce triplet constant est accepté par tous les lecteurs.
const FILE_ID: [u8; 16] = *b"\x28\xb3\x2a\xeb\xb6\x24\xcc\xc2\xbf\xc8\xb0\x2a\xa9\x2b\xfc\xf1";
const CREATION_TIME: &str = "1970-01-01 10:00:00:000";
const FOOTER_ID: [u8; 16] = *b"\xfa\xbc\xab\x09\xd0\xc8\xd4\x66\xb1\x76\xfb\x83\x1c\xf7\x26\x7e";
const FOOTER_MAGIC: [u8; 16] = *b"\xf8\x5a\x8c\x6a\xde\xf5\xd9\x7e\xec\xe9\x0c\xe3\x75\x8f\x29\x0b";
const TICKS_PER_SECOND: i64 = 46_186_158_000;

pub struct Material {
    pub name: String,
    /// Chemins relatifs au FBX.
    pub diffuse: String,
    pub normal: String,
}

pub struct MeshObject {
    pub name: String,
    /// Indice dans [`Scene::materials`].
    pub material: usize,
    pub translation: [f32; 3],
    /// UV au sens glTF (V vers le bas), convertis à l'écriture.
    pub mesh: MeshData,
}

pub struct Empty {
    pub name: String,
    pub translation: [f32; 3],
    /// Rotation autour de Y, en degrés.
    pub yaw_deg: f64,
}

#[derive(Default)]
pub struct Scene {
    pub materials: Vec<Material>,
    pub meshes: Vec<MeshObject>,
    pub empties: Vec<Empty>,
}

enum Prop {
    Bool(bool),
    I32(i32),
    I64(i64),
    F64(f64),
    Str(String),
    Raw(Vec<u8>),
    /// Tableau déjà encodé (type, en-tête et données compressées).
    Array(Vec<u8>),
}

impl From<i32> for Prop {
    fn from(v: i32) -> Self {
        Self::I32(v)
    }
}
impl From<i64> for Prop {
    fn from(v: i64) -> Self {
        Self::I64(v)
    }
}
impl From<f64> for Prop {
    fn from(v: f64) -> Self {
        Self::F64(v)
    }
}
impl From<&str> for Prop {
    fn from(v: &str) -> Self {
        Self::Str(v.into())
    }
}
impl From<String> for Prop {
    fn from(v: String) -> Self {
        Self::Str(v)
    }
}

fn array(kind: u8, count: usize, raw: &[u8]) -> Prop {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(raw).expect("écriture en mémoire");
    let data = z.finish().expect("écriture en mémoire");
    let mut out = vec![kind];
    for v in [count as u32, 1, data.len() as u32] {
        out.extend(v.to_le_bytes());
    }
    out.extend(data);
    Prop::Array(out)
}

fn doubles<const N: usize>(rows: impl ExactSizeIterator<Item = [f32; N]>) -> Prop {
    let count = rows.len() * N;
    let raw: Vec<u8> = rows.flatten().flat_map(|v| (v as f64).to_le_bytes()).collect();
    array(b'd', count, &raw)
}

fn ints(values: impl ExactSizeIterator<Item = i32>) -> Prop {
    let count = values.len();
    let raw: Vec<u8> = values.flat_map(i32::to_le_bytes).collect();
    array(b'i', count, &raw)
}

struct Node {
    name: &'static str,
    props: Vec<Prop>,
    children: Vec<Node>,
}

fn node(name: &'static str, props: Vec<Prop>, children: Vec<Node>) -> Node {
    Node { name, props, children }
}

fn leaf(name: &'static str, prop: impl Into<Prop>) -> Node {
    node(name, vec![prop.into()], vec![])
}

/// Entrée de `Properties70` : nom, type, étiquette, drapeaux, valeurs.
fn p(name: &str, ty: &str, label: &str, flags: &str, values: Vec<Prop>) -> Node {
    let mut props = vec![name.into(), ty.into(), label.into(), flags.into()];
    props.extend(values);
    node("P", props, vec![])
}

fn p_int(name: &str, v: i32) -> Node {
    p(name, "int", "Integer", "", vec![v.into()])
}

fn p_vec(name: &str, ty: &str, v: [f64; 3]) -> Node {
    p(name, ty, "", "A", v.map(Prop::F64).into())
}

fn properties(children: Vec<Node>) -> Node {
    node("Properties70", vec![], children)
}

/// Nom d'objet FBX : « nom\0\x01Classe ».
fn class(name: &str, class: &str) -> Prop {
    format!("{name}\0\u{1}{class}").into()
}

impl Node {
    fn write(&self, out: &mut Vec<u8>) {
        let start = out.len();
        out.extend([0; 12]);
        out.push(self.name.len() as u8);
        out.extend(self.name.as_bytes());
        let props_start = out.len();
        for prop in &self.props {
            match prop {
                Prop::Bool(v) => out.extend([b'C', *v as u8]),
                Prop::I32(v) => {
                    out.push(b'I');
                    out.extend(v.to_le_bytes());
                }
                Prop::I64(v) => {
                    out.push(b'L');
                    out.extend(v.to_le_bytes());
                }
                Prop::F64(v) => {
                    out.push(b'D');
                    out.extend(v.to_le_bytes());
                }
                Prop::Str(s) => {
                    out.push(b'S');
                    out.extend((s.len() as u32).to_le_bytes());
                    out.extend(s.as_bytes());
                }
                Prop::Raw(b) => {
                    out.push(b'R');
                    out.extend((b.len() as u32).to_le_bytes());
                    out.extend(b);
                }
                Prop::Array(b) => out.extend(b),
            }
        }
        let props_len = (out.len() - props_start) as u32;
        for c in &self.children {
            c.write(out);
        }
        // Un bloc se termine par un enregistrement nul, même s'il est vide.
        if !self.children.is_empty() || self.props.is_empty() {
            out.extend([0; 13]);
        }
        let header = [out.len() as u32, self.props.len() as u32, props_len];
        for (i, v) in header.iter().enumerate() {
            out[start + 4 * i..start + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
}

impl Scene {
    pub fn encode(&self) -> Result<Vec<u8>, ExportError> {
        let mut objects = Vec::new();
        let mut links: Vec<Node> = Vec::new();
        let mut link = |child: i64, parent: i64| {
            links.push(node("C", vec!["OO".into(), child.into(), parent.into()], vec![]));
        };
        // Identifiants par plages : modèle, géométrie ou attribut, matériau, texture, vidéo.
        let id = |range: i64, i: usize| (range + 1) * 10_000_000 + i as i64;

        let geometries: Vec<Node> =
            self.meshes.par_iter().enumerate().map(|(i, m)| geometry(id(1, i), m)).collect();
        objects.extend(geometries);
        for (i, m) in self.meshes.iter().enumerate() {
            objects.push(model(id(0, i), &m.name, "Mesh", m.translation, 0.0));
            link(id(0, i), 0);
            link(id(1, i), id(0, i));
            link(id(2, m.material), id(0, i));
        }
        for (k, e) in self.empties.iter().enumerate() {
            let i = self.meshes.len() + k;
            objects.push(node(
                "NodeAttribute",
                vec![id(1, i).into(), class(&e.name, "NodeAttribute"), "Null".into()],
                vec![leaf("TypeFlags", "Null")],
            ));
            objects.push(model(id(0, i), &e.name, "Null", e.translation, e.yaw_deg));
            link(id(0, i), 0);
            link(id(1, i), id(0, i));
        }
        for (i, m) in self.materials.iter().enumerate() {
            objects.push(material(id(2, i), &m.name));
            for (slot, (file, channel)) in
                [(&m.diffuse, "DiffuseColor"), (&m.normal, "NormalMap")].into_iter().enumerate()
            {
                let k = 2 * i + slot;
                let label = format!("{}_{channel}", m.name);
                objects.push(texture(id(3, k), &label, file));
                objects.push(video(id(4, k), &label, file));
                links.push(node(
                    "C",
                    vec!["OP".into(), id(3, k).into(), id(2, i).into(), channel.into()],
                    vec![],
                ));
                links.push(node("C", vec!["OO".into(), id(4, k).into(), id(3, k).into()], vec![]));
            }
        }

        let mut out = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
        out.extend(VERSION.to_le_bytes());
        for n in header().into_iter().chain([
            self.definitions(),
            node("Objects", vec![], objects),
            node("Connections", vec![], links),
            node("Takes", vec![], vec![leaf("Current", "")]),
        ]) {
            n.write(&mut out);
        }
        out.extend([0; 13]);
        out.extend(FOOTER_ID);
        out.extend([0; 4]);
        out.resize(out.len() + 16 - out.len() % 16, 0);
        out.extend(VERSION.to_le_bytes());
        out.extend([0; 120]);
        out.extend(FOOTER_MAGIC);
        // Les décalages sont sur 32 bits dans cette version du format.
        if u32::try_from(out.len()).is_err() {
            return Err(ExportError::TooLarge);
        }
        Ok(out)
    }

    fn definitions(&self) -> Node {
        let (n, e, m) = (self.meshes.len(), self.empties.len(), self.materials.len());
        let counts = [
            ("GlobalSettings", 1),
            ("Model", n + e),
            ("Geometry", n),
            ("NodeAttribute", e),
            ("Material", m),
            ("Texture", 2 * m),
            ("Video", 2 * m),
        ];
        let mut children = vec![
            leaf("Version", 100),
            leaf("Count", counts.iter().map(|c| c.1).sum::<usize>() as i32),
        ];
        children.extend(counts.into_iter().filter(|c| c.1 > 0).map(|(ty, count)| {
            node("ObjectType", vec![ty.into()], vec![leaf("Count", count as i32)])
        }));
        node("Definitions", vec![], children)
    }
}

fn header() -> [Node; 7] {
    let stamp = [
        ("Version", 1000),
        ("Year", 1970),
        ("Month", 1),
        ("Day", 1),
        ("Hour", 10),
        ("Minute", 0),
        ("Second", 0),
        ("Millisecond", 0),
    ];
    let info = node(
        "SceneInfo",
        vec![class("GlobalInfo", "SceneInfo"), "UserData".into()],
        vec![
            leaf("Type", "UserData"),
            leaf("Version", 100),
            node("MetaData", vec![], vec![leaf("Version", 100), leaf("Title", "")]),
            properties(vec![
                p("Original", "Compound", "", "", vec![]),
                p("Original|ApplicationName", "KString", "", "", vec!["SimRacingWorld".into()]),
                p("LastSaved", "Compound", "", "", vec![]),
                p("LastSaved|ApplicationName", "KString", "", "", vec!["SimRacingWorld".into()]),
            ]),
        ],
    );
    // Sommets en mètres et facteur neutre : ksEditor prend une unité FBX pour un mètre
    // sans lire UnitScaleFactor (c'est le réglage « scale 0.01 » conseillé sous Blender).
    let settings = properties(vec![
        p_int("UpAxis", 1),
        p_int("UpAxisSign", 1),
        p_int("FrontAxis", 2),
        p_int("FrontAxisSign", 1),
        p_int("CoordAxis", 0),
        p_int("CoordAxisSign", 1),
        p_int("OriginalUpAxis", 1),
        p_int("OriginalUpAxisSign", 1),
        p("UnitScaleFactor", "double", "Number", "", vec![1.0.into()]),
        p("OriginalUnitScaleFactor", "double", "Number", "", vec![1.0.into()]),
        p("AmbientColor", "ColorRGB", "Color", "", [0.0; 3].map(Prop::F64).into()),
        p("DefaultCamera", "KString", "", "", vec!["Producer Perspective".into()]),
        p("TimeMode", "enum", "", "", vec![11.into()]),
        p("TimeSpanStart", "KTime", "Time", "", vec![0i64.into()]),
        p("TimeSpanStop", "KTime", "Time", "", vec![TICKS_PER_SECOND.into()]),
    ]);
    [
        node(
            "FBXHeaderExtension",
            vec![],
            vec![
                leaf("FBXHeaderVersion", 1003),
                leaf("FBXVersion", VERSION as i32),
                leaf("EncryptionType", 0),
                node(
                    "CreationTimeStamp",
                    vec![],
                    stamp.into_iter().map(|(n, v)| leaf(n, v)).collect(),
                ),
                leaf("Creator", "SimRacingWorld"),
                info,
            ],
        ),
        leaf("FileId", Prop::Raw(FILE_ID.into())),
        leaf("CreationTime", CREATION_TIME),
        leaf("Creator", "SimRacingWorld"),
        node("GlobalSettings", vec![], vec![leaf("Version", 1000), settings]),
        node(
            "Documents",
            vec![],
            vec![
                leaf("Count", 1),
                node(
                    "Document",
                    vec![1i64.into(), "Scene".into(), "Scene".into()],
                    vec![
                        properties(vec![
                            p("SourceObject", "object", "", "", vec![]),
                            p("ActiveAnimStackName", "KString", "", "", vec!["".into()]),
                        ]),
                        leaf("RootNode", 0i64),
                    ],
                ),
            ],
        ),
        node("References", vec![], vec![]),
    ]
}

fn model(id: i64, name: &str, kind: &str, t: [f32; 3], yaw_deg: f64) -> Node {
    node(
        "Model",
        vec![id.into(), class(name, "Model"), kind.into()],
        vec![
            leaf("Version", 232),
            properties(vec![
                p_int("DefaultAttributeIndex", 0),
                p("InheritType", "enum", "", "", vec![1.into()]),
                p_vec("Lcl Translation", "Lcl Translation", t.map(f64::from)),
                p_vec("Lcl Rotation", "Lcl Rotation", [0.0, yaw_deg, 0.0]),
                p_vec("Lcl Scaling", "Lcl Scaling", [1.0; 3]),
            ]),
            leaf("Shading", Prop::Bool(true)),
            leaf("Culling", "CullingOff"),
        ],
    )
}

fn geometry(id: i64, m: &MeshObject) -> Node {
    let mesh = &m.mesh;
    // Le dernier sommet d'un polygone est complémenté.
    let polygons = mesh
        .indices
        .iter()
        .enumerate()
        .map(|(k, &i)| if k % 3 == 2 { !(i as i32) } else { i as i32 });
    let layer = |name, data: Node, index| {
        node(
            name,
            vec![0.into()],
            vec![
                leaf("Version", 101),
                leaf("Name", "UVMap"),
                leaf("MappingInformationType", "ByPolygonVertex"),
                leaf("ReferenceInformationType", "IndexToDirect"),
                data,
                leaf(index, ints(mesh.indices.iter().map(|&i| i as i32))),
            ],
        )
    };
    let element = |name: &'static str| {
        node("LayerElement", vec![], vec![leaf("Type", name), leaf("TypedIndex", 0)])
    };
    node(
        "Geometry",
        vec![id.into(), class(&m.name, "Geometry"), "Mesh".into()],
        vec![
            leaf("GeometryVersion", 124),
            leaf("Vertices", doubles(mesh.positions.iter().copied())),
            leaf("PolygonVertexIndex", ints(polygons)),
            layer(
                "LayerElementNormal",
                leaf("Normals", doubles(mesh.normals.iter().map(|&n| unit(n)))),
                "NormalsIndex",
            ),
            layer(
                "LayerElementUV",
                leaf("UV", doubles(mesh.uvs.iter().map(|&[u, v]| [u, 1.0 - v]))),
                "UVIndex",
            ),
            node(
                "LayerElementMaterial",
                vec![0.into()],
                vec![
                    leaf("Version", 101),
                    leaf("Name", ""),
                    leaf("MappingInformationType", "AllSame"),
                    leaf("ReferenceInformationType", "IndexToDirect"),
                    leaf("Materials", ints([0].into_iter())),
                ],
            ),
            node(
                "Layer",
                vec![0.into()],
                vec![
                    leaf("Version", 100),
                    element("LayerElementNormal"),
                    element("LayerElementUV"),
                    element("LayerElementMaterial"),
                ],
            ),
        ],
    )
}

fn material(id: i64, name: &str) -> Node {
    node(
        "Material",
        vec![id.into(), class(name, "Material"), "".into()],
        vec![
            leaf("Version", 102),
            leaf("ShadingModel", "Phong"),
            leaf("MultiLayer", 0),
            properties(vec![
                p_vec("DiffuseColor", "Color", [0.8; 3]),
                p_vec("SpecularColor", "Color", [0.05; 3]),
                p("Shininess", "double", "Number", "", vec![10.0.into()]),
            ]),
        ],
    )
}

fn texture(id: i64, name: &str, file: &str) -> Node {
    node(
        "Texture",
        vec![id.into(), class(name, "Texture"), "".into()],
        vec![
            leaf("Type", "TextureVideoClip"),
            leaf("Version", 202),
            leaf("TextureName", class(name, "Texture")),
            leaf("Media", class(name, "Video")),
            leaf("FileName", file),
            leaf("RelativeFilename", file),
            properties(vec![p("UseMaterial", "bool", "", "", vec![1.into()])]),
        ],
    )
}

fn video(id: i64, name: &str, file: &str) -> Node {
    node(
        "Video",
        vec![id.into(), class(name, "Video"), "Clip".into()],
        vec![
            leaf("Type", "Clip"),
            properties(vec![p("Path", "KString", "XRefUrl", "", vec![file.into()])]),
            leaf("UseMipMap", 0),
            leaf("Filename", file),
            leaf("RelativeFilename", file),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u32_at(b: &[u8], i: usize) -> usize {
        u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
    }

    /// Parcourt les enregistrements en vérifiant décalages et terminateurs ; renvoie
    /// la position suivant le bloc et ajoute `chemin → position des propriétés`.
    fn walk(b: &[u8], mut at: usize, path: &str, seen: &mut Vec<(String, usize)>) -> usize {
        loop {
            let (end, props, len) = (u32_at(b, at), u32_at(b, at + 4), b[at + 12] as usize);
            if end == 0 {
                assert!(b[at..at + 13].iter().all(|&v| v == 0));
                return at + 13;
            }
            let name = std::str::from_utf8(&b[at + 13..at + 13 + len]).unwrap();
            let start = at + 13 + len;
            let body = start + u32_at(b, at + 8);
            assert!(body <= end && end <= b.len(), "{path}/{name}");
            assert!(props > 0 || body == start);
            let full = format!("{path}/{name}");
            seen.push((full.clone(), start));
            if body < end {
                assert_eq!(walk(b, body, &full, seen), end, "{full}");
            }
            at = end;
        }
    }

    #[test]
    fn records_nest_exactly_and_objects_are_linked() {
        let mesh = MeshData {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
            normals: vec![[0.0, 3.0, 0.0]; 3],
            uvs: vec![[0.0, 0.25]; 3],
            colors: vec![],
            indices: vec![0, 1, 2],
        };
        let material =
            |n: &str| Material { name: n.into(), diffuse: "a.png".into(), normal: "b.png".into() };
        let scene = Scene {
            materials: vec![material("un"), material("deux")],
            meshes: vec![MeshObject {
                name: "1ROAD_A".into(),
                material: 1,
                translation: [1.0, 2.0, 3.0],
                mesh,
            }],
            empties: vec![Empty {
                name: "AC_START_0".into(),
                translation: [0.0; 3],
                yaw_deg: 90.0,
            }],
        };
        let b = scene.encode().unwrap();
        assert!(b.starts_with(b"Kaydara FBX Binary  \0\x1a\0"));
        assert!(b.ends_with(&FOOTER_MAGIC));
        let mut seen = Vec::new();
        let after = walk(&b, 27, "", &mut seen);
        assert_eq!(b[after..after + 16], FOOTER_ID);
        let count = |p: &str| seen.iter().filter(|(n, _)| n == p).count();
        assert_eq!(count("/Objects/Model"), 2);
        assert_eq!(count("/Objects/Geometry"), 1);
        assert_eq!(count("/Objects/Material"), 2);
        assert_eq!(count("/Objects/Texture"), 4);

        // Chaque lien désigne un objet existant (ou la racine).
        let id = |at: usize| i64::from_le_bytes(b[at + 1..at + 9].try_into().unwrap());
        let is_object = |n: &str| n.matches('/').count() == 2 && n.starts_with("/Objects/");
        let ids: Vec<i64> =
            seen.iter().filter(|(n, _)| is_object(n)).map(|(_, at)| id(*at)).collect();
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
        for (_, at) in seen.iter().filter(|(n, _)| n == "/Connections/C") {
            // « S », longueur, « OO » ou « OP ».
            let (child, parent) = (id(at + 7), id(at + 16));
            assert!(ids.contains(&child) && (parent == 0 || ids.contains(&parent)));
        }
    }
}
