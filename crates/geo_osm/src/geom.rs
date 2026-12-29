//! Géométrie plane en repère local (mètres, `x` = est, `z` = sud).

use track_core::{LatLon, Projection, TrackProject};

/// Rectangle local aligné sur les axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl Rect {
    /// Emprise du tracé élargie de `margin` mètres ; `None` sans point valide.
    pub fn around_track(project: &TrackProject, margin: f32) -> Option<Self> {
        let proj = project.projection();
        let mut pts = project.points.iter().filter(|p| p.pos.is_valid());
        let first = proj.to_local(pts.next()?.pos);
        let mut r = Self { min: first, max: first };
        for p in pts {
            let q = proj.to_local(p.pos);
            for k in 0..2 {
                r.min[k] = r.min[k].min(q[k]);
                r.max[k] = r.max[k].max(q[k]);
            }
        }
        for k in 0..2 {
            r.min[k] -= margin;
            r.max[k] += margin;
        }
        Some(r)
    }

    pub fn size(&self) -> [f32; 2] {
        [self.max[0] - self.min[0], self.max[1] - self.min[1]]
    }

    pub fn area_km2(&self) -> f32 {
        let [w, h] = self.size();
        w * h * 1e-6
    }

    pub fn contains(&self, p: [f32; 2]) -> bool {
        (0..2).all(|k| p[k] >= self.min[k] && p[k] <= self.max[k])
    }
}

/// Sommet conservant ses coordonnées d'origine : les carrefours restent identiques
/// au bit près d'une route à l'autre.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Vertex {
    pub geo: LatLon,
    pub xz: [f32; 2],
}

impl Vertex {
    pub fn new(proj: &Projection, geo: LatLon) -> Self {
        Self { geo, xz: proj.to_local(geo) }
    }

    fn at(proj: &Projection, xz: [f32; 2]) -> Self {
        Self { geo: proj.to_latlon(xz), xz }
    }
}

pub(crate) fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(crate) fn lerp(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// Projection de `p` sur `[a, b]` : `(t, distance)`.
pub(crate) fn project_on_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let d = [b[0] - a[0], b[1] - a[1]];
    let len2 = (d[0] * d[0] + d[1] * d[1]).max(1e-12);
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0);
    (t, dist(p, lerp(a, b, t)))
}

/// Aire signée, positive dans le sens horaire vu du dessus.
pub(crate) fn signed_area(ring: &[Vertex]) -> f32 {
    let Some(o) = ring.first().map(|v| v.xz) else { return 0.0 };
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(a, b)| {
            ((a.xz[0] - o[0]) * (b.xz[1] - o[1]) - (b.xz[0] - o[0]) * (a.xz[1] - o[1])) * 0.5
        })
        .sum()
}

/// Douglas-Peucker ; les sommets pour lesquels `keep(i)` est vrai sont préservés.
pub(crate) fn simplify(
    pts: &[Vertex],
    tolerance: f32,
    keep: impl Fn(usize) -> bool,
) -> Vec<Vertex> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut kept: Vec<bool> = (0..pts.len()).map(&keep).collect();
    kept[0] = true;
    kept[pts.len() - 1] = true;
    let anchors: Vec<usize> = (0..pts.len()).filter(|i| kept[*i]).collect();
    let mut stack: Vec<_> = anchors.windows(2).map(|w| (w[0], w[1])).collect();
    while let Some((a, b)) = stack.pop() {
        let far = (a + 1..b)
            .map(|i| (i, project_on_segment(pts[i].xz, pts[a].xz, pts[b].xz).1))
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, d)) = far
            && d > tolerance
        {
            kept[i] = true;
            stack.extend([(a, i), (i, b)]);
        }
    }
    pts.iter().zip(kept).filter_map(|(p, k)| k.then_some(*p)).collect()
}

/// Simplifie un anneau (sans répétition du premier point).
pub(crate) fn simplify_ring(ring: &[Vertex], tolerance: f32) -> Vec<Vertex> {
    let Some(first) = ring.first().copied() else { return Vec::new() };
    let closed: Vec<_> = ring.iter().copied().chain([first]).collect();
    // Un second point fixe évite que l'anneau, plié sur lui-même, s'effondre.
    let far = (0..ring.len())
        .max_by(|a, b| dist(ring[*a].xz, first.xz).total_cmp(&dist(ring[*b].xz, first.xz)))
        .unwrap_or(0);
    let mut out = simplify(&closed, tolerance, |i| i == far);
    out.pop();
    out
}

