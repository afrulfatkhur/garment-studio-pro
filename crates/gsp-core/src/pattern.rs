//! Pattern pieces: closed outlines of points joined by lines or cubic Béziers.

use crate::garment::Placement;
use glam::DVec2;
use serde::{Deserialize, Serialize};

/// Straight pieces a curve is flattened into when measuring it.
const FLATTEN: usize = 48;

/// An outline point. The edge that *starts* here is named by this point's id.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u32,
    pub p: DVec2,
    /// Bézier handle towards the next point, relative to `p`. Zero means straight.
    #[serde(default)]
    pub out: DVec2,
    /// Bézier handle towards the previous point, relative to `p`.
    #[serde(default)]
    pub inn: DVec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notch {
    pub edge: u32,
    /// Fraction of the edge's length from its start.
    pub t: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub id: u32,
    pub name: String,
    pub nodes: Vec<Node>,
    pub next_node: u32,
    /// Where the piece sits on the 2D canvas. Geometry stays local.
    pub pos: DVec2,
    pub fabric: u32,
    /// Grainline angle in degrees; 90 is parallel to y.
    pub grain_deg: f64,
    pub seam_allowance: f64,
    #[serde(default)]
    pub notches: Vec<Notch>,
    #[serde(default)]
    pub internal: Vec<Vec<DVec2>>,
    pub placement: Placement,
}

#[derive(Clone, Copy, Debug)]
pub struct Cubic(pub [DVec2; 4]);

impl Cubic {
    pub fn at(&self, t: f64) -> DVec2 {
        let [a, b, c, d] = self.0;
        let u = 1.0 - t;
        a * (u * u * u) + b * (3.0 * u * u * t) + c * (3.0 * u * t * t) + d * (t * t * t)
    }

    pub fn is_line(&self) -> bool {
        self.0[0] == self.0[1] && self.0[2] == self.0[3]
    }

    pub fn split(&self, t: f64) -> (Cubic, Cubic) {
        let [a, b, c, d] = self.0;
        let (ab, bc, cd) = (a.lerp(b, t), b.lerp(c, t), c.lerp(d, t));
        let (abc, bcd) = (ab.lerp(bc, t), bc.lerp(cd, t));
        let m = abc.lerp(bcd, t);
        (Cubic([a, ab, abc, m]), Cubic([m, bcd, cd, d]))
    }

    /// Cumulative length at `FLATTEN + 1` evenly spaced parameters.
    fn table(&self) -> [f64; FLATTEN + 1] {
        let mut out = [0.0; FLATTEN + 1];
        let mut prev = self.at(0.0);
        for i in 1..=FLATTEN {
            let p = self.at(i as f64 / FLATTEN as f64);
            out[i] = out[i - 1] + p.distance(prev);
            prev = p;
        }
        out
    }

    pub fn length(&self) -> f64 {
        if self.is_line() { self.0[0].distance(self.0[3]) } else { self.table()[FLATTEN] }
    }

    /// Curve parameters at the given fractions of arc length.
    pub fn params_at(&self, fractions: impl IntoIterator<Item = f64>) -> Vec<f64> {
        if self.is_line() {
            // A cubic with coincident handles still moves unevenly in t, so solve 3t² - 2t³ = s.
            return fractions.into_iter().map(|s| 0.5 - ((1.0 - 2.0 * s.clamp(0.0, 1.0)).asin() / 3.0).sin()).collect();
        }
        let tab = self.table();
        let total = tab[FLATTEN];
        fractions
            .into_iter()
            .map(|s| {
                let want = s.clamp(0.0, 1.0) * total;
                let i = tab.partition_point(|&l| l < want).clamp(1, FLATTEN);
                let span = tab[i] - tab[i - 1];
                let f = if span > 0.0 { (want - tab[i - 1]) / span } else { 0.0 };
                (i as f64 - 1.0 + f) / FLATTEN as f64
            })
            .collect()
    }

    /// `n + 1` points at equal arc-length steps, ends included.
    pub fn sample(&self, n: usize) -> Vec<DVec2> {
        let ts = self.params_at((0..=n).map(|i| i as f64 / n as f64));
        ts.into_iter().map(|t| self.at(t)).collect()
    }

