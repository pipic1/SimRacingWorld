//! Convertit les plantes scannées de Poly Haven (CC0), de 1 à 17 millions de triangles, en
//! `.glb` jouables pour `assets/models/vegetation/`.
//!
//! ```bash
//! cargo run --release -p world_gen --example bake_vegetation -- <sources> <sortie> [espèce…]
//! ```
//!
//! `<sources>/<nom>/m.gltf` est le glTF 1K d'origine, à côté de ses tampons et textures (voir
//! `assets/models/vegetation/SOURCES.md`). Le tronc et les charpentières restent des maillages
//! simplifiés ; feuilles et brindilles sont regroupées par rameau et dessinées sur des cartes.
//! Chaque sujet donne trois nœuds, `nom_LOD0` à `nom_LOD2` ; le dernier se réduit à deux
//! silhouettes croisées. Fougères et arbrisseaux n'ont pas de niveau intermédiaire.
//!
//! Les roches (`rocks/`, `stones/`) restent de vrais maillages à tous les niveaux.

use rayon::prelude::*;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;

type V3 = [f32; 3];
type V2 = [f32; 2];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, k: f32) -> V3 {
    a.map(|v| v * k)
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: V3) -> V3 {
    mul(a, 1.0 / dot(a, a).sqrt().max(1e-9))
}
fn hash(k: usize) -> f32 {
    let mut x = (k as u64).wrapping_add(0x9E37_79B9_7F4A_7C15).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u64 << 24) as f32
}

/// Les couleurs mesurées par Poly Haven sont celles de feuilles isolées, à plat. Réparties sur des
/// cartes et ombrées par le houppier, elles paraissent plus sombres qu'un arbre au soleil.
const GAIN: f32 = 1.6;

/// Part de sa tuile qu'un rameau peut couvrir.
const FULLEST: f32 = 0.44;

/// Une espèce : un fichier, plusieurs sujets partageant les mêmes textures.
struct Recipe {
    /// Chemin de sortie, sans extension.
    out: &'static str,
    source: &'static str,
    /// Préfixes de nœuds de la source ; vide = tous.
    nodes: &'static [&'static str],
    /// Cartes du premier et du deuxième niveau.
    cards: [usize; 2],
    /// Triangles de bois du premier et du deuxième niveau.
    wood: [usize; 2],
    /// Petite plante : le premier niveau garde le maillage d'origine, simplifié à ce nombre.
    native: Option<usize>,
    atlas: u32,
    /// Feuillage en plateaux étalés plutôt qu'en boules.
    flat: bool,
    /// Correction de la couleur des feuilles, vers une flore d'Europe.
    tint: V3,
    /// Roche : triangles de chaque niveau, du plus fin au plus simple. Vide pour une plante.
    stone: &'static [usize],
}

const fn tree(out: &'static str, source: &'static str, cards: [usize; 2], tint: V3) -> Recipe {
    Recipe {
        out,
        source,
        nodes: &[],
        cards,
        wood: [2400, 420],
        native: None,
        atlas: 2048,
        flat: false,
        tint,
        stone: &[],
    }
}

/// `atlas` : côté des textures.
fn stone(out: &'static str, source: &'static str, stone: &'static [usize], atlas: u32) -> Recipe {
    Recipe { stone, atlas, ..tree(out, source, [0, 0], [1.08, 1.0, 0.87]) }
}

fn layered(out: &'static str, source: &'static str, cards: [usize; 2], tint: V3) -> Recipe {
    Recipe { flat: true, ..tree(out, source, cards, tint) }
}

fn recipes() -> Vec<Recipe> {
    let plain = [1.0; 3];
    vec![
        layered("trees/conifer_fir", "fir_tree_01", [640, 150], [0.92, 1.0, 0.9]),
        layered("trees/conifer_pine", "pine_tree_01", [640, 150], [0.74, 1.0, 0.72]),
        layered("trees/conifer_young", "fir_sapling_medium", [340, 80], plain),
        layered("trees/broadleaf_ash", "jacaranda_tree", [1000, 230], [0.74, 0.92, 0.55]),
        tree("trees/broadleaf_a", "island_tree_01", [700, 160], [0.8, 1.0, 0.8]),
        tree("trees/broadleaf_b", "island_tree_02", [560, 140], [0.95, 1.05, 0.9]),
        tree("trees/broadleaf_c", "tree_small_02", [560, 140], [1.02, 1.0, 0.72]),
        Recipe {
            nodes: &["searsia_lucida_a", "searsia_lucida_b", "searsia_lucida_c"],
            wood: [500, 60],
            ..tree("bushes/bush_round", "searsia_lucida", [170, 40], plain)
        },
        Recipe {
            nodes: &["searsia_burchellii_medium", "searsia_burchellii_small"],
            wood: [700, 60],
            ..tree("bushes/bush_wide", "searsia_burchellii", [260, 60], plain)
        },
        Recipe {
            native: Some(3200),
            atlas: 1024,
            ..tree("bushes/bush_low", "shrub_02", [0, 0], plain)
        },
        Recipe { native: Some(900), atlas: 1024, ..tree("ferns/fern", "fern_02", [0, 0], plain) },
        stone("rocks/rock_warm", "rock_moss_set_01", &[2200, 600, 150], 1024),
        stone("rocks/rock_grey", "rock_moss_set_02", &[2200, 600, 150], 1024),
        stone("stones/stone_warm", "rock_moss_set_01", &[180, 60], 256),
        stone("stones/stone_grey", "rock_moss_set_02", &[180, 60], 256),
    ]
}

/// Image RGBA8.
struct Tex {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}

impl Tex {
    fn at(&self, uv: V2) -> [u8; 4] {
        let wrap = |v: f32, n: usize| (((v - v.floor()) * n as f32) as usize).min(n - 1);
        self.px[wrap(uv[1], self.h) * self.w + wrap(uv[0], self.w)]
    }
}

#[derive(Clone, Copy)]
struct Tri {
    p: [V3; 3],
    uv: [V2; 3],
    tint: V3,
    tex: u16,
}

impl Tri {
    fn mid(&self) -> V3 {
        mul(add(add(self.p[0], self.p[1]), self.p[2]), 1.0 / 3.0)
    }
    fn area(&self) -> f32 {
        let n = cross(sub(self.p[1], self.p[0]), sub(self.p[2], self.p[0]));
        0.5 * dot(n, n).sqrt()
    }
}

/// Maillage indexé d'une matière de la source ou de la sortie.
#[derive(Default, Clone)]
struct Mesh {
    p: Vec<V3>,
    n: Vec<V3>,
    uv: Vec<V2>,
    c: Vec<V3>,
    idx: Vec<u32>,
}

impl Mesh {
    fn quad(&mut self, corners: [V3; 4], uv: [V2; 4], n: [V3; 4], c: [f32; 4]) {
        let b = self.p.len() as u32;
        self.p.extend(corners);
        self.uv.extend(uv);
        self.n.extend(n);
        self.c.extend(c.map(|v| [v; 3]));
        self.idx.extend([b, b + 1, b + 2, b, b + 2, b + 3]);
    }

