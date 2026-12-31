//! Parametric mannequin. The body is an implicit surface baked into a distance grid; the visible mesh
//! is extracted from that same grid, so what cloth collides with is exactly what is drawn.

use glam::{UVec3, Vec2, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Sex {
    Male,
    Female,
}

/// Body measurements in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Avatar {
    pub sex: Sex,
    pub height: f32,
    pub chest: f32,
    pub waist: f32,
    pub hip: f32,
    /// Across the back, shoulder tip to shoulder tip.
    pub shoulder: f32,
    pub neck: f32,
    /// Shoulder tip to wrist.
    pub arm: f32,
    /// Floor to crotch.
    pub leg: f32,
    /// Arm angle below horizontal, degrees.
    pub arm_angle: f32,
}

impl Avatar {
    pub fn default_for(sex: Sex) -> Self {
        match sex {
            Sex::Male => Avatar { sex, height: 1760., chest: 980., waist: 820., hip: 980., shoulder: 440., neck: 380., arm: 590., leg: 800., arm_angle: 42. },
            Sex::Female => Avatar { sex, height: 1660., chest: 880., waist: 690., hip: 950., shoulder: 385., neck: 325., arm: 550., leg: 760., arm_angle: 42. },
        }
    }
}

/// A place on the body that pattern pieces are arranged around. `out` faces away from the body.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub origin: Vec3,
    pub up: Vec3,
    pub out: Vec3,
}

pub struct Body {
    pub verts: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub tris: Vec<[u32; 3]>,
    grid: Grid,
    pub neck: Frame,
    pub chest: Frame,
    pub hip: Frame,
    /// Index 0 is the +x (avatar's left) arm.
    pub arms: [Frame; 2],
    pub legs: [Frame; 2],
    /// Height of the highest point of the shoulder line beside the neck, m.
    pub neck_side_y: f32,
}

struct Grid {
    lo: Vec3,
    cell: f32,
    n: UVec3,
    d: Vec<f32>,
}

impl Grid {
    fn idx(&self, x: u32, y: u32, z: u32) -> usize {
        ((y * self.n.z + z) * self.n.x + x) as usize
    }
    fn at(&self, i: UVec3) -> f32 {
        self.d[self.idx(i.x, i.y, i.z)]
    }
    fn pos(&self, i: UVec3) -> Vec3 {
        self.lo + i.as_vec3() * self.cell
    }
}

fn smin(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn ellipse2(p: Vec2, r: Vec2) -> f32 {
    let (k0, k1) = ((p / r).length(), (p / (r * r)).length());
    if k1 < 1e-6 { -r.min_element() } else { k0 * (k0 - 1.0) / k1 }
}

fn ellipsoid(p: Vec3, r: Vec3) -> f32 {
    let (k0, k1) = ((p / r).length(), (p / (r * r)).length());
    if k1 < 1e-6 { -r.min_element() } else { k0 * (k0 - 1.0) / k1 }
}

/// Capsule whose radius runs from `ra` to `rb`.
fn limb(p: Vec3, a: Vec3, b: Vec3, ra: f32, rb: f32) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
    p.distance(a + ab * t) - (ra + (rb - ra) * t)
}

/// Torso cross-section: ellipse half-axes and forward offset at a height.
#[derive(Clone, Copy)]
struct Slice {
    y: f32,
    r: Vec2,
    z: f32,
}

struct Shape {
    female: bool,
    s: f32,
    slices: Vec<Slice>,
    chest_y: f32,
    bust: f32,
    shoulder_y: f32,
    joints: [[Vec3; 3]; 2],
    hands: [Vec3; 2],
    leg: f32,
    height: f32,
    hip_x: f32,
    neck_r: f32,
    neck_y: f32,
}

