//! Long-range tension.
//!
//! One Gauss-Seidel pass moves a load only from triangle to neighbouring triangle, so a panel that hangs
//! from its shoulder seam used to stretch by however much the solver had not caught up yet: a few percent,
//! the same for denim and silk. Here every piece also gets much coarser meshes. A coarse triangle stands
//! for the mean deformation of the cloth around it and takes up the tension over long distances at once.
//!
//! It does not make cloth stiffer. It pulls only where the averaged cloth is longer than the material allows
//! under the tension it already carries, and averaging can shorten a wrinkled sheet but never lengthen it.
//!
//! Averages are weighted by mass, and corrections are spread back with the transposed weights, so each
//! correction is a projection in the metric of the kinetic energy and cannot add energy.

use crate::strain::Rest;
use glam::{DVec2, Vec2, Vec3};
use gsp_core::garment::Garment;
use gsp_core::mesh::triangulate;
use gsp_core::{FabricPhysics, Piece};
use std::collections::HashMap;

struct Element {
    i: [u32; 3],
    rest: Rest,
    /// Area of the cloth it stands for, m2. Not the area of its own triangle, which averaging shrinks.
    covers: f32,
}

pub struct Level {
    /// First particle and number of particles of the piece.
    first: usize,
    /// For each particle, the coarse nodes it belongs to and how much.
    share: Vec<([u32; 3], [f32; 3])>,
    uv: Vec<Vec2>,
    grain: Vec2,
    elements: Vec<Element>,
    /// Coarse element that each fine triangle lies in.
    pub parent: Vec<u32>,
    /// First fine triangle of the piece.
    pub first_tri: usize,
    k: Vec2,
    poisson: f32,
    max: f32,
    nodes: Vec<Vec3>,
    moved: Vec<Vec3>,
    /// How readily each node gives way.
    inv: Vec<f32>,
    /// One over the mass each node averages.
    average: Vec<f32>,
    /// Mass of each particle as used for averaging.
    mass: Vec<f32>,
    /// Tension that the other levels carry, and what this one adds, N/m along warp and weft.
    fine: Vec<Vec2>,
    /// Strain this level reads but the cloth does not have, learned from the fine triangles. Averages over a
    /// bend can look stretched, and pulling on that would straighten the bend.
    bias: Vec<Vec2>,
    pub tension: Vec<Vec2>,
}

