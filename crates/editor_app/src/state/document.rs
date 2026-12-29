//! Document ouvert : seul endroit où le projet est modifié, toujours par une [`Edit`].

use std::path::PathBuf;
use track_core::*;

const MAX_UNDO: usize = 200;

/// Modification annulable du projet.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    AppendPoints(Vec<SplinePoint>),
    InsertPoint {
        index: usize,
        point: SplinePoint,
    },
    /// Remplace tout le tracé (recalage sur les routes).
    SetPoints(Vec<SplinePoint>),
    MovePoint {
        index: usize,
        pos: LatLon,
    },
    SetPoint {
        index: usize,
        point: SplinePoint,
    },
    DeletePoint(usize),
    Reverse,
    SetClosed(bool),
    /// Fait commencer un circuit fermé à ce point.
    SetStart(usize),
    SetBiome(BiomeSettings),
    SetElevation(ElevationProfile),
    SetInfo(Info),
    SetSeed(u64),
    AddProp(PlacedProp),
    SetProp {
        index: usize,
        prop: PlacedProp,
    },
    DeleteProp(usize),
    SetGeo(Box<GeoData>),
}

/// Champs descriptifs du projet.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Info {
    pub name: String,
    pub author: String,
    pub description: String,
    pub country: String,
    pub region: String,
}

impl Info {
    pub fn of(p: &TrackProject) -> Self {
        Self {
            name: p.name.clone(),
            author: p.author.clone(),
            description: p.description.clone(),
            country: p.country.clone(),
            region: p.region.clone(),
        }
    }

    fn write(self, p: &mut TrackProject) {
        p.name = self.name;
        p.author = self.author;
        p.description = self.description;
        p.country = self.country;
        p.region = self.region;
    }
}

/// Données volumineuses : échangées plutôt que copiées dans l'historique.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GeoData {
    pub terrain: Option<TerrainGrid>,
    pub panorama: Option<Panorama>,
    pub imagery: Option<AerialImagery>,
    pub features: Vec<MapFeature>,
    pub attributions: Vec<String>,
}

