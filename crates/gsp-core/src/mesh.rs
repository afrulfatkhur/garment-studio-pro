//! Turns a pattern piece into triangles.

use crate::pattern::{Piece, nearest_on_segment, point_in_polygon, polygon_area};
use glam::{DVec2, Vec3};
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug)]
pub struct PieceMesh {
    pub piece: u32,
    /// Pattern-space position of each vertex, mm. Doubles as the texture coordinate.
    pub uv: Vec<DVec2>,
    /// Counter-clockwise in pattern space, so normals face outwards once placed.
    pub tris: Vec<[u32; 3]>,
    /// Outline vertices of each edge in order, both ends included.
    pub edges: Vec<(u32, Vec<u32>)>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum MeshError {
    #[error("{0}: the outline crosses itself")]
    SelfIntersecting(String),
    #[error("{0}: the outline has been turned inside out")]
    InsideOut(String),
    #[error("{0}: the outline has no area")]
    Degenerate(String),
}

/// `counts` gives the number of segments per edge id, so both sides of a seam can be made to match.
pub fn triangulate(piece: &Piece, spacing: f64, counts: &HashMap<u32, usize>) -> Result<PieceMesh, MeshError> {
    if piece.nodes.len() < 3 || piece.area() < 1.0 {
        return Err(MeshError::Degenerate(piece.name.clone()));
    }
    if piece.self_intersects() {
        return Err(MeshError::SelfIntersecting(piece.name.clone()));
    }
    if polygon_area(&piece.flatten(16)) < 0.0 {
        return Err(MeshError::InsideOut(piece.name.clone()));
    }
    let mut uv: Vec<DVec2> = vec![];
    let mut edges = vec![];
    for i in 0..piece.nodes.len() {
        let c = piece.cubic(i);
        let id = piece.nodes[i].id;
        let n = counts.get(&id).copied().unwrap_or_else(|| segments_for(c.length(), spacing));
        let start = uv.len() as u32;
        let mut pts = c.sample(n);
        pts.pop();
        uv.extend(pts);
        edges.push((id, (start..=start + n as u32).collect::<Vec<_>>()));
    }
    let rim = uv.len();
    if let Some(last) = edges.last_mut().and_then(|e| e.1.last_mut()) {
        *last = 0;
    }
    let outline = uv.clone();

    // Interior points on a triangular lattice, kept clear of the rim so no sliver touches it.
    let (lo, hi) = piece.bounds();
    let dy = spacing * 0.75f64.sqrt();
    let clear = spacing * 0.55;
    let rows = ((hi.y - lo.y) / dy).ceil() as i64;
    let cols = ((hi.x - lo.x) / spacing).ceil() as i64 + 1;
    let c = (lo + hi) * 0.5;
    for r in -rows / 2 - 1..=rows / 2 + 1 {
        for k in -cols / 2 - 1..=cols / 2 + 1 {
            let shift = if r.rem_euclid(2) == 1 { 0.5 } else { 0.0 };
            let q = c + DVec2::new((k as f64 + shift) * spacing, r as f64 * dy);
            if point_in_polygon(q, &outline) && (0..rim).all(|i| nearest_on_segment(q, outline[i], outline[(i + 1) % rim]).0.distance(q) > clear) {
                uv.push(q);
            }
        }
    }

    let mut cdt = ConstrainedDelaunayTriangulation::<Point2<f64>>::new();
    let bad = || MeshError::SelfIntersecting(piece.name.clone());
    let mut handles = Vec::with_capacity(uv.len());
    for p in &uv {
        handles.push(cdt.insert(Point2::new(p.x, p.y)).map_err(|_| bad())?);
    }
    if cdt.num_vertices() != uv.len() {
        return Err(bad()); // two outline points coincide
    }
    for i in 0..rim {
        let (a, b) = (handles[i], handles[(i + 1) % rim]);
        if !cdt.can_add_constraint(a, b) {
            return Err(bad());
        }
        cdt.add_constraint(a, b);
    }
    // Handles are handed out in insertion order, so a handle's index is our vertex index.
    let tris = cdt
        .inner_faces()
        .map(|f| f.vertices().map(|v| v.fix().index() as u32))
        .filter(|t| {
            let [a, b, c] = t.map(|i| uv[i as usize]);
            point_in_polygon((a + b + c) / 3.0, &outline) && (b - a).perp_dot(c - a) > 1e-6
        })
        .collect();
    Ok(PieceMesh { piece: piece.id, uv, tris, edges })
}

pub fn segments_for(length: f64, spacing: f64) -> usize {
    ((length / spacing).round() as usize).max(1)
}

impl PieceMesh {
    pub fn edge(&self, id: u32) -> Option<&[u32]> {
        self.edges.iter().find(|e| e.0 == id).map(|e| e.1.as_slice())
    }