impl Level {
    /// A coarse mesh with nodes about `spacing` mm apart, or nothing if the piece is too small to need one.
    pub fn new(piece: &Piece, g: &Garment, mesh: usize, spacing: f64, f: &FabricPhysics, first_tri: usize) -> Option<Level> {
        let m = &g.meshes[mesh];
        let coarse = triangulate(piece, spacing, &HashMap::new()).ok()?;
        if coarse.tris.len() < 4 || coarse.uv.len() * 2 > m.uv.len() {
            return None;
        }
        let locate = |p: DVec2| {
            let mut best = (f64::MAX, 0, [0.0; 3]);
            for (t, i) in coarse.tris.iter().enumerate() {
                let [a, b, c] = i.map(|k| coarse.uv[k as usize]);
                let d = (b - a).perp_dot(c - a);
                let (u, v) = ((p - a).perp_dot(c - a) / d, (b - a).perp_dot(p - a) / d);
                let w = [1.0 - u - v, u, v];
                let miss = w.iter().map(|x| (-x).max(0.0)).fold(0.0, f64::max);
                if miss < best.0 {
                    best = (miss, t, w);
                }
            }
            // Curved outlines leave slivers outside the coarse mesh; the nearest inside mix will do.
            let w = best.2.map(|x| x.max(0.0));
            let sum: f64 = w.iter().sum();
            (best.1, w.map(|x| (x / sum) as f32))
        };
        let share =
            m.uv.iter()
                .map(|p| {
                    let (t, w) = locate(*p);
                    (coarse.tris[t], w)
                })
                .collect();
        let parent: Vec<u32> = m.tris.iter().map(|t| locate(t.iter().map(|k| m.uv[*k as usize]).sum::<DVec2>() / 3.0).0 as u32).collect();
        let zero = Rest { b: [Vec2::ZERO; 3], area: 0.0 };
        let mut elements: Vec<Element> = coarse.tris.iter().map(|t| Element { i: *t, rest: zero, covers: 0.0 }).collect();
        for (t, p) in m.tris.iter().zip(&parent) {
            let [a, b, c] = t.map(|k| m.uv[k as usize]);
            elements[*p as usize].covers += ((b - a).perp_dot(c - a) * 0.5e-6) as f32;
        }
        Some(Level {
            first: g.start[mesh] as usize,
            share,
            mass: vec![0.0; m.uv.len()],
            uv: m.uv.iter().map(|q| (*q * 0.001).as_vec2()).collect(),
            grain: Vec2::from_angle(piece.grain_deg.to_radians() as f32),
            parent,
            first_tri,
            k: Vec2::new(f.warp, f.weft).max(Vec2::ONE),
            poisson: f.poisson.clamp(0.0, 0.49),
            max: f.max_stretch.max(0.1) * 0.01,
            nodes: vec![Vec3::ZERO; coarse.uv.len()],
            moved: vec![Vec3::ZERO; coarse.uv.len()],
            inv: vec![0.0; coarse.uv.len()],
            average: vec![0.0; coarse.uv.len()],
            fine: vec![Vec2::ZERO; elements.len()],
            bias: vec![Vec2::ZERO; elements.len()],
            tension: vec![Vec2::ZERO; elements.len()],
            elements,
        })
    }

    /// Sets up averaging for these particle masses. The rest shape is averaged in the same way, which makes a
    /// uniform stretch read exactly right on the coarse mesh, at its edges too.
    pub fn weigh(&mut self, inv_mass: &[f32]) {
        let inv = &inv_mass[self.first..self.first + self.share.len()];
        let typical = inv.iter().filter(|w| **w > 0.0).fold(0.0, |m: f32, w| m.max(1.0 / w)).max(1e-9);
        let mut mass = vec![0.0f32; self.nodes.len()];
        // Pinned particles count in the average but do not give way, so a node moves only by its free share.
        let mut free = vec![0.0f32; self.nodes.len()];
        let mut uv = vec![Vec2::ZERO; self.nodes.len()];
        for ((((n, w), q), im), own) in self.share.iter().zip(&self.uv).zip(inv).zip(&mut self.mass) {
            let m = if *im > 0.0 { 1.0 / im } else { typical * 1000.0 };
            *own = m;
            for (n, w) in n.iter().zip(w) {
                mass[*n as usize] += *w * m;
                free[*n as usize] += if *im > 0.0 { *w * m } else { 0.0 };
                uv[*n as usize] += *q * (*w * m);
            }
        }
        for (((u, m), f), (i, average)) in uv.iter_mut().zip(&mass).zip(&free).zip(self.inv.iter_mut().zip(&mut self.average)) {
            let m = m.max(1e-12);
            *u /= m;
            *average = 1.0 / m;
            *i = f / (m * m);
        }
        for e in &mut self.elements {
            let q = e.i.map(|k| uv[k as usize]);
            let twice = (q[1] - q[0]).perp_dot(q[2] - q[0]);
            // Averaging can flatten a corner triangle; one that small measures nothing useful.
            e.rest = if twice > 1e-6 { Rest::new(q, self.grain) } else { Rest { b: [Vec2::ZERO; 3], area: 0.0 } };
        }
    }

