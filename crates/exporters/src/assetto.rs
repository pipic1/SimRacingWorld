//! Dossier de circuit Assetto Corsa prêt pour ksEditor, qui convertit le FBX en KN5.

use crate::{
    ExportError, ExportOptions, ExportReport,
    common::{self, io, unit},
    fbx, overview,
};
use rayon::prelude::*;
use serde_json::json;
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};
use track_core::{Centerline, SurfaceType, TrackProject, TrackSample, TrackStats};
use world_gen::{
    CHUNK_SIZE, Collider, ColliderShape, Instance, MaterialId, MeshData, PhysicsClass, World,
};

/// Limite du format KN5 (indices 16 bits).
pub const MAX_VERTICES: usize = 65_535;
/// Découpe effective : ksEditor soude les sommets par recherche linéaire, un maillage
/// proche de la limite est donc très long à importer.
const SPLIT_VERTICES: usize = 30_000;
/// Portée des obstacles générés autour des troncs et rochers, depuis l'axe de la route.
const COLLIDER_RANGE: f32 = 40.0;

/// Crée ou met à jour `<dir>/<slug>/` ; le FBX produit doit ensuite passer par ksEditor.
///
/// Les fichiers étrangers à l'export (KN5, ligne IA…) sont conservés. Un `.fbx.ini`
/// retouché dans ksEditor est copié en `.bak` avant d'être remplacé.
pub fn export(
    project: &TrackProject,
    world: &World,
    opts: &ExportOptions,
    dir: &Path,
) -> Result<ExportReport, ExportError> {
    common::check_options(opts)?;
    let slug = slug(&project.name);
    let target = dir.join(&slug);
    let staging = dir.join(format!(".{slug}.tmp-{}", std::process::id()));
    fs::create_dir_all(&staging).map_err(io(&staging))?;
    let result = build(project, world, opts, &slug, &staging)
        .and_then(|(files, report)| install(&staging, &target, files, report));
    let _ = fs::remove_dir_all(&staging);
    result
}

fn build(
    project: &TrackProject,
    world: &World,
    opts: &ExportOptions,
    slug: &str,
    out: &Path,
) -> Result<(Vec<PathBuf>, ExportReport), ExportError> {
    let mut files = Vec::new();
    let mut write = |rel: String, bytes: &[u8]| {
        let path = out.join(&rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        fs::write(&path, bytes).map_err(io(&path))?;
        files.push(PathBuf::from(rel));
        Ok::<_, ExportError>(())
    };

    let (objects, mut report) = collect_objects(world, opts)?;
    let mut materials: Vec<Material> = objects.iter().map(|o| o.material).collect();
    materials.sort();
    materials.dedup();

    let fbx_name = format!("{slug}.fbx");
    let ini = persistence(&fbx_name, &materials, &objects);
    let scene = fbx::Scene {
        materials: materials
            .iter()
            .map(|m| fbx::Material {
                name: m.slug().into(),
                diffuse: format!("texture/{}.png", m.slug()),
                normal: format!("texture/{}_nm.png", m.slug()),
            })
            .collect(),
        meshes: objects
            .into_iter()
            .map(|o| fbx::MeshObject {
                material: materials.binary_search(&o.material).expect("matériau recensé"),
                name: o.name,
                translation: o.origin,
                mesh: o.mesh,
            })
            .collect(),
        empties: empties(world),
    };
    write(fbx_name.clone(), &scene.encode()?)?;
    drop(scene);
    write(format!("{fbx_name}.ini"), ini.as_bytes())?;

    let sets: Vec<_> = materials
        .par_iter()
        .map(|m| match m {
            Material::World(id) => {
                let set = common::encode_textures(*id, opts.texture_size, project.seed, true)?;
                Ok((set.albedo, set.normal))
            }
            Material::Backdrop => {
                let source = world.backdrop.as_ref().expect("panorama recensé");
                let pngs = common::encode_backdrop(source, opts.texture_size, true)?;
                Ok((pngs.albedo, pngs.normal))
            }
            Material::Aerial => {
                let source = world.aerial.as_ref().expect("orthophoto recensée");
                let albedo = common::encode_aerial(source, opts.texture_size)?;
                let mut normal = Vec::new();
                image::RgbImage::from_pixel(1, 1, image::Rgb([128, 128, 255]))
                    .write_to(&mut std::io::Cursor::new(&mut normal), image::ImageFormat::Png)
                    .map_err(ExportError::Image)?;
                Ok((albedo, normal))
            }
        })
        .collect::<Result<_, ExportError>>()?;
    for (m, (albedo, normal)) in materials.iter().zip(sets) {
        write(format!("texture/{}.png", m.slug()), &albedo)?;
        write(format!("texture/{}_nm.png", m.slug()), &normal)?;
    }

    let (map, framing) = overview::map(world, 20.0, 1600.0);
    write("data/surfaces.ini".into(), surfaces_ini(world).as_bytes())?;
    write("data/map.ini".into(), map_ini(&map, framing).as_bytes())?;
    write("data/cameras.ini".into(), cameras_ini(world).as_bytes())?;
    write("data/lighting.ini".into(), lighting_ini(project).as_bytes())?;
    write("map.png".into(), &png(&map)?)?;
    write("ui/outline.png".into(), &png(&overview::outline(world, [512, 512]))?)?;
    write("ui/preview.png".into(), &png(&overview::preview(world, [355, 200]))?)?;
    write("ui/ui_track.json".into(), &serde_json::to_vec_pretty(&ui_track(project, world))?)?;
    write(
        "LISEZMOI.txt".into(),
        readme(project, slug, materials.contains(&Material::Backdrop)).as_bytes(),
    )?;

    report.warnings.push(
        "Dernière étape manuelle : ouvrir le FBX dans ksEditor et enregistrer le KN5 \
         (voir LISEZMOI.txt)."
            .into(),
    );
    Ok((files, report))
}

/// Déplace les fichiers un à un, sans toucher au reste du dossier cible.
fn install(
    staging: &Path,
    target: &Path,
    files: Vec<PathBuf>,
    mut report: ExportReport,
) -> Result<ExportReport, ExportError> {
    for rel in files {
        let (from, to) = (staging.join(&rel), target.join(&rel));
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        if rel.to_string_lossy().ends_with(".fbx.ini")
            && let Ok(old) = fs::read(&to)
            && fs::read(&from).map_err(io(&from))? != old
        {
            let mut backup = to.as_os_str().to_owned();
            backup.push(".bak");
            common::write_atomic(Path::new(&backup), &old)?;
        }
        report.bytes += fs::metadata(&from).map_err(io(&from))?.len();
        fs::rename(&from, &to).map_err(io(&to))?;
        report.files.push(to);
    }
    Ok(report)
}

/// Matériau exporté ; nomme aussi ses textures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Material {
    World(MaterialId),
    Backdrop,
    Aerial,
}

