//! In-plane cloth: one orthotropic element per triangle.
//!
//! Each triangle carries three strains, stretch along the warp, stretch along the weft and shear, each with
//! its own stiffness. Springs along mesh edges cannot do this: on any triangle mesh a warp pull also loads
//! edges that lie partly along the weft, so the directions and the shear are never independent.

use crate::coarse::elastic;
use crate::strain::{Rest, Strain};
use glam::{Vec2, Vec3, Vec3A};
use gsp_core::FabricPhysics;

/// How much harder cloth resists once its yarns are pulled straight.
pub const LOCK: f32 = 8.0;
/// Cloth pushed together buckles into folds smaller than a triangle, so it resists far less than when pulled.
const BUCKLE: f32 = 0.2;
/// Yarns in a weave jam against each other at about this shear, radians.
const JAM: f32 = 0.6;

/// A fabric in the form the solver uses. Elements refer to it by index, which keeps them small.
#[derive(Clone, Copy, Debug)]
pub struct Material {
    /// Stiffness along warp and weft (N/m) and in shear (N/m per radian).
    k: Vec3,
    /// Contraction one way per unit of tension the other way, m/N.
    across: f32,
    damping: f32,
    max: f32,
    yields: f32,
}

impl Material {
    pub fn new(f: &FabricPhysics) -> Material {
        let k = Vec3::new(f.warp, f.weft, f.shear).max(Vec3::ONE);
        Material {
            k,
            across: f.poisson.clamp(0.0, 0.49) / (k.x * k.y).sqrt(),
            damping: f.damping.clamp(0.0, 1.0),
            max: f.max_stretch.max(0.1) * 0.01,
            yields: if f.yield_stretch > 0.0 { f.yield_stretch.max(f.max_stretch) * 0.01 } else { f32::MAX },
        }
    }

    /// The elastic limit, as a fraction.
    pub fn limit(&self) -> f32 {
        self.max
    }