    pub fn point_at_length(&self, fraction: f64) -> DVec2 {
        self.at(self.params_at([fraction])[0])
    }

    /// Nearest point as (fraction of arc length, point, distance).
    pub fn nearest(&self, q: DVec2) -> (f64, DVec2, f64) {
        let pts = self.sample(FLATTEN);
        let mut best = (0.0, pts[0], f64::MAX);
        for i in 0..FLATTEN {
            let (p, f) = nearest_on_segment(q, pts[i], pts[i + 1]);
            let d = p.distance(q);
            if d < best.2 {
                best = ((i as f64 + f) / FLATTEN as f64, p, d);
            }
        }
        best
    }
}

pub fn nearest_on_segment(q: DVec2, a: DVec2, b: DVec2) -> (DVec2, f64) {
    let ab = b - a;
    let f = if ab.length_squared() > 0.0 { ((q - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * f, f)
}

pub fn polygon_area(poly: &[DVec2]) -> f64 {
    let n = poly.len();
    (0..n).map(|i| poly[i].perp_dot(poly[(i + 1) % n])).sum::<f64>() * 0.5
}

pub fn point_in_polygon(q: DVec2, poly: &[DVec2]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > q.y) != (b.y > q.y) && q.x < (b.x - a.x) * (q.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

impl Piece {
    /// Builds a piece from corner points, turning it counter-clockwise if needed.
    pub fn polygon(id: u32, name: impl Into<String>, points: &[DVec2]) -> Self {
        let mut pts = points.to_vec();
        if polygon_area(&pts) < 0.0 {
            pts.reverse();
        }
        let nodes = pts.iter().enumerate().map(|(i, &p)| Node { id: i as u32, p, out: DVec2::ZERO, inn: DVec2::ZERO }).collect::<Vec<_>>();
        Piece {
            id,
            name: name.into(),
            next_node: nodes.len() as u32,
            nodes,
            pos: DVec2::ZERO,
            fabric: 0,
            grain_deg: 90.0,
            seam_allowance: 10.0,
            notches: vec![],
            internal: vec![],
            placement: Placement::default(),
        }
    }

    pub fn index_of(&self, node: u32) -> Option<usize> {
        self.nodes.iter().position(|n| n.id == node)
    }

    pub fn cubic(&self, i: usize) -> Cubic {
        let (a, b) = (&self.nodes[i], &self.nodes[(i + 1) % self.nodes.len()]);
        Cubic([a.p, a.p + a.out, b.p + b.inn, b.p])
    }

    pub fn edge(&self, id: u32) -> Option<Cubic> {
        self.index_of(id).map(|i| self.cubic(i))
    }

    /// Closed outline as a polyline; curves get `per_curve` steps. The first point is not repeated.
    pub fn flatten(&self, per_curve: usize) -> Vec<DVec2> {
        let mut out = vec![];
        for i in 0..self.nodes.len() {
            let c = self.cubic(i);
            let mut pts = if c.is_line() { vec![c.0[0], c.0[3]] } else { c.sample(per_curve) };
            pts.pop();
            out.extend(pts);
        }
        out
    }

    pub fn bounds(&self) -> (DVec2, DVec2) {
        self.flatten(16).iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
    }

    pub fn center(&self) -> DVec2 {
        let (lo, hi) = self.bounds();
        (lo + hi) * 0.5
    }

    pub fn perimeter(&self) -> f64 {
        (0..self.nodes.len()).map(|i| self.cubic(i).length()).sum()
    }

    pub fn area(&self) -> f64 {
        polygon_area(&self.flatten(32)).abs()
    }

    pub fn contains(&self, local: DVec2) -> bool {
        point_in_polygon(local, &self.flatten(16))
    }

    /// Nearest edge as (edge id, fraction of length, point, distance).
    pub fn nearest_edge(&self, q: DVec2) -> Option<(u32, f64, DVec2, f64)> {
        (0..self.nodes.len())
            .map(|i| {
                let (t, p, d) = self.cubic(i).nearest(q);
                (self.nodes[i].id, t, p, d)
            })
            .min_by(|a, b| a.3.total_cmp(&b.3))
    }

    /// Splits an edge at a fraction of its length without changing its shape. Returns the new point's id.
    /// Seams must be updated with [`crate::sewing::on_edge_split`]; `Project::split_edge` does both.
    pub(crate) fn split_edge(&mut self, edge: u32, t: f64) -> Option<u32> {
        let i = self.index_of(edge)?;
        let c = self.cubic(i);
        let j = (i + 1) % self.nodes.len();
        let id = self.next_node;
        self.next_node += 1;
        let mut node = Node { id, p: c.point_at_length(t), out: DVec2::ZERO, inn: DVec2::ZERO };
        if !c.is_line() {
            let (l, r) = c.split(c.params_at([t])[0]);
            self.nodes[i].out = l.0[1] - l.0[0];
            node.inn = l.0[2] - l.0[3];
            node.out = r.0[1] - r.0[0];
            self.nodes[j].inn = r.0[2] - r.0[3];
            node.p = l.0[3];
        }
        self.nodes.insert(i + 1, node);
        for n in self.notches.iter_mut().filter(|n| n.edge == edge) {
            if n.t > t {
                *n = Notch { edge: id, t: (n.t - t) / (1.0 - t) };
            } else {
                n.t /= t;
            }
        }
        Some(id)
    }

    /// Turns a straight edge into an editable curve, or a curve back into a line.
    pub fn set_curved(&mut self, edge: u32, curved: bool) {
        let Some(i) = self.index_of(edge) else { return };
        let j = (i + 1) % self.nodes.len();
        let d = if curved { (self.nodes[j].p - self.nodes[i].p) / 3.0 } else { DVec2::ZERO };
        self.nodes[i].out = d;
        self.nodes[j].inn = -d;
    }

    /// Applies `f` to every coordinate. `f` must be affine. Keeps the outline counter-clockwise only if
    /// `f` does not mirror; use [`Piece::mirror`] for that.
    pub fn transform(&mut self, f: impl Fn(DVec2) -> DVec2) {
        let zero = f(DVec2::ZERO);
        for n in &mut self.nodes {
            n.p = f(n.p);
            n.out = f(n.out) - zero;
            n.inn = f(n.inn) - zero;
        }
        for p in self.internal.iter_mut().flatten() {
            *p = f(*p);
        }
    }

    pub fn rotate(&mut self, degrees: f64) {
        let (c, r) = (self.center(), DVec2::from_angle(degrees.to_radians()));
        self.transform(|p| c + r.rotate(p - c));
        self.grain_deg = (self.grain_deg + degrees).rem_euclid(360.0);
    }

    pub fn scale(&mut self, s: DVec2) {
        let c = self.center();
        self.transform(|p| c + (p - c) * s);
    }

    /// Mirrors left to right. Edge ids stay on the edge they named, so seams survive.
    pub fn mirror(&mut self) {
        let c = self.center();
        self.transform(|p| DVec2::new(2.0 * c.x - p.x, p.y));
        // Reversing the order makes edge i run from old i+1 to old i, so its id moves to old i+1.
        let ids: Vec<u32> = self.nodes.iter().map(|n| n.id).collect();
        let n = ids.len();
        for (i, node) in self.nodes.iter_mut().enumerate() {
            node.id = ids[(i + n - 1) % n];
            std::mem::swap(&mut node.inn, &mut node.out);
        }
        self.nodes.reverse();
        for k in &mut self.notches {
            k.t = 1.0 - k.t;
        }
        self.grain_deg = (180.0 - self.grain_deg).rem_euclid(360.0);
    }

    /// The cutting line: the outline pushed outwards by the seam allowance, mitred at corners.
    pub fn cut_line(&self) -> Vec<DVec2> {
        offset_polygon(&self.flatten(24), self.seam_allowance)
    }

    /// Moves one edge along its outward normal, dragging both end points.
    pub fn offset_edge(&mut self, edge: u32, by: f64) {
        let Some(i) = self.index_of(edge) else { return };
        let j = (i + 1) % self.nodes.len();
        let d = (self.nodes[j].p - self.nodes[i].p).normalize_or_zero();
        let shift = DVec2::new(d.y, -d.x) * by;
        self.nodes[i].p += shift;
        self.nodes[j].p += shift;
    }

    /// Changes an edge's length by moving its end point along the edge.
    pub fn set_edge_length(&mut self, edge: u32, length: f64) {
        let Some(i) = self.index_of(edge) else { return };
        let j = (i + 1) % self.nodes.len();
        let now = self.cubic(i).length();
        if now < 1e-6 || length < 1.0 {
            return;
        }
        let k = length / now;
        let a = self.nodes[i].p;
        self.nodes[j].p = a + (self.nodes[j].p - a) * k;
        self.nodes[i].out *= k;
        self.nodes[j].inn *= k;
    }

    /// True when the outline crosses itself.
    pub fn self_intersects(&self) -> bool {
        let p = self.flatten(12);
        let n = p.len();
        for i in 0..n {
            for j in i + 2..n {
                if (j + 1) % n != i && segments_cross(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]) {
                    return true;
                }
            }
        }
        false
    }
}

fn segments_cross(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    let side = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - p);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// Offsets a counter-clockwise polygon outwards, bevelling corners sharper than a 3:1 mitre.
pub fn offset_polygon(poly: &[DVec2], by: f64) -> Vec<DVec2> {
    let mut poly = poly.to_vec();
    poly.dedup_by(|a, b| a.distance(*b) < 1e-6);
    if by.abs() < 1e-9 || poly.len() < 3 {
        return poly;
    }
    let n = poly.len();
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b, c) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
        let (d0, d1) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
        let (n0, n1) = (DVec2::new(d0.y, -d0.x), DVec2::new(d1.y, -d1.x));
        let cos = n0.dot(n1);
        if 1.0 + cos < 2.0 / 9.0 {
            out.extend([b + n0 * by, b + n1 * by]);
        } else {
            out.push(b + (n0 + n1) * (by / (1.0 + cos)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> DVec2 {
        DVec2::new(x, y)
    }
    fn square() -> Piece {
        Piece::polygon(1, "sq", &[v(0., 0.), v(100., 0.), v(100., 100.), v(0., 100.)])
    }

    #[test]
    fn clockwise_input_is_turned_round() {
        let p = Piece::polygon(1, "cw", &[v(0., 100.), v(100., 100.), v(100., 0.), v(0., 0.)]);
        assert!(polygon_area(&p.flatten(1)) > 0.0);
    }

    #[test]
    fn even_samples_on_lines_and_curves() {
        let mut p = square();
        p.nodes[1].out = v(80., 10.);
        for i in 0..4 {
            let c = p.cubic(i);
            let s = c.sample(10);
            for w in s.windows(2) {
                // Chords cut corners slightly, so allow 3%.
                assert!((w[0].distance(w[1]) / c.length() * 10.0 - 1.0).abs() < 0.03, "edge {i}");
            }
        }
    }

    #[test]
    fn splitting_a_curve_keeps_its_shape() {
        let mut p = square();
        p.nodes[1].out = v(60., 0.);
        p.nodes[2].inn = v(60., 0.);
        let (len, area) = (p.perimeter(), p.area());
        p.split_edge(1, 0.3).unwrap();
        assert_eq!(p.nodes.len(), 5);
        assert!((p.perimeter() - len).abs() < 0.05 && (p.area() - area).abs() < 5.0);
    }

    #[test]
    fn mirror_keeps_orientation_and_edge_identity() {
        let mut p = square();
        p.nodes[2].p = v(100., 140.); // edge 1 is now the 140 mm one
        p.mirror();
        assert!(polygon_area(&p.flatten(1)) > 0.0);
        assert!((p.edge(1).unwrap().length() - 140.0).abs() < 1e-9);
    }

    #[test]
    fn seam_allowance_is_exact_on_a_square() {
        let mut p = square();
        p.seam_allowance = 10.0;
        assert!((polygon_area(&p.cut_line()) - 120.0 * 120.0).abs() < 1e-6);
    }

    #[test]
    fn bow_tie_is_detected() {
        let mut p = square();
        assert!(!p.self_intersects());
        p.nodes[2].p = v(0., 90.);
        p.nodes[3].p = v(100., 100.);
        assert!(p.self_intersects());
    }

    #[test]
    fn exact_edge_length() {
        let mut p = square();
        p.set_edge_length(0, 137.5);
        assert!((p.edge(0).unwrap().length() - 137.5).abs() < 1e-9);
    }
}
