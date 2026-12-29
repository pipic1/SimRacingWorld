//! Import de traces GPS au format GPX (`.gpx`) en [`TrackProject`].

use crate::{LatLon, SplinePoint, TrackProject};
use thiserror::Error;

const MIN_STEP_M: f32 = 1.5;
const SIMPLIFY_EPS_M: f32 = 3.2;
const MAX_SEG_M: f32 = 160.0;
const CLOSE_GAP_M: f32 = 25.0;

#[derive(Debug, Error)]
pub enum GpxError {
    #[error("fichier GPX vide ou illisible")]
    Invalid,
    #[error("la trace GPX contient moins de deux points valides")]
    TooFewPoints,
}

/// Lit un fichier GPX (`<trkpt>`, sinon `<rtept>`, sinon `<wpt>`) et simplifie
/// le tracé en points de contrôle éditables.
pub fn import_gpx(xml: &str) -> Result<TrackProject, GpxError> {
    if xml.trim().is_empty() {
        return Err(GpxError::Invalid);
    }
    let name = extract_name(xml).unwrap_or_else(|| "Spéciale GPX".into());
    let mut raw = parse_points(xml, "trkpt");
    if raw.is_empty() {
        raw = parse_points(xml, "rtept");
    }
    if raw.is_empty() {
        raw = parse_points(xml, "wpt");
    }
    if raw.len() < 2 {
        return Err(GpxError::TooFewPoints);
    }

    let origin = raw[0];
    let proj = crate::Projection::new(origin);

    // Filtre le bruit GPS (< 1,5 m entre points successifs).
    let mut local: Vec<[f32; 2]> = Vec::with_capacity(raw.len());
    for p in raw {
        let q = proj.to_local(p);
        if local.last().is_none_or(|prev| dist(*prev, q) >= MIN_STEP_M) {
            local.push(q);
        }
    }
    if local.len() < 2 {
        return Err(GpxError::TooFewPoints);
    }

    // Simplification Ramer–Douglas–Peucker + pas maximal pour garder les courbes douces.
    let mut keep = vec![false; local.len()];
    keep[0] = true;
    keep[local.len() - 1] = true;
    rdp(&local, 0, local.len() - 1, SIMPLIFY_EPS_M, &mut keep);

    let mut simplified: Vec<[f32; 2]> = Vec::new();
    let mut last_kept = 0usize;
    for (i, &k) in keep.iter().enumerate() {
        if i == 0 || k || dist(local[last_kept], local[i]) >= MAX_SEG_M {
            simplified.push(local[i]);
            last_kept = i;
        }
    }

    let total_len: f32 = simplified.windows(2).map(|w| dist(w[0], w[1])).sum();
    let mut closed = false;
    if simplified.len() > 4
        && total_len > 300.0
        && dist(simplified[0], *simplified.last().expect("non vide")) < CLOSE_GAP_M
    {
        closed = true;
        simplified.pop();
    }

    let mut project = TrackProject::new(name, origin);
    project.closed = closed;
    project.points = simplified.into_iter().map(|q| SplinePoint::new(proj.to_latlon(q))).collect();
    Ok(project)
}

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn point_line_dist(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let len_sq = ab[0] * ab[0] + ab[1] * ab[1];
    if len_sq < 1e-6 {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / len_sq).clamp(0.0, 1.0);
    dist(p, [a[0] + ab[0] * t, a[1] + ab[1] * t])
}

fn rdp(pts: &[[f32; 2]], start: usize, end: usize, eps: f32, keep: &mut [bool]) {
    if end <= start + 1 {
        return;
    }
    let (a, b) = (pts[start], pts[end]);
    let (mut best_i, mut best_d) = (start, 0.0f32);
    for (i, &p) in pts.iter().enumerate().take(end).skip(start + 1) {
        let d = point_line_dist(p, a, b);
        if d > best_d {
            best_d = d;
            best_i = i;
        }
    }
    if best_d > eps {
        keep[best_i] = true;
        rdp(pts, start, best_i, eps, keep);
        rdp(pts, best_i, end, eps, keep);
    }
}

fn extract_name(xml: &str) -> Option<String> {
    let open = xml.find("<name>")?;
    let rest = &xml[open + 6..];
    let close = rest.find("</name>")?;
    let raw = rest[..close].trim();
    if raw.is_empty() {
        return None;
    }
    Some(
        raw.replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'"),
    )
}

fn parse_points(xml: &str, tag: &str) -> Vec<LatLon> {
    let needle = format!("<{tag}");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(idx) = rest.find(&needle) {
        let after = &rest[idx + needle.len()..];
        let next = after.as_bytes().first().copied();
        if !matches!(next, Some(b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>')) {
            rest = after;
            continue;
        }
        let Some(end) = after.find('>') else { break };
        let attrs = &after[..end];
        if let (Some(lat), Some(lon)) = (attr(attrs, "lat"), attr(attrs, "lon"))
            && let (Ok(lat), Ok(lon)) = (lat.parse::<f64>(), lon.parse::<f64>())
        {
            let p = LatLon::new(lat, lon);
            if p.is_valid() {
                out.push(p);
            }
        }
        rest = &after[end + 1..];
    }
    out
}

fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while let Some(idx) = rest.find(name) {
        let before = rest[..idx].chars().next_back();
        let after = &rest[idx + name.len()..];
        if before.is_some_and(|c| !c.is_whitespace()) {
            rest = after;
            continue;
        }
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('=') else {
            rest = after;
            continue;
        };
        let after = after.trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let inner = &after[1..];
        let close = inner.find(quote)?;
        return Some(&inner[..close]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simplifies_dense_hairpin_and_unescapes_name() {
        let origin = LatLon::new(45.064, 6.408);
        let proj = crate::Projection::new(origin);
        let mut pts = String::new();
        for i in 0..=40 {
            let z = -i as f32 * 5.0;
            let x = if i > 20 { (i - 20) as f32 * 5.0 } else { 0.0 };
            let noise = if i % 2 == 0 { 0.3 } else { -0.3 };
            let p = proj.to_latlon([x + noise, z]);
            pts.push_str(&format!("<trkpt lat=\"{:.7}\" lon=\"{:.7}\"/>\n", p.lat, p.lon));
        }
        let xml =
            format!("<gpx><trk><name>Col &amp; Lacets</name><trkseg>{pts}</trkseg></trk></gpx>");
        let project = import_gpx(&xml).unwrap();
        assert_eq!(project.name, "Col & Lacets");
        assert!(!project.closed);
        assert!(
            project.points.len() >= 3 && project.points.len() <= 10,
            "{}",
            project.points.len()
        );
    }

    #[test]
    fn detects_closed_loop_and_route_points() {
        let origin = LatLon::new(45.0, 6.0);
        let proj = crate::Projection::new(origin);
        let mut pts = String::new();
        for i in 0..=24 {
            let a = i as f32 / 24.0 * std::f32::consts::TAU;
            let p = proj.to_latlon([a.cos() * 120.0, a.sin() * 120.0]);
            pts.push_str(&format!("<rtept lat='{:.7}' lon='{:.7}'></rtept>", p.lat, p.lon));
        }
        let xml = format!("<gpx><rte>{pts}</rte></gpx>");
        let project = import_gpx(&xml).unwrap();
        assert!(project.closed);
        assert_eq!(project.name, "Spéciale GPX");
    }

    #[test]
    fn rejects_empty_or_degenerate_gpx() {
        assert!(import_gpx("").is_err());
        assert!(import_gpx("<gpx><trkpt lat=\"45.0\" lon=\"6.0\"/></gpx>").is_err());
    }
}