    fn tris(&self, tex: u16) -> impl Iterator<Item = Tri> + '_ {
        self.idx.as_chunks::<3>().0.iter().map(move |t| {
            let k = t.map(|i| i as usize);
            let tint = if self.c.is_empty() {
                [1.0; 3]
            } else {
                mul(add(add(self.c[k[0]], self.c[k[1]]), self.c[k[2]]), 1.0 / 3.0)
            };
            Tri { p: k.map(|i| self.p[i]), uv: k.map(|i| self.uv[i]), tint, tex }
        })
    }

    /// Garde les seuls sommets utilisés.
    fn compact(&self, idx: &[u32]) -> Mesh {
        let mut map: HashMap<u32, u32> = HashMap::new();
        let mut out = Mesh::default();
        for &i in idx {
            let next = out.p.len() as u32;
            let k = *map.entry(i).or_insert_with(|| {
                let i = i as usize;
                out.p.push(self.p[i]);
                out.n.push(self.n[i]);
                out.uv.push(self.uv[i]);
                if !self.c.is_empty() {
                    out.c.push(self.c[i]);
                }
                next
            });
            out.idx.push(k);
        }
        out
    }

    fn simplify(&self, target: usize) -> Mesh {
        if self.idx.len() / 3 <= target {
            return self.clone();
        }
        let bytes: &[u8] = meshopt::typed_to_bytes(&self.p);
        let adapter = meshopt::VertexDataAdapter::new(bytes, 12, 0).expect("sommets");
        // Coutures de texture franchies au besoin : sans cela, un tronc reste bloqué à dix fois
        // l'objectif, et la simplification grossière casse les branches.
        let options = meshopt::SimplifyOptions::Prune | meshopt::SimplifyOptions::Permissive;
        let idx = meshopt::simplify(&self.idx, &adapter, target * 3, 1.0, options, None);
        self.compact(&idx)
    }

    /// Simplification fidèle aux coutures de texture, pour une surface fermée comme un bloc.
    fn reduce(&self, target: usize) -> Mesh {
        let bytes: &[u8] = meshopt::typed_to_bytes(&self.p);
        let adapter = meshopt::VertexDataAdapter::new(bytes, 12, 0).expect("sommets");
        let extra: Vec<[f32; 5]> =
            (self.n.iter().zip(&self.uv)).map(|(n, t)| [n[0], n[1], n[2], t[0], t[1]]).collect();
        let idx = meshopt::simplify_with_attributes_and_locks(
            &self.idx,
            &adapter,
            extra.as_flattened(),
            &[0.3, 0.3, 0.3, 1.5, 1.5],
            20,
            &vec![false; self.p.len()],
            target * 3,
            1.0,
            meshopt::SimplifyOptions::None,
            None,
        );
        self.compact(&idx)
    }

    /// Morceaux d'un seul tenant, du plus long au plus court.
    fn pieces(&self) -> Vec<(f32, Vec<u32>)> {
        let mut weld: HashMap<[u32; 3], u32> = HashMap::new();
        let ids: Vec<u32> = self
            .p
            .iter()
            .enumerate()
            .map(|(i, p)| *weld.entry(p.map(f32::to_bits)).or_insert(i as u32))
            .collect();
        let mut up: Vec<u32> = (0..self.p.len() as u32).collect();
        fn root(up: &mut [u32], mut i: u32) -> u32 {
            while up[i as usize] != i {
                up[i as usize] = up[up[i as usize] as usize];
                i = up[i as usize];
            }
            i
        }
        for t in self.idx.as_chunks::<3>().0 {
            let r = t.map(|i| root(&mut up, ids[i as usize]));
            up[r[1] as usize] = r[0];
            let c = root(&mut up, r[2]);
            let a = root(&mut up, r[0]);
            up[c as usize] = a;
        }
        let mut groups: HashMap<u32, Vec<u32>> = HashMap::new();
        for t in self.idx.as_chunks::<3>().0 {
            groups.entry(root(&mut up, ids[t[0] as usize])).or_default().extend(t);
        }
        let mut out: Vec<_> = groups
            .into_values()
            .map(|idx| {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for &i in &idx {
                    for k in 0..3 {
                        lo[k] = lo[k].min(self.p[i as usize][k]);
                        hi[k] = hi[k].max(self.p[i as usize][k]);
                    }
                }
                let d = sub(hi, lo);
                (dot(d, d).sqrt(), idx)
            })
            .collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1[0].cmp(&b.1[0])));
        out
    }
}

struct Source {
    name: String,
    /// Matière de la source, feuillage ou non, maillage posé au sol.
    parts: Vec<(usize, bool, Mesh)>,
    height: f32,
}

struct Loaded {
    subjects: Vec<Source>,
    textures: Vec<Tex>,
    materials: Vec<String>,
    /// Images de couleur, de relief et d'occlusion, rugosité et métal de chaque matière.
    files: Vec<[Option<std::path::PathBuf>; 3]>,
}

fn is_leaf(name: &str) -> bool {
    ["leaves", "leaf", "twig", "shrub", "fern"].iter().any(|k| name.contains(k))
        && !name.contains("branches")
}

fn load(dir: &Path, only: &[&str]) -> Loaded {
    let bytes = std::fs::read(dir.join("m.gltf")).expect("m.gltf");
    let doc = gltf::Gltf::from_slice_without_validation(&bytes).expect("glTF");
    let buffers: Vec<Vec<u8>> = doc
        .buffers()
        .map(|b| match b.source() {
            gltf::buffer::Source::Uri(u) => std::fs::read(dir.join(u)).expect("tampon"),
            gltf::buffer::Source::Bin => Vec::new(),
        })
        .collect();
    let (mut textures, mut materials, mut files) = (Vec::new(), Vec::new(), Vec::new());
    for m in doc.materials() {
        let name = m.name().unwrap_or("").to_owned();
        let file = |t: Option<gltf::Texture>| {
            t.and_then(|t| match t.source().source() {
                gltf::image::Source::Uri { uri, .. } => Some(dir.join(uri)),
                _ => None,
            })
        };
        let color = file(m.pbr_metallic_roughness().base_color_texture().map(|t| t.texture()))
            .map(|p| Some(p.with_extension("png")).filter(|q| q.exists()).unwrap_or(p));
        let normal = file(m.normal_texture().map(|t| t.texture()));
        let tex = color.as_ref().map_or(Tex { w: 1, h: 1, px: vec![[90, 90, 60, 255]] }, |p| {
            let img = image::open(p).unwrap_or_else(|e| panic!("{p:?} : {e}")).into_rgba8();
            let (w, h) = (img.width() as usize, img.height() as usize);
            let mut px = img.into_raw().as_chunks::<4>().0.to_vec();
            // Transparence livrée à part.
            let side = p.to_string_lossy().replace("_diff_", "_alpha_");
            if let (true, Ok(a)) = (side != p.to_string_lossy(), image::open(&side)) {
                let a = a.resize_exact(w as u32, h as u32, image::imageops::Triangle).into_luma8();
                px.iter_mut().zip(a.into_raw()).for_each(|(p, a)| p[3] = a);
            }
            Tex { w, h, px }
        });
        let matter =
            file(m.pbr_metallic_roughness().metallic_roughness_texture().map(|t| t.texture()));
        textures.push(tex);
        materials.push(name);
        files.push([color, normal, matter]);
    }
    let mut subjects = Vec::new();
    for node in doc.nodes() {
        let Some(mesh) = node.mesh() else { continue };
        let name = node.name().unwrap_or("").trim_end_matches("_LOD0").to_owned();
        if !only.is_empty() && !only.contains(&name.as_str()) {
            continue;
        }
        let (_, q, s) = node.transform().decomposed();
        let turn = |v: V3| {
            let u = [q[0], q[1], q[2]];
            let t = mul(cross(u, v), 2.0);
            add(add(v, mul(t, q[3])), cross(u, t))
        };
        let mut parts = Vec::new();
        for prim in mesh.primitives() {
            let m = prim.material().index().unwrap_or(0);
            let r = prim.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let p: Vec<V3> = r
                .read_positions()
                .expect("positions")
                .map(|p| turn([p[0] * s[0], p[1] * s[1], p[2] * s[2]]))
                .collect();
            let n = r.read_normals().expect("normales").map(turn).collect();
            let uv =
                r.read_tex_coords(0).map_or(vec![[0.5; 2]; p.len()], |t| t.into_f32().collect());
            let idx = r.read_indices().expect("indices").into_u32().collect();
            parts.push((m, is_leaf(&materials[m]), Mesh { p, n, uv, c: Vec::new(), idx }));
        }
        // Pied du tronc à l'origine.
        let all = || parts.iter().flat_map(|p| &p.2.p);
        let top = all().map(|p| p[1]).fold(f32::MIN, f32::max);
        let foot: Vec<&V3> = all().filter(|p| p[1] < 0.05 * top).collect();
        let n = foot.len().max(1) as f32;
        let (cx, cz) = (
            foot.iter().map(|p| p[0]).sum::<f32>() / n,
            foot.iter().map(|p| p[2]).sum::<f32>() / n,
        );
        for (_, _, m) in &mut parts {
            m.p.iter_mut().for_each(|p| *p = [p[0] - cx, p[1], p[2] - cz]);
        }
        subjects.push(Source { name, parts, height: top });
    }
    Loaded { subjects, textures, materials, files }
}