impl Shape {
    fn new(a: &Avatar) -> Shape {
        let m = 0.001;
        let (h, leg) = (a.height * m, a.leg * m);
        let female = a.sex == Sex::Female;
        let s = h / 1.76;
        let hip_y = leg + 0.045 * h;
        let shoulder_y = 0.815 * h;
        let up = |t: f32| hip_y + (shoulder_y - hip_y) * t;
        let (waist_y, chest_y) = (up(if female { 0.46 } else { 0.42 }), up(0.74));
        let axes = |girth: f32, depth: f32| {
            // Ramanujan's ellipse perimeter for half-axes (1, depth), solved for scale.
            let p = PI * (3.0 * (1.0 + depth) - ((3.0 + depth) * (1.0 + 3.0 * depth)).sqrt());
            Vec2::new(1.0, depth) * (girth * m / p)
        };
        let (hip, waist, chest) = (axes(a.hip, 0.70), axes(a.waist, 0.72), axes(a.chest, 0.68));
        let slices = vec![
            Slice { y: leg - 0.03 * s, r: hip * Vec2::new(0.80, 0.80), z: 0.0 },
            Slice { y: hip_y, r: hip, z: -0.006 * s },
            Slice { y: waist_y, r: waist, z: 0.004 * s },
            Slice { y: chest_y, r: chest, z: 0.0 },
            Slice { y: up(0.90), r: chest * Vec2::new(0.93, 0.86), z: -0.008 * s },
            Slice { y: shoulder_y, r: chest * Vec2::new(0.62, 0.56), z: -0.014 * s },
            Slice { y: shoulder_y + 0.035 * s, r: Vec2::splat(a.neck * m / TAU) * Vec2::new(1.25, 1.1), z: -0.012 * s },
        ];
        let ang = a.arm_angle.to_radians();
        let tip = a.shoulder * m * 0.5;
        let reach = a.arm * m;
        let mut joints = [[Vec3::ZERO; 3]; 2];
        let mut hands = [Vec3::ZERO; 2];
        for (i, side) in [1.0f32, -1.0].into_iter().enumerate() {
            let d = Vec3::new(side * ang.cos(), -ang.sin(), 0.0);
            let j = Vec3::new(side * (tip - 0.040 * s), shoulder_y - 0.030 * s, -0.012 * s);
            let elbow = j + d * reach * 0.50;
            let wrist = elbow + (d + Vec3::Z * 0.10).normalize() * reach * 0.44;
            joints[i] = [j, elbow, wrist];
            hands[i] = wrist + (d + Vec3::Z * 0.12).normalize() * 0.075 * s;
        }
        let mut shape = Shape {
            female,
            s,
            slices,
            chest_y,
            bust: if female { 1.0 } else { 0.0 },
            shoulder_y,
            joints,
            hands,
            leg,
            height: h,
            hip_x: hip.x * 0.50,
            neck_r: a.neck * m / TAU,
            neck_y: shoulder_y + 0.035 * s,
        };
        // Blending and the bust change the girths, so measure with a virtual tape and correct.
        for _ in 0..6 {
            for (i, want) in [(1, a.hip), (2, a.waist), (3, a.chest)] {
                let k = want * m / shape.girth(shape.slices[i].y);
                shape.slices[i].r *= k;
                if i == 3 {
                    shape.slices[4].r *= k;
                    shape.slices[5].r *= k;
                }
            }
        }
        shape
    }

    fn slice_at(&self, y: f32) -> (Vec2, f32) {
        let s = &self.slices;
        let i = s.partition_point(|q| q.y < y).clamp(1, s.len() - 1);
        let (a, b) = (&s[i - 1], &s[i]);
        let t = ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
        // Hermite with finite-difference tangents gives a smooth silhouette.
        let tan = |k: usize| {
            let (p, n) = (&s[k.saturating_sub(1)], &s[(k + 1).min(s.len() - 1)]);
            (n.r - p.r) / (n.y - p.y)
        };
        let w = b.y - a.y;
        let (t2, t3) = (t * t, t * t * t);
        let r = a.r * (2.0 * t3 - 3.0 * t2 + 1.0) + tan(i - 1) * w * (t3 - 2.0 * t2 + t) + b.r * (3.0 * t2 - 2.0 * t3) + tan(i) * w * (t3 - t2);
        (r.max(Vec2::splat(0.02)), a.z + (b.z - a.z) * (3.0 * t2 - 2.0 * t3))
    }

