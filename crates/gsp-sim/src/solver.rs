use crate::coarse::Level;
use crate::membrane::{Hinge, Material, Membrane};
use crate::strain::Strain;
use glam::{IVec3, Vec2, Vec3};
use gsp_core::garment::Stitch;
use gsp_core::{Body, Garment, Project, SimSettings};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

pub const FRAME: f32 = 1.0 / 60.0;
/// Open seams are reeled in together over this many seconds, so pieces wrap the body evenly.
const REEL_TIME: f32 = 0.7;
/// Fastest a stitch may pull its two sides together while reeling, m/s.
const PULL: f32 = 3.0;
/// Seams count as closed below this gap, m.
const CLOSED: f32 = 0.006;
/// Stiffness of one stitch, N/m. Finite, so that a corner where three seams meet cannot fight itself.
const THREAD: f32 = 5.0e4;
const AIR: f32 = 1.2;
/// Spacing of the coarse meshes relative to the cloth mesh, coarsest first.
const LEVELS: [f64; 2] = [8.0, 4.0];
/// Rounds that close the seams at the end of a substep.
const CLOSING: usize = 4;
/// How fast each level believes a change in what the others carry, per frame. Without it, two levels can
/// hand a load back and forth.
const TRUST: f32 = 0.25;
/// Particles per region of cloth. Large enough that few elements cross between regions.
const REGION: usize = 1000;
/// Loops over fewer particles than this are faster on one core.
const WORTH_SPLITTING: usize = 1500;

/// What cloth rests on.
#[derive(Clone)]
pub enum Collider {
    None,
    Body(Arc<Body>),
    /// Endless cylinder along x through a point, m.
    Cylinder {
        center: Vec3,
        radius: f32,
    },
}

