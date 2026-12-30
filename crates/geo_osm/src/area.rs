use crate::{Config, GeoError, OSM_ATTRIBUTION, Rect, elevation, hedges, imagery, overpass};
use track_core::{AerialImagery, MapFeature, Panorama, TerrainGrid, TrackProject};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Elevation,
    Panorama,
    Imagery,
    Osm,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    /// Avancement total, 0 à 1.
    pub fraction: f32,
}

impl Progress {
    pub fn label(&self) -> &'static str {
        match self.stage {
            Stage::Elevation => "Téléchargement du relief",
            Stage::Panorama => "Téléchargement des sommets à l'horizon",
            Stage::Imagery => "Téléchargement de l'imagerie aérienne",
            Stage::Osm => "Téléchargement des données OpenStreetMap",
        }
    }
}

/// Résultat éventuellement partiel : `None` = partie indisponible, expliquée dans `warnings`.
#[derive(Debug, Clone, Default)]
pub struct AreaData {
    pub terrain: Option<TerrainGrid>,
    pub terrain_attribution: Option<String>,
    pub panorama: Option<Panorama>,
    pub imagery: Option<AerialImagery>,
    pub imagery_attribution: Option<String>,
    pub features: Option<Vec<MapFeature>>,
    pub hedges_attribution: Option<String>,
    pub warnings: Vec<String>,
}

impl AreaData {
    /// Remplace dans le projet les parties obtenues et leurs mentions de source.
    pub fn apply(self, project: &mut TrackProject) {
        let mut attributions = Vec::new();
        if let Some(terrain) = self.terrain {
            // Un relief haute résolution (IGN 1–2 m) n'a pas besoin d'un lissage de 30 m.
            if terrain.cell <= 3.0 && project.elevation.smoothing_m >= 29.0 {
                project.elevation.smoothing_m = 12.0;
            }
            project.terrain = Some(terrain);
            // Centré sur le relief : l'ancien ne correspond plus au nouveau.
            project.panorama = self.panorama;
            project.attributions.retain(|a| !a.starts_with("Relief"));
            attributions.extend(self.terrain_attribution);
        }
        if let Some(imagery) = self.imagery {
            project.imagery = Some(imagery);
            project.attributions.retain(|a| !a.starts_with("Imagerie"));
            attributions.extend(self.imagery_attribution);
        }
        if let Some(features) = self.features {
            project.features = features;
            // Y compris la mention « éléments fictifs » de la démo.
            project
                .attributions
                .retain(|a| !a.contains("OpenStreetMap contributors") && !a.contains("fictifs"));
            attributions.push(OSM_ATTRIBUTION.to_owned());
            project.attributions.retain(|a| !a.starts_with("Haies"));
            attributions.extend(self.hedges_attribution);
        }
        project.attributions.extend(attributions);
    }
}

/// Relief, imagerie aérienne et éléments OSM autour du tracé. N'échoue que si rien
/// n'a pu être obtenu.
pub fn download_area(
    cfg: &Config,
    project: &TrackProject,
    progress: &dyn Fn(Progress),
) -> Result<AreaData, GeoError> {
    let area = Rect::around_track(project, elevation::MARGIN_M)
        .ok_or(GeoError::Invalid("tracé sans point"))?;
    let mut data = AreaData::default();

    let step = |stage, fraction| progress(Progress { stage, fraction });
    step(Stage::Elevation, 0.0);
    let cell = elevation::cell_for_origin(project.origin, &area);
    let terrain = elevation::fetch_terrain(cfg, project.origin, &area, cell, &|f| {
        step(Stage::Elevation, 0.2 * f)
    });
    let failure = match terrain {
        Ok(t) => {
            data.terrain = Some(t.grid);
            data.terrain_attribution = Some(t.attribution.to_owned());
            // Source principale en panne : inutile de lui demander cent tuiles de plus.
            if t.warning.is_none() {
                step(Stage::Panorama, 0.2);
                let far = elevation::fetch_panorama(cfg, project.origin, &area, &|f| {
                    step(Stage::Panorama, 0.2 + 0.35 * f)
                });
                match far {
                    Ok(p) => data.panorama = Some(p),
                    Err(e) => {
                        data.warnings.push(format!("Sommets à l'horizon indisponibles : {e}"))
                    }
                }
            }
            data.warnings.extend(t.warning);
            None
        }
        Err(e) => {
            data.warnings.push(format!("Relief indisponible : {e}"));
            Some(e)
        }
    };

    if !cfg.endpoints.ign_ortho.is_empty() || !cfg.endpoints.world_ortho.is_empty() {
        step(Stage::Imagery, 0.55);
        match imagery::fetch_imagery(cfg, project, &|f| step(Stage::Imagery, 0.55 + 0.2 * f)) {
            Ok(img) => {
                data.imagery = Some(img.image);
                data.imagery_attribution = Some(img.attribution.to_owned());
            }
            Err(e) => data.warnings.push(format!("Imagerie aérienne indisponible : {e}")),
        }
    }

    step(Stage::Osm, 0.75);
    match overpass::fetch_features(cfg, project) {
        Ok(mut features) => {
            // Un complément : son absence ne prive pas du reste.
            match hedges::fetch(cfg, project) {
                Ok(found) => {
                    if hedges::merge(project, &mut features, found) > 0 {
                        data.hedges_attribution = Some(hedges::ATTRIBUTION.to_owned());
                    }
                }
                Err(e) => data.warnings.push(format!("Haies IGN indisponibles : {e}")),
            }
            data.features = Some(features);
        }
        Err(e) if failure.is_some() => return Err(e),
        Err(e) => data.warnings.push(format!("Données OpenStreetMap indisponibles : {e}")),
    }
    step(Stage::Osm, 1.0);
    Ok(data)
}