/// Repère d'un rameau : `u` vers la pointe, `v` sa largeur, `n` son épaisseur.
#[derive(Clone)]
struct Clump {
    mid: V3,
    axes: [V3; 3],
    half: V3,
    tris: Vec<u32>,
    /// Surface de feuilles rapportée à celle de la carte.
    density: f32,
}

/// Regroupe les triangles en `count` rameaux (k-moyennes sur leurs centres).
fn clumps(tris: &[Tri], count: usize, axis: impl Fn(V3) -> V3 + Sync) -> Vec<Clump> {
    if tris.is_empty() || count == 0 {
        return Vec::new();
    }
    let mids: Vec<V3> = tris.par_iter().map(Tri::mid).collect();
    let step = (mids.len() / 50_000).max(1);
    let sample: Vec<V3> = mids.iter().step_by(step).copied().collect();
    let mut centers: Vec<V3> = (0..count)
        .map(|k| sample[(hash(k) * sample.len() as f32) as usize % sample.len()])
        .collect();
    let nearest = |centers: &[V3], p: V3| {
        let (mut best, mut at) = (f32::MAX, 0);
        for (i, c) in centers.iter().enumerate() {
            let d = sub(p, *c);
            let d = dot(d, d);
            if d < best {
                (best, at) = (d, i);
            }
        }
        at
    };
    for _ in 0..10 {
        let owner: Vec<usize> = sample.par_iter().map(|p| nearest(&centers, *p)).collect();
        let mut sum = vec![([0.0f32; 3], 0.0f32); count];
        for (p, o) in sample.iter().zip(owner) {
            sum[o].0 = add(sum[o].0, *p);
            sum[o].1 += 1.0;
        }
        for (c, (s, n)) in centers.iter_mut().zip(sum) {
            if n > 0.0 {
                *c = mul(s, 1.0 / n);
            }
        }
    }
    let owner: Vec<usize> = mids.par_iter().map(|p| nearest(&centers, *p)).collect();
    let mut groups = vec![Vec::new(); count];
    owner.into_iter().enumerate().for_each(|(i, o)| groups[o].push(i as u32));
    groups.retain(|g| g.len() > 2);
    groups
        .into_par_iter()
        .map(|g| {
            let step = (g.len() / 4000).max(1);
            let points: Vec<V3> =
                g.iter().step_by(step).flat_map(|i| tris[*i as usize].p).collect();
            let c = mul(points.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / points.len() as f32);
            let u = unit(axis(c));
            let a =
                unit(cross(u, if u[1].abs() > 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
            let b = cross(u, a);
            // Plus grande étendue dans le plan perpendiculaire à la pousse.
            let (mut aa, mut bb, mut ab) = (0.0, 0.0, 0.0);
            for p in &points {
                let d = sub(*p, c);
                let (x, y) = (dot(d, a), dot(d, b));
                (aa, bb, ab) = (aa + x * x, bb + y * y, ab + x * y);
            }
            let t = 0.5 * (2.0 * ab).atan2(aa - bb);
            let v = unit(add(mul(a, t.cos()), mul(b, t.sin())));
            let axes = [u, v, cross(u, v)];
            let mut mid = c;
            let half = axes.map(|e| {
                let mut s: Vec<f32> = points.iter().map(|p| dot(sub(*p, c), e)).collect();
                s.sort_by(f32::total_cmp);
                let (lo, hi) = (s[s.len() / 100], s[s.len() - 1 - s.len() / 100]);
                mid = add(mid, mul(e, 0.5 * (lo + hi)));
                (0.5 * (hi - lo)).max(0.01)
            });
            let area: f32 = g.iter().map(|i| tris[*i as usize].area()).sum();
            Clump { mid, axes, half, tris: g, density: area / (4.0 * half[0] * half[1]) }
        })
        .collect()
}

/// Planche de sortie, en RGBA flottant linéaire pour la couleur.
struct Atlas {
    side: usize,
    px: Vec<[f32; 4]>,
}

/// Vue orthographique : centre, axes droite/haut/vers l'œil et demi-tailles.
struct View {
    mid: V3,
    right: V3,
    up: V3,
    eye: V3,
    half: V2,
}

fn linear(v: u8) -> f32 {
    (v as f32 / 255.0).powf(2.2)
}

/// Dessine des triangles, suréchantillonnés, dans une image `w × h` à alpha adouci.
fn draw<'a>(
    view: &View,
    w: usize,
    h: usize,
    ss: usize,
    tris: impl Iterator<Item = &'a Tri>,
    textures: &[Tex],
) -> Vec<[f32; 4]> {
    let (sw, sh) = (w * ss, h * ss);
    let mut depth = vec![f32::MIN; sw * sh];
    let mut color = vec![[0u8; 4]; sw * sh];
    let mut tints = vec![[1.0f32; 3]; sw * sh];
    for t in tris {
        let q = t.p.map(|p| {
            let d = sub(p, view.mid);
            [
                (dot(d, view.right) / view.half[0] * 0.5 + 0.5) * sw as f32,
                (0.5 - dot(d, view.up) / view.half[1] * 0.5) * sh as f32,
                dot(d, view.eye),
            ]
        });
        let area =
            (q[1][0] - q[0][0]) * (q[2][1] - q[0][1]) - (q[1][1] - q[0][1]) * (q[2][0] - q[0][0]);
        if area.abs() < 1e-7 {
            continue;
        }
        let bound = |k: usize, n: usize| {
            let lo = q[0][k].min(q[1][k]).min(q[2][k]).floor().max(0.0) as usize;
            let hi = q[0][k].max(q[1][k]).max(q[2][k]).ceil().min(n as f32).max(0.0) as usize;
            lo..hi
        };
        for y in bound(1, sh) {
            for x in bound(0, sw) {
                let c = [x as f32 + 0.5, y as f32 + 0.5];
                let edge = |a: V3, b: V3| {
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / area
                };
                let b = [edge(q[1], q[2]), edge(q[2], q[0]), edge(q[0], q[1])];
                if b.iter().any(|v| *v < 0.0) {
                    continue;
                }
                let z = b[0] * q[0][2] + b[1] * q[1][2] + b[2] * q[2][2];
                let at = y * sw + x;
                if z <= depth[at] {
                    continue;
                }
                let uv = [0, 1].map(|k| b[0] * t.uv[0][k] + b[1] * t.uv[1][k] + b[2] * t.uv[2][k]);
                let s = textures[t.tex as usize].at(uv);
                if s[3] < 110 {
                    continue;
                }
                depth[at] = z;
                color[at] = s;
                tints[at] = t.tint;
            }
        }
    }
    // Les feuilles du fond du rameau reçoivent moins de lumière.
    let seen: Vec<f32> = depth.iter().copied().filter(|z| *z > f32::MIN).collect();
    let near = seen.iter().copied().fold(f32::MIN, f32::max);
    let far = seen.iter().copied().fold(f32::MAX, f32::min);
    let shape = relief(view, &depth, sw, sh);
    let mut out = vec![[0.0f32; 4]; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0f32; 4];
            for j in 0..ss {
                for i in 0..ss {
                    let at = (y * ss + j) * sw + x * ss + i;
                    if depth[at] > f32::MIN {
                        let k = 0.5 + 0.5 * (depth[at] - far) / (near - far).max(1e-4);
                        let k = k * shape[at];
                        for c in 0..3 {
                            sum[c] += linear(color[at][c]) * tints[at][c] * k;
                        }
                        sum[3] += 1.0;
                    }
                }
            }
            if sum[3] > 0.0 {
                let a = sum[3] / (ss * ss) as f32;
                out[y * w + x] = [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3], a];
            }
        }
    }
    keep_cover(&mut out);
    out
}

