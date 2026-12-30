#![allow(dead_code)] // Contrat prêt pour le baker hors-ligne `.srwchunk`.

//! Format binaire hors-ligne `.srwchunk` et file de streaming bornée par image.
//!
//! Phase 1 (hors-ligne) compile chaque tronçon spatial (relief, feuillage pré-cullé,
//! instances triées par LOD) en paquet `.srwchunk` prêt à l'emploi.
//! Phase 2 (jeu) lit ces paquets de façon asynchrone et borne strictement les uploads GPU
//! par image (`UploadBudget`) sans bloquer le thread principal ni le thread de rendu.

use bevy::prelude::*;
use std::collections::VecDeque;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;

pub const MAGIC: [u8; 4] = *b"SRWC";
pub const VERSION: u32 = 1;
pub const HEADER_SIZE: usize = 64;

/// En-tête binaire little-endian de 64 octets d'un paquet `.srwchunk`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChunkHeader {
    pub version: u32,
    pub flags: u32,
    pub spline_start_m: f32,
    pub spline_end_m: f32,
    pub aabb_min: [f32; 3],
    pub aabb_max: [f32; 3],
    pub vertex_bytes: u32,
    pub index_bytes: u32,
    pub instance_count: u32,
    pub crc32: u32,
}

/// Instance pré-triée par LOD et pré-cullée hors-ligne depuis la spline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackedInstance {
    pub archetype: u16,
    pub lod_hint: u8,
    pub flags: u8,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub scale: f32,
}

/// Paquet binaire décodé prêt à être transféré vers le GPU selon le budget par image.
#[derive(Debug, Clone)]
pub struct SrwChunk {
    pub header: ChunkHeader,
    pub instances: Vec<PackedInstance>,
    pub raw_mesh_bytes: Vec<u8>,
}

impl SrwChunk {
    pub fn gpu_bytes(&self) -> usize {
        self.header.vertex_bytes as usize
            + self.header.index_bytes as usize
            + self.instances.len() * std::mem::size_of::<PackedInstance>()
    }
}

/// Budget strict d'upload GPU par image (anti micro-stutter).
#[derive(Resource, Debug, Clone, Copy)]
pub struct UploadBudget {
    pub max_bytes_per_frame: usize,
    pub max_chunks_per_frame: usize,
    pub prefetch_ahead_m: f32,
    pub evict_behind_m: f32,
}

impl Default for UploadBudget {
    fn default() -> Self {
        Self {
            max_bytes_per_frame: 4 * 1024 * 1024, // 4 MiB / frame max
            max_chunks_per_frame: 2,
            prefetch_ahead_m: 450.0,
            evict_behind_m: 160.0,
        }
    }
}

/// File de paquets prêts à être consommés par le thread principal (`try_lock` non bloquant).
#[derive(Resource)]
pub struct ChunkStream {
    rx: Mutex<Receiver<SrwChunk>>,
    pub pending: VecDeque<SrwChunk>,
    pub uploaded_last_frame_bytes: usize,
}

impl ChunkStream {
    pub fn channel() -> (Sender<SrwChunk>, Self) {
        let (tx, rx) = mpsc::channel();
        (tx, Self { rx: Mutex::new(rx), pending: VecDeque::new(), uploaded_last_frame_bytes: 0 })
    }

    /// Dépile les paquets reçus et retourne au plus `budget` octets / paquets pour cette image.
    pub fn drain_budget(&mut self, budget: &UploadBudget) -> Vec<SrwChunk> {
        if let Ok(rx) = self.rx.try_lock() {
            while let Ok(chunk) = rx.try_recv() {
                self.pending.push_back(chunk);
            }
        }
        let mut out = Vec::new();
        let mut used = 0usize;
        while out.len() < budget.max_chunks_per_frame {
            let Some(front) = self.pending.front() else { break };
            let cost = front.gpu_bytes();
            if !out.is_empty() && used + cost > budget.max_bytes_per_frame {
                break;
            }
            if let Some(chunk) = self.pending.pop_front() {
                used += cost;
                out.push(chunk);
            }
        }
        self.uploaded_last_frame_bytes = used;
        out
    }
}

