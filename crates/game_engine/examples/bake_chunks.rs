//! Exécutable hors-ligne : pré-compile une spéciale en paquets binaires `.srwchunk`
//! validés par CRC32 et prêts pour le streaming borné en jeu (`ChunkStream`).
//!
//! Usage :
//!   cargo run -p game_engine --example bake_chunks -- [projet.rallyproj] [dossier_sortie]

use game_engine::srwchunk::{
    ChunkHeader, PackedInstance, SrwChunk, VERSION, decode_chunk, encode_chunk,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;
use track_core::{TrackProject, demo_project};

const CHUNK_LEN_M: f32 = 128.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let begin = Instant::now();
    let mut args = std::env::args().skip(1);
    let project_path = args.next().map(PathBuf::from);
    let out_dir = args.next().map_or_else(|| PathBuf::from("target/srwchunks"), PathBuf::from);

    let project = match &project_path {
        Some(p) => {
            println!("chargement projet : {}", p.display());
            TrackProject::load(p)?
        }
        None => {
            println!("aucun projet fourni : spéciale de démonstration");
            demo_project()
        }
    };

    let options = world_gen::Options { blended_ground: true, ..Default::default() };
    let world = world_gen::generate_with(&project, &options)?;
    println!(
        "monde généré en {:.2} s : {} batches, {} archétypes",
        begin.elapsed().as_secs_f32(),
        world.batches.len(),
        world.archetypes.len()
    );

    // Regroupe les instances par tranche spatiale le long de la spline.
    let mut buckets: BTreeMap<usize, Vec<PackedInstance>> = BTreeMap::new();
    let mut aabbs: BTreeMap<usize, ([f32; 3], [f32; 3])> = BTreeMap::new();
    let mut total_instances = 0usize;

    for batch in &world.batches {
        let arch = batch.archetype.min(u16::MAX as usize) as u16;
        for inst in &batch.instances {
            let near = world.line.nearest(inst.pos[0], inst.pos[2], 700.0);
            let station = near.map_or(0.0, |n| n.distance);
            let lateral = near.map_or(f32::MAX, |n| n.lateral.abs());
            let idx = (station / CHUNK_LEN_M).floor().max(0.0) as usize;
            let lod_hint = match lateral {
                d if d < 24.0 => 0,
                d if d < 58.0 => 1,
                _ => 2,
            };
            buckets.entry(idx).or_default().push(PackedInstance {
                archetype: arch,
                lod_hint,
                flags: 0,
                pos: inst.pos,
                yaw: inst.yaw,
                scale: inst.scale,
            });
            let entry = aabbs.entry(idx).or_insert((inst.pos, inst.pos));
            for axis in 0..3 {
                entry.0[axis] = entry.0[axis].min(inst.pos[axis]);
                entry.1[axis] = entry.1[axis].max(inst.pos[axis]);
            }
            total_instances += 1;
        }
    }

    fs::create_dir_all(&out_dir)?;
    let mut total_bytes = 0usize;
    let mut manifest = String::new();
    manifest.push_str("# manifest srwchunk v1\n");

    for (idx, mut instances) in buckets {
        // Pré-tri par LOD (0 puis 1 puis 2) pour optimiser les uploads et le culling GPU.
        instances.sort_by_key(|i| (i.lod_hint, i.archetype));
        let (aabb_min, aabb_max) = aabbs[&idx];
        let spline_start_m = idx as f32 * CHUNK_LEN_M;
        let spline_end_m = spline_start_m + CHUNK_LEN_M;
        let chunk = SrwChunk {
            header: ChunkHeader {
                version: VERSION,
                flags: 0,
                spline_start_m,
                spline_end_m,
                aabb_min,
                aabb_max,
                vertex_bytes: 0,
                index_bytes: 0,
                instance_count: instances.len() as u32,
                crc32: 0,
            },
            instances,
            raw_mesh_bytes: Vec::new(),
        };
        let encoded = encode_chunk(&chunk);
        // Vérification immédiate par décodage CRC32.
        let decoded = decode_chunk(&encoded).map_err(|e| format!("chunk {idx} invalide : {e}"))?;
        let file_name = format!("chunk_{idx:04}.srwchunk");
        fs::write(out_dir.join(&file_name), &encoded)?;
        total_bytes += encoded.len();
        manifest.push_str(&format!(
            "{file_name} {spline_start_m:.1} {spline_end_m:.1} {} {}\n",
            decoded.instances.len(),
            encoded.len()
        ));
    }

    fs::write(out_dir.join("manifest.txt"), manifest)?;
    println!(
        "baking terminé en {:.2} s : {} chunks, {} instances, {:.2} KiB -> {}",
        begin.elapsed().as_secs_f32(),
        aabbs.len(),
        total_instances,
        total_bytes as f32 / 1024.0,
        out_dir.display()
    );
    Ok(())
}
