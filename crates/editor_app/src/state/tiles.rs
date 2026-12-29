//! Tuiles de la carte, chargées ou dessinées par de petits groupes de threads.

use super::{Event, Outbox, relief::Scene};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Image RGBA 8 bits opaque.
#[derive(Default)]
pub struct Pixels {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Layer {
    Osm,
    Satellite,
    /// Dessin local d'une [`Scene`], à `px` pixels de côté.
    Relief {
        scene: u64,
        dark: bool,
        px: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub layer: Layer,
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileKey {
    /// Ancêtre `up` niveaux plus haut.
    pub fn parent(self, up: u8) -> Option<Self> {
        let z = self.z.checked_sub(up)?;
        Some(Self { z, x: self.x >> up, y: self.y >> up, ..self })
    }
}

pub type FetchTile = dyn Fn(Layer, u8, u32, u32) -> Result<Vec<u8>, String> + Send + Sync;

/// Délai avant de redemander une tuile en échec.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Queue {
    osm: Vec<TileKey>,
    relief: Vec<TileKey>,
    busy: HashSet<TileKey>,
    scene: Option<Arc<Scene>>,
    failed: HashMap<TileKey, Instant>,
    /// Dernière erreur réseau, effacée au premier succès.
    error: Option<String>,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct TilePool(Arc<Shared>);

impl TilePool {
    pub fn spawn(fetch: Arc<FetchTile>, out: Outbox) -> Self {
        let shared =
            Arc::new(Shared { queue: Mutex::new(Queue::default()), ready: Condvar::new() });
        // Groupes séparés : un réseau lent ne retarde jamais le fond local.
        for (osm, count) in [(true, 3), (false, 2)] {
            for _ in 0..count {
                let (shared, fetch, out) = (Arc::clone(&shared), Arc::clone(&fetch), out.clone());
                std::thread::spawn(move || worker(&shared, osm, &*fetch, &out));
            }
        }
        Self(shared)
    }

    pub fn set_scene(&self, scene: Arc<Scene>) {
        self.0.lock().scene = Some(scene);
    }

    /// Remplace la file d'attente par les tuiles visibles manquantes, par priorité.
    pub fn want(&self, tiles: impl IntoIterator<Item = TileKey>) {
        let mut q = self.0.lock();
        q.osm.clear();
        q.relief.clear();
        q.failed.retain(|_, t| t.elapsed() < RETRY);
        for t in tiles {
            if q.busy.contains(&t) || q.failed.contains_key(&t) {
                continue;
            }
            match t.layer {
                Layer::Osm | Layer::Satellite => q.osm.push(t),
                Layer::Relief { .. } => q.relief.push(t),
            }
        }
        // Les threads dépilent par la fin.
        q.osm.reverse();
        q.relief.reverse();
        drop(q);
        self.0.ready.notify_all();
    }

    pub fn network_error(&self) -> Option<String> {
        self.0.lock().error.clone()
    }

    pub fn retry(&self) {
        let mut q = self.0.lock();
        q.failed.clear();
        q.error = None;
    }
}

fn worker(shared: &Shared, osm: bool, fetch: &FetchTile, out: &Outbox) {
    loop {
        let (key, scene) = {
            let mut q = shared.lock();
            loop {
                let next = if osm { q.osm.pop() } else { q.relief.pop() };
                match next {
                    Some(k) => {
                        q.busy.insert(k);
                        break (k, q.scene.clone());
                    }
                    None => q = shared.ready.wait(q).unwrap_or_else(|e| e.into_inner()),
                }
            }
        };
        let result = match key.layer {
            Layer::Osm | Layer::Satellite => {
                fetch(key.layer, key.z, key.x, key.y).and_then(|b| decode(&b)).map(Some)
            }
            Layer::Relief { scene: id, dark, px } => {
                Ok(scene.filter(|s| s.id == id).map(|s| s.render(key.z, key.x, key.y, px, dark)))
            }
        };
        let mut q = shared.lock();
        q.busy.remove(&key);
        let event = match result {
            Ok(image) => {
                if osm {
                    q.error = None;
                }
                image.map(|i| Event::Tile(key, i))
            }
            Err(e) => {
                log::debug!("tuile {key:?} : {e}");
                q.failed.insert(key, Instant::now());
                // Une seule notification : l'interface redessine l'avertissement.
                q.error.replace(e).is_none().then_some(Event::Wake)
            }
        };
        drop(q);
        if event.is_some_and(|e| !out.send(e)) {
            return;
        }
    }
}

fn decode(bytes: &[u8]) -> Result<Pixels, String> {
    let img =
        image::load_from_memory(bytes).map_err(|e| format!("image illisible : {e}"))?.into_rgba8();
    Ok(Pixels { size: [img.width(), img.height()], rgba: img.into_raw() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn failures_are_reported_once_and_not_hammered() {
        let calls = Arc::new(Mutex::new(0));
        let counter = Arc::clone(&calls);
        let (tx, rx) = mpsc::channel();
        let pool = TilePool::spawn(
            Arc::new(move |_, _, _, _| {
                *counter.lock().unwrap() += 1;
                Err("hors ligne".into())
            }),
            Outbox::new(tx, Arc::new(|| {})),
        );
        let key = TileKey { layer: Layer::Osm, z: 3, x: 1, y: 1 };
        pool.want([key]);
        assert!(matches!(rx.recv_timeout(Duration::from_secs(5)), Ok(Event::Wake)));
        for _ in 0..5 {
            pool.want([key]);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*calls.lock().unwrap(), 1);
        assert_eq!(pool.network_error().as_deref(), Some("hors ligne"));
    }
}