/// Calcule un CRC32 IEEE simple sur le payload.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Sérialise un paquet `.srwchunk` au format binaire little-endian.
pub fn encode_chunk(chunk: &SrwChunk) -> Vec<u8> {
    let inst_bytes = chunk.instances.len() * 24;
    let payload_len = inst_bytes + chunk.raw_mesh_bytes.len();
    let mut payload = Vec::with_capacity(payload_len);
    for i in &chunk.instances {
        payload.extend_from_slice(&i.archetype.to_le_bytes());
        payload.push(i.lod_hint);
        payload.push(i.flags);
        for v in i.pos {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&i.yaw.to_le_bytes());
        payload.extend_from_slice(&i.scale.to_le_bytes());
    }
    payload.extend_from_slice(&chunk.raw_mesh_bytes);
    let checksum = crc32(&payload);

    let mut out = Vec::with_capacity(HEADER_SIZE + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&chunk.header.flags.to_le_bytes());
    out.extend_from_slice(&chunk.header.spline_start_m.to_le_bytes());
    out.extend_from_slice(&chunk.header.spline_end_m.to_le_bytes());
    for v in chunk.header.aabb_min {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in chunk.header.aabb_max {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&chunk.header.vertex_bytes.to_le_bytes());
    out.extend_from_slice(&chunk.header.index_bytes.to_le_bytes());
    out.extend_from_slice(&(chunk.instances.len() as u32).to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    debug_assert_eq!(out.len(), HEADER_SIZE - 4);
    out.extend_from_slice(&[0u8; 4]); // réserve alignement 64 octets
    out.extend_from_slice(&payload);
    out
}

/// Décode et valide un paquet `.srwchunk` (sans panique sur données tronquées/corrompues).
pub fn decode_chunk(bytes: &[u8]) -> Result<SrwChunk, &'static str> {
    if bytes.len() < HEADER_SIZE {
        return Err("srwchunk trop court");
    }
    if bytes[0..4] != MAGIC {
        return Err("magic SRWC invalide");
    }
    let r_u32 = |o: usize| u32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);
    let r_f32 = |o: usize| f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]);

    let version = r_u32(4);
    if version != VERSION {
        return Err("version SRWC non supportée");
    }
    let instance_count = r_u32(52) as usize;
    let expected_crc = r_u32(56);
    let payload = &bytes[HEADER_SIZE..];
    let inst_bytes = instance_count.checked_mul(24).ok_or("dépassement instance_count")?;
    if payload.len() < inst_bytes {
        return Err("payload instances tronqué");
    }
    if crc32(payload) != expected_crc {
        return Err("checksum CRC32 invalide");
    }

    let mut instances = Vec::with_capacity(instance_count);
    for k in 0..instance_count {
        let b = &payload[k * 24..(k + 1) * 24];
        let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        instances.push(PackedInstance {
            archetype: u16::from_le_bytes([b[0], b[1]]),
            lod_hint: b[2],
            flags: b[3],
            pos: [f(4), f(8), f(12)],
            yaw: f(16),
            scale: f(20),
        });
    }

    Ok(SrwChunk {
        header: ChunkHeader {
            version,
            flags: r_u32(8),
            spline_start_m: r_f32(12),
            spline_end_m: r_f32(16),
            aabb_min: [r_f32(20), r_f32(24), r_f32(28)],
            aabb_max: [r_f32(32), r_f32(36), r_f32(40)],
            vertex_bytes: r_u32(44),
            index_bytes: r_u32(48),
            instance_count: instance_count as u32,
            crc32: expected_crc,
        },
        instances,
        raw_mesh_bytes: payload[inst_bytes..].to_vec(),
    })
}

/// Retourne `true` si un chunk est dans la fenêtre de préchargement directionnel.
#[inline]
pub fn in_prefetch_window(
    header: &ChunkHeader,
    car_distance_m: f32,
    budget: &UploadBudget,
) -> bool {
    header.spline_end_m >= car_distance_m - budget.evict_behind_m
        && header.spline_start_m <= car_distance_m + budget.prefetch_ahead_m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_crc_validation() {
        let chunk = SrwChunk {
            header: ChunkHeader {
                version: VERSION,
                flags: 1,
                spline_start_m: 100.0,
                spline_end_m: 228.0,
                aabb_min: [-40.0, 0.0, 100.0],
                aabb_max: [40.0, 35.0, 228.0],
                vertex_bytes: 1024,
                index_bytes: 512,
                instance_count: 1,
                crc32: 0,
            },
            instances: vec![PackedInstance {
                archetype: 3,
                lod_hint: 2,
                flags: 0,
                pos: [12.5, 4.0, 150.0],
                yaw: 1.25,
                scale: 1.1,
            }],
            raw_mesh_bytes: vec![1, 2, 3, 4],
        };
        let encoded = encode_chunk(&chunk);
        let decoded = decode_chunk(&encoded).expect("décodage valide");
        assert_eq!(decoded.instances, chunk.instances);
        assert_eq!(decoded.raw_mesh_bytes, chunk.raw_mesh_bytes);

        let mut corrupt = encoded;
        *corrupt.last_mut().unwrap() ^= 0xFF;
        assert!(decode_chunk(&corrupt).is_err());
    }
}
