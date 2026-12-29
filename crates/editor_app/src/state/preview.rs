//! Aperçu calculé hors du thread d'interface : axe réel, statistiques, problèmes.

use super::{Event, Outbox, document::GeoData, view::mercator};
use std::sync::{Arc, Condvar, Mutex};
use track_core::{Centerline, Issue, TrackProject, TrackStats, validate};

pub struct Preview {
    pub revision: u64,
    pub line: Option<Centerline>,
    pub stats: TrackStats,
    pub issues: Vec<Issue>,
    /// Échantillons de l'axe en Mercator normalisé.
    pub path: Vec<[f64; 2]>,
    /// Distance de chaque point de contrôle le long de l'axe.
    pub knots: Vec<f32>,
}

impl Preview {
    pub fn compute(project: &TrackProject, revision: u64) -> Self {
        let issues = validate(project);
        let line = Centerline::build(project);
        let stats = line.as_ref().map(TrackStats::compute).unwrap_or_default();
        let proj = project.projection();
        let path = line.iter().flat_map(|l| &l.samples);
        let path =
            path.map(|s| mercator(proj.to_latlon([s.pos[0], s.pos[2]]))).collect::<Vec<_>>();
        let knots = line.as_ref().map(|l| knots(project, l)).unwrap_or_default();
        Self { revision, line, stats, issues, path, knots }
    }

    /// Rang où insérer un point situé à `distance` sur l'axe.
    pub fn insert_index(&self, distance: f32) -> usize {
        self.knots.partition_point(|k| *k <= distance).max(1)
    }
}

/// La spline passe par chaque point de contrôle, dans l'ordre : une seule marche suffit.
fn knots(project: &TrackProject, line: &Centerline) -> Vec<f32> {
    let proj = project.projection();
    let gap = |i: usize, xz: [f32; 2]| {
        let p = line.samples[i].pos;
        (p[0] - xz[0]).hypot(p[2] - xz[1])
    };
    let mut at = 0;
    let n = line.samples.len();
    project
        .points
        .iter()
        .map(|p| {
            let xz = proj.to_local(p.pos);
            if let Some(hit) = (at..n).find(|&i| gap(i, xz) <= line.step) {
                at = hit;
                while at + 1 < n && gap(at + 1, xz) < gap(at, xz) {
                    at += 1;
                }
            }
            line.samples[at].distance
        })
        .collect()
}

struct Request {
    project: TrackProject,
    revision: u64,
    geo: Arc<GeoData>,
}

/// Thread unique à boîte aux lettres : seule la demande la plus récente compte.
pub struct PreviewWorker(Arc<(Mutex<Option<Request>>, Condvar)>);

impl PreviewWorker {
    pub fn spawn(out: Outbox) -> Self {
        let slot = Arc::new((Mutex::new(None::<Request>), Condvar::new()));
        let inner = Arc::clone(&slot);
        std::thread::spawn(move || {
            loop {
                let mut request = {
                    let mut guard = inner.0.lock().unwrap_or_else(|e| e.into_inner());
                    loop {
                        match guard.take() {
                            Some(r) => break r,
                            None => {
                                guard = inner.1.wait(guard).unwrap_or_else(|e| e.into_inner());
                            }
                        }
                    }
                };
                request.project.terrain = request.geo.terrain.clone();
                let preview = Preview::compute(&request.project, request.revision);
                if !out.send(Event::Preview(Box::new(preview))) {
                    return;
                }
            }
        });
        Self(slot)
    }

    /// `project` est attendu sans relief : il est pris dans `geo`.
    pub fn request(&self, project: TrackProject, revision: u64, geo: Arc<GeoData>) {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Request { project, revision, geo });
        self.0.1.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use track_core::demo_project;

    #[test]
    fn a_point_clicked_on_a_segment_goes_between_its_neighbours() {
        for closed in [false, true] {
            let mut p = demo_project();
            p.closed = closed;
            let v = Preview::compute(&p, 1);
            assert!(v.knots.is_sorted(), "{:?}", v.knots);
            let line = v.line.as_ref().unwrap();
            for i in 0..p.points.len() - 1 {
                let middle = (v.knots[i] + v.knots[i + 1]) * 0.5;
                assert_eq!(v.insert_index(middle), i + 1);
            }
            if closed {
                let last = (v.knots[p.points.len() - 1] + line.length) * 0.5;
                assert_eq!(v.insert_index(last), p.points.len());
            }
        }
    }
}
