//! Seams between edge ranges.

use crate::project::Project;
use serde::{Deserialize, Serialize};

/// Part of an edge, from fraction `a` to `b` of its length. `a > b` runs against the outline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeRef {
    pub piece: u32,
    pub edge: u32,
    pub a: f64,
    pub b: f64,
}

impl EdgeRef {
    pub fn whole(piece: u32, edge: u32) -> Self {
        EdgeRef { piece, edge, a: 0.0, b: 1.0 }
    }
    pub fn flipped(self) -> Self {
        EdgeRef { a: self.b, b: self.a, ..self }
    }
    pub fn is_whole(&self) -> bool {
        (self.a - self.b).abs() > 1.0 - 1e-9
    }
    fn overlap(&self, o: &EdgeRef) -> f64 {
        if (self.piece, self.edge) != (o.piece, o.edge) {
            return 0.0;
        }
        self.a.max(self.b).min(o.a.max(o.b)) - self.a.min(self.b).max(o.a.min(o.b))
    }
}

/// Side `a` is joined to side `b`, both walked from their first range to their last and matched by
/// proportion of length. One range each is segment sewing; several is M:N; partial ranges are free sewing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seam {
    pub id: u32,
    pub a: Vec<EdgeRef>,
    pub b: Vec<EdgeRef>,
}

impl Seam {
    pub fn reverse(&mut self) {
        self.b.reverse();
        for r in &mut self.b {
            *r = r.flipped();
        }
    }
    pub fn refs(&self) -> impl Iterator<Item = &EdgeRef> {
        self.a.iter().chain(&self.b)
    }
    pub fn touches_piece(&self, piece: u32) -> bool {
        self.refs().any(|r| r.piece == piece)
    }
}

pub fn ref_length(p: &Project, r: &EdgeRef) -> f64 {
    p.piece(r.piece).and_then(|x| x.edge(r.edge)).map_or(0.0, |c| c.length() * (r.a - r.b).abs())
}

pub fn side_length(p: &Project, side: &[EdgeRef]) -> f64 {
    side.iter().map(|r| ref_length(p, r)).sum()
}

/// Edge `old` was cut at `t`; the part after the cut is now edge `new`.
pub fn on_edge_split(seams: &mut [Seam], piece: u32, old: u32, new: u32, t: f64) {
    for side in seams.iter_mut().flat_map(|s| [&mut s.a, &mut s.b]) {
        let mut out = Vec::with_capacity(side.len() + 1);
        for r in side.drain(..) {
            if (r.piece, r.edge) != (piece, old) {
                out.push(r);
                continue;
            }
            let (lo, hi) = (r.a.min(r.b), r.a.max(r.b));
            let mut parts = vec![];
            if lo < t - 1e-9 {
                parts.push(EdgeRef { edge: old, a: lo / t, b: (hi / t).min(1.0), ..r });
            }
            if hi > t + 1e-9 {
                parts.push(EdgeRef { edge: new, a: ((lo - t) / (1.0 - t)).max(0.0), b: (hi - t) / (1.0 - t), ..r });
            }
            if r.a > r.b {
                parts.reverse();
                parts.iter_mut().for_each(|p| *p = p.flipped());
            }
            out.extend(parts);
        }
        *side = out;
    }
}

/// The point starting `gone` was deleted, so `prev` now covers both edges. Lengths are from before.
pub fn on_edges_merged(seams: &mut [Seam], piece: u32, prev: u32, gone: u32, len_prev: f64, len_gone: f64) {
    let f = len_prev / (len_prev + len_gone).max(1e-9);
    for side in seams.iter_mut().flat_map(|s| [&mut s.a, &mut s.b]) {
        let mut out: Vec<EdgeRef> = Vec::with_capacity(side.len());
        for mut r in side.drain(..) {
            if r.piece == piece && r.edge == prev {
                (r.a, r.b) = (r.a * f, r.b * f);
            } else if r.piece == piece && r.edge == gone {
                (r.edge, r.a, r.b) = (prev, f + r.a * (1.0 - f), f + r.b * (1.0 - f));
            }
            match out.last_mut() {
                Some(l) if (l.piece, l.edge) == (r.piece, r.edge) && (l.b - r.a).abs() < 1e-6 && (l.b > l.a) == (r.b > r.a) => {
                    l.b = r.b;
                }
                _ => out.push(r),
            }
        }
        *side = out;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub seam: u32,
    /// Errors stop the seam from being simulated; the rest are warnings.
    pub error: bool,
    pub text: String,
}

pub fn validate(p: &Project) -> Vec<Issue> {
    let mut out = vec![];
    let mut push = |seam, error, text: String| out.push(Issue { seam, error, text });
    for (i, s) in p.seams.iter().enumerate() {
        let (la, lb) = (side_length(p, &s.a), side_length(p, &s.b));
        if la < 1.0 || lb < 1.0 {
            push(s.id, true, "One side has no length".into());
            continue;
        }
        let ratio = la.max(lb) / la.min(lb);
        // Rib and eased sleeve caps differ on purpose by up to a fifth.
        if ratio > 1.22 {
            push(s.id, false, format!("Sides differ by {:.0}%: {la:.0} mm and {lb:.0} mm", (ratio - 1.0) * 100.0));
        }
        if s.a.iter().any(|x| s.b.iter().any(|y| x.overlap(y) > 1e-6)) {
            push(s.id, true, "An edge is sewn to itself".into());
        }
        for o in &p.seams[..i] {
            if s.refs().any(|x| o.refs().any(|y| x.overlap(y) > 1e-6)) {
                push(s.id, false, format!("Shares an edge with seam {}", o.id));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_then_merge_restores_the_seam() {
        let whole = EdgeRef::whole(1, 0);
        for r in [whole, whole.flipped(), EdgeRef { a: 0.2, b: 0.9, ..whole }] {
            let mut seams = vec![Seam { id: 1, a: vec![r], b: vec![EdgeRef::whole(2, 0)] }];
            on_edge_split(&mut seams, 1, 0, 9, 0.4);
            assert_eq!(seams[0].a.len(), 2);
            on_edges_merged(&mut seams, 1, 0, 9, 40.0, 60.0);
            assert_eq!(seams[0].a.len(), 1);
            let g = seams[0].a[0];
            assert!((g.a - r.a).abs() < 1e-9 && (g.b - r.b).abs() < 1e-9, "{g:?} vs {r:?}");
        }
    }

    #[test]
    fn reversing_twice_is_identity() {
        let mut s = Seam { id: 1, a: vec![EdgeRef::whole(1, 0)], b: vec![EdgeRef::whole(2, 0), EdgeRef::whole(2, 1)] };
        let before = s.clone();
        s.reverse();
        assert_eq!(s.b[0], EdgeRef::whole(2, 1).flipped());
        s.reverse();
        assert_eq!(s, before);
    }
}