/// Creux sombres et masses claires, d'après la profondeur comparée à son voisinage. Sans eux un
/// arbre lointain, réduit à deux cartes, n'est qu'un aplat. Moyenne 1 sur la surface dessinée.
fn relief(view: &View, depth: &[f32], w: usize, h: usize) -> Vec<f32> {
    // Sommes cumulées de la profondeur et du nombre de points.
    let mut sums = vec![[0.0f64; 2]; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = [0.0f64; 2];
        for x in 0..w {
            let z = depth[y * w + x];
            if z > f32::MIN {
                row[0] += z as f64;
                row[1] += 1.0;
            }
            let above = sums[y * (w + 1) + x + 1];
            sums[(y + 1) * (w + 1) + x + 1] = [above[0] + row[0], above[1] + row[1]];
        }
    }
    let texel = 2.0 * view.half[1] / h as f32;
    // Rayon des masses en mètres, par rapport à la taille du sujet.
    let size = 0.05 * view.half[0].max(view.half[1]);
    let across = 2.0 * view.half[0] / w as f32;
    let (rx, ry) = ((size / across).max(2.0) as isize, (size / texel).max(2.0) as isize);
    let mean = |x: isize, y: isize| {
        let (x0, x1) = ((x - rx).clamp(0, w as isize), (x + rx + 1).clamp(0, w as isize));
        let (y0, y1) = ((y - ry).clamp(0, h as isize), (y + ry + 1).clamp(0, h as isize));
        let at = |x: isize, y: isize| sums[y as usize * (w + 1) + x as usize];
        let [a, b, c, d] = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
        let n = d[1] - b[1] - c[1] + a[1];
        (n > 0.0).then(|| ((d[0] - b[0] - c[0] + a[0]) / n) as f32)
    };
    let mut out = vec![1.0f32; w * h];
    let (mut total, mut count) = (0.0f64, 0.0f64);
    for y in 0..h {
        for x in 0..w {
            let z = depth[y * w + x];
            if z == f32::MIN {
                continue;
            }
            let (i, j) = (x as isize, y as isize);
            let near = mean(i, j).unwrap_or(z);
            let hollow = ((z - near) / size).clamp(-1.0, 1.0);
            // Une masse tournée vers le ciel est plus claire que son dessous.
            let above = mean(i, j - ry).unwrap_or(near);
            let below = mean(i, j + ry).unwrap_or(near);
            let sky = ((below - above) / (2.0 * size)).clamp(-1.0, 1.0);
            let k = (1.0 + 0.45 * hollow + 0.35 * sky).max(0.25);
            out[y * w + x] = k;
            total += k as f64;
            count += 1.0;
        }
    }
    let scale = (count / total.max(1e-9)) as f32;
    out.iter_mut().for_each(|k| *k *= scale);
    out
}

/// Aiguilles plus fines qu'un texel : relève l'alpha pour que la découpe à 0,5 couvre autant
/// de surface que le modèle.
fn keep_cover(px: &mut [[f32; 4]]) {
    let target = px.iter().map(|p| p[3]).sum::<f32>();
    let (mut lo, mut hi) = (1.0f32, 8.0f32);
    for _ in 0..14 {
        let k = 0.5 * (lo + hi);
        let cover = px.iter().filter(|p| p[3] * k >= 0.5).count() as f32;
        if cover < target { lo = k } else { hi = k }
    }
    px.iter_mut().for_each(|p| p[3] = (p[3] * lo).min(1.0));
}

impl Atlas {
    fn put(&mut self, [x0, y0]: [usize; 2], w: usize, tile: &[[f32; 4]]) {
        for (y, row) in tile.chunks(w).enumerate() {
            let at = (y0 + y) * self.side + x0;
            self.px[at..at + w].copy_from_slice(row);
        }
    }

    /// Étale la couleur sous les vides (pyramide) : ni liseré sombre, ni bruit à comprimer.
    fn finish(self) -> image::RgbaImage {
        let mut levels = vec![(self.side, self.px.clone())];
        while levels.last().is_some_and(|l| l.0 > 1) {
            let (n, src) = levels.last().expect("niveau");
            let m = n / 2;
            let next = (0..m * m)
                .map(|i| {
                    let (x, y) = (i % m * 2, i / m * 2);
                    let mut s = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let p = src[(y + dy) * n + x + dx];
                        (0..3).for_each(|k| s[k] += p[k] * p[3]);
                        s[3] += p[3];
                    }
                    let k = 1.0 / s[3].max(1e-9);
                    [s[0] * k, s[1] * k, s[2] * k, (s[3]).min(1.0)]
                })
                .collect();
            levels.push((m, next));
        }
        for l in (0..levels.len() - 1).rev() {
            let (a, b) = levels.split_at_mut(l + 1);
            let (n, dst) = &mut a[l];
            let (m, src) = &b[0];
            for (i, p) in dst.iter_mut().enumerate() {
                let q = src[(i / *n / 2) * m + i % *n / 2];
                let k = p[3].min(1.0);
                (0..3).for_each(|c| p[c] = p[c] * k + q[c] * (1.0 - k));
                if l > 0 {
                    p[3] = 1.0;
                }
            }
        }
        let side = self.side as u32;
        let raw = levels[0]
            .1
            .iter()
            .zip(&self.px)
            .flat_map(|(p, a)| {
                let c = |k: usize| (p[k].clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
                [c(0), c(1), c(2), (a[3] * 255.0).round() as u8]
            })
            .collect();
        image::RgbaImage::from_raw(side, side, raw).expect("planche")
    }
}

/// Profil du houppier : rayon par tranche de hauteur, pour l'ombre intérieure et les normales.
struct Crown {
    base: f32,
    top: f32,
    mid: V3,
    radius: Vec<f32>,
}