impl Material {
    fn slug(self) -> &'static str {
        match self {
            Self::World(m) => m.slug(),
            Self::Backdrop => "backdrop",
            Self::Aerial => "aerial",
        }
    }

    fn is_foliage(self) -> bool {
        matches!(self, Self::World(m) if m.is_foliage())
    }

    fn casts_shadow(self) -> bool {
        !matches!(self, Self::Backdrop | Self::Aerial | Self::World(MaterialId::GrassBlades))
    }
}

struct Object {
    name: String,
    material: Material,
    origin: [f32; 3],
    mesh: MeshData,
    renderable: bool,
    /// Distance d'affichage maximale ; 0 = illimitée.
    lod_out: f32,
}

/// Groupe, portée d'affichage, case, matériau.
type MergeKey = (String, u32, i32, i32, MaterialId);

/// Clé de `surfaces.ini` d'un sol.
fn surface_key(s: SurfaceType) -> &'static str {
    match s {
        SurfaceType::Asphalt => "ROAD",
        SurfaceType::Gravel => "GRAVEL",
        SurfaceType::Dirt => "DIRT",
        SurfaceType::Grass => "GRASS",
    }
}

fn collect_objects(
    world: &World,
    opts: &ExportOptions,
) -> Result<(Vec<Object>, ExportReport), ExportError> {
    let mut names = HashSet::new();
    let mut objects = Vec::new();
    let mut push = |mut object: Object| {
        let base = std::mem::take(&mut object.name);
        let parts = split(std::mem::take(&mut object.mesh), SPLIT_VERTICES);
        let several = parts.len() > 1;
        for (i, mesh) in parts.into_iter().enumerate() {
            let mut name = if several { format!("{base}_{i}") } else { base.clone() };
            while !names.insert(name.clone()) {
                name.push('x');
            }
            objects.push(Object { name, mesh, ..object });
        }
    };

    for m in &world.meshes {
        if !common::check(&m.name, &m.mesh)? {
            continue;
        }
        let label = sanitize(&m.name);
        // `<nombre non nul><CLÉ>` déclare une surface physique ; un chiffre en tête
        // est donc interdit pour un maillage purement visuel.
        let name = match m.physics {
            PhysicsClass::Ground(s) => format!("1{}_{label}", surface_key(s)),
            PhysicsClass::Wall => format!("1WALL_{label}"),
            PhysicsClass::Visual => format!("VIS_{label}"),
        };
        push(Object {
            name,
            material: Material::World(m.material),
            origin: m.origin,
            mesh: visible_both_sides(Material::World(m.material), m.mesh.clone()),
            renderable: true,
            lod_out: 0.0,
        });
    }

    // Pas d'instancing dans un KN5 : tout est fusionné par case et par matériau.
    let selection = common::select_instances(world, opts);
    let mut merged: BTreeMap<MergeKey, Object> = BTreeMap::new();
    let mut instance_count = 0;
    for pick in &selection.picks {
        let arch = &world.archetypes[pick.batch.archetype];
        let last = arch.lods.len() - 1;
        let reach = arch.lods[last].max_distance.min(5_000.0).ceil();
        let mut add = |list: &[Instance], lod: usize, cell: f32, label: &str| {
            for (material, part) in &arch.lods[lod].parts {
                if list.is_empty() || !common::check(&arch.name, part)? {
                    continue;
                }
                let [x, _, z] = pick.batch.center;
                let (i, j) = ((x / cell).floor() as i32, (z / cell).floor() as i32);
                let key = (label.to_owned(), reach as u32, i, j, *material);
                let object = merged.entry(key).or_insert_with(|| Object {
                    name: sanitize(&format!(
                        "VEG_{label}_{}_{i}_{j}_{}",
                        reach as u32,
                        material.slug()
                    )),
                    material: Material::World(*material),
                    origin: pick.batch.center,
                    mesh: MeshData::default(),
                    renderable: true,
                    lod_out: reach + cell,
                });
                for inst in list {
                    append(&mut object.mesh, part, inst, object.origin);
                }
            }
            instance_count += list.len();
            Ok::<_, ExportError>(())
        };
        add(&pick.near, opts.lod.max(1).min(last), CHUNK_SIZE, "near")?;
        add(&pick.far, last, 2.0 * CHUNK_SIZE, "far")?;
    }
    for object in merged.into_values() {
        push(Object { mesh: visible_both_sides(object.material, object.mesh), ..object });
    }

    for (k, (origin, mesh)) in collider_meshes(world).into_iter().enumerate() {
        push(Object {
            name: format!("1WALL_COLLIDER_{k}"),
            material: Material::World(MaterialId::Bark),
            origin,
            mesh,
            renderable: false,
            lod_out: 0.0,
        });
    }

    if let Some(aerial) = common::aerial(world)? {
        for (k, m) in aerial.meshes.iter().enumerate() {
            push(Object {
                name: format!("1GRASS_AERIAL_{k}"),
                material: Material::Aerial,
                origin: m.origin,
                mesh: m.mesh.clone(),
                renderable: true,
                lod_out: 0.0,
            });
        }
    }

    if let Some(backdrop) = common::backdrop(world, opts)? {
        // Le jeu répète toujours les textures : `v` reste à un demi-texel des bords
        // pour que les sommets ne se mélangent pas au premier plan.
        let edge = 0.5 / common::backdrop_size(backdrop, opts.texture_size)[1] as f32;
        for (k, sector) in backdrop.sectors.iter().enumerate() {
            let mut mesh = sector.mesh.clone();
            mesh.uvs.iter_mut().for_each(|uv| uv[1] = uv[1].clamp(edge, 1.0 - edge));
            push(Object {
                name: format!("BACKDROP_{k}"),
                material: Material::Backdrop,
                origin: sector.origin,
                mesh,
                renderable: true,
                lod_out: 0.0,
            });
        }
    }

    let mut report = ExportReport {
        meshes: objects.len(),
        vertices: objects.iter().map(|o| o.mesh.positions.len()).sum(),
        triangles: objects.iter().map(|o| o.mesh.indices.len() / 3).sum(),
        instances: instance_count,
        ..Default::default()
    };
    report.warnings.extend(selection.warning());
    Ok((objects, report))
}

