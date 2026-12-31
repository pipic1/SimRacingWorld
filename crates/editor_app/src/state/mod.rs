//! État de l'éditeur, sans aucun type d'interface : l'UI le lit et émet des [`Command`].

mod document;
mod presets;
mod preview;
mod relief;
mod settings;
mod tasks;
mod tiles;
mod view;

pub use document::{Document, Edit, GeoData, Info};
pub use presets::{CIRCUIT, PRESETS};

/// Coordonnées du Circuit de Charade (Saint-Genès-Champanelle, Puy-de-Dôme).
pub const CHARADE: LatLon = LatLon { lat: 45.7475, lon: 3.0385 };
pub use preview::Preview;
pub use settings::{BaseMap, Settings, TrackColor};
pub use tasks::{ExportKind, ExportRequest, Job, JobKind, safe_name};
pub use tiles::{Layer, Pixels, TileKey, TilePool};
pub use view::{MapView, from_mercator, mercator};

use crate::platform::{self, Engine, Pick};
use preview::PreviewWorker;
use relief::Scene;
use settings::Session;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tasks::Disk;
use track_core::*;

const SYNC_DELAY: Duration = Duration::from_millis(600);
const AUTOSAVE_DELAY: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Selection {
    #[default]
    None,
    Point(usize),
    Prop(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Ajoute et insère des points.
    #[default]
    Draw,
    /// Déplace la carte et sélectionne, sans rien créer.
    Browse,
    Place(PropKind),
}

/// Intentions de l'utilisateur. Seules les [`Command::Edit`] modifient le projet.
#[derive(Debug, Clone)]
pub enum Command {
    Edit(Edit),
    /// Fin de geste : la modification suivante sera une nouvelle étape d'annulation.
    Seal,
    Undo,
    Redo,
    /// Point ajouté en bout de tracé, en suivant les routes si l'option est active.
    Extend(LatLon),
    /// Point inséré sur l'axe, à cette distance du départ.
    InsertAt(f32),
    SnapTrack,
    /// Active/désactive l'adaptation globale des largeurs de tout le tracé/circuit au satellite.
    SetMatchRoadWidthFromSatellite(bool),
    /// Recalcule la largeur de l'ensemble des points du tracé/circuit depuis la photo satellite.
    MatchRoadWidthFromSatellite,
    /// Recherche les circuits OSM (`highway=raceway`) autour du centre de la carte.
    FindOsmCircuits,
    /// Centre sur le Circuit de Charade et lance son import OSM en un clic.
    OpenCharade,
    /// Charge directement un circuit OSM trouvé dans le panneau Tracé.
    ImportOsmCircuit(geo_osm::OsmCircuit),
    DeleteSelection,
    Select(Selection),
    SetTool(Tool),
    Configure(Settings),
    New {
        name: String,
        origin: LatLon,
    },
    Demo,
    Open(PathBuf),
    /// Importe une trace GPS `.gpx` en nouveau projet éditable.
    ImportGpx(PathBuf),
    /// Ouvre une copie sans nom : le fichier d'exemple n'est jamais réécrit.
    OpenExample(PathBuf),
    Save,
    SaveTo(PathBuf),
    Browse(Pick, String),
    Fit,
    Center(LatLon),
    Download,
    Launch,
    Export(ExportRequest),
    Cancel(u64),
    RetryTiles,
    DismissNotice(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
    until: Instant,
}

/// Résultats des threads de fond.
pub enum Event {
    Preview(Box<Preview>),
    Tile(TileKey, Pixels),
    Opened { path: PathBuf, example: bool, result: Result<Box<TrackProject>, String> },
    ImportedGpx { path: PathBuf, result: Result<Box<TrackProject>, String> },
    Saved { path: PathBuf, revision: u64, document: u64, result: Result<(), String> },
    Session(Result<(), String>),
    Autosave(Result<(), String>),
    Picked(Pick, Option<PathBuf>),
    Task { id: u64, outcome: tasks::Outcome },
    Wake,
}

/// Canal vers l'état, qui réveille l'interface à chaque message.
#[derive(Clone)]
pub struct Outbox {
    tx: mpsc::Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Outbox {
    pub fn new(tx: mpsc::Sender<Event>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { tx, wake }
    }

    /// `false` quand l'application se ferme.
    pub fn send(&self, e: Event) -> bool {
        let alive = self.tx.send(e).is_ok();
        (self.wake)();
        alive
    }

    pub fn wake(&self) {
        (self.wake)();
    }
}

pub struct Editor {
    pub doc: Document,
    /// Change à chaque document ouvert.
    doc_id: u64,
    pub settings: Settings,
    pub selection: Selection,
    pub tool: Tool,
    pub view: MapView,
    /// Recadrage demandé, exécuté quand la taille de la carte est connue.
    pub fit_pending: bool,
    pub preview: Option<Preview>,
    /// Distance survolée sur la carte ou le profil.
    pub hover: Option<f32>,
    /// Même donnée relevée pendant l'image en cours, affichée à la suivante.
    pub next_hover: Option<f32>,
    pub notices: Vec<Notice>,
    pub jobs: Vec<Job>,
    /// Circuits OSM (`highway=raceway`) trouvés lors de la dernière recherche.
    pub osm_circuits: Vec<geo_osm::OsmCircuit>,
    pub tiles: TilePool,
    /// Dossier choisi pour l'export, à relever par la boîte de dialogue.
    pub export_folder: Option<PathBuf>,
    scene_id: u64,
    engine: Engine,
    engine_running: bool,
    pending_launch: bool,
    auto_download_done: Option<u64>,
    route_queue: VecDeque<LatLon>,
    requested: Option<u64>,
    sync_at: Option<Instant>,
    autosave_at: Option<Instant>,
    worker: PreviewWorker,
    geo: Arc<GeoData>,
    disk: Disk,
    out: Outbox,
    inbox: mpsc::Receiver<Event>,
    next_job: u64,
}

fn autosave_path() -> PathBuf {
    platform::data_dir().join("reprise.rallyproj")
}

fn session_file() -> PathBuf {
    platform::data_dir().join("reprise.json")
}

impl Editor {
    /// Reprend la session précédente, ou la démo au premier lancement.
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>, open: Option<PathBuf>) -> Self {
        let session: Session = std::fs::read(session_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let restored = if open.is_some() { None } else { TrackProject::load(autosave_path()).ok() };
        let doc = match restored {
            Some(p) => Document::new(p, session.path, !session.dirty, 1),
            None => Document::new(demo_project(), None, true, 1),
        };
        let mut editor = Self::new(doc, session.settings, wake, tasks::tile_fetcher());
        if let Some(path) = open {
            editor.run(Command::Open(path));
        }
        editor
    }

    fn new(
        doc: Document,
        settings: Settings,
        wake: Arc<dyn Fn() + Send + Sync>,
        fetch: Arc<tiles::FetchTile>,
    ) -> Self {
        let (tx, inbox) = mpsc::channel();
        let out = Outbox::new(tx, wake);
        let mut editor = Self {
            view: MapView::new(doc.project().origin, 15.0),
            doc,
            doc_id: 0,
            settings,
            selection: Selection::None,
            tool: Tool::Draw,
            fit_pending: true,
            preview: None,
            hover: None,
            next_hover: None,
            notices: Vec::new(),
            jobs: Vec::new(),
            osm_circuits: Vec::new(),
            tiles: TilePool::spawn(fetch, out.clone()),
            export_folder: None,
            scene_id: 0,
            engine: Engine::default(),
            engine_running: false,
            pending_launch: false,
            auto_download_done: None,
            route_queue: VecDeque::new(),
            requested: None,
            sync_at: None,
            autosave_at: None,
            worker: PreviewWorker::spawn(out.clone()),
            geo: Arc::default(),
            disk: Disk::spawn(),
            out,
            inbox,
            next_job: 0,
        };
        editor.refresh();
        editor
    }

    pub fn project(&self) -> &TrackProject {
        self.doc.project()
    }

    /// Identifiant du fond de carte local à jour.
    pub fn scene_id(&self) -> u64 {
        self.scene_id
    }

    pub fn engine_running(&self) -> bool {
        self.engine_running
    }

    pub fn is_busy(&self, kind: JobKind) -> bool {
        self.jobs.iter().any(|j| j.kind == kind)
    }

    /// Problèmes bloquants connus : ni lancement ni export.
    pub fn has_errors(&self) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|p| p.issues.iter().any(|i| i.severity == Severity::Error))
    }

    pub fn title(&self) -> String {
        let name = self.project().name.trim();
        let name = if name.is_empty() { "Sans nom" } else { name };
        format!("{name}{}", if self.doc.is_dirty() { " •" } else { "" })
    }

    pub fn notify(&mut self, kind: NoticeKind, text: impl Into<String>) {
        let text = text.into();
        let seconds = if kind == NoticeKind::Info { 5 } else { 10 };
        self.notices.retain(|n| n.text != text);
        self.notices.push(Notice {
            kind,
            text,
            until: Instant::now() + Duration::from_secs(seconds),
        });
        if self.notices.len() > 4 {
            self.notices.remove(0);
        }
    }

    pub fn run(&mut self, command: Command) {
        match command {
            Command::Edit(edit) => self.edit(edit),
            Command::Seal => self.doc.seal(),
            Command::Undo => {
                self.doc.undo();
            }
            Command::Redo => {
                self.doc.redo();
            }
            Command::Extend(pos) => self.extend(pos),
            Command::InsertAt(distance) => self.insert_at(distance),
            Command::SnapTrack => self.snap_track(),
            Command::SetMatchRoadWidthFromSatellite(on) => {
                self.set_match_road_width_from_satellite(on)
            }
            Command::MatchRoadWidthFromSatellite => self.match_road_width_from_satellite(),
            Command::FindOsmCircuits => self.find_osm_circuits(),
            Command::OpenCharade => self.open_charade(),
            Command::ImportOsmCircuit(circuit) => self.import_osm_circuit(circuit),
            Command::DeleteSelection => match self.selection {
                Selection::Point(i) => self.edit(Edit::DeletePoint(i)),
                Selection::Prop(i) => self.edit(Edit::DeleteProp(i)),
                Selection::None => {}
            },
            Command::Select(s) => self.selection = s,
            Command::SetTool(t) => self.tool = t,
            Command::Configure(s) => {
                if s.live_sync && !self.settings.live_sync && self.engine_running {
                    self.sync_at = Some(Instant::now());
                }
                self.settings = s;
                self.autosave_at.get_or_insert(Instant::now() + AUTOSAVE_DELAY);
            }
            Command::New { name, origin } => {
                self.replace(TrackProject::new(name, origin), None);
                // Sans relief embarqué, la carte en ligne est le seul repère.
                self.settings.base_map = BaseMap::Osm;
                self.view = MapView { size: self.view.size, ..MapView::new(origin, 14.0) };
                self.fit_pending = false;
            }
            Command::Demo => self.replace(demo_project(), None),
            Command::Open(path) => {
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gpx")) {
                    self.import_gpx(path);
                } else {
                    self.open(path, false);
                }
            }
            Command::ImportGpx(path) => self.import_gpx(path),
            Command::OpenExample(path) => self.open(path, true),
            Command::Save => {
                if let Some(path) = self.doc.path.clone() {
                    self.save_to(path);
                }
            }
            Command::SaveTo(path) => self.save_to(with_extension(path)),
            Command::Browse(pick, name) => {
                let folder = match (&self.doc.path, pick) {
                    (Some(p), Pick::Open | Pick::Save) => p.parent().map(Path::to_owned),
                    _ => None,
                };
                let folder = folder.unwrap_or_else(platform::projects_dir);
                let out = self.out.clone();
                std::thread::spawn(move || {
                    out.send(Event::Picked(pick, platform::browse(pick, &folder, &name)));
                });
            }
            Command::Fit => self.fit_pending = true,
            Command::Center(pos) => self.view.center = mercator(pos),
            Command::Download => self.download(),
            Command::Launch => self.launch(),
            Command::Export(request) => self.export(request),
            Command::Cancel(id) => self.jobs.retain(|j| j.id != id),
            Command::RetryTiles => self.tiles.retry(),
            Command::DismissNotice(i) => {
                if i < self.notices.len() {
                    self.notices.remove(i);
                }
            }
        }
        self.refresh();
    }

    fn open(&self, path: PathBuf, example: bool) {
        let out = self.out.clone();
        std::thread::spawn(move || {
            let result = TrackProject::load(&path).map(Box::new).map_err(|e| e.to_string());
            out.send(Event::Opened { path, example, result });
        });
    }

    fn import_gpx(&self, path: PathBuf) {
        let out = self.out.clone();
        std::thread::spawn(move || {
            let result = std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|xml| gpx::import_gpx(&xml).map(Box::new).map_err(|e| e.to_string()));
            out.send(Event::ImportedGpx { path, result });
        });
    }

    fn edit(&mut self, edit: Edit) {
        let inserted = match &edit {
            Edit::AppendPoints(p) => Some(self.project().points.len() + p.len() - 1),
            Edit::InsertPoint { index, .. } => Some(*index),
            _ => None,
        };
        let prop = matches!(edit, Edit::AddProp(_)).then_some(self.project().props.len());
        let index = match (&edit, self.selection) {
            // La sélection suit l'élément quand les rangs changent.
            (Edit::Reverse, Selection::Point(i)) => self.project().points.len().checked_sub(i + 1),
            (Edit::SetStart(s), Selection::Point(i)) => {
                let n = self.project().points.len();
                Some((i + n - s.min(&n)) % n.max(1))
            }
            // Après suppression, le voisin précédent reste sélectionné.
            (Edit::DeletePoint(d), Selection::Point(i)) if *d <= i && i > 0 => Some(i - 1),
            _ => None,
        };
        let removed_prop = matches!(edit, Edit::DeleteProp(_));
        if !self.doc.apply(edit) {
            return;
        }
        if let Some(i) = inserted.or(index) {
            self.selection = Selection::Point(i);
        } else if let Some(i) = prop {
            self.selection = Selection::Prop(i);
        } else if removed_prop {
            self.selection = Selection::None;
        }
    }

    fn extend(&mut self, pos: LatLon) {
        let points = &self.project().points;
        if !self.settings.follow_roads || points.is_empty() {
            let last = points.last().copied().unwrap_or_default();
            let point =
                SplinePoint { width: last.width, surface: last.surface, ..SplinePoint::new(pos) };
            return self.edit(Edit::AppendPoints(vec![point]));
        }
        self.route_queue.push_back(pos);
        self.route_next();
    }

    /// Un seul itinéraire à la fois : le suivant part de l'arrivée du précédent.
    fn route_next(&mut self) {
        if self.is_busy(JobKind::Route) {
            return;
        }
        let Some(to) = self.route_queue.pop_front() else { return };
        let Some(from) = self.project().points.last().map(|p| p.pos) else {
            return self.edit(Edit::AppendPoints(vec![SplinePoint::new(to)]));
        };
        let geo = Arc::clone(&self.geo);
        self.start_task(JobKind::Route, "Recherche de l'itinéraire", move |_| {
            tasks::route(&geo, &[from, to]).map(|path| tasks::Output::Route { path, from, to })
        });
    }

    fn snap_track(&mut self) {
        let p = self.project();
        let mut waypoints: Vec<_> = p.points.iter().map(|p| p.pos).collect();
        if p.closed {
            waypoints.extend(waypoints.first().copied());
        }
        if waypoints.len() < 2 || self.is_busy(JobKind::Route) {
            return;
        }
        let (geo, revision) = (Arc::clone(&self.geo), self.doc.revision());
        self.start_task(JobKind::Route, "Recalage sur les routes", move |_| {
            tasks::route(&geo, &waypoints).map(|path| tasks::Output::Snapped { path, revision })
        });
    }

    fn find_osm_circuits(&mut self) {
        if self.is_busy(JobKind::Route) {
            return;
        }
        let center = from_mercator(self.view.center);
        self.osm_circuits.clear();
        self.start_task(JobKind::Route, "Recherche de circuits OSM", move |_| {
            tasks::find_circuits(center, 4_000.0).map(tasks::Output::Circuits)
        });
    }

    fn open_charade(&mut self) {
        if self.is_busy(JobKind::Route) {
            return;
        }
        self.settings.base_map = BaseMap::Osm;
        self.view = MapView { size: self.view.size, ..MapView::new(CHARADE, 15.0) };
        self.fit_pending = false;
        self.osm_circuits.clear();
        self.start_task(JobKind::Route, "Import OSM — Circuit de Charade", move |_| {
            tasks::find_circuits(CHARADE, 2_500.0).map(tasks::Output::Circuits)
        });
    }

    fn import_osm_circuit(&mut self, circuit: geo_osm::OsmCircuit) {
        let Some(&origin) = circuit.points.first() else { return };
        let mut p = TrackProject::new(circuit.name.clone(), origin);
        p.closed = circuit.closed;
        if circuit.closed {
            p.biome = CIRCUIT;
        }
        p.biome.road_width = circuit.width.clamp(3.0, 12.0);
        p.biome.road_surface = circuit.surface;
        p.points = circuit.points.into_iter().map(SplinePoint::new).collect();
        let count = p.points.len();
        let km = circuit.length_m / 1000.0;
        let kind = if circuit.closed { "Circuit fermé" } else { "Tracé" };
        self.replace(p, None);
        self.doc = Document::new(self.project().clone(), None, false, self.doc.revision());
        self.settings.base_map = BaseMap::Osm;
        self.notify(
            NoticeKind::Info,
            format!(
                "{kind} « {} » importé ({km:.2} km, {count} pts) — téléchargez la zone pour le relief et le décor.",
                circuit.name
            ),
        );
    }

    fn set_match_road_width_from_satellite(&mut self, enabled: bool) {
        self.settings.match_width_from_satellite = enabled;
        self.autosave_at.get_or_insert(Instant::now() + AUTOSAVE_DELAY);
        if enabled {
            if self.project().imagery.is_some() && self.project().points.len() >= 2 {
                self.match_road_width_from_satellite();
            } else {
                self.notify(
                    NoticeKind::Info,
                    "Option activée : la largeur de tout le tracé s'adaptera dès le téléchargement satellite.",
                );
            }
        } else {
            // Réinitialise les largeurs unitaires pour revenir au curseur global sur tout le tracé.
            let mut pts = self.project().points.clone();
            if pts.iter().any(|p| p.width.is_some()) {
                for pt in &mut pts {
                    pt.width = None;
                }
                self.edit(Edit::SetPoints(pts));
                self.notify(
                    NoticeKind::Info,
                    "Largeurs satellite désactivées : retour à la largeur uniforme sur tout le tracé.",
                );
            }
        }
    }

    fn match_road_width_from_satellite(&mut self) {
        if self.project().imagery.is_none() {
            self.notify(
                NoticeKind::Warning,
                "Aucune image satellite dans le projet : téléchargez d'abord la zone.",
            );
            return;
        }
        let Some(report) = world_gen::match_road_widths(self.project()) else {
            self.notify(
                NoticeKind::Warning,
                "Impossible de mesurer la largeur sur l'image satellite (tracé hors cadre ou sous forêt dense).",
            );
            return;
        };
        let total = self.project().points.len();
        let mut pts = self.project().points.clone();
        for (pt, w) in pts.iter_mut().zip(&report.widths) {
            pt.width = Some(*w);
        }
        let mut biome = self.project().biome;
        biome.road_width = report.median;
        self.doc.seal();
        self.edit(Edit::SetBiome(biome));
        self.edit(Edit::SetPoints(pts));
        self.doc.seal();
        self.notify(
            NoticeKind::Info,
            format!(
                "Largeurs adaptées au satellite ({}/{total} pts mesurés) : {:.1} m – {:.1} m (médiane {:.1} m)",
                report.measured, report.min, report.max, report.median
            ),
        );
    }

    /// Le point inséré ne modifie ni la largeur ni le revêtement existants.
    fn insert_at(&mut self, distance: f32) {
        let Some(preview) = self.preview.as_ref().filter(|p| p.revision == self.doc.revision())
        else {
            return;
        };
        let Some(line) = &preview.line else { return };
        let p = self.project();
        let index = preview.insert_index(distance).min(p.points.len());
        let s = line.sample_at(distance);
        let before = p.points[index - 1];
        let after = p.points[index % p.points.len()];
        let start = preview.knots[index - 1];
        let end = preview.knots.get(index).copied().unwrap_or(line.length);
        let t = ((distance - start) / (end - start).max(1e-3)).clamp(0.0, 1.0);
        let point = SplinePoint {
            pos: p.projection().to_latlon([s.pos[0], s.pos[2]]),
            width: if before.width == after.width { before.width } else { Some(s.width) },
            surface: before.surface,
            banking_deg: before.banking_deg.filter(|_| before.banking_deg == after.banking_deg),
            height_offset: before.height_offset + (after.height_offset - before.height_offset) * t,
        };
        self.edit(Edit::InsertPoint { index, point });
    }

    fn replace(&mut self, project: TrackProject, path: Option<PathBuf>) {
        self.doc = Document::new(project, path, true, self.doc.next_revision());
        self.doc_id += 1;
        self.selection = Selection::None;
        self.hover = None;
        self.preview = None;
        self.jobs.clear();
        self.osm_circuits.clear();
        self.route_queue.clear();
        self.fit_pending = true;
        self.view.center = mercator(self.project().origin);
    }

    /// Répercute un changement de contenu sur l'aperçu, le fond et les écritures.
    fn refresh(&mut self) {
        let revision = self.doc.revision();
        if self.requested == Some(revision) {
            return;
        }
        let first = self.requested.replace(revision).is_none();
        let geo_id = self.doc.geo_revision();
        if self.scene_id != geo_id {
            self.scene_id = geo_id;
            self.geo = Arc::new(self.doc.geo());
            let origin = self.project().origin;
            self.tiles.set_scene(Arc::new(Scene::new(geo_id, origin, Arc::clone(&self.geo))));
        }
        self.worker.request(self.doc.skeleton(), revision, Arc::clone(&self.geo));
        let (points, props) = (self.project().points.len(), self.project().props.len());
        match self.selection {
            Selection::Point(i) if i >= points => self.selection = Selection::None,
            Selection::Prop(i) if i >= props => self.selection = Selection::None,
            _ => {}
        }
        if !first {
            let now = Instant::now();
            self.autosave_at = Some(now + AUTOSAVE_DELAY);
            if self.settings.live_sync && self.engine_running {
                self.sync_at = Some(now + SYNC_DELAY);
            }
        }
    }

    /// Relève les résultats des threads ; les tuiles sont rendues à l'appelant.
    pub fn poll(&mut self) -> Vec<(TileKey, Pixels)> {
        let mut tiles = Vec::new();
        while let Ok(event) = self.inbox.try_recv() {
            match event {
                Event::Wake => {}
                Event::Tile(key, pixels) => tiles.push((key, pixels)),
                Event::Preview(p) => {
                    // Un aperçu en retard d'un geste reste préférable à rien.
                    if p.revision > self.preview.as_ref().map_or(0, |q| q.revision)
                        || p.revision == self.doc.revision()
                    {
                        self.preview = Some(*p);
                    }
                }
                Event::Opened { path, example, result } => match result {
                    Ok(p) if example => self.replace(*p, None),
                    Ok(p) => {
                        self.settings.remember(path.clone());
                        self.replace(*p, Some(path));
                    }
                    Err(e) => {
                        self.settings.recent.retain(|p| *p != path);
                        let name = file_name(&path);
                        self.notify(NoticeKind::Error, format!("« {name} » illisible : {e}"));
                    }
                },
                Event::ImportedGpx { path, result } => match result {
                    Ok(p) => {
                        let count = p.points.len();
                        self.replace(*p, None);
                        self.doc =
                            Document::new(self.project().clone(), None, false, self.doc.revision());
                        self.settings.base_map = BaseMap::Osm;
                        self.notify(
                            NoticeKind::Info,
                            format!(
                                "Trace GPX importée ({count} points) — téléchargez la zone pour le relief et le décor."
                            ),
                        );
                    }
                    Err(e) => {
                        let name = file_name(&path);
                        self.notify(NoticeKind::Error, format!("GPX « {name} » refusé : {e}"));
                    }
                },
                Event::Saved { path, revision, document, result } => match result {
                    Ok(()) => {
                        self.notify(NoticeKind::Info, format!("Enregistré : {}", file_name(&path)));
                        self.settings.remember(path.clone());
                        if document == self.doc_id {
                            self.doc.mark_saved(revision);
                            self.doc.path = Some(path);
                        }
                        self.autosave_at = Some(Instant::now());
                    }
                    Err(e) => {
                        self.notify(NoticeKind::Error, format!("Échec d'enregistrement : {e}"))
                    }
                },
                Event::Session(Err(e)) => {
                    self.notify(NoticeKind::Error, format!("Synchronisation impossible : {e}"));
                }
                Event::Session(Ok(())) => {}
                Event::Autosave(Err(e)) => {
                    self.notify(NoticeKind::Warning, format!("Sauvegarde automatique : {e}"));
                }
                Event::Autosave(Ok(())) => {}
                Event::Picked(_, None) => {}
                Event::Picked(Pick::Open, Some(p)) => self.run(Command::Open(p)),
                Event::Picked(Pick::ImportGpx, Some(p)) => self.run(Command::ImportGpx(p)),
                Event::Picked(Pick::Save, Some(p)) => self.run(Command::SaveTo(p)),
                Event::Picked(Pick::ExportFolder, p) => self.export_folder = p,
                Event::Task { id, outcome } => {
                    // Tâche annulée ou document fermé entre-temps : résultat ignoré.
                    if let Some(i) = self.jobs.iter().position(|j| j.id == id) {
                        let kind = self.jobs.remove(i).kind;
                        self.finish(kind, outcome);
                    }
                }
            }
            self.refresh();
        }
        tiles
    }

    fn finish(&mut self, kind: JobKind, outcome: tasks::Outcome) {
        use tasks::Output;
        match outcome {
            Ok(Output::Area(data)) => {
                let warnings = data.warnings;
                self.edit(Edit::SetGeo(Box::new(data.geo)));
                let p = self.project();
                let relief = match &p.terrain {
                    Some(t) => format!("relief {:.0} m, ", t.cell),
                    None => String::new(),
                };
                let horizon = if p.panorama.is_some() { "horizon, " } else { "" };
                let photo = if p.imagery.is_some() { "photo aérienne, " } else { "" };
                let count = p.features.len();
                let text = format!("Zone à jour : {relief}{horizon}{photo}{count} éléments OSM");
                self.notify(NoticeKind::Info, text);
                for w in warnings {
                    self.notify(NoticeKind::Warning, w);
                }
                if self.settings.match_width_from_satellite && self.project().imagery.is_some() {
                    self.match_road_width_from_satellite();
                }
                if std::mem::take(&mut self.pending_launch) {
                    self.launch_now();
                }
            }
            Ok(Output::Route { path, from, to }) => {
                let default_surface = self.project().biome.road_surface;
                let points = &self.project().points;
                if points.last().map(|p| p.pos) != Some(from) {
                    // Le tracé a changé pendant la recherche : point simple.
                    return self.edit(Edit::AppendPoints(vec![SplinePoint::new(to)]));
                }
                let last = points[points.len() - 1];
                let new = path.into_iter().map(|pt| {
                    let surface = match pt.surface {
                        Some(s) if s != default_surface => Some(s),
                        Some(_) => None,
                        None => last.surface,
                    };
                    SplinePoint { pos: pt.pos, surface, ..last }
                });
                if points.len() == 1 {
                    self.edit(Edit::SetPoints(new.collect()));
                    self.selection = Selection::Point(self.project().points.len() - 1);
                } else {
                    self.edit(Edit::AppendPoints(new.skip(1).collect()));
                }
                self.route_next();
            }
            Ok(Output::Snapped { path, revision }) => {
                if revision != self.doc.revision() {
                    let text = "Le tracé a changé pendant le recalage : relancez-le.";
                    return self.notify(NoticeKind::Warning, text);
                }
                let points = restyle(self.project(), &path);
                self.edit(Edit::SetPoints(points));
                self.selection = Selection::None;
                if self.settings.match_width_from_satellite && self.project().imagery.is_some() {
                    self.match_road_width_from_satellite();
                }
            }
            Ok(Output::Circuits(list)) => {
                if list.is_empty() {
                    self.notify(
                        NoticeKind::Warning,
                        "Aucun circuit OSM (highway=raceway) trouvé dans un rayon de 4 km autour de la carte.",
                    );
                } else if list.len() == 1 {
                    self.import_osm_circuit(list.into_iter().next().unwrap());
                } else {
                    let n = list.len();
                    self.osm_circuits = list;
                    self.notify(
                        NoticeKind::Info,
                        format!("{n} circuits OSM trouvés — choisissez celui à importer dans le panneau Tracé."),
                    );
                }
            }
            Ok(Output::Export { target, report }) => {
                let mo = report.bytes.div_ceil(1_000_000);
                let text = format!("Export terminé ({mo} Mo) : {}", target.display());
                self.notify(NoticeKind::Info, text);
                for w in report.warnings {
                    self.notify(NoticeKind::Warning, w);
                }
            }
            Err(e) => {
                let what = match kind {
                    JobKind::Area => {
                        self.pending_launch = false;
                        "Téléchargement impossible"
                    }
                    JobKind::Route => "Itinéraire introuvable",
                    JobKind::Export => "Échec de l'export",
                };
                self.route_queue.clear();
                self.notify(NoticeKind::Error, format!("{what} : {e}"));
            }
        }
    }

    /// Exécute les actions temporisées ; renvoie le délai avant la prochaine.
    pub fn tick(&mut self, now: Instant, focused: bool) -> Option<Duration> {
        self.engine_running = self.engine.is_running();
        let due = |t: &mut Option<Instant>| t.take_if(|t| *t <= now).is_some();
        if due(&mut self.sync_at) && self.engine_running && !self.has_errors() {
            self.write_session();
        }
        // Un téléphone peut suspendre l'application dès qu'elle quitte l'écran.
        if !focused && self.autosave_at.is_some() {
            self.autosave_at = Some(now);
        }
        if due(&mut self.autosave_at) {
            self.autosave();
        }
        self.notices.retain(|n| n.until > now);
        let notices = self.notices.iter().map(|n| n.until);
        let next = self.sync_at.into_iter().chain(self.autosave_at).chain(notices).min()?;
        Some(next.saturating_duration_since(now))
    }

    fn write_session(&self) {
        let (project, out) = (self.project().clone(), self.out.clone());
        self.disk.run(move || {
            out.send(Event::Session(write(
                &project,
                &platform::session_path(),
                ProjectFormat::Binary,
            )));
        });
    }

    fn autosave(&self) {
        let session = Session {
            settings: self.settings.clone(),
            path: self.doc.path.clone(),
            dirty: self.doc.is_dirty(),
        };
        let (project, out) = (self.project().clone(), self.out.clone());
        self.disk.run(move || {
            let result = write(&project, &autosave_path(), ProjectFormat::Binary).and_then(|()| {
                let json = serde_json::to_vec_pretty(&session).map_err(|e| e.to_string())?;
                std::fs::write(session_file(), json).map_err(|e| e.to_string())
            });
            out.send(Event::Autosave(result));
        });
    }

    /// Dernière sauvegarde avant fermeture ; attend la fin des écritures.
    pub fn shutdown(&mut self) {
        self.autosave();
        self.disk.finish();
    }

    fn save_to(&mut self, path: PathBuf) {
        let format = if self.settings.binary { ProjectFormat::Binary } else { ProjectFormat::Json };
        let (project, out) = (self.project().clone(), self.out.clone());
        let (revision, document) = (self.doc.revision(), self.doc_id);
        self.doc.seal();
        self.disk.run(move || {
            let result = write(&project, &path, format);
            out.send(Event::Saved { path, revision, document, result });
        });
    }

    fn launch(&mut self) {
        if self.has_errors() {
            let text = "Le tracé contient des erreurs : corrigez-les avant de le lancer.";
            return self.notify(NoticeKind::Error, text);
        }
        // Si le tracé n'a ni relief ni photo aérienne, télécharger automatiquement avant de lancer.
        if self.project().terrain.is_none()
            && self.project().points.len() >= 2
            && self.auto_download_done != Some(self.doc.revision())
            && !self.is_busy(JobKind::Area)
        {
            self.pending_launch = true;
            self.auto_download_done = Some(self.doc.revision());
            self.notify(
                NoticeKind::Info,
                "Téléchargement du relief, de la photo aérienne et d'OSM avant lancement…",
            );
            return self.download();
        }
        self.launch_now();
    }

    fn launch_now(&mut self) {
        // Le moteur doit trouver le fichier à son démarrage : écriture immédiate.
        let path = platform::session_path();
        if let Err(e) = write(self.project(), &path, ProjectFormat::Binary) {
            return self.notify(NoticeKind::Error, format!("Session non écrite : {e}"));
        }
        // Sur ordinateur, un moteur ouvert recharge seul ; sur Android il faut l'afficher.
        if self.engine.is_running() && !platform::TOUCH {
            return self.notify(NoticeKind::Info, "Spéciale renvoyée au moteur 3D");
        }
        match self.engine.launch(&path) {
            Ok(()) => {
                self.engine_running = true;
                self.autosave_at = Some(Instant::now());
                self.notify(NoticeKind::Info, "Moteur 3D lancé");
            }
            Err(e) => self.notify(NoticeKind::Error, e),
        }
    }

    fn download(&mut self) {
        if self.is_busy(JobKind::Area) {
            return;
        }
        let mut project = self.doc.skeleton();
        if project.points.is_empty() {
            // Pas encore de tracé : la zone affichée à l'écran sert de repère.
            project.points.push(SplinePoint::new(from_mercator(self.view.center)));
        }
        let previous = Arc::clone(&self.geo);
        self.start_task(JobKind::Area, "Téléchargement de la zone", move |progress| {
            tasks::download(project, &previous, progress).map(tasks::Output::Area)
        });
    }

    fn export(&mut self, request: ExportRequest) {
        if self.is_busy(JobKind::Export) {
            return;
        }
        if self.has_errors() {
            let text = "Le tracé contient des erreurs : corrigez-les avant d'exporter.";
            return self.notify(NoticeKind::Error, text);
        }
        let project = self.project().clone();
        self.start_task(JobKind::Export, "Génération du monde 3D", move |progress| {
            tasks::export(&project, &request, progress)
        });
    }
}

