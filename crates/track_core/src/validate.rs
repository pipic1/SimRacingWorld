use crate::{Centerline, SCHEMA_VERSION, TrackProject, TrackStats};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    pub severity: Severity,
    pub message: String,
    /// Indice du point de contrôle concerné, le cas échéant.
    pub point: Option<usize>,
}

/// Les erreurs interdisent la génération ; les avertissements non.
pub fn validate(p: &TrackProject) -> Vec<Issue> {
    let mut out = Vec::new();
    let mut push = |severity, point, message: String| out.push(Issue { severity, message, point });
    use Severity::*;

    if p.schema_version > SCHEMA_VERSION {
        push(Error, None, format!("Version de projet {} trop récente", p.schema_version));
    }
    if p.name.trim().is_empty() {
        push(Warning, None, "La spéciale n'a pas de nom".into());
    }
    if !p.origin.is_valid() {
        push(Error, None, "Origine géographique invalide".into());
    }
    let proj = p.projection();
    for (i, pt) in p.points.iter().enumerate() {
        if !pt.pos.is_valid() {
            push(Error, Some(i), format!("Point {} : coordonnées invalides", i + 1));
            continue;
        }
        if !pt.height_offset.is_finite()
            || pt.width.is_some_and(|w| !(2.0..=20.0).contains(&w))
            || pt.banking_deg.is_some_and(|b| b.is_nan() || b.abs() > 20.0)
        {
            push(
                Error,
                Some(i),
                format!("Point {} : largeur, dévers ou hauteur hors limites", i + 1),
            );
        }
        let [x, z] = proj.to_local(pt.pos);
        if p.terrain.as_ref().is_some_and(|t| t.is_consistent() && !t.contains(x, z)) {
            push(Warning, Some(i), format!("Point {} hors du relief téléchargé", i + 1));
        }
    }
    if p.terrain.as_ref().is_some_and(|t| !t.is_consistent()) {
        push(Error, None, "Grille de relief incohérente".into());
    }
    if p.panorama.as_ref().is_some_and(|t| !t.is_consistent()) {
        push(Error, None, "Panorama incohérent".into());
    }
    let b = &p.biome;
    let ratios = [
        b.road_wear,
        b.forest_density,
        b.broadleaf_ratio,
        b.undergrowth_density,
        b.hedge_density,
        b.wall_density,
        b.dryness,
        b.fog,
    ];
    if ratios.iter().any(|v| !(0.0..=1.0).contains(v))
        || !(2.0..=20.0).contains(&b.road_width)
        || !(0.0..=10.0).contains(&b.shoulder_width)
        || !(0.0..=9000.0).contains(&b.snow_line)
    {
        push(Error, None, "Réglage de biome hors limites".into());
    }
    let e = &p.elevation;
    if !(0.0..=500.0).contains(&e.smoothing_m)
        || !(1.0..=60.0).contains(&e.max_grade_pct)
        || !(0.0..=20.0).contains(&e.max_banking_deg)
    {
        push(Error, None, "Profil en long hors limites".into());
    }
    if out.iter().any(|i| i.severity == Error) {
        return out;
    }

    let mut push = |severity, message: String| out.push(Issue { severity, message, point: None });
    match Centerline::build(p) {
        None => push(
            Error,
            format!("Il faut au moins {} points distincts", if p.closed { 3 } else { 2 }),
        ),
        Some(line) => {
            let st = TrackStats::compute(&line);
            if st.length_m < 100.0 {
                push(Warning, "Spéciale très courte (moins de 100 m)".into());
            }
            if st.length_m > 40_000.0 {
                push(Warning, "Spéciale de plus de 40 km : génération lente".into());
            }
            let half = line.samples.iter().map(|s| s.width).fold(0.0, f32::max) * 0.5;
            if st.min_radius_m < half + 1.0 {
                push(
                    Warning,
                    format!(
                        "Virage trop serré ({:.0} m) pour la largeur de route",
                        st.min_radius_m
                    ),
                );
            }
        }
    }
    out
}