impl Crown {
    fn new(tris: &[Tri]) -> Self {
        let step = (tris.len() / 60_000).max(1);
        let pts: Vec<V3> = tris.iter().step_by(step).map(Tri::mid).collect();
        let base = pts.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let top = pts.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        let n = pts.len().max(1) as f32;
        let mid = mul(pts.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / n);
        let mut bins = vec![Vec::new(); 12];
        for p in &pts {
            let k = ((p[1] - base) / (top - base).max(1e-3) * 11.99) as usize;
            bins[k].push((p[0] - mid[0]).hypot(p[2] - mid[2]));
        }
        let radius = bins
            .into_iter()
            .map(|mut b| {
                b.sort_by(f32::total_cmp);
                b.get(b.len() * 9 / 10).copied().unwrap_or(0.1).max(0.05)
            })
            .collect();
        Self { base, top, mid, radius }
    }

    /// Lumière reçue, de 0,5 au cœur à 1 en surface.
    fn light(&self, p: V3) -> f32 {
        let t = ((p[1] - self.base) / (self.top - self.base).max(1e-3)).clamp(0.0, 1.0);
        let r = (p[0] - self.mid[0]).hypot(p[2] - self.mid[2]) / self.radius[(t * 11.99) as usize];
        let edge = r.max((t - 0.45) / 0.55).clamp(0.0, 1.0);
        (0.5 + 0.5 * edge.powf(1.3)) * (0.82 + 0.18 * t)
    }

    /// Normale arrondie : le houppier s'éclaire comme un volume, pas carte par carte.
    fn normal(&self, p: V3, face: V3) -> V3 {
        let low = [self.mid[0], self.base + 0.25 * (self.top - self.base), self.mid[2]];
        let out = unit(sub(p, low));
        let face = if dot(face, out) < 0.0 { mul(face, -1.0) } else { face };
        unit(add(add(mul(out, 0.8), mul(face, 0.25)), [0.0, 0.25, 0.0]))
    }
}

/// Deux cartes croisées par rameau, prises dans la case de densité la plus proche.
fn cards(list: &[Clump], tiles: &[(V2, [f32; 4])], crown: &Crown, grow: f32) -> Mesh {
    let mut order: Vec<usize> = (0..list.len()).collect();
    order.sort_by(|a, b| list[*a].density.total_cmp(&list[*b].density));
    let mut rank = vec![0; list.len()];
    order.iter().enumerate().for_each(|(r, i)| rank[*i] = r);
    let mut mesh = Mesh::default();
    for (i, c) in list.iter().enumerate() {
        let at = rank[i] as f32 / list.len() as f32 * tiles.len() as f32 + hash(i) * 1.6 - 0.8;
        let (own, [u0, v0, u1, v1]) = tiles[(at.max(0.0) as usize).min(tiles.len() - 1)];
        let flip = hash(i + 7919) < 0.5;
        let (u0, u1) = if flip { (u1, u0) } else { (u0, u1) };
        // Même surface que le rameau, aux proportions du dessin : aucune feuille étirée.
        let size = grow * (c.half[0] * c.half[1] / (own[0] * own[1])).sqrt();
        let up = mul(c.axes[0], own[1] * size);
        // La carte de travers n'est pas plus large que le rameau n'est épais.
        let thin = (c.half[2].max(0.4 * c.half[1]) * grow / (own[0] * size)).min(1.0);
        for (side, normal, part) in [(c.axes[1], c.axes[2], 1.0), (c.axes[2], c.axes[1], thin)] {
            let s = mul(side, own[0] * size * part);
            let (a, b) = (0.5 * (u0 + u1), 0.5 * (u1 - u0) * part);
            let (u0, u1) = (a - b, a + b);
            let p = [
                sub(sub(c.mid, s), up),
                sub(add(c.mid, s), up),
                add(add(c.mid, s), up),
                add(sub(c.mid, s), up),
            ];
            let uv = [[u0, v1], [u1, v1], [u1, v0], [u0, v0]];
            mesh.quad(p, uv, p.map(|p| crown.normal(p, normal)), p.map(|p| crown.light(p)));
        }
    }
    mesh
}

struct Prim {
    material: usize,
    mesh: Mesh,
}