impl Collider {
    #[inline]
    fn distance(&self, p: Vec3) -> (f32, Vec3) {
        match self {
            Collider::None => (1.0, Vec3::Y),
            Collider::Body(b) => b.distance(p),
            Collider::Cylinder { center, radius } => {
                let d = Vec3::new(0.0, p.y - center.y, p.z - center.z);
                (d.length() - radius, d.normalize_or(Vec3::Y))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub particles: usize,
    pub frame_ms: f32,
    /// Widest open seam, mm, measured between the actual 3D positions.
    pub seam_gap: f32,
    /// Mean seam gap, mm.
    pub seam_mean: f32,
    /// Strain below which 95 % of the main fabric lies, percent. The main fabric is the one covering the
    /// largest area; ribs and trims are reported per piece instead (see [`crate::strain`]).
    pub stretch: f32,
    /// Share of the main fabric beyond its own elastic limit, percent.
    pub over: f32,
    /// Strain that the tension in the cloth does not account for, 95th percentile, percentage points.
    /// This is solver error, not material behaviour.
    pub error: f32,
    /// Largest permanent stretch anywhere, percent.
    pub set: f32,
    /// Deepest particle inside the body, mm.
    pub depth: f32,
    /// Mean particle speed, mm/s.
    pub speed: f32,
    pub time: f32,
}

/// What the solver knows about one triangle and positions alone do not show.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Health {
    /// Strain that the tension in the cloth does not account for: solver error, as a fraction.
    pub error: f32,
    /// Permanent stretch, as a fraction.
    pub set: f32,
}

pub struct Solver {
    pub pos: Vec<Vec3>,
    prev: Vec<Vec3>,
    vel: Vec<Vec3>,
    force: Vec<Vec3>,
    inv_mass: Vec<f32>,
    /// Used while sewing: equal masses, so that a light band is not dragged off by a heavy panel.
    inv_even: Vec<f32>,
    /// Coarse meshes of each piece, coarsest first, with the particles of the piece.
    levels: Vec<(Range<usize>, Vec<Level>)>,
    /// Which set of masses (sewn or not) the elements are prepared for.
    weighed: Option<bool>,
    /// Latches once the seams have met, so a seam under tension cannot flip the phase back and forth.
    sewn: bool,
    /// Distance each stitch had to cover at the start.
    gap0: Vec<f32>,
    materials: Vec<Material>,
    tris: Regions<Membrane>,
    hinges: Regions<Hinge>,
    /// Where each triangle, in mesh order, went when they were sorted into batches.
    place: Vec<u32>,
    /// Which triangles are made of the main fabric.
    main: Vec<bool>,
    stitches: Vec<Stitch>,
    stitch_lambda: Vec<Vec3>,
    /// Pattern position (m) and piece index, for rest distances in self-collision.
    rest: Vec<(Vec2, u32)>,
    friction: Vec<f32>,
    half_thick: Vec<f32>,
    /// Particles a few steps away over the sewn mesh, which are allowed to be close.
    near: Vec<Vec<u32>>,
    pairs: Vec<(u32, u32, f32)>,
    grid: Buckets,
    /// Where each particle was when its distance to the body was last looked up, and how far it may move
    /// before it has to be looked up again.
    clear: Vec<(Vec3, f32)>,
    collider: Collider,
    pub settings: SimSettings,
    good: Vec<Vec3>,
    pub stats: Stats,
    grab: Option<(u32, Vec3)>,
    /// The pinch of cloth around the held particle, as offsets from it.
    pinch: Vec<(u32, Vec3)>,
}

/// Elements sorted for solving: one stretch per region of cloth, then those that cross between regions.
struct Regions<T> {
    items: Vec<T>,
    /// Length of each region's stretch. What is left over belongs to more than one region.
    sizes: Vec<usize>,
}

impl<T> Regions<T> {
    /// `region` gives the region of each particle.
    ///
    /// Within a region neighbours are kept apart by a greedy colouring. Solving elements in mesh order would
    /// push errors the same way every time, which feeds energy into the cloth until it shakes.
    fn new<const N: usize>(items: Vec<T>, region: &[u32], ids: impl Fn(&T) -> [u32; N]) -> Regions<T> {
        let count = region.iter().max().map_or(0, |r| *r as usize + 1);
        let mut used = vec![0u64; region.len()];
        let mut sizes = vec![0; count];
        let mut keyed: Vec<((usize, u32), T)> = items
            .into_iter()
            .map(|t| {
                let i = ids(&t);
                let taken = i.iter().fold(0, |m, k| m | used[*k as usize]);
                let colour = (!taken).trailing_zeros().min(63);
                i.iter().for_each(|k| used[*k as usize] |= 1 << colour);
                let home = region[i[0] as usize];
                let home = if i.iter().all(|k| region[*k as usize] == home) { home as usize } else { count };
                if home < count {
                    sizes[home] += 1;
                }
                ((home, colour), t)
            })
            .collect();
        keyed.sort_by_key(|k| k.0);
        Regions { items: keyed.into_iter().map(|k| k.1).collect(), sizes }
    }

    /// One exclusive slice per region, and the rest.
    fn split(&mut self) -> (Vec<&mut [T]>, &mut [T]) {
        let mut rest = &mut self.items[..];
        let mut own = Vec::with_capacity(self.sizes.len());
        for n in &self.sizes {
            let (a, b) = rest.split_at_mut(*n);
            own.push(a);
            rest = b;
        }
        (own, rest)
    }
}

/// Positions shared between threads that work on different regions.
struct Shared {
    at: *mut Vec3,
    count: usize,
}
// SAFETY: see `Shared::solve`.
unsafe impl Sync for Shared {}

impl Shared {
    /// Reads the corners of an element, solves it and moves them.
    ///
    /// # Safety
    /// No other thread may touch any of these particles in the meantime. Regions guarantee it: every particle
    /// belongs to one region, a region is worked on by one thread, and elements that cross between regions
    /// are solved afterwards by a single thread.
    #[inline]
    unsafe fn solve<const N: usize>(&self, i: [u32; N], f: impl FnOnce([Vec3; N]) -> [Vec3; N]) {
        assert!(i.iter().all(|k| (*k as usize) < self.count));
        // SAFETY: in bounds by the check above, not aliased by the contract of this function.
        unsafe {
            let x = i.map(|k| *self.at.add(k as usize));
            for (k, d) in i.into_iter().zip(f(x)) {
                *self.at.add(k as usize) += d;
            }
        }
    }
}

/// Particles sorted into cubic cells by a hash of the cell. Reuses its memory from frame to frame.
#[derive(Default)]
struct Buckets {
    start: Vec<u32>,
    items: Vec<(IVec3, u32)>,
    keys: Vec<IVec3>,
}

impl Buckets {
    fn slot(&self, k: IVec3) -> usize {
        let h = (k.x as u32).wrapping_mul(0x8da6_b343) ^ (k.y as u32).wrapping_mul(0xd816_3841) ^ (k.z as u32).wrapping_mul(0xcb1a_b31f);
        (h ^ (h >> 15)) as usize & (self.start.len() - 2)
    }

    fn fill(&mut self, pos: &[Vec3], cell: f32) {
        // One slot more than a power of two, so that `start[s]..start[s + 1]` always exists.
        let slots = (pos.len() * 2).next_power_of_two().max(2);
        self.start.clear();
        self.start.resize(slots + 1, 0);
        self.keys.clear();
        self.keys.extend(pos.iter().map(|p| (*p / cell).floor().as_ivec3()));
        for i in 0..self.keys.len() {
            let s = self.slot(self.keys[i]);
            self.start[s] += 1;
        }
        let mut sum = 0;
        for s in &mut self.start {
            sum += *s;
            *s = sum;
        }
        self.items.clear();
        self.items.resize(pos.len(), (IVec3::ZERO, 0));
        for i in (0..self.keys.len()).rev() {
            let s = self.slot(self.keys[i]);
            self.start[s] -= 1;
            self.items[self.start[s] as usize] = (self.keys[i], i as u32);
        }
    }

    fn cell(&self, k: IVec3) -> impl Iterator<Item = u32> + '_ {
        let s = self.slot(k);
        self.items[self.start[s] as usize..self.start[s + 1] as usize].iter().filter(move |x| x.0 == k).map(|x| x.1)
    }
}

/// Particles within four steps of each other over the sewn mesh, for particles close to a seam. They are
/// allowed to be near each other; elsewhere the distance in the pattern already says so.
fn near_seams(tris: &[Membrane], stitches: &[Stitch], n: usize) -> Vec<Vec<u32>> {
    let mut adj = vec![vec![]; n];
    for t in tris {
        for k in 0..3 {
            let (a, b) = (t.i[k], t.i[(k + 1) % 3]);
            adj[a as usize].push(b);
            adj[b as usize].push(a);
        }
    }
    for s in stitches {
        for o in [s.a, s.b] {
            adj[s.v as usize].push(o);
            adj[o as usize].push(s.v);
        }
    }
    // Only particles by a seam need this: within a piece, rest distance already covers it.
    let mut seam_side: HashSet<u32> = stitches.iter().flat_map(|s| [s.v, s.a, s.b]).collect();
    for _ in 0..2 {
        seam_side.extend(seam_side.iter().flat_map(|&i| adj[i as usize].clone()).collect::<Vec<_>>());
    }
    (0..n as u32)
        .into_par_iter()
        .map(|i| {
            if !seam_side.contains(&i) {
                return vec![];
            }
            let mut seen = vec![i];
            let mut from = 0;
            for _ in 0..4 {
                let end = seen.len();
                for k in from..end {
                    for &o in &adj[seen[k] as usize] {
                        if !seen.contains(&o) {
                            seen.push(o);
                        }
                    }
                }
                from = end;
            }
            seen.sort_unstable();
            seen
        })
        .collect()
}

impl Solver {
    pub fn new(p: &Project, g: &Garment, pos: Vec<Vec3>, body: Arc<Body>) -> Solver {
        Solver::with(p, g, pos, Collider::Body(body))
    }

