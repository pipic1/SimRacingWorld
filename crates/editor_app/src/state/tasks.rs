//! Tâches longues : réseau, génération et écriture disque.

use super::{Editor, Event, GeoData, tiles::FetchTile};
use crate::platform;
use exporters::{ExportOptions, ExportReport};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use track_core::{LatLon, TrackProject};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Area,
    Route,
    Export,
}

pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    status: Arc<Mutex<Status>>,
}

#[derive(Clone)]
pub struct Status {
    pub label: String,
    /// 0 à 1 ; `None` = durée inconnue.
    pub fraction: Option<f32>,
}

fn lock(m: &Mutex<Status>) -> MutexGuard<'_, Status> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Job {
    pub fn status(&self) -> Status {
        lock(&self.status).clone()
    }
}

pub type Progress<'a> = &'a dyn Fn(&str, Option<f32>);

pub struct Area {
    pub geo: GeoData,
    pub warnings: Vec<String>,
}

pub enum Output {
    Area(Area),
    /// Prolongement du tracé de `from` à `to`.
    Route {
        path: Vec<geo_osm::SnappedPoint>,
        from: LatLon,
        to: LatLon,
    },
    Snapped {
        path: Vec<geo_osm::SnappedPoint>,
        revision: u64,
    },
    /// Circuits OSM (`highway=raceway`) découverts autour de la vue carte.
    Circuits(Vec<geo_osm::OsmCircuit>),
    Export {
        target: PathBuf,
        report: ExportReport,
    },
}

pub type Outcome = Result<Output, String>;

impl Editor {
    pub(super) fn start_task(
        &mut self,
        kind: JobKind,
        label: &str,
        work: impl FnOnce(Progress) -> Outcome + Send + 'static,
    ) {
        self.next_job += 1;
        let id = self.next_job;
        let status = Arc::new(Mutex::new(Status { label: label.into(), fraction: None }));
        self.jobs.push(Job { id, kind, status: Arc::clone(&status) });
        let out = self.out.clone();
        std::thread::spawn(move || {
            let waker = out.clone();
            let report = move |label: &str, fraction| {
                *lock(&status) = Status { label: label.into(), fraction };
                waker.wake();
            };
            // Une panne interne doit clore la tâche, pas la laisser tourner à l'écran.
            let run = std::panic::AssertUnwindSafe(|| work(&report));
            let outcome = std::panic::catch_unwind(run)
                .unwrap_or_else(|_| Err("erreur interne (voir le journal)".into()));
            out.send(Event::Task { id, outcome });
        });
    }
}

/// Écritures disque dans l'ordre des demandes.
pub struct Disk {
    tx: Option<mpsc::Sender<Box<dyn FnOnce() + Send>>>,
    thread: Option<JoinHandle<()>>,
}

impl Disk {
    pub fn spawn() -> Self {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let thread = std::thread::spawn(move || rx.iter().for_each(|f| f()));
        Self { tx: Some(tx), thread: Some(thread) }
    }

    pub fn run(&self, f: impl FnOnce() + Send + 'static) {
        if let Some(tx) = &self.tx {
            // Échec seulement si le thread a paniqué : rien à écrire de plus.
            let _ = tx.send(Box::new(f));
        }
    }

    pub fn finish(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn tile_fetcher() -> Arc<FetchTile> {
    let source = geo_osm::TileSource::new(&platform::geo_config());
    Arc::new(move |layer, z, x, y| {
        let res = match layer {
            super::tiles::Layer::Satellite => source.fetch_satellite(z, x, y),
            _ => source.fetch(z, x, y),
        };
        res.map_err(|e| e.to_string())
    })
}

/// Relief, photo aérienne et OSM autour du tracé ; une partie indisponible garde sa version précédente.
pub fn download(
    mut project: TrackProject,
    previous: &GeoData,
    progress: Progress,
) -> Result<Area, String> {
    let report = |p: geo_osm::Progress| progress(p.label(), Some(p.fraction));
    let mut data = geo_osm::download_area(&platform::geo_config(), &project, &report)
        .map_err(|e| e.to_string())?;
    let warnings = std::mem::take(&mut data.warnings);
    project.terrain = previous.terrain.clone();
    project.panorama = previous.panorama.clone();
    project.imagery = previous.imagery.clone();
    project.features = previous.features.clone();
    project.attributions = previous.attributions.clone();
    data.apply(&mut project);
    let TrackProject { terrain, panorama, imagery, features, attributions, .. } = project;
    Ok(Area { geo: GeoData { terrain, panorama, imagery, features, attributions }, warnings })
}

pub fn route(geo: &GeoData, waypoints: &[LatLon]) -> Result<Vec<geo_osm::SnappedPoint>, String> {
    geo_osm::snap_route_styled(&platform::geo_config(), &geo.features, waypoints)
        .map_err(|e| e.to_string())
}

pub fn find_circuits(center: LatLon, radius_m: f32) -> Result<Vec<geo_osm::OsmCircuit>, String> {
    geo_osm::fetch_circuits(&platform::geo_config(), center, radius_m).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Gltf,
    Assetto,
}

#[derive(Debug, Clone)]
pub struct ExportRequest {
    pub kind: ExportKind,
    pub folder: PathBuf,
    pub options: ExportOptions,
}

pub fn export(project: &TrackProject, request: &ExportRequest, progress: Progress) -> Outcome {
    let world = world_gen::generate(project).map_err(|e| e.to_string())?;
    progress("Écriture des fichiers", None);
    std::fs::create_dir_all(&request.folder).map_err(|e| e.to_string())?;
    let (folder, options) = (&request.folder, &request.options);
    let report = match request.kind {
        ExportKind::Gltf => {
            let path = folder.join(format!("{}.glb", safe_name(&project.name)));
            exporters::gltf::export_project_glb(project, &world, options, &path)
        }
        ExportKind::Assetto => exporters::assetto::export(project, &world, options, folder),
    }
    .map_err(|e| e.to_string())?;
    let target = match (request.kind, report.files.first()) {
        (ExportKind::Gltf, Some(f)) => f.clone(),
        // Le circuit a son propre sous-dossier, où se trouve le fichier principal.
        (ExportKind::Assetto, Some(f)) => f.parent().unwrap_or(folder).to_owned(),
        (_, None) => folder.clone(),
    };
    Ok(Output::Export { target, report })
}

/// Nom de fichier accepté par tous les systèmes.
pub fn safe_name(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    let s = s.trim_matches(['.', ' ']);
    if s.is_empty() { "speciale".into() } else { s.into() }
}