fn append(out: &mut MeshData, part: &MeshData, inst: &Instance, center: [f32; 3]) {
    let base = out.positions.len() as u32;
    let (s, c) = inst.yaw.sin_cos();
    let turn = |[x, y, z]: [f32; 3]| [c * x + s * z, y, c * z - s * x];
    out.positions.extend(part.positions.iter().map(|&p| {
        let q = turn(p);
        std::array::from_fn::<f32, 3, _>(|i| inst.pos[i] - center[i] + q[i] * inst.scale)
    }));
    out.normals.extend(part.normals.iter().map(|&n| turn(unit(n))));
    out.uvs.extend(&part.uvs);
    out.indices.extend(part.indices.iter().map(|i| base + i));
}

/// Assetto Corsa élimine les faces arrière : le feuillage est donc doublé, à sommets partagés.
fn visible_both_sides(material: Material, mut mesh: MeshData) -> MeshData {
    if material.is_foliage() {
        let back: Vec<u32> =
            mesh.indices.as_chunks::<3>().0.iter().flat_map(|&[a, b, c]| [a, c, b]).collect();
        mesh.indices.extend(back);
    }
    mesh
}

/// Découpe en maillages d'au plus `limit` sommets, dans l'ordre des triangles.
fn split(mesh: MeshData, limit: usize) -> Vec<MeshData> {
    if mesh.positions.len() <= limit {
        return vec![mesh];
    }
    let mut parts = Vec::new();
    let mut part = MeshData::default();
    let mut remap = vec![u32::MAX; mesh.positions.len()];
    let mut taken: Vec<u32> = Vec::new();
    for tri in mesh.indices.as_chunks::<3>().0 {
        let fresh = tri.iter().filter(|&&i| remap[i as usize] == u32::MAX).count();
        if part.positions.len() + fresh > limit {
            parts.push(std::mem::take(&mut part));
            taken.drain(..).for_each(|i| remap[i as usize] = u32::MAX);
        }
        for &i in tri {
            let k = i as usize;
            if remap[k] == u32::MAX {
                remap[k] = part.positions.len() as u32;
                taken.push(i);
                part.positions.push(mesh.positions[k]);
                part.normals.push(mesh.normals[k]);
                part.uvs.push(mesh.uvs[k]);
            }
            part.indices.push(remap[k]);
        }
    }
    if !part.indices.is_empty() {
        parts.push(part);
    }
    parts
}