    /// Takes in, for each fine triangle, the total tension along warp and weft (N/m), how much longer it is than
    /// that tension explains, and its area. Remembers the tension that others carry and corrects `bias`: if this
    /// level pulls and the cloth under it goes slack, the pull was a misreading.
    pub fn listen(&mut self, all: impl Iterator<Item = (Vec2, Vec2, f32)>, trust: f32) {
        /// No reading is off by more than this.
        const MOST: f32 = 0.03;
        let mut sum = vec![(Vec2::ZERO, Vec2::ZERO); self.fine.len()];
        for (p, (t, e, a)) in self.parent.iter().zip(all) {
            let s = &mut sum[*p as usize];
            s.0 += t * a;
            s.1 += e * a;
        }
        for (i, (t, e)) in sum.into_iter().enumerate() {
            let area = self.elements[i].covers.max(1e-12);
            let others = (t / area - self.tension[i]).max(Vec2::ZERO);
            self.fine[i] = self.fine[i].lerp(others, trust);
            self.bias[i] = (self.bias[i] - e / area * trust).clamp(Vec2::ZERO, Vec2::splat(MOST));
        }
    }

    /// `pos` and `inv_mass` are those of this piece only.
    pub fn solve(&mut self, pos: &mut [Vec3], inv_mass: &[f32], per_h2: f32, first: bool) {
        if first {
            self.tension.fill(Vec2::ZERO);
        }
        self.nodes.fill(Vec3::ZERO);
        for (((n, w), p), m) in self.share.iter().zip(pos.iter()).zip(&self.mass) {
            let q = *p * *m;
            for (n, w) in n.iter().zip(w) {
                self.nodes[*n as usize] += q * *w;
            }
        }
        for (x, i) in self.nodes.iter_mut().zip(&self.average) {
            *x *= *i;
        }
        self.moved.copy_from_slice(&self.nodes);
        for (((e, fine), bias), tension) in self.elements.iter().zip(&self.fine).zip(&self.bias).zip(&mut self.tension) {
            if e.rest.area <= 0.0 || e.covers <= 0.0 {
                continue;
            }
            let i = e.i.map(|k| k as usize);
            let w = i.map(|k| self.inv[k]);
            for axis in 0..2 {
                let (u, v) = e.rest.axes_from(i.map(|k| self.moved[k]));
                let f = if axis == 0 { u } else { v };
                let len = f.length();
                let k = self.k[axis];
                let across = self.poisson * fine[1 - axis] / (self.k.x * self.k.y).sqrt();
                let (allowed, k) = elastic(fine[axis] + tension[axis], k, self.max);
                let c = len - 1.0 - bias[axis] - (allowed - across).max(0.0);
                let b = e.rest.b.map(|b| b[axis]);
                let sum = w[0] * b[0] * b[0] + w[1] * b[1] * b[1] + w[2] * b[2] * b[2];
                // The cloth can pull but not push, so an earlier pull may be taken back but never turned round.
                let unit = per_h2 / e.covers;
                let push = (c / (sum + unit / k)).max(-tension[axis] / unit);
                if push == 0.0 {
                    continue;
                }
                tension[axis] += push * unit;
                let dir = f * (push / len);
                for j in 0..3 {
                    self.moved[i[j]] -= dir * (b[j] * w[j]);
                }
            }
        }
        for (m, x) in self.moved.iter_mut().zip(&self.nodes) {
            *m -= *x;
        }
        for (((n, w), p), im) in self.share.iter().zip(pos.iter_mut()).zip(inv_mass) {
            if *im > 0.0 {
                *p += self.moved[n[0] as usize] * w[0] + self.moved[n[1] as usize] * w[1] + self.moved[n[2] as usize] * w[2];
            }
        }
    }
}

/// Strain under a tension (N/m) and the stiffness there. Beyond `max` the yarns are straight.
pub fn elastic(tension: f32, k: f32, max: f32) -> (f32, f32) {
    let e = tension / k;
    if e > max { (max + (e - max) / crate::membrane::LOCK, k * crate::membrane::LOCK) } else { (e, k) }
}
