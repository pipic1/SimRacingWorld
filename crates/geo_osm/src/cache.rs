use crate::{Config, GeoError};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

pub(crate) const DAY: Duration = Duration::from_secs(86_400);

pub(crate) struct Entry<'a> {
    /// Sous-dossier du cache.
    pub category: &'static str,
    /// Identifie la requête, serveur compris si la réponse en dépend.
    pub key: &'a str,
    pub ttl: Duration,
    /// Rejette une réponse inutilisable, qu'elle vienne du cache ou du réseau.
    pub check: fn(&[u8]) -> Result<(), GeoError>,
}

/// Contenu du cache s'il est frais, sinon du réseau, sinon du cache périmé.
pub(crate) fn get_or_fetch(
    cfg: &Config,
    entry: Entry<'_>,
    fetch: impl FnOnce() -> Result<Vec<u8>, GeoError>,
) -> Result<Vec<u8>, GeoError> {
    let path =
        cfg.cache_dir.join(entry.category).join(format!("{:032x}", fnv128(entry.key.as_bytes())));
    let cached = fs::read(&path).ok().filter(|b| (entry.check)(b).is_ok());
    let fresh = age(&path).is_some_and(|a| a < entry.ttl);
    if cfg.offline || (fresh && cached.is_some()) {
        return cached.ok_or(GeoError::Offline);
    }
    match fetch().and_then(|b| (entry.check)(&b).map(|()| b)) {
        Ok(bytes) => {
            // Un cache inaccessible (disque plein…) ne doit pas faire perdre la donnée.
            if let Err(e) = write_atomic(&path, &bytes) {
                log::warn!("cache non écrit ({}) : {e}", path.display());
            }
            Ok(bytes)
        }
        Err(e) => match cached {
            Some(bytes) => {
                log::warn!("{e} ; réutilisation d'une copie périmée");
                Ok(bytes)
            }
            None => Err(e),
        },
    }
}

fn age(path: &Path) -> Option<Duration> {
    // Une date future (horloge reculée) compte comme périmée.
    fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp: PathBuf = path.with_extension(format!("{}-{n}.tmp", std::process::id()));
    fs::write(&tmp, bytes).and_then(|()| fs::rename(&tmp, path)).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// FNV-1a 128 bits : stable d'une version de Rust à l'autre, contrairement au hacheur std.
fn fnv128(data: &[u8]) -> u128 {
    data.iter().fold(0x6c62272e07bb014262b821756295c58d, |h, b| {
        (h ^ *b as u128).wrapping_mul(0x0000000001000000000000000000013b)
    })
}
