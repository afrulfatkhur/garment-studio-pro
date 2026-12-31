//! A virtual textile laboratory: identical samples of any fabric, put through repeatable tests.
//!
//! Every scene uses the ordinary pattern, mesher and solver. Only the fabric differs between runs, so any
//! difference in the result comes from the material.

use crate::solver::{Collider, FRAME, Solver};
use crate::strain::{self, PieceStrain};
use glam::{DVec2, Vec3};
use gsp_core::{Fabric, Garment, Piece, Project};

/// Mesh and solver settings shared by a series of tests.
#[derive(Clone, Copy, Debug)]
pub struct Setup {
    /// Particle distance, mm.
    pub spacing: f64,
    pub substeps: u32,
}

impl Default for Setup {
    fn default() -> Self {
        Setup { spacing: 14.0, substeps: 20 }
    }
}

/// A rectangular sample. x runs across it and y along it, both from the lower left corner, in mm.
pub struct Sample {
    pub project: Project,
    pub garment: Garment,
    pub solver: Solver,
    uv: Vec<DVec2>,
    size: DVec2,
}

impl Sample {
    /// `grain` is the direction of the warp: 90 along the sample, 0 across it, 45 on the bias.
    pub fn new(fabric: &Fabric, width: f64, length: f64, grain: f64, setup: Setup, collider: Collider, place: impl Fn(DVec2) -> Vec3) -> Sample {
        let mut project = Project { fabrics: vec![fabric.clone()], ..Default::default() };
        let size = DVec2::new(width, length);
        let mut piece = Piece::polygon(1, "Sample", &[DVec2::ZERO, DVec2::new(width, 0.0), size, DVec2::new(0.0, length)]);
        piece.fabric = fabric.id;
        piece.grain_deg = grain;
        project.pieces.push(piece);
        project.sim.spacing = setup.spacing;
        project.sim.substeps = setup.substeps;
        project.sim.self_collision = false;
        let (garment, _) = Garment::build(&project, setup.spacing);
        let uv = garment.meshes[0].uv.clone();
        let pos = uv.iter().map(|q| place(*q)).collect();
        let solver = Solver::with(&project, &garment, pos, collider);
        Sample { project, garment, solver, uv, size }
    }

    /// Particles whose pattern position satisfies `f`.
    pub fn find(&self, f: impl Fn(DVec2) -> bool) -> Vec<usize> {
        (0..self.uv.len()).filter(|i| f(self.uv[*i])).collect()
    }
    pub fn top(&self) -> Vec<usize> {
        self.find(|q| q.y > self.size.y - 0.01)
    }
    pub fn bottom(&self) -> Vec<usize> {
        self.find(|q| q.y < 0.01)
    }
    pub fn pin(&mut self, who: &[usize]) {
        who.iter().for_each(|i| self.solver.pin(*i));
    }

    /// Hangs a bar on an edge that weighs `load` N per metre of width; a negative load takes one off again. End points carry half a share.
    pub fn pull(&mut self, edge: &[usize], load: f32) {
        let share = (self.size.x * 0.001) as f32 / (edge.len() - 1) as f32;
        for &i in edge {
            let end = self.uv[i].x < 0.01 || self.uv[i].x > self.size.x - 0.01;
            self.solver.hang(i, load / 9.81 * share * if end { 0.5 } else { 1.0 });
        }
    }

    /// Runs for a number of simulated seconds. False if the cloth blew up.
    pub fn run(&mut self, seconds: f32) -> bool {
        (0..(seconds / FRAME) as usize).all(|_| self.solver.step())
    }

    pub fn mean(&self, who: &[usize]) -> Vec3 {
        who.iter().map(|i| self.solver.pos[*i]).sum::<Vec3>() / who.len().max(1) as f32
    }

    pub fn strain(&self) -> PieceStrain {
        strain::by_piece(&self.project, &self.garment, &self.solver.pos).remove(0)
    }