    fn torso(&self, p: Vec3) -> f32 {
        let (y0, y1) = (self.slices[0].y, self.slices[self.slices.len() - 1].y);
        let (r, z) = self.slice_at(p.y);
        let side = ellipse2(Vec2::new(p.x, p.z - z), r);
        let cap = (y0 - p.y).max(p.y - y1);
        let mut d = if cap > 0.0 { Vec2::new(side.max(0.0), cap).length() } else { side.max(cap) };
        if self.bust > 0.0 {
            let s = self.s;
            let front = self.slice_at(self.chest_y).0;
            for x in [-1.0f32, 1.0] {
                let c = Vec3::new(x * front.x * 0.46, self.chest_y - 0.004 * s, front.y * 0.72);
                d = smin(d, ellipsoid(p - c, Vec3::new(0.066, 0.070, 0.062) * s), 0.045 * s);
            }
        }
        d
    }

    /// Tape-measure girth: the convex hull of a horizontal slice through the torso, m.
    fn girth(&self, y: f32) -> f32 {
        let n = 96;
        let pts: Vec<Vec2> = (0..n)
            .map(|i| {
                let dir = Vec2::from_angle(i as f32 / n as f32 * TAU);
                let (mut lo, mut hi) = (0.0f32, 0.6f32);
                for _ in 0..22 {
                    let m = (lo + hi) * 0.5;
                    if self.torso(Vec3::new(dir.x * m, y, dir.y * m)) < 0.0 { lo = m } else { hi = m }
                }
                dir * lo
            })
            .collect();
        hull_perimeter(pts)
    }

    fn eval(&self, p: Vec3) -> f32 {
        let s = self.s;
        let mut d = self.torso(p);
        for x in [-1.0f32, 1.0] {
            let hip = Vec3::new(x * self.hip_x, self.leg + 0.02 * s, -0.004 * s);
            let knee = Vec3::new(x * self.hip_x * 0.92, self.leg * 0.56, 0.004 * s);
            let ankle = Vec3::new(x * self.hip_x * 0.88, 0.075 * s, -0.018 * s);
            let calf = Vec3::new(knee.x, self.leg * 0.40, -0.014 * s);
            let thigh = self.slices[1].r.x * 0.47;
            let mut l = limb(p, hip, knee, thigh, 0.052 * s);
            l = smin(l, limb(p, knee, ankle, 0.050 * s, 0.034 * s), 0.03 * s);
            l = smin(l, ellipsoid(p - calf, Vec3::new(0.050, 0.11, 0.052) * s), 0.03 * s);
            let foot = Vec3::new(ankle.x + x * 0.008, 0.036 * s, 0.045 * s);
            l = smin(l, ellipsoid(p - foot, Vec3::new(0.043, 0.036, 0.125) * s), 0.035 * s);
            d = smin(d, l, 0.035 * s);
        }
        let base = Vec3::new(0.0, self.neck_y - 0.03 * s, -0.012 * s);
        let head = Vec3::new(0.0, self.height - 0.120 * s, 0.018 * s);
        d = smin(d, limb(p, base, head - Vec3::Y * 0.05 * s, self.neck_r * 1.05, self.neck_r * 0.92), 0.03 * s);
        let mut skull = ellipsoid(p - head, Vec3::new(0.076, 0.118, 0.094) * s);
        let jaw = head + Vec3::new(0.0, -0.062, 0.022) * s;
        skull = smin(skull, ellipsoid(p - jaw, Vec3::new(0.054, 0.056, 0.064) * s), 0.04 * s);
        d = smin(d, skull, 0.022 * s);
        let slim = if self.female { 0.84 } else { 1.0 } * s;
        for i in 0..2 {
            let [sh, el, wr] = self.joints[i];
            let trap = Vec3::new(sh.x * 0.25, self.neck_y - 0.014 * s, -0.018 * s);
            d = smin(d, limb(p, trap, sh, 0.036 * s, 0.046 * slim), 0.035 * s);
            let mut a = limb(p, sh, el, 0.053 * slim, 0.039 * slim);
            a = smin(a, limb(p, el, wr, 0.040 * slim, 0.026 * slim), 0.02 * s);
            let along = (self.hands[i] - wr).normalize();
            let q = p - self.hands[i];
            let t = q.dot(along);
            let rest = q - along * t;
            // A flat mitten: thin front to back is wrong for hanging arms, so flatten across the palm.
            let palm = along.cross(Vec3::Z).normalize();
            let u = rest.dot(palm);
            let w = (rest - palm * u).length();
            a = smin(a, ellipsoid(Vec3::new(u, t, w), Vec3::new(0.017, 0.088, 0.040) * slim), 0.018 * s);
            let th = wr + along * 0.03 * s;
            a = smin(a, limb(p, th, th + (along + Vec3::Z * 1.1).normalize() * 0.062 * s, 0.013 * slim, 0.010 * slim), 0.012 * s);
            d = smin(d, a, 0.022 * s);
        }
        d
    }
}