    /// Changes whenever vertex positions or triangles do.
    pub fn hash(&self) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        self.tris.hash(&mut h);
        for p in &self.uv {
            ((p.x * 1e3).round() as i64, (p.y * 1e3).round() as i64).hash(&mut h);
        }
        h.finish()
    }

    /// Carries 3D positions from this mesh to another mesh of the same (edited) piece by finding each
    /// new vertex in the old pattern. Points just outside extrapolate from the closest triangle.
    pub fn transfer(&self, old3d: &[Vec3], to: &PieceMesh) -> Vec<Vec3> {
        let cell = 40.0;
        let key = |p: DVec2| ((p.x / cell).floor() as i32, (p.y / cell).floor() as i32);
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for (ti, t) in self.tris.iter().enumerate() {
            let q = t.map(|i| self.uv[i as usize]);
            let (lo, hi) = (key(q[0].min(q[1]).min(q[2])), key(q[0].max(q[1]).max(q[2])));
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    grid.entry((x, y)).or_default().push(ti as u32);
                }
            }
        }
        let bary = |ti: usize, p: DVec2| {
            let [a, b, c] = self.tris[ti].map(|i| self.uv[i as usize]);
            let d = (b - a).perp_dot(c - a);
            let (u, v) = ((p - a).perp_dot(c - a) / d, (b - a).perp_dot(p - a) / d);
            [1.0 - u - v, u, v]
        };
        let miss = |w: &[f64; 3]| w.iter().map(|x| (-x).max(0.0)).fold(0.0, f64::max);
        to.uv
            .iter()
            .map(|&p| {
                let near =
                    grid.get(&key(p)).and_then(|c| c.iter().map(|&t| (t as usize, bary(t as usize, p))).min_by(|a, b| miss(&a.1).total_cmp(&miss(&b.1))));
                let (t, w) = match near {
                    Some(hit) if miss(&hit.1) < 1e-6 => hit,
                    _ => {
                        let dist = |t: usize| {
                            let q = self.tris[t].map(|i| self.uv[i as usize]);
                            (0..3).map(|k| nearest_on_segment(p, q[k], q[(k + 1) % 3]).0.distance(p)).fold(f64::MAX, f64::min)
                        };
                        let t = (0..self.tris.len()).min_by(|&a, &b| dist(a).total_cmp(&dist(b))).unwrap_or(0);
                        (t, bary(t, p))
                    }
                };
                (0..3).map(|k| old3d[self.tris[t][k] as usize] * w[k] as f32).sum()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_outlines_are_reported_not_meshed() {
        let v = |x, y| DVec2::new(x, y);
        let good = Piece::polygon(1, "p", &[v(0., 0.), v(100., 0.), v(100., 100.), v(0., 100.)]);
        let none = HashMap::new();
        assert!(triangulate(&good, 10.0, &none).is_ok());
        let mut crossed = good.clone();
        (crossed.nodes[2].p, crossed.nodes[3].p) = (v(-20., 40.), v(100., 160.));
        assert_eq!(triangulate(&crossed, 10.0, &none).unwrap_err(), MeshError::SelfIntersecting("p".into()));
        let mut inside_out = good.clone();
        inside_out.nodes.iter_mut().for_each(|n| n.p.x = -n.p.x);
        assert_eq!(triangulate(&inside_out, 10.0, &none).unwrap_err(), MeshError::InsideOut("p".into()));
        let mut flat = good;
        flat.nodes.iter_mut().for_each(|n| n.p.y = 0.0);
        assert!(triangulate(&flat, 10.0, &none).is_err());
    }
}