fn write(project: &TrackProject, path: &Path, format: ProjectFormat) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    project.save(path, format).map_err(|e| e.to_string())
}

fn with_extension(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rallyproj")) {
        return path;
    }
    // Pas `set_extension` : « col.v2 » deviendrait « col.rallyproj ».
    let mut name = path.into_os_string();
    name.push(".rallyproj");
    name.into()
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Nouveau tracé dont chaque point reprend les propriétés de l'ancien point le plus proche,
/// tout en appliquant le revêtement OSM détecté sur les chemins/pistes si aucun revêtement
/// manuel n'avait été fixé.
fn restyle(project: &TrackProject, path: &[geo_osm::SnappedPoint]) -> Vec<SplinePoint> {
    let proj = project.projection();
    let default_surface = project.biome.road_surface;
    let old: Vec<_> = project.points.iter().map(|p| (proj.to_local(p.pos), *p)).collect();
    let mut out: Vec<_> = path
        .iter()
        .map(|pt| {
            let [x, z] = proj.to_local(pt.pos);
            let gap = |q: &[f32; 2]| (q[0] - x).hypot(q[1] - z);
            let near = old.iter().min_by(|a, b| gap(&a.0).total_cmp(&gap(&b.0)));
            let base = near.map(|n| n.1).unwrap_or_default();
            let surface = base.surface.or_else(|| pt.surface.filter(|&s| s != default_surface));
            SplinePoint { pos: pt.pos, surface, ..base }
        })
        .collect();
    if project.closed {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        let doc = Document::new(demo_project(), None, true, 1);
        Editor::new(
            doc,
            Settings::default(),
            Arc::new(|| {}),
            Arc::new(|_, _, _, _| Err("hors ligne".into())),
        )
    }

    fn settle(e: &mut Editor) {
        let limit = Instant::now() + Duration::from_secs(20);
        while e.preview.as_ref().map(|p| p.revision) != Some(e.doc.revision()) {
            e.poll();
            assert!(Instant::now() < limit, "aperçu jamais reçu");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn inserting_on_the_line_barely_moves_it_and_keeps_its_surface() {
        let mut e = editor();
        let styled = SplinePoint {
            surface: Some(SurfaceType::Gravel),
            width: Some(8.0),
            ..e.project().points[4]
        };
        e.run(Command::Edit(Edit::SetPoint { index: 4, point: styled }));
        settle(&mut e);
        let p = e.preview.as_ref().unwrap();
        let line = p.line.clone().unwrap();
        let at = (p.knots[4] + p.knots[5]) * 0.5;
        e.run(Command::InsertAt(at));
        assert_eq!(e.selection, Selection::Point(5));
        settle(&mut e);
        let new = e.preview.as_ref().unwrap().line.as_ref().unwrap();
        for d in [at - 20.0, at, at + 20.0] {
            let (a, b) = (line.sample_at(d), new.sample_at(d));
            assert_eq!(a.surface, b.surface);
            assert!((a.width - b.width).abs() < 0.5, "{} {}", a.width, b.width);
            assert!((a.pos[0] - b.pos[0]).hypot(a.pos[2] - b.pos[2]) < 1.5);
        }
    }

    #[test]
    fn selection_follows_points_and_survives_undo() {
        let mut e = editor();
        let n = e.project().points.len();
        let third = e.project().points[2].pos;
        e.run(Command::Select(Selection::Point(2)));
        e.run(Command::Edit(Edit::Reverse));
        assert_eq!(e.selection, Selection::Point(n - 3));
        assert_eq!(e.project().points[n - 3].pos, third);
        e.run(Command::Extend(LatLon::new(45.88, 3.04)));
        assert_eq!(e.selection, Selection::Point(n));
        e.run(Command::Undo);
        assert_eq!(e.selection, Selection::None);
        e.run(Command::Select(Selection::Point(n - 1)));
        e.run(Command::DeleteSelection);
        assert_eq!(e.selection, Selection::Point(n - 2));
        assert_eq!(e.project().points.len(), n - 1);
    }

    #[test]
    fn a_new_project_never_shows_the_previous_preview() {
        let mut e = editor();
        settle(&mut e);
        e.run(Command::New { name: "x".into(), origin: LatLon::new(60.0, 10.0) });
        assert!(e.preview.is_none() && !e.doc.is_dirty());
        settle(&mut e);
        assert!(e.has_errors());
        assert_eq!(e.view.to_latlon([400.0, 300.0]).lat.round(), 60.0);
    }

    #[test]
    fn following_roads_uses_the_embedded_network() {
        let mut e = editor();
        let demo = demo_project();
        let road = |f: &&MapFeature| matches!(f.kind, FeatureKind::Road { .. });
        let longest = demo.features.iter().filter(road).max_by_key(|f| f.geometry.len());
        let road = &longest.expect("la démo contient des routes").geometry;
        let (from, to) = (road[0], road[road.len() - 1]);
        e.run(Command::New { name: "x".into(), origin: from });
        let geo = GeoData { features: demo.features.clone(), ..Default::default() };
        e.run(Command::Edit(Edit::SetGeo(Box::new(geo))));
        e.run(Command::Configure(Settings { follow_roads: true, ..Default::default() }));
        e.run(Command::Extend(from));
        e.run(Command::Extend(to));
        let limit = Instant::now() + Duration::from_secs(20);
        while e.is_busy(JobKind::Route) {
            e.poll();
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(2));
        }
        let points = &e.project().points;
        assert!(points.len() > 2, "{:?}", e.notices);
        let proj = e.project().projection();
        let ([x, z], [u, v]) = (proj.to_local(to), proj.to_local(points[points.len() - 1].pos));
        assert!((x - u).hypot(z - v) < 5.0);
    }

    #[test]
    fn extension_is_added_without_cutting_dotted_names() {
        let f = |s: &str| with_extension(s.into()).to_string_lossy().into_owned();
        assert_eq!(f("col.v2"), "col.v2.rallyproj");
        assert_eq!(f("a.RallyProj"), "a.RallyProj");
    }
}