    pub fn with(p: &Project, g: &Garment, pos: Vec<Vec3>, collider: Collider) -> Solver {
        let n = g.len();
        assert_eq!(pos.len(), n, "positions must match the garment");
        let mut mass = vec![0.0f32; n];
        let mut rest = vec![(Vec2::ZERO, 0); n];
        let (mut friction, mut half_thick) = (vec![0.4; n], vec![0.0; n]);
        let (mut tris, mut hinges) = (vec![], vec![]);
        let mut cover: HashMap<u32, f32> = HashMap::new();
        let mut made_of = vec![];
        for (mi, m) in g.meshes.iter().enumerate() {
            let base = g.start[mi];
            let Some(piece) = p.piece(m.piece) else { continue };
            let Some(fabric) = p.fabric(piece.fabric).or(p.fabrics.first()) else { continue };
            let phys = &fabric.physics;
            let material = p.fabrics.iter().position(|f| f.id == fabric.id).unwrap_or(0);
            let uv: Vec<Vec2> = m.uv.iter().map(|q| (*q * 0.001).as_vec2()).collect();
            for i in g.range(mi) {
                rest[i] = (uv[i - base as usize], mi as u32);
                friction[i] = phys.friction;
                half_thick[i] = phys.thickness * 0.0005;
            }
            let grain = Vec2::from_angle(piece.grain_deg.to_radians() as f32);
            // Opposite corners of the triangles on either side of each edge. Ordered, so that every run
            // gives the same drape.
            let mut sides: std::collections::BTreeMap<(u32, u32), Vec<u32>> = Default::default();
            for t in &m.tris {
                let tri = Membrane::new(t.map(|i| base + i), t.map(|i| uv[i as usize]), grain, material as u32);
                for i in t {
                    mass[(base + i) as usize] += tri.area() * phys.density * 0.001 / 3.0;
                }
                *cover.entry(fabric.id).or_default() += tri.area();
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    sides.entry((a.min(b), a.max(b))).or_default().push(t[(k + 2) % 3]);
                }
                made_of.push(fabric.id);
                tris.push(tri);
            }
            for ((a, b), opp) in sides {
                if let [x, y] = opp[..] {
                    let i = [a, b, x, y];
                    hinges.push(Hinge::new(i.map(|k| base + k), i.map(|k| uv[k as usize]), grain, phys));
                }
            }
        }
        let mut levels = vec![];
        let mut first_tri = 0;
        for (mi, m) in g.meshes.iter().enumerate() {
            if let Some(piece) = p.piece(m.piece)
                && let Some(fabric) = p.fabric(piece.fabric).or(p.fabrics.first())
            {
                let own = (piece.area() / m.tris.len().max(1) as f64 * 2.31).sqrt();
                let coarse = LEVELS.iter().filter_map(|ratio| Level::new(piece, g, mi, own * ratio, &fabric.physics, first_tri)).collect();
                levels.push((g.range(mi), coarse));
                first_tri += m.tris.len();
            }
        }
        let main = cover.iter().max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0))).map(|c| *c.0);
        // Strips of about a thousand particles. The size is fixed, not derived from the number of threads, so
        // that every computer gets the same drape.
        let mut region = vec![0u32; n];
        let mut regions = 0;
        for (mi, m) in g.meshes.iter().enumerate() {
            let mut order: Vec<usize> = (0..m.uv.len()).collect();
            order.sort_by(|a, b| m.uv[*a].y.total_cmp(&m.uv[*b].y).then(a.cmp(b)));
            let strips = (order.len() as f32 / REGION as f32).round().max(1.0) as usize;
            for (at, i) in order.iter().enumerate() {
                region[g.start[mi] as usize + i] = regions + (at * strips / m.uv.len()) as u32;
            }
            regions += strips as u32;
        }
        let near = near_seams(&tris, &g.stitches, n);
        // Carry the fabric flag and the original index along, so that they stay in step.
        let flagged: Vec<(Membrane, bool, u32)> = tris.into_iter().zip(made_of).enumerate().map(|(i, (t, f))| (t, Some(f) == main, i as u32)).collect();
        let sorted = Regions::new(flagged, &region, |t| t.0.i);
        let mut place = vec![0; sorted.items.len()];
        sorted.items.iter().enumerate().for_each(|(at, t)| place[t.2 as usize] = at as u32);
        let main = sorted.items.iter().map(|t| t.1).collect();
        let tris = Regions { items: sorted.items.into_iter().map(|t| t.0).collect(), sizes: sorted.sizes };
        let hinges = Regions::new(hinges, &region, |h| h.i);
        let even = n as f32 / mass.iter().sum::<f32>().max(1e-9);
        let gap0 = g.stitches.iter().map(|s| pos[s.a as usize].lerp(pos[s.b as usize], s.w).distance(pos[s.v as usize])).collect();
        Solver {
            inv_even: mass.iter().map(|m| if *m > 0.0 { even } else { 0.0 }).collect(),
            inv_mass: mass.iter().map(|m| if *m > 0.0 { 1.0 / m } else { 0.0 }).collect(),
            sewn: g.stitches.is_empty(),
            gap0,
            prev: pos.clone(),
            good: pos.clone(),
            clear: vec![(Vec3::ZERO, -1.0); n],
            pos,
            vel: vec![Vec3::ZERO; n],
            force: vec![Vec3::ZERO; n],
            levels,
            weighed: None,
            materials: p.fabrics.iter().map(|f| Material::new(&f.physics)).collect(),
            tris,
            hinges,
            main,
            place,
            stitch_lambda: vec![Vec3::ZERO; g.stitches.len()],
            stitches: g.stitches.clone(),
            rest,
            friction,
            half_thick,
            near,
            pairs: vec![],
            grid: Buckets::default(),
            collider,
            settings: p.sim,
            stats: Stats { particles: n, seam_gap: f32::MAX, ..Default::default() },
            grab: None,
            pinch: vec![],
        }
    }

    pub fn sewn(&self) -> bool {
        self.sewn
    }

    /// Turns off the coarse levels that spread tension over a piece. Slower to carry load, but nothing except
    /// the fine mesh acts on the cloth, which is what a test of the bending model needs.
    pub fn without_levels(&mut self) {
        self.levels.clear();
    }

    /// Fixes a particle in space. It can still be moved by writing to `pos`.
    pub fn pin(&mut self, i: usize) {
        self.inv_mass[i] = 0.0;
        self.inv_even[i] = 0.0;
        self.vel[i] = Vec3::ZERO;
        self.weighed = None;
    }

    /// Hangs an extra weight on a particle, kg.
    pub fn hang(&mut self, i: usize, kg: f32) {
        if self.inv_mass[i] > 0.0 {
            self.inv_mass[i] = 1.0 / (1.0 / self.inv_mass[i] + kg).max(1e-9);
            self.weighed = None;
        }
    }

    /// Mass of a particle, kg; 0 when pinned.
    pub fn mass(&self, i: usize) -> f32 {
        if self.inv_mass[i] > 0.0 { 1.0 / self.inv_mass[i] } else { 0.0 }
    }

    /// Pulls a fingertip's worth of cloth around a particle towards a point, or lets go.
    pub fn grab(&mut self, g: Option<(u32, Vec3)>) {
        if let Some((i, _)) = g
            && self.grab.map(|g| g.0) != Some(i)
            && let Some(&at) = self.pos.get(i as usize)
        {
            self.pinch = (0..self.pos.len() as u32).map(|k| (k, self.pos[k as usize] - at)).filter(|(_, d)| d.length() < 0.022).collect();
        }
        self.grab = g;
    }

    /// Advances one 60 Hz frame. Returns false, restoring the last good state, if the cloth blew up.
    pub fn step(&mut self) -> bool {
        if self.pos.is_empty() {
            return true;
        }
        let clock = std::time::Instant::now();
        self.sewn |= self.stats.seam_gap < CLOSED * 1000.0 || self.stats.time > REEL_TIME + 0.8;
        let closed = self.sewn;
        let n = self.settings.substeps.clamp(1, 200);
        let h = FRAME / n as f32;
        // Pieces are nearly weightless until they are sewn, or they would slide off the shoulders.
        let g = Vec3::NEG_Y * self.settings.gravity * if closed { 1.0 } else { 0.05 };
        // While seams are closing, extra drag stops the panels from swinging.
        let drag = (-(self.settings.damping + if closed { 0.0 } else { 8.0 }) * h).exp();
        let reach = if self.settings.self_collision && closed { (self.settings.spacing * 0.0006) as f32 } else { 0.0 };
        self.wind();
        // Work on the masses for this phase and put the real ones back afterwards.
        if !closed {
            std::mem::swap(&mut self.inv_mass, &mut self.inv_even);
        }
        if self.weighed != Some(closed) {
            self.weighed = Some(closed);
            let w = &self.inv_mass;
            self.levels.iter_mut().flat_map(|p| &mut p.1).for_each(|l| l.weigh(w));
            self.tris.items.iter_mut().for_each(|t| t.weigh(t.i.map(|k| w[k as usize])));
            self.hinges.items.iter_mut().for_each(|t| t.weigh(t.i.map(|k| w[k as usize])));
        }
        self.find_pairs(reach);
        if closed {
            self.share_tension(h);
        }
        let vmax = (0.5 * (self.settings.spacing * 0.001) as f32 / h).min(12.0);
        for sub in 0..n {
            let slack = 1.0 - (self.stats.time + sub as f32 * h) / REEL_TIME;
            for i in 0..self.pos.len() {
                let w = self.inv_mass[i];
                self.prev[i] = self.pos[i];
                if w > 0.0 {
                    let v = ((self.vel[i] + (g + self.force[i] * w) * h) * drag).clamp_length_max(vmax);
                    self.pos[i] += v * h;
                }
            }
            for pass in 0..self.settings.iterations.clamp(1, 20) {
                if closed {
                    self.solve_coarse(h, pass == 0);
                }
                self.solve_cloth(h, pass == 0);
                self.solve_stitches(h, slack.max(0.0), pass == 0);
            }
            self.solve_self(reach);
            if let Some((_, to)) = self.grab {
                for (i, off) in &self.pinch {
                    let from = self.prev[*i as usize];
                    self.pos[*i as usize] = from + (to + *off - from).clamp_length_max(1.5 * h);
                }
            }
            self.solve_body();
            if closed {
                // Seams have the last word. They touch few particles, so several rounds cost next to nothing.
                (0..CLOSING).for_each(|k| self.solve_stitches(h, 0.0, k == 0));
            }
            for i in 0..self.pos.len() {
                self.vel[i] = (self.pos[i] - self.prev[i]) / h;
            }
        }
        if !closed {
            std::mem::swap(&mut self.inv_mass, &mut self.inv_even);
        }
        if self.pos.iter().any(|p| !p.is_finite() || p.length_squared() > 100.0) {
            self.pos.copy_from_slice(&self.good);
            self.vel.fill(Vec3::ZERO);
            return false;
        }
        self.good.copy_from_slice(&self.pos);
        self.measure(closed, h);
        self.stats.time += FRAME;
        self.stats.frame_ms = clock.elapsed().as_secs_f32() * 1000.0;
        true
    }

    /// Tells each level what the others carry. Once a frame is enough: tension changes slowly.
    fn share_tension(&mut self, h: f32) {
        let per_h2 = 1.0 / (h * h);
        let mut coarse = vec![Vec2::ZERO; self.tris.items.len()];
        for l in self.levels.iter().flat_map(|p| &p.1) {
            for (k, parent) in l.parent.iter().enumerate() {
                coarse[self.place[l.first_tri + k] as usize] += l.tension[*parent as usize];
            }
        }
        let (pos, materials) = (&self.pos, &self.materials);
        let news: Vec<(Vec2, Vec2, f32)> = self
            .tris
            .items
            .par_iter()
            .zip(&coarse)
            .with_min_len(WORTH_SPLITTING)
            .map(|(t, c)| {
                let s = t.strain(t.i.map(|k| pos[k as usize]));
                (t.tension(per_h2) + *c, Vec2::new(s.warp, s.weft) - t.explained(&materials[t.material as usize], per_h2), t.area())
            })
            .collect();
        for l in self.levels.iter_mut().flat_map(|p| &mut p.1) {
            let place = &self.place[l.first_tri..l.first_tri + l.parent.len()];
            l.listen(place.iter().map(|k| news[*k as usize]), TRUST);
        }
        for (t, c) in self.tris.items.iter_mut().zip(coarse) {
            t.held += (c - t.held) * TRUST;
        }
    }

    fn solve_coarse(&mut self, h: f32, first: bool) {
        let per_h2 = 1.0 / (h * h);
        // Pieces lie one after another in the particle list, so each gets its own slice of it.
        let mut rest = &mut self.pos[..];
        let mut jobs = Vec::with_capacity(self.levels.len());
        for (range, levels) in &mut self.levels {
            let (own, after) = rest.split_at_mut(range.len());
            jobs.push((own, &self.inv_mass[range.clone()], levels));
            rest = after;
        }
        jobs.into_par_iter().for_each(|(pos, w, levels)| levels.iter_mut().for_each(|l| l.solve(pos, w, per_h2, first)));
    }

    fn solve_cloth(&mut self, h: f32, first: bool) {
        let per_h2 = 1.0 / (h * h);
        let (w, prev, materials) = (&self.inv_mass, &self.prev, &self.materials);
        let shared = Shared { at: self.pos.as_mut_ptr(), count: self.pos.len().min(w.len()).min(prev.len()) };
        let work = |tris: &mut [Membrane], hinges: &mut [Hinge]| {
            for t in tris {
                if first {
                    t.begin();
                }
                let (p, w) = (t.i.map(|k| prev[k as usize]), t.i.map(|k| w[k as usize]));
                // SAFETY: `work` runs on one region per thread, then alone on what crosses between them.
                unsafe { shared.solve(t.i, |x| t.solve(&materials[t.material as usize], x, p, w, per_h2)) };
            }
            for t in hinges {
                if first {
                    t.begin();
                }
                let (p, w) = (t.i.map(|k| prev[k as usize]), t.i.map(|k| w[k as usize]));
                // SAFETY: as above.
                unsafe { shared.solve(t.i, |x| t.solve(x, p, w, per_h2)) };
            }
        };
        let (tris, crossing_tris) = self.tris.split();
        let (hinges, crossing_hinges) = self.hinges.split();
        tris.into_par_iter().zip(hinges).for_each(|(t, h)| work(t, h));
        work(crossing_tris, crossing_hinges);
    }

    fn solve_stitches(&mut self, h: f32, slack: f32, first: bool) {
        let soft = if self.sewn { 1.0 / (THREAD * h * h) } else { 0.0 };
        for ((s, gap0), lambda) in self.stitches.iter().zip(&self.gap0).zip(&mut self.stitch_lambda) {
            // On uneven seams the finer side alone pins every point to the coarser line. Binding both ways
            // would ask two different polylines to coincide, and they would fight for ever.
            if s.coarse && self.sewn {
                continue;
            }
            let (v, a, b) = (s.v as usize, s.a as usize, s.b as usize);
            let (wa, wb) = (1.0 - s.w, s.w);
            let d = self.pos[a] * wa + self.pos[b] * wb - self.pos[v];
            let (mv, ma, mb) = (self.inv_mass[v], self.inv_mass[a], self.inv_mass[b]);
            let w = mv + if a == b { ma } else { wa * wa * ma + wb * wb * mb };
            if w == 0.0 {
                continue;
            }
            let q = if self.sewn {
                if first {
                    *lambda = Vec3::ZERO;
                }
                let step = (d - *lambda * soft) / (w + soft);
                *lambda += step;
                step
            } else {
                let len = d.length();
                let excess = len - gap0 * slack;
                if excess < 1e-9 {
                    continue;
                }
                d * (excess.min(PULL * h) / len / w)
            };
            self.pos[v] += q * mv;
            if a == b {
                self.pos[a] -= q * ma;
            } else {
                self.pos[a] -= q * (ma * wa);
                self.pos[b] -= q * (mb * wb);
            }
        }
    }

    /// Lists particle pairs that could touch during the coming frame.
    fn find_pairs(&mut self, reach: f32) {
        self.pairs.clear();
        if reach <= 0.0 {
            return;
        }
        let fastest = self.vel.iter().map(|v| v.length_squared()).fold(0.0, f32::max).sqrt();
        let cell = reach + (2.0 * fastest * FRAME).min(reach);
        self.grid.fill(&self.pos, cell);
        /// Half of the neighbouring cells; the other half finds the same pairs from the other side.
        const AHEAD: [IVec3; 13] = {
            let v = IVec3::new;
            [
                v(1, 0, 0),
                v(-1, 1, 0),
                v(0, 1, 0),
                v(1, 1, 0),
                v(-1, -1, 1),
                v(0, -1, 1),
                v(1, -1, 1),
                v(-1, 0, 1),
                v(0, 0, 1),
                v(1, 0, 1),
                v(-1, 1, 1),
                v(0, 1, 1),
                v(1, 1, 1),
            ]
        };
        let (grid, pos, rest, near) = (&self.grid, &self.pos, &self.rest, &self.near);
        let list = |range: Range<u32>| {
            let mut found = vec![];
            for i in range {
                let (p, k) = (pos[i as usize], grid.keys[i as usize]);
                let ri = rest[i as usize];
                let mut test = |j: u32| {
                    if pos[j as usize].distance_squared(p) > cell * cell {
                        return;
                    }
                    let rj = rest[j as usize];
                    let gap = if ri.1 == rj.1 { reach.min(ri.0.distance(rj.0)) } else { reach };
                    if near[i as usize].binary_search(&j).is_err() {
                        found.push((i, j, gap));
                    }
                };
                grid.cell(k).filter(|j| *j > i).for_each(&mut test);
                for d in AHEAD {
                    grid.cell(k + d).for_each(&mut test);
                }
            }
            found
        };
        let n = self.pos.len() as u32;
        // Fixed-size chunks joined in order: the list is the same however many threads there are.
        let chunks: Vec<_> = (0..n.div_ceil(2048)).into_par_iter().map(|c| list(c * 2048..((c + 1) * 2048).min(n))).collect();
        self.pairs.extend(chunks.into_iter().flatten());
    }

    fn solve_self(&mut self, reach: f32) {
        if reach <= 0.0 {
            return;
        }
        for &(i, j, gap) in &self.pairs {
            let (i, j) = (i as usize, j as usize);
            let d = self.pos[j] - self.pos[i];
            let len2 = d.length_squared();
            let w = self.inv_mass[i] + self.inv_mass[j];
            if len2 >= gap * gap || len2 < 1e-14 || w == 0.0 {
                continue;
            }
            let len = len2.sqrt();
            let n = d / len;
            // Cap the push so that a deep overlap eases apart rather than exploding.
            let push = (gap - len).min(gap * 0.2) / w;
            self.pos[i] -= n * (push * self.inv_mass[i]);
            self.pos[j] += n * (push * self.inv_mass[j]);
            // Cloth on cloth: damp the sliding part of the relative motion.
            let slide = (self.pos[j] - self.prev[j]) - (self.pos[i] - self.prev[i]);
            let slide = (slide - n * slide.dot(n)) * (0.3 * self.friction[i].min(self.friction[j]) / w);
            self.pos[i] += slide * self.inv_mass[i];
            self.pos[j] -= slide * self.inv_mass[j];
        }
    }

    fn solve_body(&mut self) {
        let gap = self.settings.skin_gap * 0.001;
        let (body, prev, mu, thick, w) = (&self.collider, &self.prev, &self.friction, &self.half_thick, &self.inv_mass);
        let one = |i: usize, p: &mut Vec3, clear: &mut (Vec3, f32)| {
            if w[i] == 0.0 {
                return;
            }
            let want = gap + thick[i];
            if clear.1 <= 0.0 || p.distance_squared(clear.0) > clear.1 * clear.1 {
                let (d, n) = body.distance(*p);
                // The field is a true distance only near the skin, so do not trust far values fully.
                *clear = (*p, (d.min(0.05) - want) * 0.7);
                if d < want {
                    let depth = want - d;
                    *p += n * depth;
                    let slide = *p - prev[i];
                    let slide = slide - n * slide.dot(n);
                    let len = slide.length();
                    if len > 1e-9 {
                        *p -= slide * (mu[i] * depth / len).min(1.0);
                    }
                }
            }
            if p.y < thick[i] {
                (p.x, p.y, p.z) = (prev[i].x, thick[i], prev[i].z);
            }
        };
        let all = self.pos.par_iter_mut().zip(&mut self.clear).with_min_len(WORTH_SPLITTING).enumerate();
        all.for_each(|(i, (p, c))| one(i, p, c));
    }

    fn wind(&mut self) {
        self.force.fill(Vec3::ZERO);
        let wind = Vec3::from(self.settings.wind);
        if wind == Vec3::ZERO {
            return;
        }
        // Gusts, so that the cloth moves instead of leaning.
        let t = self.stats.time;
        let wind = wind * (1.0 + 0.35 * (t * 2.3).sin() + 0.2 * (t * 5.1 + 1.0).sin());
        for t in &self.tris.items {
            let [a, b, c] = t.i.map(|i| i as usize);
            let nrm = (self.pos[b] - self.pos[a]).cross(self.pos[c] - self.pos[a]);
            let area = nrm.length() * 0.5;
            if area < 1e-12 {
                continue;
            }
            let n = nrm / (area * 2.0);
            let rel = wind - (self.vel[a] + self.vel[b] + self.vel[c]) / 3.0;
            let f = n * (AIR * area * rel.dot(n) * rel.length() / 3.0);
            for i in [a, b, c] {
                self.force[i] += f;
            }
        }
    }

    /// One entry per triangle, in the garment's order. Empty until the seams have closed, because pieces that
    /// are still on their way have no meaningful tension.
    pub fn health(&self) -> Vec<Health> {
        if !self.sewn || self.stats.time == 0.0 {
            return vec![];
        }
        let h = FRAME / self.settings.substeps.max(1) as f32;
        let one = |at: &u32| {
            let t = &self.tris.items[*at as usize];
            let s = t.strain(t.i.map(|k| self.pos[k as usize]));
            let e = Vec2::new(s.warp, s.weft) - t.explained(&self.materials[t.material as usize], 1.0 / (h * h));
            Health { error: e.abs().max_element(), set: t.set.max_element() }
        };
        self.place.iter().map(one).collect()
    }

    fn measure(&mut self, closed: bool, h: f32) {
        let gaps = self.stitches.iter().map(|s| {
            let to = self.pos[s.a as usize].lerp(self.pos[s.b as usize], s.w);
            to.distance(self.pos[s.v as usize]) * 1000.0
        });
        let (most, sum) = gaps.fold((0.0f32, 0.0), |(m, s), g| (m.max(g), s + g));
        self.stats.seam_gap = most;
        self.stats.seam_mean = sum / self.stitches.len().max(1) as f32;
        self.stats.depth = self.pos.iter().map(|p| -self.collider.distance(*p).0).fold(0.0, f32::max) * 1000.0;
        self.stats.speed = self.vel.iter().map(|v| v.length()).sum::<f32>() / self.vel.len() as f32 * 1000.0;
        if !closed {
            return;
        }
        let per_h2 = 1.0 / (h * h);
        let pos = &self.pos;
        let (mut tension, mut error) = (vec![], vec![]);
        let (mut over, mut total, mut set) = (0.0, 0.0, 0.0f32);
        for (t, main) in self.tris.items.iter_mut().zip(&self.main) {
            let m = &self.materials[t.material as usize];
            let s: Strain = t.strain(t.i.map(|k| pos[k as usize]));
            t.creep(m, per_h2);
            set = set.max(t.set.max_element());
            if *main {
                let most = s.warp.max(s.weft);
                let e = (Vec2::new(s.warp, s.weft) - t.explained(m, per_h2)).abs();
                tension.push(most);
                error.push(e.max_element());
                total += t.area();
                if most > m.limit() {
                    over += t.area();
                }
            }
        }
        let p95 = |v: &mut Vec<f32>| {
            if v.is_empty() {
                return 0.0;
            }
            let k = v.len() * 95 / 100;
            *v.select_nth_unstable_by(k, f32::total_cmp).1 * 100.0
        };
        self.stats.stretch = p95(&mut tension);
        self.stats.error = p95(&mut error);
        self.stats.over = (over / f32::max(total, 1e-9) * 100.0).max(0.0);
        self.stats.set = set * 100.0;
    }
}