    /// Mean strain (warp, weft, shear in radians, signs kept) over the middle of the sample, away from the clamps.
    pub fn middle(&self) -> [f32; 3] {
        let all = strain::field(&self.project, &self.garment, &self.solver.pos);
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for (t, s) in self.garment.meshes[0].tris.iter().zip(&all[0]) {
            let c = t.iter().map(|k| self.uv[*k as usize]).sum::<DVec2>() / 3.0;
            let r = ((c - self.size * 0.5) / self.size).abs();
            if r.x < 0.3 && r.y < 0.3 {
                for (a, v) in sum.iter_mut().zip([s.warp, s.weft, s.shear]) {
                    *a += v;
                }
                n += 1.0;
            }
        }
        sum.map(|v| v / f32::max(n, 1.0))
    }
}

/// Upright in the xy plane with its top edge at y = 1.5 m.
pub fn upright(length: f64) -> impl Fn(DVec2) -> Vec3 {
    move |q| Vec3::new(q.x as f32 * 0.001, 1.5 + (q.y - length) as f32 * 0.001, 0.0)
}

/// Test 1. Hanging under its own weight, 300 x 700 mm. Returns (mean strain along the sample, what the
/// material's stiffness predicts).
pub fn hanging(f: &Fabric, setup: Setup) -> (f32, f32) {
    let mut s = Sample::new(f, 300.0, 700.0, 90.0, setup, Collider::None, upright(700.0));
    let top = s.top();
    s.pin(&top);
    s.run(2.5);
    (s.strain().warp.mean, weight(f) * 0.35 * f.physics.stretch_compliance()[0])
}

/// Test 2. Cantilever stiffness test: cloth `width` mm wide sticks out 100 mm from a clamp and bends under its own
/// weight. `levels` keeps the coarse levels, which carry load well but stiffen a fold close to a clamp.
/// Returns (bending length measured by Peirce's formula, bending length from the rigidity), mm.
pub fn bending(f: &Fabric, width: f64, levels: bool, setup: Setup) -> (f32, f32) {
    let (length, clamp) = (140.0, 41.0);
    let flat = |q: DVec2| Vec3::new(q.x as f32 * 0.001, 1.0, q.y as f32 * 0.001);
    let mut s = Sample::new(f, width, length, 90.0, setup, Collider::None, flat);
    if !levels {
        s.solver.without_levels();
    }
    let held = s.find(|q| q.y < clamp);
    s.pin(&held);
    s.run(5.0);
    let edge = held.iter().map(|i| s.solver.pos[*i].z).fold(0.0, f32::max);
    let tip = s.mean(&s.top());
    let angle = (1.0 - tip.y).atan2(tip.z - edge);
    let free = length as f32 - edge * 1000.0;
    let measured = free * ((angle * 0.5).cos() / (8.0 * angle.tan())).max(0.0).cbrt();
    (measured, (f.physics.bend_warp * 1e-6 / weight(f)).cbrt() * 1000.0)
}

/// Test 3. Pull test, 200 x 300 mm with a bar of `load` N/m hanging from it. `grain` 90 pulls the warp, 0 the weft.
/// Returns (strain in the middle, strain expected).
pub fn stretching(f: &Fabric, grain: f64, load: f32, setup: Setup) -> (f32, f32) {
    let s = pulled(f, grain, load, setup);
    let axis = if grain == 90.0 { 0 } else { 1 };
    (s.middle()[axis], (load + weight(f) * 0.15) * f.physics.stretch_compliance()[axis])
}

/// Test 4. Pull test on the bias: the warp runs at 45 degrees, so the cloth gives mostly by shearing.
/// Returns (mean shear angle in the middle, lengthening of the middle), radians and fraction.
pub fn shearing(f: &Fabric, load: f32, setup: Setup) -> (f32, f32) {
    let s = pulled(f, 45.0, load, setup);
    let (hi, lo) = (s.find(|q| q.y > 190.0 && q.y < 215.0), s.find(|q| q.y > 85.0 && q.y < 110.0));
    let rest = |who: &[usize]| who.iter().map(|i| s.uv[*i].y).sum::<f64>() / who.len() as f64 * 0.001;
    let now = s.mean(&hi).y - s.mean(&lo).y;
    (s.middle()[2].abs(), now / (rest(&hi) - rest(&lo)) as f32 - 1.0)
}