fn bake(recipe: &Recipe, sources: &Path, out: &Path) {
    let begin = std::time::Instant::now();
    let mut src = load(&sources.join(recipe.source), recipe.nodes);
    src.subjects.sort_by(|a, b| a.name.cmp(&b.name));
    if !recipe.stone.is_empty() {
        return bake_stone(recipe, &mut src, out);
    }
    src.subjects.truncate(4);
    // Feuilles seules : les troncs dessinés sur les silhouettes gardent leur couleur.
    for (tex, name) in src.textures.iter_mut().zip(&src.materials) {
        if is_leaf(name) {
            for p in &mut tex.px {
                for k in 0..3 {
                    let v = (linear(p[k]) * recipe.tint[k] * GAIN).min(1.0);
                    p[k] = (v.powf(1.0 / 2.2) * 255.0).round() as u8;
                }
            }
        }
    }
    let side = recipe.atlas as usize;
    let mut atlas = Atlas { side, px: vec![[0.0; 4]; side * side] };
    let q = side / 4;
    // Case en texels et ses UV, rentrées d'un demi-texel.
    let rect = |x: usize, y: usize, w: usize, h: usize| {
        let e = |v: usize, d: f32| (v as f32 + d) / side as f32;
        [e(x, 0.5), e(y, 0.5), e(x + w, -0.5), e(y + h, -0.5)]
    };

    struct Ready {
        name: String,
        height: f32,
        wood: Vec<(usize, Mesh)>,
        leaves: Vec<Tri>,
        whole: Vec<Tri>,
        crown: Crown,
        groups: [Vec<Clump>; 2],
        native: Option<Vec<Prim>>,
    }
    let flat = recipe.flat;
    let ready: Vec<Ready> = src
        .subjects
        .drain(..)
        .map(|s| {
            let (mut wood, mut leaves, mut whole) = (Vec::new(), Vec::new(), Vec::new());
            let mut native = recipe.native.map(|_| Vec::new());
            for (m, leaf, mesh) in s.parts {
                whole.extend(mesh.tris(m as u16));
                if let (Some(list), Some(target)) = (&mut native, recipe.native) {
                    list.push(Prim { material: m, mesh: mesh.simplify(target) });
                }
                if leaf {
                    leaves.extend(mesh.tris(m as u16));
                    continue;
                }
                // Charpente : les grands morceaux ; les brindilles vont sur les cartes.
                let mut kept = Vec::new();
                for (k, (long, idx)) in mesh.pieces().into_iter().enumerate() {
                    if k < 70 && long > 0.11 * s.height {
                        kept.extend(idx);
                    } else if !src.materials[m].contains("dead") {
                        leaves.extend(mesh.compact(&idx).tris(m as u16));
                    }
                }
                if !kept.is_empty() {
                    wood.push((m, mesh.compact(&kept)));
                }
            }
            let crown = Crown::new(&leaves);
            let mid = crown.mid;
            let axis = |p: V3| {
                let d = [p[0] - mid[0], 0.0, p[2] - mid[2]];
                let l = d[0].hypot(d[2]);
                let rise = if flat { 0.15 } else { 0.7 } * l.max(0.05 * s.height);
                let rise = rise + 0.8 * (p[1] - mid[1]).max(0.0) * if flat { 0.1 } else { 1.0 };
                add(d, [0.0, rise, 0.0])
            };
            let groups = recipe.cards.map(|n| clumps(&leaves, n, axis));
            Ready { name: s.name, height: s.height, wood, leaves, whole, crown, groups, native }
        })
        .collect();

    // Rameaux types, étagés du plus clairsemé au plus fourni, pour chacun des deux niveaux.
    let tiles: Vec<Vec<(V2, [f32; 4])>> = (0..2)
        .map(|level| {
            let mut pool: Vec<(usize, &Clump)> = ready
                .iter()
                .enumerate()
                .flat_map(|(s, r)| r.groups[level].iter().map(move |c| (s, c)))
                .collect();
            if pool.is_empty() {
                return Vec::new();
            }
            pool.sort_by(|a, b| a.1.density.total_cmp(&b.1.density));
            let (n, size) = if level == 0 { (8, q) } else { (16, q / 2) };
            let picks: Vec<_> = (0..n)
                .map(|k| {
                    let at = (0.12 + 0.86 * (k as f32 + 0.5) / n as f32) * pool.len() as f32;
                    pool[at as usize % pool.len()]
                })
                .collect();
            let drawn: Vec<_> = picks
                .par_iter()
                .map(|(s, c)| {
                    let half = [c.half[1], c.half[0]];
                    let [up, right, eye] = c.axes;
                    let view = View { mid: c.mid, right, up, eye, half };
                    // Contour effrangé : le découpage en rameaux laisse sinon des bords droits.
                    let image = |share: f32| {
                        let tris = c.tris.iter().filter_map(|i| {
                            let t = &ready[*s].leaves[*i as usize];
                            let d = sub(t.mid(), c.mid);
                            let r = (dot(d, right) / half[0]).hypot(dot(d, up) / half[1]);
                            let sprig = *i as usize / 24;
                            let kept = r < 0.8 + 0.3 * hash(sprig) && hash(sprig + 7919) < share;
                            kept.then_some(t)
                        });
                        draw(&view, size, size, 3, tris, &src.textures)
                    };
                    // Un rameau trop fourni devient un disque plein : on l'éclaircit pour que
                    // le ciel et les rameaux du fond se voient au travers.
                    let mut share = 1.0;
                    let mut tile = image(share);
                    while share > 0.05
                        && tile.iter().map(|p| p[3]).sum::<f32>() > FULLEST * tile.len() as f32
                    {
                        share *= 0.75;
                        tile = image(share);
                    }
                    tile
                })
                .collect();
            let per = side / size;
            let top = if level == 0 { 0 } else { 2 * q };
            drawn
                .iter()
                .enumerate()
                .map(|(k, tile)| {
                    let at = [k % per * size, top + k / per * size];
                    atlas.put(at, size, tile);
                    ([picks[k].1.half[1], picks[k].1.half[0]], rect(at[0], at[1], size, size))
                })
                .collect()
        })
        .collect();

    // Matières du fichier : bois et feuillage d'origine, puis la planche.
    let sheet = src.materials.len();
    let mut nodes: Vec<(String, Vec<Prim>)> = Vec::new();
    for (k, r) in ready.iter().enumerate() {
        let shade = |mut m: Mesh| {
            m.c =
                m.p.iter()
                    .map(|p| [if p[1] < r.crown.base { 0.95 } else { r.crown.light(*p) }; 3])
                    .collect();
            m
        };
        let total: f32 =
            r.wood.iter().map(|w| w.1.tris(0).map(|t| t.area()).sum::<f32>().sqrt()).sum();
        for level in 0..2 {
            if level == 1 && r.native.is_some() {
                continue;
            }
            let mut prims: Vec<Prim> = Vec::new();
            if level == 0
                && let Some(native) = &r.native
            {
                prims.extend(native.iter().map(|p| {
                    let mut m = shade(p.mesh.clone());
                    // Une petite plante s'éclaire par le dessus.
                    m.n = m.p.iter().zip(&m.n).map(|(p, n)| r.crown.normal(*p, *n)).collect();
                    Prim { material: p.material, mesh: m }
                }));
            } else {
                for (m, wood) in &r.wood {
                    let share = wood.tris(0).map(|t| t.area()).sum::<f32>().sqrt() / total;
                    let target = (recipe.wood[level] as f32 * share) as usize;
                    let mesh = shade(wood.simplify(target.max(24)));
                    if mesh.idx.len() >= 36 {
                        prims.push(Prim { material: *m, mesh });
                    }
                }
                let grow = if level == 0 { 1.18 } else { 1.14 };
                let mesh = cards(&r.groups[level], &tiles[level], &r.crown, grow);
                prims.push(Prim { material: sheet, mesh });
            }
            nodes.push((format!("{}_LOD{level}", r.name), prims));
        }
        // Lointain : deux silhouettes à angle droit.
        let reach = |e: V3| {
            let s: Vec<f32> = r.whole.iter().step_by(7).map(|t| dot(t.p[0], e)).collect();
            (s.iter().copied().fold(f32::MAX, f32::min), s.iter().copied().fold(f32::MIN, f32::max))
        };
        let mut mesh = Mesh::default();
        for (j, right) in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]].into_iter().enumerate() {
            let (lo, hi) = reach(right);
            let (w, h) = (q / 2, q);
            let mid = add(mul(right, 0.5 * (lo + hi)), [0.0, 0.5 * r.height, 0.0]);
            let up = [0.0, 1.0, 0.0];
            let eye = cross(right, up);
            let half = [0.5 * (hi - lo), 0.5 * r.height];
            let at = [(2 * k + j) * w, 3 * q];
            let view = View { mid, right, up, eye, half };
            atlas.put(at, w, &draw(&view, w, h, 4, r.whole.iter(), &src.textures));
            let [u0, v0, u1, v1] = rect(at[0], at[1], w, h);
            let (s, t) = (mul(right, half[0]), mul(up, half[1]));
            let p = [
                sub(sub(mid, s), t),
                sub(add(mid, s), t),
                add(add(mid, s), t),
                add(sub(mid, s), t),
            ];
            // Normales vers l'extérieur et le ciel : mêmes tons que les niveaux proches.
            let n = p.map(|p| r.crown.normal(p, [0.0, 1.0, 0.0]));
            mesh.quad(p, [[u0, v1], [u1, v1], [u1, v0], [u0, v0]], n, [0.8, 0.8, 1.0, 1.0]);
        }
        let last = if r.native.is_some() { 1 } else { 2 };
        nodes.push((format!("{}_LOD{last}", r.name), vec![Prim { material: sheet, mesh }]));
    }

    let sheet_img = atlas.finish();
    preview(
        recipe,
        &ready.iter().map(|r| (r.height, &r.whole)).collect::<Vec<_>>(),
        &nodes,
        &sheet_img,
        &src,
        out,
    );
    let path = out.join(format!("{}.glb", recipe.out));
    std::fs::create_dir_all(path.parent().expect("dossier")).expect("dossier");
    let size = write(&path, recipe, &nodes, &src, &sheet_img);
    println!("{} : {} Ko, {:.0} s", recipe.out, size / 1024, begin.elapsed().as_secs_f32());
    for (name, prims) in &nodes {
        let n: usize = prims.iter().map(|p| p.mesh.idx.len() / 3).sum();
        println!("  {name:<32} {n:>6} triangles, {} matières", prims.len());
    }
}

