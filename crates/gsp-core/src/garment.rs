//! From flat pieces to an arranged, seam-linked 3D garment ready to simulate.

use crate::avatar::{Body, Frame};
use crate::mesh::{MeshError, PieceMesh, segments_for, triangulate};
use crate::project::Project;
use crate::sewing::{EdgeRef, Seam, ref_length, side_length, validate};
use glam::{DVec2, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Anchor {
    Chest,
    Hip,
    Neck,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}

impl Anchor {
    pub const ALL: [Anchor; 7] = [Anchor::Chest, Anchor::Hip, Anchor::Neck, Anchor::LeftArm, Anchor::RightArm, Anchor::LeftLeg, Anchor::RightLeg];
}

/// Where a piece starts before simulation: wrapped on a cylinder around a body part.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub anchor: Anchor,
    /// Rotation around the body part, degrees. 0 is the front, 180 the back.
    pub around: f32,
    /// Shift along the body part, mm, measured from the anchor to the piece's centre.
    pub along: f32,
    /// Distance from the body part's axis, mm.
    pub distance: f32,
    /// Wrap radius, mm. 0 keeps the piece flat.
    pub wrap: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Placement { anchor: Anchor::Chest, around: 0.0, along: 0.0, distance: 260.0, wrap: 0.0 }
    }
}

impl Placement {
    pub fn place(&self, body: &Body, center: DVec2, p: DVec2) -> Vec3 {
        let f: Frame = match self.anchor {
            Anchor::Chest => body.chest,
            Anchor::Hip => body.hip,
            Anchor::Neck => body.neck,
            Anchor::LeftArm => body.arms[0],
            Anchor::RightArm => body.arms[1],
            Anchor::LeftLeg => body.legs[0],
            Anchor::RightLeg => body.legs[1],
        };
        let out = Quat::from_axis_angle(f.up, self.around.to_radians()) * f.out;
        let right = f.up.cross(out);
        let q = ((p - center) * 0.001).as_vec2();
        let (dist, r) = (self.distance * 0.001, self.wrap * 0.001);
        let (x, z) = if r > 1e-4 { (r * (q.x / r).sin(), r * (q.x / r).cos() - r) } else { (q.x, 0.0) };
        f.origin + f.up * (q.y + self.along * 0.001) + right * x + out * (dist + z)
    }
}

/// Particle `v` is sewn to the point `w` of the way from particle `a` to particle `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stitch {
    pub v: u32,
    pub a: u32,
    pub b: u32,
    pub w: f32,
    /// `v` is on the side with fewer particles, for seams whose sides do not match one to one.
    pub coarse: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Garment {
    pub meshes: Vec<PieceMesh>,
    /// First particle of each mesh, plus the total at the end.
    pub start: Vec<u32>,
    pub stitches: Vec<Stitch>,
}

/// Narrow pieces such as bands need several rows of particles or they flip over like a ribbon.
fn spacing_for(p: &Project, piece: u32, spacing: f64) -> f64 {
    let width = p.piece(piece).map_or(f64::MAX, |x| 2.0 * x.area() / x.perimeter().max(1.0));
    spacing.min((width / 2.6).max(3.0))
}

/// Segment counts that make both sides of every whole-edge 1:1 seam agree, so stitches meet point to point.
fn seam_counts(p: &Project, spacing: f64) -> HashMap<(u32, u32), usize> {
    let mut parent: HashMap<(u32, u32), (u32, u32)> = HashMap::new();
    fn root(parent: &HashMap<(u32, u32), (u32, u32)>, mut k: (u32, u32)) -> (u32, u32) {
        while let Some(&n) = parent.get(&k).filter(|n| **n != k) {
            k = n;
        }
        k
    }
    for s in &p.seams {
        if let ([a], [b]) = (&s.a[..], &s.b[..])
            && a.is_whole()
            && b.is_whole()
        {
            let (ka, kb) = ((a.piece, a.edge), (b.piece, b.edge));
            parent.entry(ka).or_insert(ka);
            parent.entry(kb).or_insert(kb);
            let (ra, rb) = (root(&parent, ka), root(&parent, kb));
            parent.insert(ra, rb);
        }
    }
    let mut most: HashMap<(u32, u32), usize> = HashMap::new();
    for k in parent.keys() {
        let n = segments_for(ref_length(p, &EdgeRef::whole(k.0, k.1)), spacing_for(p, k.0, spacing));
        let m = most.entry(root(&parent, *k)).or_default();
        *m = n.max(*m);
    }
    parent.keys().map(|k| (*k, most[&root(&parent, *k)])).collect()
}

