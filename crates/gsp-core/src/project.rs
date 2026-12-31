//! The document: everything that is saved and undone.

use crate::avatar::{Avatar, Sex};
use crate::fabric::{Fabric, PRESETS};
use crate::pattern::Piece;
use crate::sewing::{EdgeRef, Seam, on_edge_split, on_edges_merged};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SimSettings {
    /// Average distance between cloth particles, mm.
    pub spacing: f64,
    pub substeps: u32,
    /// Constraint passes per substep.
    pub iterations: u32,
    /// m/s², downwards.
    pub gravity: f32,
    /// Fraction of velocity lost per second.
    pub damping: f32,
    /// m/s.
    pub wind: [f32; 3],
    /// Gap kept between cloth and skin, mm.
    pub skin_gap: f32,
    pub self_collision: bool,
}

impl Default for SimSettings {
    fn default() -> Self {
        SimSettings { spacing: 14.0, substeps: 20, iterations: 1, gravity: 9.81, damping: 1.5, wind: [0.0; 3], skin_gap: 3.0, self_collision: true }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub pieces: Vec<Piece>,
    pub seams: Vec<Seam>,
    pub fabrics: Vec<Fabric>,
    pub avatar: Avatar,
    pub sim: SimSettings,
    pub next_id: u32,
}

impl Default for Project {
    fn default() -> Self {
        let fabrics = PRESETS.iter().enumerate().filter_map(|(i, n)| Fabric::from_preset(i as u32, n)).collect();
        Project {
            name: "Untitled".into(),
            pieces: vec![],
            seams: vec![],
            fabrics,
            avatar: Avatar::default_for(Sex::Male),
            sim: SimSettings::default(),
            next_id: 100,
        }
    }
}

impl Project {
    pub fn fresh_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }
    pub fn piece(&self, id: u32) -> Option<&Piece> {
        self.pieces.iter().find(|p| p.id == id)
    }
    pub fn piece_mut(&mut self, id: u32) -> Option<&mut Piece> {
        self.pieces.iter_mut().find(|p| p.id == id)
    }
    pub fn fabric(&self, id: u32) -> Option<&Fabric> {
        self.fabrics.iter().find(|f| f.id == id)
    }

    pub fn sew(&mut self, a: Vec<EdgeRef>, b: Vec<EdgeRef>) -> u32 {
        let id = self.fresh_id();
        self.seams.push(Seam { id, a, b });
        id
    }

    /// Adds a point on an edge; seams on that edge keep covering the same stretch.
    pub fn split_edge(&mut self, piece: u32, edge: u32, t: f64) -> Option<u32> {
        let t = t.clamp(0.02, 0.98);
        let new = self.piece_mut(piece)?.split_edge(edge, t)?;
        on_edge_split(&mut self.seams, piece, edge, new, t);
        Some(new)
    }

    /// Removes a point, joining its two edges. Refuses to go below a triangle.
    pub fn delete_node(&mut self, piece: u32, node: u32) -> bool {
        let Some(p) = self.pieces.iter_mut().find(|p| p.id == piece) else { return false };
        let Some(i) = p.index_of(node).filter(|_| p.nodes.len() > 3) else { return false };
        let k = (i + p.nodes.len() - 1) % p.nodes.len();
        let (l0, l1) = (p.cubic(k).length(), p.cubic(i).length());
        let prev = p.nodes[k].id;
        let f = l0 / (l0 + l1).max(1e-9);
        for n in &mut p.notches {
            if n.edge == prev {
                n.t *= f;
            } else if n.edge == node {
                (n.edge, n.t) = (prev, f + n.t * (1.0 - f));
            }
        }
        p.nodes.remove(i);
        on_edges_merged(&mut self.seams, piece, prev, node, l0, l1);
        true
    }

    pub fn remove_piece(&mut self, id: u32) {
        self.pieces.retain(|p| p.id != id);
        self.seams.retain(|s| !s.touches_piece(id));
    }

    pub fn duplicate_piece(&mut self, id: u32) -> Option<u32> {
        let mut p = self.piece(id)?.clone();
        p.id = self.fresh_id();
        p.name += " copy";
        let (lo, hi) = p.bounds();
        p.pos.x += hi.x - lo.x + 40.0;
        let new = p.id;
        self.pieces.push(p);
        Some(new)
    }
}