impl GeoData {
    fn swap(&mut self, p: &mut TrackProject) {
        std::mem::swap(&mut self.terrain, &mut p.terrain);
        std::mem::swap(&mut self.panorama, &mut p.panorama);
        std::mem::swap(&mut self.imagery, &mut p.imagery);
        std::mem::swap(&mut self.features, &mut p.features);
        std::mem::swap(&mut self.attributions, &mut p.attributions);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Light {
    info: Info,
    points: Vec<SplinePoint>,
    closed: bool,
    elevation: ElevationProfile,
    biome: BiomeSettings,
    props: Vec<PlacedProp>,
    seed: u64,
}

impl Light {
    fn of(p: &TrackProject) -> Self {
        Self {
            info: Info::of(p),
            points: p.points.clone(),
            closed: p.closed,
            elevation: p.elevation,
            biome: p.biome,
            props: p.props.clone(),
            seed: p.seed,
        }
    }

    fn write(self, p: &mut TrackProject) {
        self.info.write(p);
        p.points = self.points;
        p.closed = self.closed;
        p.elevation = self.elevation;
        p.biome = self.biome;
        p.props = self.props;
        p.seed = self.seed;
    }
}

/// Deux modifications consécutives de même clé forment une seule étape.
#[derive(Debug, Clone, Copy, PartialEq)]
enum MergeKey {
    Point(usize),
    Prop(usize),
    Biome,
    Elevation,
    Info,
}

impl Edit {
    fn merge_key(&self) -> Option<MergeKey> {
        match self {
            Self::MovePoint { index, .. } | Self::SetPoint { index, .. } => {
                Some(MergeKey::Point(*index))
            }
            Self::SetProp { index, .. } => Some(MergeKey::Prop(*index)),
            Self::SetBiome(_) => Some(MergeKey::Biome),
            Self::SetElevation(_) => Some(MergeKey::Elevation),
            Self::SetInfo(_) => Some(MergeKey::Info),
            _ => None,
        }
    }
}

/// État antérieur (ou postérieur) à une modification.
struct Step {
    light: Light,
    geo: Option<Box<GeoData>>,
    revision: u64,
    geo_revision: u64,
    key: Option<MergeKey>,
}

pub struct Document {
    project: TrackProject,
    pub path: Option<PathBuf>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// La prochaine modification ouvre une nouvelle étape.
    sealed: bool,
    /// Identifie le contenu ; retrouvée telle quelle après une annulation.
    revision: u64,
    geo_revision: u64,
    next: u64,
    saved: Option<u64>,
}

impl Document {
    /// `clean` : le contenu correspond à un fichier (ou à un modèle vierge).
    pub fn new(project: TrackProject, path: Option<PathBuf>, clean: bool, first: u64) -> Self {
        Self {
            project,
            path,
            undo: Vec::new(),
            redo: Vec::new(),
            sealed: true,
            revision: first,
            geo_revision: first,
            next: first + 1,
            saved: clean.then_some(first),
        }
    }

    pub fn project(&self) -> &TrackProject {
        &self.project
    }

    /// Copie sans relief ni éléments OSM, bon marché à chaque image.
    pub fn skeleton(&self) -> TrackProject {
        let mut p = TrackProject::new("", self.project.origin);
        Light::of(&self.project).write(&mut p);
        p
    }

    pub fn geo(&self) -> GeoData {
        GeoData {
            terrain: self.project.terrain.clone(),
            panorama: self.project.panorama.clone(),
            imagery: self.project.imagery.clone(),
            features: self.project.features.clone(),
            attributions: self.project.attributions.clone(),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Change seulement quand le relief ou les éléments OSM changent.
    pub fn geo_revision(&self) -> u64 {
        self.geo_revision
    }

    /// Premier numéro libre : garde les révisions uniques d'un document à l'autre.
    pub fn next_revision(&self) -> u64 {
        self.next
    }

    pub fn is_dirty(&self) -> bool {
        self.saved != Some(self.revision)
    }

    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = Some(revision);
        self.sealed = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Clôt le geste en cours.
    pub fn seal(&mut self) {
        self.sealed = true;
    }

    /// Renvoie `false` si la modification est sans effet ou vise un élément disparu.
    pub fn apply(&mut self, edit: Edit) -> bool {
        let key = edit.merge_key();
        let merge = !self.sealed
            && key.is_some()
            && self.redo.is_empty()
            && self.undo.last().is_some_and(|s| s.key == key);
        let before = Light::of(&self.project);
        let (old_revision, old_geo) = (self.revision, self.geo_revision);
        let mut geo = None;
        if let Edit::SetGeo(mut data) = edit {
            data.swap(&mut self.project);
            self.geo_revision = self.next;
            geo = Some(data);
        } else {
            edit_light(&mut self.project, edit);
            if Light::of(&self.project) == before {
                return false;
            }
        }
        self.revision = self.next;
        self.next += 1;
        self.redo.clear();
        if !merge {
            self.undo.push(Step {
                light: before,
                geo,
                revision: old_revision,
                geo_revision: old_geo,
                key,
            });
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        }
        self.sealed = false;
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else { return false };
        let back = self.exchange(step);
        self.redo.push(back);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else { return false };
        let back = self.exchange(step);
        self.undo.push(back);
        true
    }

    fn exchange(&mut self, mut step: Step) -> Step {
        let current = Light::of(&self.project);
        std::mem::replace(&mut step.light, current).write(&mut self.project);
        if let Some(g) = &mut step.geo {
            g.swap(&mut self.project);
        }
        std::mem::swap(&mut step.revision, &mut self.revision);
        std::mem::swap(&mut step.geo_revision, &mut self.geo_revision);
        self.sealed = true;
        step
    }
}

fn edit_light(p: &mut TrackProject, edit: Edit) {
    match edit {
        Edit::AppendPoints(pts) => p.points.extend(pts),
        Edit::InsertPoint { index, point } => p.points.insert(index.min(p.points.len()), point),
        Edit::SetPoints(pts) => p.points = pts,
        Edit::MovePoint { index, pos } => {
            if let Some(pt) = p.points.get_mut(index) {
                pt.pos = pos;
            }
        }
        Edit::SetPoint { index, point } => {
            if let Some(pt) = p.points.get_mut(index) {
                *pt = point;
            }
        }
        Edit::DeletePoint(i) => {
            if i < p.points.len() {
                p.points.remove(i);
            }
        }
        Edit::Reverse => reverse(&mut p.points),
        Edit::SetClosed(c) => p.closed = c,
        Edit::SetStart(i) => {
            if p.closed && i < p.points.len() {
                p.points.rotate_left(i);
            }
        }
        Edit::SetBiome(b) => p.biome = b,
        Edit::SetElevation(e) => p.elevation = e,
        Edit::SetInfo(i) => i.write(p),
        Edit::SetSeed(s) => p.seed = s,
        Edit::AddProp(prop) => p.props.push(prop),
        Edit::SetProp { index, prop } => {
            if let Some(slot) = p.props.get_mut(index) {
                *slot = prop;
            }
        }
        Edit::DeleteProp(i) => {
            if i < p.props.len() {
                p.props.remove(i);
            }
        }
        Edit::SetGeo(_) => unreachable!("traité par apply"),
    }
}

/// Le revêtement porte sur le tronçon qui suit un point : il se décale d'un cran.
fn reverse(points: &mut [SplinePoint]) {
    let n = points.len();
    if n < 2 {
        return;
    }
    let old = points.to_vec();
    for (i, p) in points.iter_mut().enumerate() {
        *p = old[n - 1 - i];
        p.surface = old[(2 * n - 2 - i) % n].surface;
        p.banking_deg = p.banking_deg.map(|b| -b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        Document::new(demo_project(), None, true, 1)
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut d = doc();
        let start = d.project().clone();
        for i in 0..10 {
            let pos = LatLon::new(45.87 + i as f64 * 1e-4, 3.03);
            assert!(d.apply(Edit::MovePoint { index: 3, pos }));
        }
        d.seal();
        let moved = d.project().clone();
        d.apply(Edit::MovePoint { index: 3, pos: LatLon::new(45.0, 3.0) });
        assert!(d.undo());
        assert_eq!(*d.project(), moved);
        assert!(d.undo());
        assert_eq!(*d.project(), start);
        assert!(!d.is_dirty() && !d.undo());
        assert!(d.redo());
        assert_eq!(*d.project(), moved);
        assert!(d.is_dirty() && d.can_redo());
        d.apply(Edit::SetClosed(true));
        assert!(!d.can_redo());
    }

    #[test]
    fn geo_swap_round_trips_with_other_edits() {
        let mut d = doc();
        let start = d.project().clone();
        let g0 = d.geo_revision();
        d.apply(Edit::SetClosed(true));
        let panorama = Panorama::from_fn([0.0; 2], vec![1e3, 5e4], 8, |_, _| 1200.0);
        let geo = GeoData { panorama: Some(panorama), ..Default::default() };
        d.apply(Edit::SetGeo(Box::new(geo)));
        d.apply(Edit::DeletePoint(0));
        assert!(d.project().terrain.is_none() && d.geo_revision() != g0);
        let end = d.project().clone();
        while d.undo() {}
        assert_eq!(*d.project(), start);
        assert_eq!(d.geo_revision(), g0);
        while d.redo() {}
        assert_eq!(*d.project(), end);
    }

    #[test]
    fn saving_mid_history_defines_the_clean_state() {
        let mut d = doc();
        d.apply(Edit::SetSeed(9));
        d.mark_saved(d.revision());
        assert!(!d.is_dirty());
        d.undo();
        assert!(d.is_dirty());
        d.redo();
        assert!(!d.is_dirty());
    }

    #[test]
    fn stale_or_neutral_edits_are_not_recorded() {
        let mut d = doc();
        assert!(!d.apply(Edit::DeletePoint(9999)));
        assert!(!d.apply(Edit::SetProp { index: 9999, prop: prop() }));
        assert!(!d.apply(Edit::SetBiome(d.project().biome)));
        assert!(!d.can_undo());
    }

    fn prop() -> PlacedProp {
        PlacedProp { kind: PropKind::Rock, pos: LatLon::default(), yaw_deg: 0.0, scale: 1.0 }
    }

    #[test]
    fn reversing_keeps_each_section_surface_in_place() {
        for closed in [false, true] {
            let mut p = demo_project();
            p.closed = closed;
            p.points.truncate(6);
            p.points[2].surface = Some(SurfaceType::Gravel);
            p.points[2].banking_deg = Some(3.0);
            p.points[5].surface = Some(SurfaceType::Dirt);
            let mut d = Document::new(p.clone(), None, true, 1);
            d.apply(Edit::Reverse);
            let r = d.project();
            // Tronçon 2→3 devenu 3→2, soit les indices 2→3 dans le nouveau sens.
            assert_eq!(r.points[2].pos, p.points[3].pos);
            assert_eq!(r.points[2].surface, Some(SurfaceType::Gravel));
            assert_eq!(r.points[3].banking_deg, Some(-3.0));
            assert_eq!(r.points[5].surface, Some(SurfaceType::Dirt));
            d.apply(Edit::Reverse);
            assert_eq!(*d.project(), p);
        }
    }
}