fn pulled(f: &Fabric, grain: f64, load: f32, setup: Setup) -> Sample {
    let mut s = Sample::new(f, 200.0, 300.0, grain, setup, Collider::None, upright(300.0));
    let (top, bottom) = (s.top(), s.bottom());
    s.pin(&top);
    s.pull(&bottom, load);
    s.run(2.0);
    s
}

/// Test 5. A 400 mm square laid over a horizontal cylinder of 30 mm radius. Returns the mean distance between the
/// two hanging halves 60 mm below the axis, mm. Limp cloth hugs the cylinder, stiff cloth stands away from it.
pub fn over_cylinder(f: &Fabric, setup: Setup) -> f32 {
    let center = Vec3::new(0.0, 1.0, 0.0);
    let flat = |q: DVec2| Vec3::new((q.x - 200.0) as f32 * 0.001, 1.035, (q.y - 200.0) as f32 * 0.001);
    let mut s = Sample::new(f, 400.0, 400.0, 90.0, setup, Collider::Cylinder { center, radius: 0.030 }, flat);
    s.run(5.0);
    let band = |side: f32| {
        let z: Vec<f32> = s.solver.pos.iter().filter(|p| p.z * side > 0.0 && (p.y - 0.94).abs() < 0.012).map(|p| p.z.abs()).collect();
        z.iter().sum::<f32>() / z.len().max(1) as f32
    };
    (band(1.0) + band(-1.0)) * 1000.0
}

/// Test 7. Holds a sample under a bar, takes the bar off and waits. Returns (strain under load, strain left).
pub fn recovery(f: &Fabric, load: f32, setup: Setup) -> (f32, f32) {
    let mut s = pulled(f, 90.0, load, setup);
    let under = s.middle()[0];
    let bottom = s.bottom();
    s.pull(&bottom, -load);
    s.run(2.0);
    (under, s.middle()[0])
}

/// N/m2.
fn weight(f: &Fabric) -> f32 {
    f.physics.density * 0.001 * 9.81
}

/// How the cloth of one piece lies in space.
#[derive(Clone, Copy, Debug)]
pub struct Drape {
    /// Mean angle between neighbouring triangles, degrees: how finely the cloth folds.
    pub crease: f32,
    /// Mean height of the lower edge below the highest point, mm.
    pub drop: f32,
    /// Mean gap between the lower third of the piece and the body, mm.
    pub flare: f32,
}

/// Test 6. Measures one piece of a garment on a body.
pub fn drape_of(g: &Garment, piece: usize, pos: &[Vec3], body: &gsp_core::Body) -> Drape {
    let m = &g.meshes[piece];
    let x = &pos[g.range(piece)];
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|k| x[k as usize]);
        (b - a).cross(c - a).normalize_or_zero()
    };
    let mut first: std::collections::BTreeMap<(u32, u32), Vec3> = Default::default();
    let (mut sum, mut n) = (0.0, 0);
    for t in &m.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if let Some(o) = first.insert((a.min(b), a.max(b)), normal(t)) {
                sum += o.dot(normal(t)).clamp(-1.0, 1.0).acos();
                n += 1;
            }
        }
    }
    let low = m.uv.iter().map(|q| q.y).fold(f64::MAX, f64::min);
    let high = m.uv.iter().map(|q| q.y).fold(f64::MIN, f64::max);
    let mean = |v: Vec<f32>| v.iter().sum::<f32>() / v.len().max(1) as f32;
    let of = |f: &dyn Fn(f64) -> bool, g: &dyn Fn(Vec3) -> f32| mean(m.uv.iter().zip(x).filter(|(q, _)| f(q.y)).map(|(_, p)| g(*p)).collect());
    let top = x.iter().map(|p| p.y).fold(0.0, f32::max);
    Drape {
        crease: (sum / n.max(1) as f32).to_degrees(),
        drop: (top - of(&|y| y < low + 0.01, &|p| p.y)) * 1000.0,
        flare: of(&|y| y < low + (high - low) / 3.0, &|p| body.distance(p).0.min(0.3)) * 1000.0,
    }
}