/// Découpe une polyligne au rectangle : un morceau par passage à l'intérieur.
pub(crate) fn clip_line(proj: &Projection, pts: &[Vertex], r: &Rect) -> Vec<Vec<Vertex>> {
    let mut out: Vec<Vec<Vertex>> = Vec::new();
    let mut current: Vec<Vertex> = Vec::new();
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = [b.xz[0] - a.xz[0], b.xz[1] - a.xz[1]];
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for k in 0..2 {
            for (p, q) in [(-d[k], a.xz[k] - r.min[k]), (d[k], r.max[k] - a.xz[k])] {
                if p == 0.0 {
                    if q < 0.0 {
                        t1 = -1.0;
                    }
                } else if p < 0.0 {
                    t0 = t0.max(q / p);
                } else {
                    t1 = t1.min(q / p);
                }
            }
        }
        if t0 >= t1 {
            continue;
        }
        if current.is_empty() || t0 > 0.0 {
            out.push(std::mem::take(&mut current));
            current.push(if t0 > 0.0 { Vertex::at(proj, lerp(a.xz, b.xz, t0)) } else { a });
        }
        current.push(if t1 < 1.0 { Vertex::at(proj, lerp(a.xz, b.xz, t1)) } else { b });
        if t1 < 1.0 {
            out.push(std::mem::take(&mut current));
        }
    }
    out.push(current);
    out.retain(|l| l.len() >= 2);
    out
}

/// Découpe un anneau au rectangle (Sutherland-Hodgman).
pub(crate) fn clip_ring(proj: &Projection, ring: &[Vertex], r: &Rect) -> Vec<Vertex> {
    if ring.iter().all(|v| r.contains(v.xz)) {
        return ring.to_vec();
    }
    let mut poly = ring.to_vec();
    for (axis, limit, sign) in
        [(0, r.min[0], 1.0), (0, r.max[0], -1.0), (1, r.min[1], 1.0), (1, r.max[1], -1.0)]
    {
        let inside = |v: &Vertex| (v.xz[axis] - limit) * sign >= 0.0;
        let mut next = Vec::with_capacity(poly.len() + 4);
        for (i, cur) in poly.iter().enumerate() {
            let prev = &poly[(i + poly.len() - 1) % poly.len()];
            if inside(cur) != inside(prev) {
                let t = (limit - prev.xz[axis]) / (cur.xz[axis] - prev.xz[axis]);
                next.push(Vertex::at(proj, lerp(prev.xz, cur.xz, t)));
            }
            if inside(cur) {
                next.push(*cur);
            }
        }
        poly = next;
    }
    poly
}

pub(crate) fn point_in_ring(p: [f32; 2], ring: &[Vertex]) -> bool {
    let mut inside = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        let (a, b) = (a.xz, b.xz);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

/// Soude un trou à l'anneau extérieur par une coupure aller-retour : le test
/// d'appartenance pair-impair voit alors le trou sans structure supplémentaire.
pub(crate) fn cut_hole(outer: &mut Vec<Vertex>, hole: &[Vertex]) {
    let nearest =
        (0..outer.len()).flat_map(|i| (0..hole.len()).map(move |j| (i, j))).min_by(|a, b| {
            dist(outer[a.0].xz, hole[a.1].xz).total_cmp(&dist(outer[b.0].xz, hole[b.1].xz))
        });
    let Some((i, j)) = nearest else { return };
    let same_way = (signed_area(outer) > 0.0) == (signed_area(hole) > 0.0);
    let mut path: Vec<Vertex> = (0..=hole.len()).map(|k| hole[(j + k) % hole.len()]).collect();
    if same_way {
        path.reverse();
    }
    path.push(outer[i]);
    outer.splice(i + 1..i + 1, path);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proj() -> Projection {
        Projection::new(LatLon::new(45.87, 3.035))
    }

    fn verts(pts: &[[f32; 2]]) -> Vec<Vertex> {
        pts.iter().map(|p| Vertex::at(&proj(), *p)).collect()
    }

    const BOX: Rect = Rect { min: [0.0, 0.0], max: [100.0, 100.0] };

    #[test]
    fn line_leaving_and_reentering_gives_two_pieces() {
        let l = verts(&[[-50.0, 10.0], [50.0, 10.0], [150.0, 10.0], [150.0, 60.0], [50.0, 60.0]]);
        let parts = clip_line(&proj(), &l, &BOX);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].len(), 3);
        assert!((parts[0][0].xz[0]).abs() < 0.01 && (parts[0][2].xz[0] - 100.0).abs() < 0.01);
        assert_eq!(parts[1].last().unwrap().geo, l[4].geo);
    }

    #[test]
    fn clipped_ring_with_hole_keeps_its_area() {
        let mut outer = verts(&[[-100.0, 0.0], [100.0, 0.0], [100.0, 100.0], [-100.0, 100.0]]);
        let hole = verts(&[[40.0, 40.0], [60.0, 40.0], [60.0, 60.0], [40.0, 60.0]]);
        cut_hole(&mut outer, &hole);
        assert!(!point_in_ring([50.0, 50.0], &outer) && point_in_ring([20.0, 50.0], &outer));
        let clipped = clip_ring(&proj(), &outer, &BOX);
        assert!((signed_area(&clipped).abs() - 9600.0).abs() < 1.0);
        assert!(!point_in_ring([50.0, 50.0], &clipped) && point_in_ring([20.0, 50.0], &clipped));
    }

    #[test]
    fn simplification_drops_collinear_but_keeps_requested_points() {
        let l = verts(&[[0.0, 0.0], [10.0, 0.1], [20.0, 0.0], [30.0, 0.0], [30.0, 30.0]]);
        assert_eq!(simplify(&l, 0.5, |_| false).len(), 3);
        assert_eq!(simplify(&l, 0.5, |i| i == 1).len(), 4);
    }
}