/// Source et trois niveaux côte à côte, pour contrôler la conversion d'un coup d'œil.
fn preview(
    recipe: &Recipe,
    whole: &[(f32, &Vec<Tri>)],
    nodes: &[(String, Vec<Prim>)],
    sheet: &image::RgbaImage,
    src: &Loaded,
    out: &Path,
) {
    let mut textures: Vec<Tex> =
        src.textures.iter().map(|t| Tex { w: t.w, h: t.h, px: t.px.clone() }).collect();
    let side = sheet.width() as usize;
    textures.push(Tex { w: side, h: side, px: sheet.as_raw().as_chunks::<4>().0.to_vec() });
    const S: usize = 480;
    let (cols, rows) = (1 + nodes.len() / whole.len(), whole.len());
    let mut img = image::RgbImage::from_pixel(
        (cols * S) as u32,
        (rows * S) as u32,
        image::Rgb([170, 190, 210]),
    );
    for (row, (height, tris)) in whole.iter().enumerate() {
        let half = 0.55
            * height.max(
                tris.iter()
                    .step_by(11)
                    .map(|t| 2.0 * t.p[0][0].abs().max(t.p[0][2].abs()))
                    .fold(0.0, f32::max),
            );
        let a = 0.6f32;
        let view = View {
            mid: [0.0, 0.5 * height, 0.0],
            right: [a.cos(), 0.0, -a.sin()],
            up: [0.0, 1.0, 0.0],
            eye: [a.sin(), 0.0, a.cos()],
            half: [half; 2],
        };
        for col in 0..cols {
            let made: Vec<Tri>;
            let list = if col == 0 {
                *tris
            } else {
                let prims = &nodes[row * (cols - 1) + col - 1].1;
                made = prims.iter().flat_map(|p| p.mesh.tris(p.material as u16)).collect();
                &made
            };
            let px = draw(&view, S, S, 2, list.iter(), &textures);
            for (i, p) in px.iter().enumerate() {
                if p[3] >= 0.5 {
                    let c =
                        [0, 1, 2].map(|k| ((p[k] * 1.6).min(1.0).powf(1.0 / 2.2) * 255.0) as u8);
                    let (x, y) = (col * S + i % S, row * S + i / S);
                    img.put_pixel(x as u32, y as u32, image::Rgb(c));
                }
            }
        }
    }
    let name = recipe.out.replace('/', "_");
    let dir = out.join("../preview");
    std::fs::create_dir_all(&dir).expect("aperçu");
    img.save(dir.join(format!("{name}.png"))).expect("aperçu");
    sheet.save(dir.join(format!("{name}_sheet.png"))).expect("aperçu");
}

fn jpeg(path: &Path, size: u32, linear: bool) -> Vec<u8> {
    let img = image::open(path).expect("texture").into_rgb8();
    let img = image::imageops::resize(&img, size, size, image::imageops::Triangle);
    let mut out = Vec::new();
    let quality = if linear { 88 } else { 86 };
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&img)
        .expect("jpeg");
    out
}

/// Couleur d'une roche, ramenée à une clarté et une teinte communes : deux blocs voisins doivent
/// sembler sortis du même talus. Le contraste et une part des nuances du scan restent.
fn weathered(source: &Tex, side: u32, tint: V3) -> Vec<u8> {
    const LIGHT: f32 = 0.155;
    const HUE: f32 = 0.55;
    let grey = |c: V3| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let n = source.px.len() as f32;
    let mean = source
        .px
        .iter()
        .fold([0.0; 3], |a, p| add(a, mul([linear(p[0]), linear(p[1]), linear(p[2])], 1.0 / n)));
    let raw = source
        .px
        .iter()
        .flat_map(|p| {
            let c = [linear(p[0]), linear(p[1]), linear(p[2])];
            let l = grey(c).max(1e-4);
            [0, 1, 2].map(|k| {
                let own = (c[k] / l) / (mean[k] / grey(mean)).max(1e-3);
                // Creux moins noirs que sur le scan : l'éclairage du jeu les assombrit déjà.
                let light = LIGHT * (l / grey(mean)).powf(0.85);
                let v = light * tint[k] * (1.0 + (own - 1.0) * HUE);
                (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8
            })
        })
        .collect();
    let img = image::RgbImage::from_raw(source.w as u32, source.h as u32, raw).expect("image");
    let img = image::imageops::resize(&img, side, side, image::imageops::Triangle);
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&img)
        .expect("jpeg");
    out
}

/// Pose un bloc : base à zéro, grand axe selon X, face la plus raide et la plus large vers +Z,
/// rayon horizontal d'un mètre. Le pied, pris dans la terre, est plus sombre.
fn settle(mesh: &mut Mesh) {
    let tris: Vec<Tri> = mesh.tris(0).collect();
    let total: f32 = tris.iter().map(Tri::area).sum();
    let mid = mul(tris.iter().fold([0.0; 3], |a, t| add(a, mul(t.mid(), t.area()))), 1.0 / total);
    // Axe principal de la répartition horizontale.
    let (mut xx, mut zz, mut xz) = (0.0, 0.0, 0.0);
    for t in &tris {
        let d = sub(t.mid(), mid);
        xx += t.area() * d[0] * d[0];
        zz += t.area() * d[2] * d[2];
        xz += t.area() * d[0] * d[2];
    }
    let mut turn = 0.5 * (2.0 * xz).atan2(xx - zz);
    let front = |turn: f32| -> f32 {
        let out = [-turn.sin(), 0.0, turn.cos()];
        let face = |t: &Tri| {
            let n = cross(sub(t.p[1], t.p[0]), sub(t.p[2], t.p[0]));
            0.5 * dot(n, out).max(0.0) * dot(unit(n), out).max(0.0).powi(3)
        };
        tris.iter().map(face).sum()
    };
    if front(turn + std::f32::consts::PI) > front(turn) {
        turn += std::f32::consts::PI;
    }
    let (s, c) = turn.sin_cos();
    let spin = |p: V3| [c * p[0] + s * p[2], p[1], -s * p[0] + c * p[2]];
    mesh.p.iter_mut().for_each(|p| *p = spin(*p));
    mesh.n.iter_mut().for_each(|n| *n = spin(*n));
    let edge = |k: usize, f: fn(f32, f32) -> f32, z: f32| mesh.p.iter().map(|p| p[k]).fold(z, f);
    let at = |k: usize| 0.5 * (edge(k, f32::min, f32::MAX) + edge(k, f32::max, f32::MIN));
    let base = [at(0), edge(1, f32::min, f32::MAX), at(2)];
    let radius = mesh.p.iter().map(|p| (p[0] - base[0]).hypot(p[2] - base[2])).fold(0.0, f32::max);
    mesh.p.iter_mut().for_each(|p| *p = mul(sub(*p, base), 1.0 / radius));
    let top = mesh.p.iter().map(|p| p[1]).fold(0.0, f32::max);
    mesh.c = (mesh.p.iter())
        .map(|p| {
            let t = (p[1] / (0.45 * top)).clamp(0.0, 1.0);
            let t = t * t * (3.0 - 2.0 * t);
            [0.66, 0.57, 0.47].map(|soil| soil + (1.0 - soil) * t)
        })
        .collect();
}

fn bake_stone(recipe: &Recipe, src: &mut Loaded, out: &Path) {
    let mut nodes = Vec::new();
    for s in &mut src.subjects {
        for (_, _, mesh) in &mut s.parts {
            settle(mesh);
        }
        for (level, target) in recipe.stone.iter().enumerate() {
            let prims = s
                .parts
                .iter()
                .map(|(m, _, mesh)| Prim { material: *m, mesh: mesh.reduce(*target) })
                .collect();
            nodes.push((format!("{}_LOD{level}", s.name), prims));
        }
    }
    let path = out.join(format!("{}.glb", recipe.out));
    std::fs::create_dir_all(path.parent().expect("dossier")).expect("dossier");
    let size = write(&path, recipe, &nodes, src, &image::RgbaImage::new(1, 1));
    println!("{} : {} Ko", recipe.out, size / 1024);
    for (name, prims) in &nodes {
        let n: usize = prims.iter().map(|p| p.mesh.idx.len() / 3).sum();
        let top = prims.iter().flat_map(|p| &p.mesh.p).map(|p| p[1]).fold(0.0, f32::max);
        println!("  {name:<32} {n:>6} triangles, hauteur {top:.2}");
    }
}