/// Prismes autour des obstacles ronds rigides (troncs, rochers), regroupés par case.
fn collider_meshes(world: &World) -> Vec<([f32; 3], MeshData)> {
    const SIDES: u32 = 6;
    let mut cells: BTreeMap<(i32, i32), ([f32; 3], MeshData)> = BTreeMap::new();
    for c in &world.colliders {
        let &Collider { shape: ColliderShape::Circle { center: [x, z], radius }, y, softness } = c
        else {
            continue;
        };
        if softness >= 0.5 || world.line.nearest(x, z, COLLIDER_RANGE).is_none() {
            continue;
        }
        let key = ((x / CHUNK_SIZE).floor() as i32, (z / CHUNK_SIZE).floor() as i32);
        let (origin, mesh) = cells.entry(key).or_insert_with(|| ([x, y[0], z], Default::default()));
        let bottom = y[0] - 0.5;
        let top = y[1].min(y[0] + 4.0);
        let base = mesh.positions.len() as u32;
        for k in 0..SIDES {
            let (s, c) = (k as f32 / SIDES as f32 * std::f32::consts::TAU).sin_cos();
            for (h, v) in [(bottom, 1.0), (top, 0.0)] {
                mesh.positions.push([
                    x + c * radius - origin[0],
                    h - origin[1],
                    z + s * radius - origin[2],
                ]);
                mesh.normals.push([c, 0.0, s]);
                mesh.uvs.push([k as f32, v]);
            }
            let (a, b) = (base + 2 * k, base + 2 * ((k + 1) % SIDES));
            mesh.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
        }
    }
    cells.into_values().collect()
}

