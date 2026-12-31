use glam::Vec3;
use gsp_core::{Body, Garment, Project, SimSettings};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const FRAME: f32 = 1.0 / 60.0;
/// Open seams are reeled in together over this many seconds, so pieces wrap the body evenly.
const REEL_TIME: f32 = 0.7;
/// Fastest a stitch may pull its two sides together, m/s.
const PULL: f32 = 3.0;
/// Seams count as closed below this gap.
const CLOSED: f32 = 0.006;
const AIR: f32 = 1.2;

/// Keeps two particles `rest` apart with the given compliance (m/N).
struct Link {
    i: u32,
    j: u32,
    rest: f32,
    compliance: f32,
    /// Longest allowed length; `f32::MAX` for bending links.
    limit: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub particles: usize,
    pub frame_ms: f32,
    /// Widest open seam, mm.
    pub seam_gap: f32,
    /// 99th percentile stretch of cloth edges, percent.
    pub stretch: f32,
    /// Deepest particle inside the body, mm.
    pub depth: f32,
    /// Mean particle speed, mm/s.
    pub speed: f32,
    pub time: f32,
}

pub struct Solver {
    pub pos: Vec<Vec3>,
    prev: Vec<Vec3>,
    vel: Vec<Vec3>,
    force: Vec<Vec3>,
    inv_mass: Vec<f32>,
    /// Used while sewing: equal masses, so that a light band is not dragged off by a heavy panel.
    inv_even: Vec<f32>,
    /// Latches once the seams have met, so a seam under tension cannot flip the phase back and forth.
    sewn: bool,
    /// Distance each stitch had to cover at the start.
    gap0: Vec<f32>,
    links: Vec<Link>,
    /// Links before this index are cloth edges, the rest resist bending.
    edges: usize,
    lambda: Vec<f32>,
    stitches: Vec<gsp_core::garment::Stitch>,
    tris: Vec<[u32; 3]>,
    /// Pattern position (m) and piece index, for rest distances in self-collision.
    rest: Vec<(glam::Vec2, u32)>,
    friction: Vec<f32>,
    half_thick: Vec<f32>,
    /// Particles a few steps away over the sewn mesh, which are allowed to be close.
    near: Vec<Vec<u32>>,
    pairs: Vec<(u32, u32, f32)>,
    body: Arc<Body>,
    pub settings: SimSettings,
    good: Vec<Vec3>,
    pub stats: Stats,
    grab: Option<(u32, Vec3)>,
    /// The pinch of cloth around the held particle, as offsets from it.
    pinch: Vec<(u32, Vec3)>,
}

/// Orders links so that consecutive ones share no particle: a greedy edge colouring.
fn spread(links: &mut [Link], particles: usize) {
    let mut used = vec![0u64; particles];
    links.sort_by_cached_key(|l| {
        let taken = used[l.i as usize] | used[l.j as usize];
        let colour = (!taken).trailing_zeros().min(63);
        used[l.i as usize] |= 1 << colour;
        used[l.j as usize] |= 1 << colour;
        colour
    });
}

