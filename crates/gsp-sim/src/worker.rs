//! Runs the solver on its own thread so that the window never waits for physics.

use crate::solver::{FRAME, Health, Solver, Stats};
use glam::Vec3;
use gsp_core::{Body, Garment, Project, SimSettings};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Load {
    /// Echoed in [`Shared`] so the receiver can discard results for an older garment.
    pub generation: u64,
    pub project: Box<Project>,
    pub garment: Arc<Garment>,
    pub body: Arc<Body>,
    pub pos: Vec<Vec3>,
}

pub enum Command {
    Load(Load),
    Run(bool),
    /// Advance exactly one frame while paused.
    Step,
    Settings(SimSettings),
    Grab(Option<(u32, Vec3)>),
    /// Also report [`Health`], which takes a little time.
    Inspect(bool),
}

/// The most recent result.
#[derive(Default)]
pub struct Shared {
    pub generation: u64,
    pub pos: Vec<Vec3>,
    pub stats: Stats,
    pub unstable: bool,
    /// Empty unless asked for.
    pub health: Vec<Health>,
}

pub struct Simulation {
    tx: Sender<Command>,
    pub shared: Arc<Mutex<Shared>>,
}

impl Simulation {
    /// `wake` is called from the worker whenever new positions are ready.
    pub fn spawn(wake: impl Fn() + Send + 'static) -> std::io::Result<Simulation> {
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let out = shared.clone();
        std::thread::Builder::new().name("cloth".into()).spawn(move || run(rx, out, wake))?;
        Ok(Simulation { tx, shared })
    }

    pub fn send(&self, c: Command) {
        // Fails only if the worker panicked; the window then keeps showing the last drape.
        let _ = self.tx.send(c);
    }
}

fn run(rx: Receiver<Command>, out: Arc<Mutex<Shared>>, wake: impl Fn()) {
    let mut solver: Option<Solver> = None;
    let (mut running, mut generation, mut inspect) = (false, 0, false);
    let mut due = Instant::now();
    loop {
        let mut once = false;
        loop {
            let busy = running && solver.is_some() || once;
            let c = if busy {
                match rx.try_recv() {
                    Ok(c) => c,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => c,
                    Err(_) => return,
                }
            };
            match c {
                Command::Load(l) => {
                    generation = l.generation;
                    solver = Some(Solver::new(&l.project, &l.garment, l.pos, l.body));
                }
                Command::Run(r) => running = r,
                Command::Step => once = solver.is_some(),
                Command::Settings(s) => {
                    if let Some(x) = &mut solver {
                        x.settings = s;
                    }
                }
                Command::Inspect(on) => {
                    inspect = on;
                    // A paused garment can be inspected too.
                    if let (Some(x), Ok(mut o)) = (&solver, out.lock()) {
                        o.health = if on { x.health() } else { vec![] };
                    }
                    wake();
                }
                Command::Grab(g) => {
                    if let Some(x) = &mut solver {
                        x.grab(g);
                    }
                }
            }
        }
        let Some(s) = &mut solver else { continue };
        let ok = s.step();
        running &= ok;
        if let Ok(mut o) = out.lock() {
            o.generation = generation;
            o.pos.clone_from(&s.pos);
            o.stats = s.stats;
            o.unstable = !ok;
            o.health = if inspect { s.health() } else { vec![] };
        }
        wake();
        // Never faster than real time.
        due = (due + Duration::from_secs_f32(FRAME)).max(Instant::now() - Duration::from_millis(50));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}