fn hull_perimeter(mut p: Vec<Vec2>) -> f32 {
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let half = |it: &mut dyn Iterator<Item = Vec2>| {
        let mut h: Vec<Vec2> = vec![];
        for q in it {
            while h.len() > 1 && (h[h.len() - 1] - h[h.len() - 2]).perp_dot(q - h[h.len() - 1]) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>()
    };
    half(&mut p.iter().copied()) + half(&mut p.iter().rev().copied())
}

impl Body {
    pub fn build(a: &Avatar) -> Body {
        let sh = Shape::new(a);
        let cell = 0.010;
        let wide = sh.hands[0].x + 0.14;
        let lo = Vec3::new(-wide, -0.04, -0.26);
        let hi = Vec3::new(wide, sh.height + 0.05, 0.30);
        let n = ((hi - lo) / cell).ceil().as_uvec3() + 1;
        let mut raw = vec![0.0f32; (n.x * n.y * n.z) as usize];
        raw.par_chunks_mut((n.x * n.z) as usize).enumerate().for_each(|(y, layer)| {
            for z in 0..n.z {
                for x in 0..n.x {
                    layer[(z * n.x + x) as usize] = sh.eval(lo + Vec3::new(x as f32, y as f32, z as f32) * cell);
                }
            }
        });
        let raw = Grid { lo, cell, n, d: raw };
        // Primitives blended together are not a true distance; dividing by the slope fixes it near the skin.
        let d = (0..raw.d.len())
            .into_par_iter()
            .map(|i| {
                let i = i as u32;
                let c = UVec3::new(i % n.x, i / (n.x * n.z), i / n.x % n.z);
                let axis = |e: UVec3| {
                    let (a, b) = ((c + e).min(n - 1), c.saturating_sub(e));
                    (raw.at(a) - raw.at(b)) / (raw.pos(a).distance(raw.pos(b)))
                };
                let g = Vec3::new(axis(UVec3::X), axis(UVec3::Y), axis(UVec3::Z)).length();
                raw.d[i as usize] / g.clamp(0.4, 2.5)
            })
            .collect();
        let grid = Grid { d, ..raw };
        let (verts, tris) = surface_nets(&grid);
        let chest = Frame { origin: Vec3::new(0.0, sh.chest_y, 0.0), up: Vec3::Y, out: Vec3::Z };
        let arm = |i: usize| {
            let d = (sh.joints[i][1] - sh.joints[i][0]).normalize();
            let out = Vec3::new(-d.y * d.x.signum(), d.x.abs(), 0.0);
            Frame { origin: sh.joints[i][0], up: -d, out }
        };
        let leg = |x: f32| Frame { origin: Vec3::new(x * sh.hip_x, sh.leg, 0.0), up: Vec3::Y, out: Vec3::Z };
        let mut body = Body {
            normals: vec![],
            verts,
            tris,
            grid,
            neck: Frame { origin: Vec3::new(0.0, sh.neck_y + 0.02 * sh.s, 0.0), ..chest },
            hip: Frame { origin: Vec3::new(0.0, sh.slices[1].y, 0.0), ..chest },
            chest,
            arms: [arm(0), arm(1)],
            legs: [leg(1.0), leg(-1.0)],
            neck_side_y: 0.0,
        };
        // Shading normals come from the exact shape; the grid is too coarse for smooth highlights.
        body.normals = body
            .verts
            .par_iter()
            .map(|&v| {
                let d = |e: Vec3| sh.eval(v + e) - sh.eval(v - e);
                let e = 0.004;
                Vec3::new(d(Vec3::X * e), d(Vec3::Y * e), d(Vec3::Z * e)).normalize_or(Vec3::Y)
            })
            .collect();
        // Drop a plumb line onto the shoulder beside the neck to find where a garment rests.
        let mut p = Vec3::new(sh.neck_r + 0.022, sh.shoulder_y + 0.12, -0.012);
        for _ in 0..200 {
            if body.distance(p).0 < 0.0 {
                break;
            }
            p.y -= 0.001;
        }
        body.neck_side_y = p.y;
        body
    }

    /// Signed distance to the skin and its outward direction. Far away it only promises to be positive.
    pub fn distance(&self, p: Vec3) -> (f32, Vec3) {
        let g = &self.grid;
        let q = (p - g.lo) / g.cell;
        let top = (g.n - 2).as_vec3();
        if q.min_element() < 0.0 || (top - q).min_element() < 0.0 {
            return (1.0, Vec3::Y);
        }
        let i = q.as_uvec3();
        let f = q - i.as_vec3();
        let b = g.idx(i.x, i.y, i.z);
        let (nx, nl) = (g.n.x as usize, (g.n.x * g.n.z) as usize);
        let v = |k: usize| g.d[b + k];
        let (c000, c100, c001, c101) = (v(0), v(1), v(nx), v(nx + 1));
        let (c010, c110, c011, c111) = (v(nl), v(nl + 1), v(nl + nx), v(nl + nx + 1));
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let (x00, x01) = (mix(c000, c100, f.x), mix(c001, c101, f.x));
        let (x10, x11) = (mix(c010, c110, f.x), mix(c011, c111, f.x));
        let (y0, y1) = (mix(x00, x10, f.y), mix(x01, x11, f.y));
        let dx = mix(mix(c100 - c000, c110 - c010, f.y), mix(c101 - c001, c111 - c011, f.y), f.z);
        let dy = mix(x10 - x00, x11 - x01, f.z);
        (mix(y0, y1, f.z), Vec3::new(dx, dy, y1 - y0).normalize_or(Vec3::Y))
    }

    /// Tape-measure girth of the finished mesh at a height, counting only the trunk, m.
    pub fn girth_at(&self, y: f32, max_x: f32) -> f32 {
        let mut pts = vec![];
        for t in &self.tris {
            let v = t.map(|i| self.verts[i as usize]);
            for k in 0..3 {
                let (a, b) = (v[k], v[(k + 1) % 3]);
                if (a.y - y) * (b.y - y) < 0.0 {
                    let p = a.lerp(b, (y - a.y) / (b.y - a.y));
                    if p.x.abs() < max_x {
                        pts.push(Vec2::new(p.x, p.z));
                    }
                }
            }
        }
        if pts.len() < 3 { 0.0 } else { hull_perimeter(pts) }
    }
}

/// Naive surface nets: one vertex per crossed cell, one quad per crossed grid edge.
fn surface_nets(g: &Grid) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let n = g.n;
    let mut id = vec![u32::MAX; g.d.len()];
    let (mut verts, mut tris) = (vec![], vec![]);
    let corner = |k: u32| UVec3::new(k & 1, k >> 1 & 1, k >> 2 & 1);
    for y in 0..n.y - 1 {
        for z in 0..n.z - 1 {
            for x in 0..n.x - 1 {
                let c = UVec3::new(x, y, z);
                let v: [f32; 8] = std::array::from_fn(|k| g.at(c + corner(k as u32)));
                let neg = v.iter().filter(|d| **d < 0.0).count();
                if neg == 0 || neg == 8 {
                    continue;
                }
                let (mut sum, mut cnt) = (Vec3::ZERO, 0.0);
                for a in 0..8u32 {
                    for bit in [1, 2, 4] {
                        let b = a | bit;
                        if a & bit == 0 && (v[a as usize] < 0.0) != (v[b as usize] < 0.0) {
                            let t = v[a as usize] / (v[a as usize] - v[b as usize]);
                            sum += g.pos(c + corner(a)).lerp(g.pos(c + corner(b)), t);
                            cnt += 1.0;
                        }
                    }
                }
                id[g.idx(x, y, z)] = verts.len() as u32;
                verts.push(sum / cnt);
            }
        }
    }
    for y in 1..n.y - 1 {
        for z in 1..n.z - 1 {
            for x in 1..n.x - 1 {
                let c = UVec3::new(x, y, z);
                let here = g.at(c) < 0.0;
                for (e, u, w) in [(UVec3::X, UVec3::Y, UVec3::Z), (UVec3::Y, UVec3::Z, UVec3::X), (UVec3::Z, UVec3::X, UVec3::Y)] {
                    if here == (g.at(c + e) < 0.0) {
                        continue;
                    }
                    let q = [c, c - u, c - u - w, c - w].map(|i| id[g.idx(i.x, i.y, i.z)]);
                    tris.push([q[0], q[1], q[2]]);
                    tris.push([q[0], q[2], q[3]]);
                }
            }
        }
    }
    // Wind every triangle so its normal points out of the body.
    for t in &mut tris {
        let [a, b, c] = t.map(|i| verts[i as usize]);
        let m: Vec3 = (a + b + c) / 3.0;
        let nrm = (b - a).cross(c - a);
        if sample(g, m + nrm.normalize_or_zero() * g.cell) < sample(g, m - nrm.normalize_or_zero() * g.cell) {
            t.swap(1, 2);
        }
    }
    (verts, tris)
}