/// Lettres, chiffres et `_` seulement.
fn sanitize(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// Nom de dossier sûr sous Windows, Linux et pour Assetto Corsa.
fn slug(name: &str) -> String {
    let ascii = deunicode::deunicode(name).to_ascii_lowercase();
    let words: Vec<&str> =
        ascii.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut slug = words.join("_");
    slug.truncate(48);
    let slug = slug.trim_end_matches('_');
    let device = |p: &str| {
        slug.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
    };
    if slug.is_empty() {
        "speciale".into()
    } else if matches!(slug, "con" | "prn" | "aux" | "nul") || device("com") || device("lpt") {
        format!("speciale_{slug}")
    } else {
        slug.into()
    }
}

/// Repères de jeu. Assetto Corsa attend Y vers le haut et Z vers l'avant.
fn empties(world: &World) -> Vec<fbx::Empty> {
    const ABOVE_GROUND: f32 = 1.5;
    // Débord des chronos hors de la chaussée : une corde coupée compte quand même.
    const GATE_MARGIN: f32 = 1.0;
    let line = &world.line;
    let mut out = Vec::new();
    let mut add = |name: String, [x, y, z]: [f32; 3], heading: f32| {
        out.push(fbx::Empty {
            name,
            translation: [x, y + ABOVE_GROUND, z],
            // Une rotation θ autour de Y envoie +Z sur (sin θ, 0, cos θ).
            yaw_deg: (180.0 - heading.to_degrees() as f64).rem_euclid(360.0),
        });
    };

    let start = &world.markers.start;
    let (start_at, finish_at) = (world.start_distance(), world.finish_distance());
    add("AC_START_0".into(), start.pos, start.heading);
    add("AC_PIT_0".into(), world.markers.pit.pos, world.markers.pit.heading);
    if line.closed {
        let s = line.sample_at(start_at - 80.0f32.min(line.length * 0.25));
        add("AC_HOTLAP_START_0".into(), s.pos, s.heading());
    } else {
        add("AC_HOTLAP_START_0".into(), start.pos, start.heading);
    }

    let mut gate = |name: &str, s: TrackSample| {
        let half = s.width * 0.5 + GATE_MARGIN;
        add(format!("{name}_L"), s.offset(-half), s.heading());
        add(format!("{name}_R"), s.offset(half), s.heading());
    };
    if line.closed {
        for k in 0..3u8 {
            let at = start_at + line.length * k as f32 / 3.0;
            gate(&format!("AC_TIME_{k}"), line.sample_at(at));
        }
    } else {
        gate("AC_AB_START", line.sample_at(start_at));
        gate("AC_AB_FINISH", line.sample_at(finish_at));
        // Deux intermédiaires : la spéciale est découpée en trois secteurs égaux.
        for k in 0..2u8 {
            let at = start_at + (finish_at - start_at) * (k + 1) as f32 / 3.0;
            gate(&format!("AC_TIME_{k}"), line.sample_at(at));
        }
    }
    out
}

fn surfaces_ini(world: &World) -> String {
    let grass_road = world.line.samples.iter().any(|s| s.surface == SurfaceType::Grass);
    let mut out = String::new();
    for (i, s) in SurfaceType::ALL.into_iter().enumerate() {
        // Son, saleté, hauteur et longueur d'onde des bosses, vibrations (gain, longueur).
        let (wav, dirt, sin, vibration) = match s {
            SurfaceType::Asphalt => ("", 0.0, (0.0, 0.0), (0.0, 0.0)),
            SurfaceType::Gravel => ("sand.wav", 0.8, (0.01, 1.5), (0.15, 0.8)),
            SurfaceType::Dirt => ("sand.wav", 0.7, (0.01, 2.0), (0.1, 1.0)),
            SurfaceType::Grass => ("grass.wav", 1.0, (0.03, 0.5), (0.2, 0.6)),
        };
        let valid = s != SurfaceType::Grass || grass_road;
        let ff = if wav.is_empty() { "NULL" } else { "1" };
        let _ = write!(
            out,
            "[SURFACE_{i}]\nKEY={}\nFRICTION={:.2}\nDAMPING=0\nWAV={wav}\nWAV_PITCH=0\n\
             FF_EFFECT={ff}\nDIRT_ADDITIVE={dirt}\nIS_VALID_TRACK={}\nBLACK_FLAG_TIME=0\n\
             SIN_HEIGHT={}\nSIN_LENGTH={}\nIS_PITLANE=0\nVIBRATION_GAIN={}\n\
             VIBRATION_LENGTH={}\n\n",
            surface_key(s),
            // 0,98 : asphalte sec des circuits d'origine.
            0.98 * s.grip(),
            valid as u8,
            sin.0,
            sin.1,
            vibration.0,
            vibration.1,
        );
    }
    crlf(&out)
}

fn map_ini(map: &overview::Image, f: overview::Framing) -> String {
    crlf(&format!(
        "[PARAMETERS]\nWIDTH={}\nHEIGHT={}\nMARGIN=20\nSCALE_FACTOR={}\nMAX_SIZE=1600\n\
         X_OFFSET={}\nZ_OFFSET={}\nDRAWING_SIZE=10\n",
        map.width, map.height, f.scale, f.offset[0], f.offset[1]
    ))
}

/// Caméras TV de replay réparties régulièrement le long du tracé (`data/cameras.ini`).
fn cameras_ini(world: &World) -> String {
    let line = &world.line;
    let (start_d, finish_d) = (world.start_distance(), world.finish_distance());
    let active_len = if line.closed { line.length } else { (finish_d - start_d).max(10.0) };
    let count = ((active_len / 200.0).round() as usize).clamp(3, 32);
    let mut out = format!("[HEADER]\nVERSION=3\nCAMERA_COUNT={count}\nSET_NAME=TV1\n\n");
    for k in 0..count {
        let in_pt = k as f32 / count as f32;
        let out_pt = (k + 1) as f32 / count as f32;
        let mid_d = start_d + active_len * (0.5 * (in_pt + out_pt));
        let s = line.sample_at(mid_d);
        // Extérieur du virage, sinon alternance gauche / droite.
        let side = if s.curvature.abs() > 1.0 / 300.0 {
            -s.curvature.signum()
        } else if k % 2 == 0 {
            1.0
        } else {
            -1.0
        };
        let lateral = side * (s.width * 0.5 + 6.5);
        let [x, _, z] = s.offset(lateral);
        let y = world.ground(x, z).height + 3.2;
        let target = [s.pos[0], s.pos[1] + 0.8, s.pos[2]];
        let raw = [target[0] - x, target[1] - y, target[2] - z];
        let len = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt().max(1e-4);
        let fwd = [raw[0] / len, raw[1] / len, raw[2] / len];
        let _ = write!(
            out,
            "[CAMERA_{k}]\nNAME=CAM_{k}\nPOSITION={x:.2} ,{y:.2} ,{z:.2}\n\
             FORWARD={:.4} ,{:.4} ,{:.4}\nUP=0 ,1 ,0\nMIN_FOV=18\nMAX_FOV=52\n\
             IN_POINT={in_pt:.4}\nOUT_POINT={out_pt:.4}\nSHADOW_SPLIT0=1.8\nSHADOW_SPLIT1=20\n\
             SHADOW_SPLIT2=180\nNEAR_PLANE=0.1\nFAR_PLANE=5000\nMIN_EXPOSURE=0\nMAX_EXPOSURE=10000\n\
             DOF_FACTOR=10\nDOF_RANGE=10000\nDOF_FOCUS=0\nDOF_MANUAL=0\nSPLINE=\n\
             SPLINE_ROTATION=0\nFOV_GAMMA=0.3\nSPLINE_ANIMATION_LENGTH=15\nIS_FIXED=0\n\n",
            fwd[0], fwd[1], fwd[2]
        );
    }
    crlf(&out)
}

/// Éclairage solaire de la spéciale (`data/lighting.ini`).
fn lighting_ini(project: &TrackProject) -> String {
    let (azimuth, altitude) = project.biome.sun.sun_angles_deg(project.origin);
    let pitch = altitude.clamp(15.0, 75.0);
    let heading = azimuth.rem_euclid(360.0);
    crlf(&format!(
        "[LIGHTING]\nSUN_PITCH_ANGLE={pitch:.1}\nSUN_HEADING_ANGLE={heading:.1}\n\
         CLOUD_SPEED=0.200\n"
    ))
}

fn ui_track(project: &TrackProject, world: &World) -> serde_json::Value {
    let line = &world.line;
    let st = TrackStats::compute(line);
    let width = line.samples.iter().map(|s| s.width).sum::<f32>() / line.samples.len() as f32;
    let run = match (line.closed, turns_clockwise(line)) {
        (false, _) => "A2B",
        (true, true) => "clockwise",
        (true, false) => "counter-clockwise",
    };
    let mut description = project.description.trim().to_owned();
    if description.is_empty() {
        description = format!(
            "{:.1} km, {:.0} m de dénivelé positif, {} virages.",
            st.length_m / 1000.0,
            st.climb_m,
            st.left_turns + st.right_turns
        );
    }
    if !project.attributions.is_empty() {
        let _ = write!(description, "\n{}", project.attributions.join(" ; "));
    }
    let o = project.origin;
    json!({
        "name": project.name,
        "description": description,
        "tags": ["rally", if line.closed { "circuit" } else { "a2b" }],
        "geotags": [
            format!("{:.4}° {}", o.lat.abs(), if o.lat < 0.0 { "S" } else { "N" }),
            format!("{:.4}° {}", o.lon.abs(), if o.lon < 0.0 { "W" } else { "E" }),
        ],
        "country": project.country,
        "city": project.region,
        "length": format!("{:.0}", line.length),
        "width": format!("{width:.1}"),
        "pitboxes": "1",
        "run": run,
        "author": project.author,
        "version": "1.0",
    })
}

/// Vu de dessus (nord en haut).
fn turns_clockwise(line: &Centerline) -> bool {
    let n = line.samples.len();
    (0..n)
        .map(|i| {
            let (a, b) = (line.samples[i].pos, line.samples[(i + 1) % n].pos);
            a[0] * b[2] - b[0] * a[2]
        })
        .sum::<f32>()
        > 0.0
}

/// Réglages que ksEditor relit à l'ouverture du FBX (`<fichier>.fbx.ini`).
fn persistence(fbx_name: &str, materials: &[Material], objects: &[Object]) -> String {
    let mut out = format!("[HEADER]\nVERSION=3\n\n[MATERIAL_LIST]\nCOUNT={}\n\n", materials.len());
    for (i, m) in materials.iter().enumerate() {
        let foliage = m.is_foliage();
        let shader = match m {
            Material::World(MaterialId::Leaves | MaterialId::Needles) => "ksTree",
            Material::World(MaterialId::GrassBlades) => "ksPerPixelAT",
            _ => "ksPerPixelNM",
        };
        let (specular, exponent) = match m {
            Material::World(MaterialId::Metal | MaterialId::Water) => (0.6, 60.0),
            Material::World(MaterialId::WhitePaint | MaterialId::RedPaint) => (0.2, 30.0),
            Material::World(MaterialId::Asphalt | MaterialId::RoofSlate) => (0.1, 15.0),
            _ => (0.0, 1.0),
        };
        let mut vars = vec![
            ("ksAmbient", 0.45),
            ("ksDiffuse", 0.4),
            ("ksSpecular", specular),
            ("ksSpecularEXP", exponent),
            ("ksEmissive", 0.0),
            ("ksAlphaRef", if foliage { 0.5 } else { 0.0 }),
        ];
        let mut textures = vec![("txDiffuse", format!("{}.png", m.slug()))];
        if !foliage {
            vars.push(("nmObjectSpace", 0.0));
            textures.push(("txNormal", format!("{}_nm.png", m.slug())));
        }
        let _ = write!(
            out,
            "[MATERIAL_{i}]\nNAME={}\nSHADER={shader}\nALPHABLEND=0\nALPHATEST={}\n\
             DEPTHMODE=0\nVARCOUNT={}\n",
            m.slug(),
            foliage as u8,
            vars.len()
        );
        for (k, (name, v)) in vars.iter().enumerate() {
            let _ = write!(
                out,
                "VAR_{k}_NAME={name}\nVAR_{k}_FLOAT1={v}\nVAR_{k}_FLOAT2=0,0\n\
                 VAR_{k}_FLOAT3=0,0,0\nVAR_{k}_FLOAT4=0,0,0,0\n"
            );
        }
        let _ = writeln!(out, "RESCOUNT={}", textures.len());
        for (k, (name, file)) in textures.iter().enumerate() {
            let _ = write!(out, "RES_{k}_NAME={name}\nRES_{k}_SLOT={k}\nRES_{k}_TEXTURE={file}\n");
        }
        out.push('\n');
    }
    let _ = write!(out, "[model_FBX: {fbx_name}]\nACTIVE=1\nPRIORITY=0\n\n");
    for o in objects {
        // ksEditor crée un nœud puis, dessous, un maillage du même nom.
        let node = format!("model_FBX: {fbx_name}_{}", o.name);
        let _ = write!(
            out,
            "[{node}]\nACTIVE=1\nPRIORITY=0\n\n[{node}_{}]\nACTIVE=1\nPRIORITY=0\nVISIBLE={}\n\
             TRANSPARENT=0\nCAST_SHADOWS={}\nLOD_IN=0\nLOD_OUT={}\nRENDERABLE={}\n\n",
            o.name,
            o.renderable as u8,
            (o.renderable && o.material.casts_shadow()) as u8,
            o.lod_out,
            o.renderable as u8,
        );
    }
    crlf(&out)
}

fn readme(project: &TrackProject, slug: &str, backdrop: bool) -> String {
    crlf(&format!(
        "{name} : dossier de circuit Assetto Corsa\n\n\
         Il reste une étape, que seul ksEditor peut faire : convertir le FBX en KN5.\n\n\
         1. Copier ce dossier « {slug} » dans <Assetto Corsa>/content/tracks/.\n\
         2. Ouvrir ksEditor (<Assetto Corsa>/sdk/editor/ksEditor.exe).\n\
         3. File > Open FBX, choisir {slug}.fbx. Les textures sont lues dans texture/ et les\n   \
            réglages des matériaux dans {slug}.fbx.ini.\n\
         4. Vérifier que les feuillages sont découpés (matériaux leaves, needles et\n   \
            grass_blades : shader ksTree ou ksPerPixelAT, Alpha Test coché).\n\
         5. File > Save KN5, sous le nom exact {slug}.kn5, dans ce dossier.\n\
         6. Lancer le jeu en mode Practice ou Hotlap.\n\n\
         {backdrop}\
         Chronos : {timing}.\n\
         Le circuit n'a pas de ligne IA : l'enregistrer en jeu avec l'application AI si besoin.\n\
         Le FBX, le .fbx.ini et texture/ ne servent plus une fois le KN5 enregistré.\n\n\
         L'échelle est de 1 unité pour 1 mètre. Pour Blender, préférer l'export glTF.\n\
         {sources}",
        name = project.name,
        backdrop = if backdrop {
            "Montagnes à l'horizon : maillages BACKDROP_*, matériau backdrop, sans collision.\n\
             Le .fbx.ini les règle déjà ; si ksEditor l'ignore, régler pour chacun : Cast Shadows\n\
             décoché, LOD In et LOD Out à 0 (toujours affiché), shader ksPerPixelNM.\n\n"
        } else {
            ""
        },
        timing = if project.closed {
            "ligne AC_TIME_0, intermédiaires AC_TIME_1 et AC_TIME_2"
        } else {
            "AC_AB_START, intermédiaires AC_TIME_0 et AC_TIME_1, AC_AB_FINISH"
        },
        sources = if project.attributions.is_empty() {
            String::new()
        } else {
            format!("\nSources : {}\n", project.attributions.join(" ; "))
        },
    ))
}

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

fn png(img: &overview::Image) -> Result<Vec<u8>, ExportError> {
    common::encode_png(&img.rgba, [img.width, img.height], image::ExtendedColorType::Rgba8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_world::{self, TempDir};

    fn small() -> ExportOptions {
        ExportOptions { texture_size: 16, ..Default::default() }
    }

    fn values<'a>(ini: &'a str, key: &str) -> Vec<&'a str> {
        ini.lines().filter_map(|l| l.strip_prefix(key)?.strip_prefix('=')).collect()
    }

    #[test]
    fn writes_a_complete_track_folder_and_keeps_foreign_files() {
        let (project, world) = test_world::build(false);
        let tmp = TempDir::new("ac");
        let root = tmp.0.join("speciale_d_ete_no1");
        fs::create_dir_all(root.join("ai")).unwrap();
        fs::write(root.join("speciale_d_ete_no1.kn5"), "kn5").unwrap();
        fs::write(root.join("ai/fast_lane.ai"), "ia").unwrap();
        fs::write(root.join("speciale_d_ete_no1.fbx.ini"), "retouché").unwrap();

        let report = export(&project, &world, &small(), &tmp.0).unwrap();

        assert_eq!(report.files[0], root.join("speciale_d_ete_no1.fbx"));
        assert!(report.files.iter().all(|f| f.is_file()));
        assert_eq!(fs::read_to_string(root.join("speciale_d_ete_no1.kn5")).unwrap(), "kn5");
        assert_eq!(fs::read_to_string(root.join("ai/fast_lane.ai")).unwrap(), "ia");
        let backup = root.join("speciale_d_ete_no1.fbx.ini.bak");
        assert_eq!(fs::read_to_string(backup).unwrap(), "retouché");
        assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 1, "dossier temporaire oublié");

        let surfaces = fs::read_to_string(root.join("data/surfaces.ini")).unwrap();
        assert_eq!(values(&surfaces, "KEY"), ["ROAD", "GRAVEL", "DIRT", "GRASS"]);
        let cameras = fs::read_to_string(root.join("data/cameras.ini")).unwrap();
        let cam_count: usize = values(&cameras, "CAMERA_COUNT")[0].parse().unwrap();
        assert!(cam_count >= 3);
        let ins: Vec<f32> =
            values(&cameras, "IN_POINT").iter().map(|v| v.parse().unwrap()).collect();
        let outs: Vec<f32> =
            values(&cameras, "OUT_POINT").iter().map(|v| v.parse().unwrap()).collect();
        assert_eq!(ins.len(), cam_count);
        assert_eq!(outs.len(), cam_count);
        assert!((ins[0] - 0.0).abs() < 1e-4 && (outs[cam_count - 1] - 1.0).abs() < 1e-4);
        for fwd in values(&cameras, "FORWARD") {
            let v: Vec<f32> = fwd.split(',').map(|s| s.trim().parse().unwrap()).collect();
            let norm = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!((norm - 1.0).abs() < 1e-2, "FORWARD non normalisé: {v:?}");
        }
        let lighting = fs::read_to_string(root.join("data/lighting.ini")).unwrap();
        assert!(lighting.contains("SUN_PITCH_ANGLE=") && lighting.contains("SUN_HEADING_ANGLE="));
        let readme = fs::read_to_string(root.join("LISEZMOI.txt")).unwrap();
        assert!(readme.contains("BACKDROP_") && readme.contains("AC_TIME_1"));
        let ui: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join("ui/ui_track.json")).unwrap()).unwrap();
        assert_eq!(ui["name"], project.name);
        assert_eq!(ui["run"], "A2B");
        assert!(ui["description"].as_str().unwrap().contains("OpenStreetMap"));

        // Le panorama ne projette pas d'ombre ; chaque texture citée par ksEditor existe.
        let ini = fs::read_to_string(root.join("speciale_d_ete_no1.fbx.ini")).unwrap();
        let section = ini.split("_BACKDROP_0_BACKDROP_0]").nth(1).unwrap();
        assert_eq!(values(section, "CAST_SHADOWS")[0], "0");
        assert_eq!(values(section, "RENDERABLE")[0], "1");
        let cited =
            ini.lines().filter(|l| l.contains("_TEXTURE=")).map(|l| l.split_once('=').unwrap().1);
        assert!(cited.clone().count() > 4);
        cited.for_each(|t| assert!(root.join("texture").join(t).is_file(), "{t}"));
    }

    #[test]
    fn mesh_names_follow_physics_and_stay_within_kn5_limit() {
        let (_, world) = test_world::build(false);
        let (objects, report) = collect_objects(&world, &small()).unwrap();
        let names: HashSet<&str> = objects.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names.len(), objects.len());
        for prefix in
            ["1ROAD_", "1GRASS_", "1WALL_wall", "1WALL_COLLIDER_", "VIS_", "VEG_", "BACKDROP_"]
        {
            assert!(names.iter().any(|n| n.starts_with(prefix)), "{prefix} absent : {names:?}");
        }
        for o in &objects {
            assert!(o.mesh.positions.len() <= MAX_VERTICES);
            assert!(o.mesh.indices.iter().all(|&i| (i as usize) < o.mesh.positions.len()));
        }
        // La découpe conserve chaque triangle du sol (plus de 65 535 sommets).
        let ground = world.meshes.iter().find(|m| m.name == "ground").unwrap();
        assert!(ground.mesh.positions.len() > MAX_VERTICES);
        let split: usize = objects
            .iter()
            .filter(|o| o.name.starts_with("1GRASS_"))
            .map(|o| o.mesh.indices.len())
            .sum();
        assert_eq!(split, ground.mesh.indices.len());
        assert_eq!(report.instances, 60);
    }

    #[test]
    fn markers_face_the_track_with_left_on_the_left() {
        for closed in [false, true] {
            let (_, world) = test_world::build(closed);
            let list = empties(&world);
            let get = |n: &str| list.iter().find(|e| e.name == n).unwrap_or_else(|| panic!("{n}"));
            let start = get("AC_START_0");
            let (s, c) = start.yaw_deg.to_radians().sin_cos();
            let forward = world
                .line
                .sample_at(
                    world
                        .line
                        .nearest(start.translation[0], start.translation[2], 20.0)
                        .unwrap()
                        .distance,
                )
                .forward;
            assert!(s as f32 * forward[0] + c as f32 * forward[1] > 0.99);

            let gates: &[&str] = if closed {
                &["AC_TIME_0", "AC_TIME_1", "AC_TIME_2"]
            } else {
                &["AC_AB_START", "AC_TIME_0", "AC_TIME_1", "AC_AB_FINISH"]
            };
            for g in gates {
                let side = |s: &str| {
                    let t = get(&format!("{g}_{s}")).translation;
                    world.line.nearest(t[0], t[2], 20.0).unwrap().lateral
                };
                assert!(side("L") < -2.5 && side("R") > 2.5, "{g}");
            }
            assert_eq!(list.iter().any(|e| e.name.starts_with("AC_AB_")), !closed);

            // Le départ précède la ligne.
            let along = |e: &fbx::Empty| {
                world.line.nearest(e.translation[0], e.translation[2], 20.0).unwrap().distance
            };
            let gap = (along(get(&format!("{}_L", gates[0]))) - along(start))
                .rem_euclid(world.line.length);
            assert!(gap > 4.0 && gap < 10.0, "{gap}");
        }
    }

    #[test]
    fn slug_is_portable() {
        for (name, expected) in [
            ("Chaîne des Puys (démo)", "chaine_des_puys_demo"),
            ("  Été / n°1 ", "ete_ndeg1"),
            ("../../etc", "etc"),
            ("COM1", "speciale_com1"),
            ("nul", "speciale_nul"),
            ("🏁", "checkered_flag"),
            ("...", "speciale"),
        ] {
            assert_eq!(slug(name), expected, "{name}");
        }
        assert!(slug(&"très long ".repeat(20)).len() <= 48);
    }

    #[test]
    fn minimap_matches_its_ini() {
        let (_, world) = test_world::build(true);
        let (map, f) = overview::map(&world, 20.0, 1600.0);
        for s in world.line.samples.iter().step_by(7) {
            let x = ((s.pos[0] + f.offset[0]) / f.scale) as u32;
            let y = ((s.pos[2] + f.offset[1]) / f.scale) as u32;
            assert!(x < map.width && y < map.height);
            assert_eq!(map.rgba[(4 * (y * map.width + x) + 3) as usize], 255);
        }
        assert_eq!(map.rgba[3], 0);
    }
}