impl Solver {
    pub fn new(p: &Project, g: &Garment, pos: Vec<Vec3>, body: Arc<Body>) -> Solver {
        let n = g.len();
        assert_eq!(pos.len(), n, "positions must match the garment");
        let mut mass = vec![0.0f32; n];
        let (mut tris, mut rest) = (vec![], vec![(glam::Vec2::ZERO, 0); n]);
        let (mut friction, mut half_thick) = (vec![0.4; n], vec![0.0; n]);
        let (mut links, mut bends) = (vec![], vec![]);
        for (mi, m) in g.meshes.iter().enumerate() {
            let base = g.start[mi];
            let Some(piece) = p.piece(m.piece) else { continue };
            let Some(phys) = p.fabric(piece.fabric).or(p.fabrics.first()).map(|f| f.physics) else { continue };
            let uv: Vec<glam::Vec2> = m.uv.iter().map(|q| (*q * 0.001).as_vec2()).collect();
            for i in g.range(mi) {
                rest[i] = (uv[i - base as usize], mi as u32);
                friction[i] = phys.friction;
                half_thick[i] = phys.thickness * 0.0005;
            }
            let grain = glam::Vec2::from_angle(piece.grain_deg.to_radians() as f32);
            // Opposite corners of the triangles on either side of each edge.
            let mut sides: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
            for t in &m.tris {
                let q = t.map(|i| uv[i as usize]);
                let area = (q[1] - q[0]).perp_dot(q[2] - q[0]) * 0.5;
                for i in t {
                    mass[(base + i) as usize] += area * phys.density * 0.001 / 3.0;
                }
                for k in 0..3 {
                    let (a, b) = (t[k], t[(k + 1) % 3]);
                    sides.entry((a.min(b), a.max(b))).or_default().push(t[(k + 2) % 3]);
                }
                tris.push(t.map(|i| base + i));
            }
            // A HashMap iterates in random order; sort so that every run gives the same drape.
            let mut sides: Vec<_> = sides.into_iter().collect();
            sides.sort();
            for ((a, b), opp) in sides {
                let d = uv[b as usize] - uv[a as usize];
                let len = d.length();
                let c2 = (d.dot(grain) / len).powi(2);
                let s2 = 1.0 - c2;
                // Off-grain edges mostly feel shear, which is what lets cloth drape on the bias.
                let k = phys.warp * c2 * c2 + phys.weft * s2 * s2 + 4.0 * phys.shear * c2 * s2;
                links.push(Link { i: base + a, j: base + b, rest: len, compliance: 1.0 / k.max(1.0), limit: len * (1.0 + phys.max_stretch * 0.01) });
                if let [x, y] = opp[..] {
                    bends.push(Link {
                        i: base + x,
                        j: base + y,
                        rest: uv[x as usize].distance(uv[y as usize]),
                        compliance: 1.0 / (0.6 * phys.bend).max(0.01),
                        limit: f32::MAX,
                    });
                }
            }
        }
        // Sweeping links in mesh order pushes errors the same way every time, which feeds energy into the
        // cloth until it shakes. Spreading them out by graph colour keeps neighbours apart.
        spread(&mut links, n);
        spread(&mut bends, n);
        let edges = links.len();
        links.extend(bends);

        let mut adj = vec![vec![]; n];
        for l in &links[..edges] {
            adj[l.i as usize].push(l.j);
            adj[l.j as usize].push(l.i);
        }
        for s in &g.stitches {
            for o in [s.a, s.b] {
                adj[s.v as usize].push(o);
                adj[o as usize].push(s.v);
            }
        }
        // Only particles by a seam need this: within a piece, rest distance already covers it.
        let mut seam_side: HashSet<u32> = g.stitches.iter().flat_map(|s| [s.v, s.a, s.b]).collect();
        for _ in 0..2 {
            seam_side.extend(seam_side.iter().flat_map(|&i| adj[i as usize].clone()).collect::<Vec<_>>());
        }
        let near = (0..n as u32)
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
            .collect();
        let even = n as f32 / mass.iter().sum::<f32>().max(1e-9);
        let gap0 = g.stitches.iter().map(|s| pos[s.a as usize].lerp(pos[s.b as usize], s.w).distance(pos[s.v as usize])).collect();
        Solver {
            inv_even: mass.iter().map(|m| if *m > 0.0 { even } else { 0.0 }).collect(),
            sewn: g.stitches.is_empty(),
            gap0,
            prev: pos.clone(),
            good: pos.clone(),
            pos,
            vel: vec![Vec3::ZERO; n],
            force: vec![Vec3::ZERO; n],
            inv_mass: mass.iter().map(|m| if *m > 0.0 { 1.0 / m } else { 0.0 }).collect(),
            lambda: vec![0.0; links.len()],
            links,
            edges,
            stitches: g.stitches.clone(),
            tris,
            rest,
            friction,
            half_thick,
            near,
            pairs: vec![],
            body,
            settings: p.sim,
            stats: Stats { particles: n, seam_gap: f32::MAX, ..Default::default() },
            grab: None,
            pinch: vec![],
        }
    }