impl Garment {
    /// Meshes every piece and links the seams. A piece that cannot be meshed is left out and reported.
    pub fn build(p: &Project, spacing: f64) -> (Garment, Vec<MeshError>) {
        let counts = seam_counts(p, spacing);
        let mut g = Garment { start: vec![0], ..Default::default() };
        let mut errors = vec![];
        for piece in &p.pieces {
            let mine = counts.iter().filter(|(k, _)| k.0 == piece.id).map(|(k, n)| (k.1, *n)).collect();
            match triangulate(piece, spacing_for(p, piece.id, spacing), &mine) {
                Ok(m) => {
                    g.start.push(g.start.last().unwrap() + m.uv.len() as u32);
                    g.meshes.push(m);
                }
                Err(e) => errors.push(e),
            }
        }
        let bad: Vec<u32> = validate(p).into_iter().filter(|i| i.error).map(|i| i.seam).collect();
        for s in p.seams.iter().filter(|s| !bad.contains(&s.id)) {
            g.link(p, s);
        }
        (g, errors)
    }

    pub fn len(&self) -> usize {
        *self.start.last().unwrap_or(&0) as usize
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn range(&self, i: usize) -> std::ops::Range<usize> {
        self.start[i] as usize..self.start[i + 1] as usize
    }

    /// Particles along one side of a seam with their fraction of the side's length.
    fn walk(&self, p: &Project, side: &[EdgeRef]) -> Vec<(u32, f64)> {
        let total = side_length(p, side);
        let mut out: Vec<(u32, f64)> = vec![];
        let mut done = 0.0;
        for r in side {
            let len = ref_length(p, r);
            if let Some(i) = self.meshes.iter().position(|m| m.piece == r.piece)
                && let Some(vs) = self.meshes[i].edge(r.edge)
            {
                let n = (vs.len() - 1) as f64;
                let mut part: Vec<_> = vs
                    .iter()
                    .enumerate()
                    .map(|(k, v)| (self.start[i] + v, (k as f64 / n - r.a) / (r.b - r.a)))
                    .filter(|(_, f)| (-1e-6..=1.0 + 1e-6).contains(f))
                    .map(|(v, f)| (v, (done + f * len) / total))
                    .collect();
                part.sort_by(|x, y| x.1.total_cmp(&y.1));
                out.extend(part);
            }
            done += len;
        }
        out
    }

    fn link(&mut self, p: &Project, s: &Seam) {
        let (a, b) = (self.walk(p, &s.a), self.walk(p, &s.b));
        if a.is_empty() || b.is_empty() {
            return;
        }
        let exact = a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x.1 - y.1).abs() < 1e-3);
        if exact {
            self.stitches.extend(a.iter().zip(&b).filter(|(x, y)| x.0 != y.0).map(|(x, y)| Stitch { v: x.0, a: y.0, b: y.0, w: 0.0, coarse: false }));
            return;
        }
        for (from, to) in [(&a, &b), (&b, &a)] {
            for &(v, f) in from {
                let j = to.partition_point(|x| x.1 < f).clamp(1.min(to.len() - 1), to.len() - 1);
                let i = j.saturating_sub(1);
                let span = to[j].1 - to[i].1;
                let w = if span > 1e-9 { ((f - to[i].1) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
                if v != to[i].0 && v != to[j].0 {
                    self.stitches.push(Stitch { v, a: to[i].0, b: to[j].0, w, coarse: from.len() < to.len() });
                }
            }
        }
    }

    /// Starting positions around the body.
    pub fn arrange(&self, p: &Project, body: &Body) -> Vec<Vec3> {
        let mut out = Vec::with_capacity(self.len());
        for m in &self.meshes {
            if let Some(piece) = p.piece(m.piece) {
                let c = piece.center();
                out.extend(m.uv.iter().map(|&q| piece.placement.place(body, c, q)));
            }
        }
        out
    }

    /// Positions for this garment taken from an earlier drape of the same pieces; new pieces are arranged.
    pub fn carry_over(&self, p: &Project, body: &Body, old: &Garment, old3d: &[Vec3]) -> Vec<Vec3> {
        let mut out = self.arrange(p, body);
        for (i, m) in self.meshes.iter().enumerate() {
            if let Some(j) = old.meshes.iter().position(|o| o.piece == m.piece) {
                let moved = old.meshes[j].transfer(&old3d[old.range(j)], m);
                out[self.range(i)].copy_from_slice(&moved);
            }
        }
        out
    }
}

/// Proposes 1:1 seams between unsewn whole edges of similar length whose ends face each other once arranged.
pub fn auto_seams(p: &Project, body: &Body) -> Vec<(EdgeRef, EdgeRef)> {
    let used = |piece: u32, edge: u32| p.seams.iter().any(|s| s.refs().any(|r| (r.piece, r.edge) == (piece, edge)));
    let mut edges = vec![];
    for piece in &p.pieces {
        let c = piece.center();
        for i in 0..piece.nodes.len() {
            let id = piece.nodes[i].id;
            if !used(piece.id, id) {
                let q = piece.cubic(i);
                let at = |t| piece.placement.place(body, c, q.point_at_length(t));
                edges.push((EdgeRef::whole(piece.id, id), q.length(), [at(0.0), at(0.5), at(1.0)], q.point_at_length(0.5)));
            }
        }
    }
    let mut pairs = vec![];
    for i in 0..edges.len() {
        for j in i + 1..edges.len() {
            let (a, b) = (&edges[i], &edges[j]);
            let ratio = a.1.max(b.1) / a.1.min(b.1).max(1e-6);
            if ratio > 1.08 {
                continue;
            }
            // Outlines all run the same way round, so matching edges run in opposite directions.
            let gap = (a.2[0].distance(b.2[2]) + a.2[1].distance(b.2[1]) + a.2[2].distance(b.2[0])) / 3.0;
            // Sewing these would close the garment through the body (a hem, or two shoulders on one piece).
            if body.distance((a.2[1] + b.2[1]) * 0.5).0 < -0.02 {
                continue;
            }
            // Edges of one piece only meet if wrapping has brought them closer than they are when flat.
            if a.0.piece == b.0.piece && gap as f64 > a.3.distance(b.3) * 0.0008 {
                continue;
            }
            if (gap as f64) < 0.35 {
                pairs.push((gap as f64 + (ratio - 1.0), i, j));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut taken = vec![false; edges.len()];
    let mut out = vec![];
    for (_, i, j) in pairs {
        if !taken[i] && !taken[j] {
            (taken[i], taken[j]) = (true, true);
            out.push((edges[i].0, edges[j].0.flipped()));
        }
    }
    out
}

/// Vertex normals, area weighted and averaged across seams so that sewn edges shade as one surface.
pub fn smooth_normals(g: &Garment, pos: &[Vec3]) -> Vec<Vec3> {
    let mut n = vec![Vec3::ZERO; pos.len()];
    for (i, m) in g.meshes.iter().enumerate() {
        let base = g.start[i];
        for t in &m.tris {
            let [a, b, c] = t.map(|k| (k + base) as usize);
            let f = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
            n[a] += f;
            n[b] += f;
            n[c] += f;
        }
    }
    for v in &mut n {
        *v = v.normalize_or(Vec3::Y);
    }
    let own = n.clone();
    for s in &g.stitches {
        let (v, o) = (s.v as usize, if s.w < 0.5 { s.a } else { s.b } as usize);
        // Skip seams that are still open or folded flat against themselves.
        if pos[v].distance(pos[o]) < 0.012 && own[v].dot(own[o]) > -0.2 {
            n[v] += own[o];
            n[o] += own[v];
        }
    }
    n.iter().map(|v| v.normalize_or(Vec3::Y)).collect()
}

/// Positions for drawing: closed seams are drawn shut, removing the last fraction of a millimetre the
/// solver leaves open. The simulated positions are not touched.
pub fn closed_seams(g: &Garment, pos: &[Vec3]) -> Vec<Vec3> {
    let mut out = pos.to_vec();
    // Finer sides settle onto the coarser line first, then give up one point to each of its corners.
    for corners in [false, true] {
        for s in g.stitches.iter().filter(|s| s.coarse == corners) {
            let (v, a, b) = (s.v as usize, s.a as usize, s.b as usize);
            let to = out[a].lerp(out[b], s.w);
            if to.distance(out[v]) > 0.008 {
                continue;
            }
            if corners {
                out[if s.w < 0.5 { a } else { b }] = out[v];
            } else if a == b {
                let mid = (to + out[v]) * 0.5;
                (out[v], out[a]) = (mid, mid);
            } else {
                out[v] = to;
            }
        }
    }
    out
}