    /// Stiffness on the current part of the force curve, and the strain at which its extension crosses zero.
    /// Which part applies depends on the force and not on the strain, so that a strain the solver has not
    /// removed yet is never mistaken for a material at its limit. `held` is the tension taken by the coarse
    /// levels; it stretches this triangle as well.
    #[inline]
    fn branch(&self, strain: f32, k: f32, own: f32, held: f32) -> (f32, f32) {
        let tension = held + own;
        if tension > k * self.max {
            (k * LOCK, self.max * (1.0 - 1.0 / LOCK) + held / (k * LOCK))
        } else if strain < 0.0 && tension <= 0.0 {
            (k * BUCKLE, 0.0)
        } else {
            (k, held / k)
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Membrane {
    pub i: [u32; 3],
    /// Index of the material.
    pub material: u32,
    /// Shape gradients of corners 1 and 2; corner 0 is minus their sum.
    b: [Vec2; 2],
    area: f32,
    /// Sums of inverse mass times gradient products (xx, xy, yy).
    sums: Vec3,
    /// Stretch along warp and weft that will not recover.
    pub set: Vec2,
    /// Tension that the coarse levels carry through this triangle, N/m.
    pub held: Vec2,
    /// Impulses (force x substep squared) for warp, weft and shear in the current substep. Negative pulls.
    lambda: Vec3,
}

impl Membrane {
    pub fn new(i: [u32; 3], uv: [Vec2; 3], grain: Vec2, material: u32) -> Membrane {
        let rest = Rest::new(uv, grain);
        Membrane { i, material, b: [rest.b[1], rest.b[2]], area: rest.area, sums: Vec3::ZERO, set: Vec2::ZERO, held: Vec2::ZERO, lambda: Vec3::ZERO }
    }

    /// Must be called whenever the inverse masses of the corners change.
    pub fn weigh(&mut self, w: [f32; 3]) {
        let b = [-self.b[0] - self.b[1], self.b[0], self.b[1]];
        self.sums = (0..3).map(|i| Vec3::new(b[i].x * b[i].x, b[i].x * b[i].y, b[i].y * b[i].y) * w[i]).sum();
    }

    #[inline]
    pub fn begin(&mut self) {
        self.lambda = Vec3::ZERO;
    }

    /// Tension along warp and weft, N/m; negative when squeezed.
    pub fn tension(&self, per_h2: f32) -> Vec2 {
        Vec2::new(-self.lambda.x, -self.lambda.y) * (per_h2 / self.area)
    }

    pub fn area(&self) -> f32 {
        self.area
    }

    /// The warp and weft unit vectors as they lie on the deformed triangle.
    #[inline]
    fn axes(&self, x: &[Vec3; 3]) -> (Vec3, Vec3) {
        let (d, e) = (x[1] - x[0], x[2] - x[0]);
        (d * self.b[0].x + e * self.b[1].x, d * self.b[0].y + e * self.b[1].y)
    }

    pub fn strain(&self, x: [Vec3; 3]) -> Strain {
        let (u, v) = self.axes(&x);
        Strain::of(u, v)
    }

    /// One Gauss-Seidel step. Returns how far each corner moves.
    #[inline]
    pub fn solve(&mut self, m: &Material, x: [Vec3; 3], prev: [Vec3; 3], w: [f32; 3], per_h2: f32) -> [Vec3; 3] {
        let (fu, fv) = self.axes(&x);
        // Reciprocal lengths; the strains follow without further divisions.
        let (ru, rv) = (1.0 / fu.length().max(1e-6), 1.0 / fv.length().max(1e-6));
        let (nu, nv) = (fu * ru, fv * rv);
        let s = nu.dot(nv);
        let eu = fu.dot(nu) - 1.0 - self.set.x;
        let ev = fv.dot(nv) - 1.0 - self.set.y;
        let unit = per_h2 / self.area;
        let (ku, ou) = m.branch(eu, m.k.x, -self.lambda.x * unit, self.held.x);
        let (kv, ov) = m.branch(ev, m.k.y, -self.lambda.y * unit, self.held.y);
        let (ks, os) = if s.abs() > JAM { (m.k.z * LOCK, JAM.copysign(s) * (1.0 - 1.0 / LOCK)) } else { (m.k.z, 0.0) };
        let a = Vec3::new(unit / ku, unit / kv, unit / ks);
        let across = -m.across * unit;

        // Gradients: corner i moves along b.x * P + b.y * Q.
        let (p, q) = ((nv - nu * s) * ru, (nu - nv * s) * rv);
        let (xx, xy, yy) = self.sums.into();
        let sin2 = 1.0 - s * s;
        let d = m.damping;
        let g = 1.0 + d;
        // The dot products of nu, nv, p and q all reduce to s and the lengths.
        let m00 = g * xx + a.x;
        let m11 = g * yy + a.y;
        let m22 = g * sin2 * (xx * ru * ru - 2.0 * xy * s * ru * rv + yy * rv * rv) + a.z;
        let m01 = g * xy * s + across;
        let m02 = g * xy * sin2 * rv;
        let m12 = g * xy * sin2 * ru;

        let (pu, pv) = self.axes(&prev);
        let (du, dv) = (fu - pu, fv - pv);
        let l = self.lambda;
        let r0 = -(eu - ou) - a.x * l.x - across * l.y - d * du.dot(nu);
        let r1 = -(ev - ov) - a.y * l.y - across * l.x - d * dv.dot(nv);
        let r2 = -(s - os) - a.z * l.z - d * (du.dot(p) + dv.dot(q));

        // Symmetric 3x3 solve by cofactors.
        let (c00, c01, c02) = (m11 * m22 - m12 * m12, m02 * m12 - m01 * m22, m01 * m12 - m02 * m11);
        let det = m00 * c00 + m01 * c01 + m02 * c02;
        if det <= 0.0 || !det.is_finite() {
            return [Vec3::ZERO; 3];
        }
        let inv = 1.0 / det;
        let (c11, c12, c22) = (m00 * m22 - m02 * m02, m01 * m02 - m00 * m12, m00 * m11 - m01 * m01);
        let step = Vec3::new(c00 * r0 + c01 * r1 + c02 * r2, c01 * r0 + c11 * r1 + c12 * r2, c02 * r0 + c12 * r1 + c22 * r2) * inv;
        self.lambda += step;
        let (pp, qq) = (nu * step.x + p * step.z, nv * step.y + q * step.z);
        let one = pp * self.b[0].x + qq * self.b[0].y;
        let two = pp * self.b[1].x + qq * self.b[1].y;
        [-(one + two) * w[0], one * w[1], two * w[2]]
    }

    /// Lets stretch beyond the yield point become permanent, a little each frame. Goes by the tension in the
    /// cloth: strain that the solver merely has not removed yet must not leave a mark.
    pub fn creep(&mut self, m: &Material, per_h2: f32) {
        /// Share of the excess that sets per frame; about a tenth of a second to settle.
        const RATE: f32 = 0.15;
        /// Cloth would tear long before this.
        const MOST: f32 = 0.5;
        if m.yields == f32::MAX {
            return;
        }
        let t = self.tension(per_h2) + self.held;
        for (set, t, k) in [(&mut self.set.x, t.x, m.k.x), (&mut self.set.y, t.y, m.k.y)] {
            let over = elastic(t, k, m.max).0 - m.yields;
            if over > 0.0 {
                *set = (*set + over * RATE).min(MOST);
            }
        }
    }

    /// Strain that the current tension would cause in this material. The difference from the measured
    /// strain is what the solver has not resolved.
    pub fn explained(&self, m: &Material, per_h2: f32) -> Vec2 {
        let t = self.tension(per_h2) + self.held;
        let one = |t: f32, k: f32| if t < 0.0 { t / (k * BUCKLE) } else { elastic(t, k, m.max).0 };
        self.set + Vec2::new(one(t.x, m.k.x) - m.across * t.y, one(t.y, m.k.y) - m.across * t.x)
    }
}

/// Bending across the edge shared by two triangles, for cloth that is flat at rest (the isometric bending
/// energy of Bergou et al. 2006). The energy is quadratic in the positions, so it is cheap and very stable.
#[derive(Clone, Copy, Debug)]
pub struct Hinge {
    /// The shared edge, then the two opposite corners.
    pub i: [u32; 4],
    /// Weights of corners 1 to 3; the weight of corner 0 is minus their sum.
    c: [f32; 3],
    /// Inverse stiffness.
    soft: f32,
    damping: f32,
    /// Sum of inverse mass times squared weight.
    sum: f32,
    lambda: Vec3A,
}

impl Hinge {
    #[inline]
    pub fn begin(&mut self) {
        self.lambda = Vec3A::ZERO;
    }

    pub fn new(i: [u32; 4], uv: [Vec2; 4], grain: Vec2, f: &FabricPhysics) -> Hinge {
        let cot = |a: Vec2, b: Vec2| a.dot(b) / a.perp_dot(b).abs().max(1e-12);
        let e = uv[1] - uv[0];
        let c01 = cot(e, uv[2] - uv[0]);
        let c02 = cot(e, uv[3] - uv[0]);
        let c03 = cot(-e, uv[2] - uv[1]);
        let c04 = cot(-e, uv[3] - uv[1]);
        let area = 0.5 * (e.perp_dot(uv[2] - uv[0]).abs() + e.perp_dot(uv[3] - uv[0]).abs());
        // Folding over this edge curves the cloth at right angles to it.
        let along = e.normalize_or(Vec2::X).perp_dot(grain).powi(2);
        let rigidity = (f.bend_warp * along + f.bend_weft * (1.0 - along)).max(0.01) * 1e-6;
        Hinge {
            i,
            c: [c01 + c02, -c01 - c03, -c02 - c04],
            // On a triangle lattice a cylinder of any direction then stores exactly B x curvature^2 / 2 per area.
            soft: area / rigidity,
            damping: f.damping.clamp(0.0, 1.0),
            sum: 0.0,
            lambda: Vec3A::ZERO,
        }
    }

    /// Must be called whenever the inverse masses of the corners change.
    pub fn weigh(&mut self, w: [f32; 4]) {
        let [a, b, c] = self.c;
        self.sum = w[0] * (a + b + c).powi(2) + w[1] * a * a + w[2] * b * b + w[3] * c * c;
    }

    #[inline]
    pub fn solve(&mut self, x: [Vec3; 4], prev: [Vec3; 4], w: [f32; 4], per_h2: f32) -> [Vec3; 4] {
        let [a, b, c] = self.c;
        // Four lanes at a time: this is the hottest loop of the program.
        let at = |x: &[Vec3; 4]| {
            let x = x.map(Vec3A::from);
            (x[1] - x[0]) * a + (x[2] - x[0]) * b + (x[3] - x[0]) * c
        };
        let soft = per_h2 * self.soft;
        let bent = at(&x);
        let gain = 1.0 / ((1.0 + self.damping) * self.sum + soft);
        let step = (-bent - self.lambda * soft - (bent - at(&prev)) * self.damping) * gain;
        self.lambda += step;
        [step * (-(a + b + c) * w[0]), step * (a * w[1]), step * (b * w[2]), step * (c * w[3])].map(Vec3::from)
    }
}