fn write(
    path: &Path,
    recipe: &Recipe,
    nodes: &[(String, Vec<Prim>)],
    src: &Loaded,
    sheet: &image::RgbaImage,
) -> usize {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors): (Vec<Value>, Vec<Value>) = (Vec::new(), Vec::new());
    let mut blob = |bin: &mut Vec<u8>, bytes: &[u8]| {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(json!({"buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len()}));
        bin.extend_from_slice(bytes);
        views.len() - 1
    };
    let used: Vec<usize> = (0..=src.materials.len())
        .filter(|m| nodes.iter().flat_map(|n| &n.1).any(|p| p.material == *m))
        .collect();
    let (mut images, mut materials) = (Vec::new(), Vec::new());
    let stem = recipe.out.rsplit('/').next().unwrap_or(recipe.out);
    for &m in &used {
        let mut texture = |bin: &mut Vec<u8>, bytes: &[u8], mime: &str| {
            let view = blob(bin, bytes);
            images.push(json!({"bufferView": view, "mimeType": mime}));
            json!({"index": images.len() - 1})
        };
        let png = |img: &image::RgbaImage| {
            let mut out = std::io::Cursor::new(Vec::new());
            let best = image::codecs::png::CompressionType::Best;
            let filter = image::codecs::png::FilterType::Adaptive;
            let enc = image::codecs::png::PngEncoder::new_with_quality(&mut out, best, filter);
            img.write_with_encoder(enc).expect("png");
            out.into_inner()
        };
        if m == src.materials.len() {
            let t = texture(&mut bin, &png(sheet), "image/png");
            materials.push(json!({"name": format!("{stem}_leaves"), "alphaMode": "MASK",
                "alphaCutoff": 0.5, "doubleSided": true, "pbrMetallicRoughness":
                {"baseColorTexture": t, "metallicFactor": 0.0, "roughnessFactor": 0.75}}));
            continue;
        }
        let name = &src.materials[m];
        if is_leaf(name) {
            let t = &src.textures[m];
            // Même étalement que la planche, hors des feuilles.
            let px = t.px.iter().map(|p| {
                let c = [0, 1, 2].map(|k| linear(p[k]));
                [c[0], c[1], c[2], p[3] as f32 / 255.0]
            });
            let img = Atlas { side: t.w, px: px.collect() }.finish();
            let t = texture(&mut bin, &png(&img), "image/png");
            materials.push(json!({"name": format!("{stem}_fronds_leaves"), "alphaMode": "MASK",
                "alphaCutoff": 0.5, "doubleSided": true, "pbrMetallicRoughness":
                {"baseColorTexture": t, "metallicFactor": 0.0, "roughnessFactor": 0.75}}));
            continue;
        }
        let [color, normal, matter] = &src.files[m];
        let rock = !recipe.stone.is_empty();
        let side = if rock { recipe.atlas } else { 512 };
        let mut mat = json!({"name": name, "pbrMetallicRoughness":
            {"metallicFactor": 0.0, "roughnessFactor": 0.92}});
        if let Some(p) = color {
            let bytes = if rock {
                weathered(&src.textures[m], side, recipe.tint)
            } else {
                jpeg(p, side, false)
            };
            mat["pbrMetallicRoughness"]["baseColorTexture"] =
                texture(&mut bin, &bytes, "image/jpeg");
        }
        if let Some(p) = normal.as_ref().filter(|p| p.exists()) {
            mat["normalTexture"] = texture(&mut bin, &jpeg(p, side, true), "image/jpeg");
        }
        if let Some(p) = matter.as_ref().filter(|p| rock && side > 256 && p.exists()) {
            let t = texture(&mut bin, &jpeg(p, side / 2, true), "image/jpeg");
            mat["pbrMetallicRoughness"]["roughnessFactor"] = json!(1.0);
            mat["pbrMetallicRoughness"]["metallicRoughnessTexture"] = t.clone();
            mat["occlusionTexture"] = t;
        }
        materials.push(mat);
    }
    let textures: Vec<Value> =
        (0..images.len()).map(|i| json!({"source": i, "sampler": 0})).collect();
    let (mut meshes, mut list) = (Vec::new(), Vec::new());
    for (name, prims) in nodes {
        let mut out = Vec::new();
        for p in prims {
            let mut attribute = |bin: &mut Vec<u8>, data: &[f32], n: usize, kind: &str| {
                let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
                let view = blob(bin, &bytes);
                let mut a = json!({"bufferView": view, "componentType": 5126,
                    "count": data.len() / n, "type": kind});
                if kind == "VEC3" {
                    let edge = |f: fn(f32, f32) -> f32, z: f32| -> Vec<f32> {
                        (0..3).map(|k| data.iter().skip(k).step_by(3).copied().fold(z, f)).collect()
                    };
                    a["min"] = json!(edge(f32::min, f32::MAX));
                    a["max"] = json!(edge(f32::max, f32::MIN));
                }
                accessors.push(a);
                accessors.len() - 1
            };
            let m = &p.mesh;
            let position = attribute(&mut bin, m.p.as_flattened(), 3, "VEC3");
            let normal = attribute(&mut bin, m.n.as_flattened(), 3, "VEC3");
            let uv = attribute(&mut bin, m.uv.as_flattened(), 2, "VEC2");
            let color: Vec<[f32; 4]> = m.c.iter().map(|c| [c[0], c[1], c[2], 1.0]).collect();
            let color = attribute(&mut bin, color.as_flattened(), 4, "VEC4");
            let bytes: Vec<u8> = m.idx.iter().flat_map(|v| v.to_le_bytes()).collect();
            let view = blob(&mut bin, &bytes);
            accessors.push(json!({"bufferView": view, "componentType": 5125,
                "count": m.idx.len(), "type": "SCALAR"}));
            let slot = used.iter().position(|u| *u == p.material);
            out.push(json!({"attributes": {"POSITION": position, "NORMAL": normal,
                "TEXCOORD_0": uv, "COLOR_0": color}, "indices": accessors.len() - 1,
                "material": slot}));
        }
        list.push(json!({"name": name, "mesh": meshes.len()}));
        meshes.push(json!({"name": name, "primitives": out}));
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let roots: Vec<usize> = (0..list.len()).collect();
    let doc = json!({
        "asset": {"version": "2.0", "generator": "bake_vegetation",
            "copyright": format!("CC0, Poly Haven: {}", recipe.source)},
        "scene": 0, "scenes": [{"nodes": roots}], "nodes": list, "meshes": meshes,
        "materials": materials, "textures": textures, "images": images,
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "accessors": accessors, "bufferViews": views, "buffers": [{"byteLength": bin.len()}],
    });
    let mut text = doc.to_string().into_bytes();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend(b"glTF");
    for v in [2, total as u32, text.len() as u32] {
        glb.extend(v.to_le_bytes());
    }
    glb.extend(b"JSON");
    glb.extend(text);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(b"BIN\0");
    glb.extend(bin);
    std::fs::write(path, &glb).expect("écriture");
    glb.len()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [sources, out, only @ ..] = args.as_slice() else {
        eprintln!("usage : bake_vegetation <sources> <sortie> [espèce…]");
        std::process::exit(2);
    };
    for r in recipes() {
        if only.is_empty() || only.iter().any(|o| r.out.ends_with(o.as_str())) {
            bake(&r, Path::new(sources), Path::new(out));
        }
    }
}