    pub fn sewn(&self) -> bool {
        self.sewn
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
        let keep = (-(self.settings.damping + if closed { 0.0 } else { 8.0 }) * h).exp();
        let reach = if self.settings.self_collision && closed { (self.settings.spacing * 0.0006) as f32 } else { 0.0 };
        self.wind();
        // Work on the masses for this phase and put the real ones back afterwards.
        if !closed {
            std::mem::swap(&mut self.inv_mass, &mut self.inv_even);
        }
        self.find_pairs(reach);
        let vmax = (0.5 * (self.settings.spacing * 0.001) as f32 / h).min(12.0);
        for sub in 0..n {
            let slack = 1.0 - (self.stats.time + sub as f32 * h) / REEL_TIME;
            for i in 0..self.pos.len() {
                let v = ((self.vel[i] + (g + self.force[i] * self.inv_mass[i]) * h) * keep).clamp_length_max(vmax);
                self.prev[i] = self.pos[i];
                self.pos[i] += v * h;
            }
            self.lambda.fill(0.0);
            for _ in 0..self.settings.iterations.clamp(1, 20) {
                self.solve_links(h);
                self.solve_stitches(h, slack.max(0.0));
            }
            self.solve_self(reach);
            if let Some((_, to)) = self.grab {
                for (i, off) in &self.pinch {
                    let from = self.prev[*i as usize];
                    self.pos[*i as usize] = from + (to + *off - from).clamp_length_max(1.5 * h);
                }
            }
            self.solve_body();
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
        self.measure();
        self.stats.time += FRAME;
        self.stats.frame_ms = clock.elapsed().as_secs_f32() * 1000.0;
        true
    }

    fn solve_links(&mut self, h: f32) {
        /// Internal damping of the thread; also what lets one pass per substep settle.
        const DAMP: f32 = 0.5;
        let soft = 1.0 / (h * h);
        for (l, lam) in self.links.iter().zip(&mut self.lambda) {
            let (i, j) = (l.i as usize, l.j as usize);
            let w = self.inv_mass[i] + self.inv_mass[j];
            let d = self.pos[j] - self.pos[i];
            let len = d.length();
            if len < 1e-9 || w == 0.0 {
                continue;
            }
            let mut push = if len > l.limit {
                // Past the limit the thread is taut: remove the excess outright.
                (len - l.limit) / w
            } else {
                0.0
            };
            let c = len - push * w - l.rest;
            let a = l.compliance * soft;
            let rate = ((self.pos[j] - self.prev[j]) - (self.pos[i] - self.prev[i])).dot(d) / len;
            let dl = (-c - a * *lam - DAMP * rate) / ((1.0 + DAMP) * w + a);
            *lam += dl;
            push -= dl;
            let q = d * (push / len);
            self.pos[i] += q * self.inv_mass[i];
            self.pos[j] -= q * self.inv_mass[j];
        }
    }

    fn solve_stitches(&mut self, h: f32, slack: f32) {
        let step = if self.sewn { f32::MAX } else { PULL * h };
        for (s, gap0) in self.stitches.iter().zip(&self.gap0) {
            let (v, a, b) = (s.v as usize, s.a as usize, s.b as usize);
            let (wa, wb) = (1.0 - s.w, s.w);
            let d = self.pos[a] * wa + self.pos[b] * wb - self.pos[v];
            let len = d.length();
            let (mv, ma, mb) = (self.inv_mass[v], self.inv_mass[a], self.inv_mass[b]);
            let w = mv + if a == b { ma } else { wa * wa * ma + wb * wb * mb };
            let excess = len - gap0 * slack;
            if excess < 1e-9 || w == 0.0 {
                continue;
            }
            let q = d * (excess.min(step) / len / w);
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
        let key = |p: Vec3| (p / cell).floor().as_ivec3();
        let mut order: Vec<(glam::IVec3, u32)> = self.pos.iter().enumerate().map(|(i, p)| (key(*p), i as u32)).collect();
        order.par_sort_unstable_by_key(|(k, i)| (k.x, k.y, k.z, *i));
        let mut bins: HashMap<glam::IVec3, (u32, u32)> = HashMap::with_capacity(order.len());
        for (at, (k, _)) in order.iter().enumerate() {
            bins.entry(*k).or_insert((at as u32, at as u32)).1 = at as u32 + 1;
        }
        self.pairs = (0..self.pos.len() as u32)
            .into_par_iter()
            .flat_map_iter(|i| {
                let (p, k) = (self.pos[i as usize], key(self.pos[i as usize]));
                let mut found = vec![];
                for c in 0..27 {
                    let o = k + glam::IVec3::new(c % 3 - 1, c / 3 % 3 - 1, c / 9 - 1);
                    let Some(&(a, b)) = bins.get(&o) else { continue };
                    for &(_, j) in &order[a as usize..b as usize] {
                        if j <= i || self.pos[j as usize].distance_squared(p) > cell * cell {
                            continue;
                        }
                        let (ri, rj) = (self.rest[i as usize], self.rest[j as usize]);
                        let gap = if ri.1 == rj.1 { reach.min(ri.0.distance(rj.0)) } else { reach };
                        if self.near[i as usize].binary_search(&j).is_err() {
                            found.push((i, j, gap));
                        }
                    }
                }
                found
            })
            .collect();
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
        let (body, prev, mu, thick) = (&self.body, &self.prev, &self.friction, &self.half_thick);
        self.pos.par_iter_mut().with_min_len(1024).enumerate().for_each(|(i, p)| {
            let want = gap + thick[i];
            let (d, n) = body.distance(*p);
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
            if p.y < thick[i] {
                (p.x, p.y, p.z) = (prev[i].x, thick[i], prev[i].z);
            }
        });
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
        for t in &self.tris {
            let [a, b, c] = t.map(|i| i as usize);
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

    fn measure(&mut self) {
        let gap = self.stitches.iter().map(|s| {
            let to = self.pos[s.a as usize].lerp(self.pos[s.b as usize], s.w);
            to.distance(self.pos[s.v as usize])
        });
        self.stats.seam_gap = gap.fold(0.0, f32::max) * 1000.0;
        let mut st: Vec<f32> = self.links[..self.edges].iter().map(|l| self.pos[l.i as usize].distance(self.pos[l.j as usize]) / l.rest - 1.0).collect();
        if !st.is_empty() {
            let k = st.len() * 99 / 100;
            self.stats.stretch = *st.select_nth_unstable_by(k, f32::total_cmp).1 * 100.0;
        }
        self.stats.depth = self.pos.iter().map(|p| -self.body.distance(*p).0).fold(0.0, f32::max) * 1000.0;
        self.stats.speed = self.vel.iter().map(|v| v.length()).sum::<f32>() / self.vel.len() as f32 * 1000.0;
    }
}