fn sample(g: &Grid, p: Vec3) -> f32 {
    let i = ((p - g.lo) / g.cell).round().max(Vec3::ZERO).as_uvec3().min(g.n - 1);
    g.at(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn girths_match_the_tape() {
        for sex in [Sex::Male, Sex::Female] {
            for grow in [0.9, 1.0, 1.15] {
                let mut a = Avatar::default_for(sex);
                (a.chest, a.waist, a.hip) = (a.chest * grow, a.waist * grow, a.hip * grow);
                let sh = Shape::new(&a);
                let b = Body::build(&a);
                assert!(b.verts.iter().all(|v| v.is_finite()));
                for (name, y, want) in [("waist", sh.slices[2].y, a.waist), ("chest", sh.chest_y, a.chest)] {
                    let got = b.girth_at(y, a.shoulder * 0.0005) * 1000.0;
                    assert!((got - want).abs() < want * 0.03, "{sex:?} x{grow} {name}: {got} vs {want}");
                }
                let top = b.verts.iter().map(|v| v.y).fold(0.0, f32::max) * 1000.0;
                assert!((top - a.height).abs() < 15.0, "height {top}");
            }
        }
    }

    #[test]
    fn distance_has_the_right_sign_and_slope() {
        let b = Body::build(&Avatar::default_for(Sex::Male));
        assert!(b.distance(b.chest.origin).0 < -0.05);
        for (v, n) in b.verts.iter().zip(&b.normals).step_by(97) {
            assert!(b.distance(*v).0.abs() < 0.003);
            let d = b.distance(*v + *n * 0.015).0;
            assert!((0.007..0.024).contains(&d), "{d} at {v}");
        }
    }
}
