//! Application state, commands and the main window.

use crate::canvas::Canvas;
use crate::inspect::Inspect;
use crate::prefs::{Prefs, autosave_path};
use crate::render::Renderer;
use crate::theme::{self, Icon, icon_button, palette};
use crate::view3d::{Camera, Shown};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, RichText, Ui, vec2};
use glam::Vec3;
use gsp_core::templates::{TShirt, tshirt};
use gsp_core::{Avatar, Body, Garment, Project, SimSettings};
use gsp_io::{Asset, Drape, Saved, dxf, pattern2d, store};
use gsp_sim::{Command, Load, Simulation, Stats};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sel {
    None,
    Piece(u32),
    Edge(u32, u32),
    Node(u32, u32),
    Seam(u32),
}

impl Sel {
    pub fn piece(self) -> Option<u32> {
        match self {
            Sel::Piece(p) | Sel::Edge(p, _) | Sel::Node(p, _) => Some(p),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Pen,
    Point,
    Sew,
    FreeSew,
    ManySew,
    Notch,
    Line,
    Measure,
}

const TOOLS: [(Tool, Icon, &str, Key); 9] = [
    (Tool::Select, Icon::Select, "Select and move (V)", Key::V),
    (Tool::Pen, Icon::Pen, "Draw a piece (P)", Key::P),
    (Tool::Point, Icon::Point, "Add a point (A)", Key::A),
    (Tool::Notch, Icon::Notch, "Notch (N)", Key::N),
    (Tool::Line, Icon::Line, "Internal line (L)", Key::L),
    (Tool::Measure, Icon::Measure, "Measure (M)", Key::M),
    (Tool::Sew, Icon::Sew, "Sew two edges (S)", Key::S),
    (Tool::FreeSew, Icon::FreeSew, "Sew part of an edge (F)", Key::F),
    (Tool::ManySew, Icon::ManySew, "Sew several edges together (G)", Key::G),
];

/// What to do once the user has decided about unsaved changes.
#[derive(Clone, Debug, PartialEq)]
enum Next {
    New,
    Shirt,
    OpenDialog,
    Open(PathBuf),
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
enum Export {
    Svg,
    Pdf,
    Dxf,
    Obj,
    Glb,
    Png,
}

/// A pattern file waiting for the user's choices.
enum Import {
    Dxf {
        name: String,
        drawing: dxf::Drawing,
        unit: dxf::Unit,
    },
    /// CLO's own project files, which only CLO can open.
    Clo {
        name: String,
    },
}

pub struct App {
    pub doc: Project,
    pub assets: Vec<Asset>,
    pub sel: Sel,
    pub tool: Tool,
    pub canvas: Canvas,
    pub prefs: Prefs,
    saved_prefs: Prefs,
    path: Option<PathBuf>,

    /// Last settled state; undo steps are the differences between settled states.
    settled: Project,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// As last saved, to know whether there is anything to lose.
    clean: Project,
    autosaved: Project,
    autosave_at: Instant,

    pub body: Arc<Body>,
    body_of: Avatar,
    body_job: Option<Receiver<(Avatar, Body)>>,
    /// The document state the current garment was built from.
    built: Project,
    built_at: Instant,
    pub garment: Arc<Garment>,
    pub pos: Vec<Vec3>,
    pub draped: bool,
    pub problems: Vec<String>,
    generation: u64,
    pub sim: Simulation,
    sent: SimSettings,
    pub running: bool,
    pub stats: Stats,
    pub held: Option<(u32, Vec3)>,

    pub renderer: Renderer,
    pub camera: Camera,
    pub shown: Shown,
    pub inspect: Inspect,
    pub cloth_dirty: bool,
    pub body_dirty: bool,
    pub looks_dirty: bool,
    pub export_body: bool,
    /// Fabric shown in the panel while no piece is selected.
    pub fabric_shown: u32,

    note: Option<(String, Instant)>,
    home: bool,
    shirt: Option<TShirt>,
    import: Option<Import>,
    ask: Option<Next>,
    recover: bool,
    quitting: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Result<App, String> {
        let rs = cc.wgpu_render_state.clone().ok_or("This computer has no usable graphics device")?;
        let prefs = Prefs::load();
        theme::apply(&cc.egui_ctx, prefs.dark);
        let ctx = cc.egui_ctx.clone();
        let sim = Simulation::spawn(move || ctx.request_repaint()).map_err(|e| e.to_string())?;
        let doc = Project::default();
        let mut app = App {
            body: Arc::new(Body::build(&doc.avatar)),
            body_of: doc.avatar,
            body_job: None,
            settled: doc.clone(),
            clean: doc.clone(),
            autosaved: doc.clone(),
            built: doc.clone(),
            sent: doc.sim,
            doc,
            assets: vec![],
            sel: Sel::None,
            tool: Tool::Select,
            canvas: Canvas::default(),
            saved_prefs: prefs.clone(),
            prefs,
            path: None,
            undo: vec![],
            redo: vec![],
            autosave_at: Instant::now(),
            built_at: Instant::now(),
            garment: Arc::default(),
            pos: vec![],
            draped: false,
            problems: vec![],
            generation: 0,
            sim,
            running: false,
            stats: Stats::default(),
            held: None,
            renderer: Renderer::new(rs),
            camera: Camera::default(),
            shown: Shown::default(),
            inspect: Inspect::default(),
            cloth_dirty: true,
            body_dirty: true,
            looks_dirty: true,
            export_body: false,
            fabric_shown: 2,
            note: None,
            home: true,
            shirt: None,
            import: None,
            ask: None,
            recover: autosave_path().exists(),
            quitting: false,
        };
        if let Some(p) = open {
            if is_clo(&p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf")) { app.read_cad(&p) } else { app.open(&p) }
        }
        Ok(app)
    }

    /// Shows a short message in the status bar.
    pub fn say(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), Instant::now()));
    }

    fn dirty(&self) -> bool {
        self.doc != self.clean
    }

    // ---- documents ----

    fn replace(&mut self, s: Saved, path: Option<PathBuf>) {
        self.set_running(false);
        self.renderer.clear_textures();
        self.doc = s.project;
        self.assets = s.assets;
        self.settled = self.doc.clone();
        self.clean = self.doc.clone();
        self.autosaved = self.doc.clone();
        self.undo.clear();
        self.redo.clear();
        self.path = path;
        self.sel = Sel::None;
        self.canvas = Canvas::default();
        self.home = false;
        if self.body_of != self.doc.avatar {
            self.body = Arc::new(Body::build(&self.doc.avatar));
            self.body_of = self.doc.avatar;
            self.body_dirty = true;
        }
        self.looks_dirty = true;
        self.draped = false;
        self.rebuild();
        if let Some(pos) = Drape::restore(&s.drape, &self.garment) {
            self.pos = pos;
            self.draped = true;
            self.load_solver();
        }
    }

    fn open(&mut self, path: &Path) {
        match store::load(path) {
            Ok(s) => {
                self.replace(s, Some(path.to_path_buf()));
                self.prefs.remember(path);
            }
            Err(e) => {
                self.prefs.recent.retain(|r| r != path);
                self.say(format!("Could not open {}: {e}", file_name(path)));
            }
        }
    }

    fn snapshot(&self) -> Saved {
        let drape = if self.draped { Drape::of(&self.garment, &self.pos) } else { vec![] };
        // Images no fabric uses any more are not worth carrying around.
        let used = |a: &&Asset| self.doc.fabrics.iter().any(|f| [f.look.texture, f.look.normal_map].contains(&Some(a.id)));
        Saved { project: self.doc.clone(), assets: self.assets.iter().filter(used).cloned().collect(), drape }
    }

    fn save_to(&mut self, path: PathBuf) -> bool {
        if let Some(n) = path.file_stem() {
            self.doc.name = n.to_string_lossy().into_owned();
        }
        match store::save(&path, &self.snapshot()) {
            Ok(()) => {
                self.say(format!("Saved {}", file_name(&path)));
                self.prefs.remember(&path);
                self.path = Some(path);
                self.settled = self.doc.clone();
                self.clean = self.doc.clone();
                self.autosaved = self.doc.clone();
                let _ = std::fs::remove_file(autosave_path());
                true
            }
            Err(e) => {
                self.say(format!("Not saved: {e}"));
                false
            }
        }
    }

    fn save(&mut self) -> bool {
        match self.path.clone() {
            Some(p) => self.save_to(p),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        let d = rfd::FileDialog::new().add_filter("Garment Studio Pro project", &["gsp"]).set_file_name(format!("{}.gsp", self.doc.name));
        d.save_file().is_some_and(|p| self.save_to(p.with_extension("gsp")))
    }

    /// Runs `n` now, or after asking about unsaved changes.
    fn request(&mut self, n: Next) {
        if self.dirty() { self.ask = Some(n) } else { self.proceed(n) }
    }

    fn proceed(&mut self, n: Next) {
        match n {
            Next::New => self.replace(Saved::default(), None),
            Next::Shirt => self.shirt = Some(TShirt::default()),
            Next::OpenDialog => {
                if let Some(p) = rfd::FileDialog::new().add_filter("Garment Studio Pro project", &["gsp"]).pick_file() {
                    self.open(&p);
                }
            }
            Next::Open(p) => self.open(&p),
            Next::Quit => self.quitting = true,
        }
    }

    fn make_shirt(&mut self, t: &TShirt) {
        let mut s = Saved::default();
        s.project.avatar = self.doc.avatar;
        s.project.name = "T-shirt".into();
        if self.body_of != s.project.avatar {
            self.body = Arc::new(Body::build(&s.project.avatar));
            self.body_of = s.project.avatar;
            self.body_dirty = true;
        }
        let body = self.body.clone();
        tshirt(&mut s.project, t, &body);
        self.replace(s, None);
        // A new shirt has never been saved, so closing it must ask.
        self.clean = Project::default();
    }

    fn import_svg(&mut self) {
        let Some(path) = rfd::FileDialog::new().add_filter("SVG drawing", &["svg"]).pick_file() else { return };
        let read = std::fs::read(&path).map_err(gsp_io::Error::from).and_then(|b| pattern2d::import_svg(&b));
        match read {
            Ok(pieces) => {
                let n = pieces.len();
                self.add_pieces(pieces);
                self.say(format!("Imported {n} piece{} from {}", if n == 1 { "" } else { "s" }, file_name(&path)));
            }
            Err(e) => self.say(format!("Could not import {}: {e}", file_name(&path))),
        }
    }

    fn import_cad(&mut self) {
        let d = rfd::FileDialog::new().add_filter("DXF pattern or CLO project", &["dxf", "zprj", "zpac", "pac"]);
        if let Some(p) = d.pick_file() {
            self.read_cad(&p);
        }
    }

    fn read_cad(&mut self, path: &Path) {
        let name = file_name(path);
        if is_clo(path) {
            self.import = Some(Import::Clo { name });
            return;
        }
        match std::fs::read(path).map_err(gsp_io::Error::from).and_then(|b| dxf::read(&b)) {
            Ok(drawing) => {
                let unit = drawing.stated.unwrap_or(dxf::Unit::Millimetre);
                self.import = Some(Import::Dxf { name, drawing, unit });
            }
            Err(e) => self.say(format!("Could not import {name}: {e}")),
        }
    }

    fn add_pieces(&mut self, pieces: Vec<gsp_core::Piece>) {
        // Beside what is already there, not on top of it.
        let right = self.doc.pieces.iter().map(|p| p.pos.x + p.bounds().1.x).fold(f64::MIN, f64::max);
        let left = pieces.iter().map(|p| p.pos.x).fold(f64::MAX, f64::min);
        let shift = if self.doc.pieces.is_empty() { 0.0 } else { right + 60.0 - left };
        for mut p in pieces {
            p.id = self.doc.fresh_id();
            p.pos.x += shift;
            self.doc.pieces.push(p);
        }
        self.canvas.fit = true;
        self.home = false;
    }

    /// Drawn while a pattern file waits for a decision. Returns what is left to decide.
    fn import_dialog(&mut self, ctx: &egui::Context, job: Import) -> Option<Import> {
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(20);
        let accent = |t: &str| egui::Button::new(RichText::new(t).color(egui::Color32::WHITE)).fill(palette(false).accent);
        match job {
            Import::Clo { name } => {
                let r = egui::Modal::new(egui::Id::unique("clo")).frame(frame).show(ctx, |ui| {
                    ui.set_width(430.0);
                    ui.heading("Export this project from CLO first");
                    ui.label(format!("{name} is CLO3D's own closed format. Only CLO3D can open it, but it can pass the pattern on as DXF:"));
                    ui.add_space(6.0);
                    ui.label("1.  Open the project in CLO3D.");
                    ui.label("2.  Choose File > Export > DXF.");
                    ui.label("3.  Pick AAMA or ASTM as the format.");
                    ui.label("4.  Import the .dxf file here.");
                    ui.add_space(6.0);
                    ui.weak("Pieces, sewing lines, notches, grainlines and inside lines come across. DXF has no room for seams, fabrics or the avatar, so sew the pieces again here.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| (ui.add(accent("Choose a DXF file…")).clicked(), ui.button("Close").clicked())).inner
                });
                let close = r.should_close();
                if r.inner.0 {
                    self.import_cad();
                    return self.import.take();
                }
                (!r.inner.1 && !close).then_some(Import::Clo { name })
            }
            Import::Dxf { name, drawing, mut unit } => {
                let found = drawing.pieces(unit);
                let r = egui::Modal::new(egui::Id::unique("dxf")).frame(frame).show(ctx, |ui| {
                    ui.set_width(400.0);
                    ui.heading("Import pattern");
                    ui.weak(&name);
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Units in the file");
                        for u in dxf::Unit::ALL {
                            ui.selectable_value(&mut unit, u, u.name());
                        }
                    });
                    let sure = if drawing.stated == Some(unit) { "This is what the file says." } else { "The file does not say this. Check the sizes below." };
                    ui.weak(sure);
                    ui.add_space(6.0);
                    match &found {
                        Ok(i) => {
                            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                egui::Grid::new("found").num_columns(2).spacing([24.0, 4.0]).striped(true).show(ui, |ui| {
                                    for p in &i.pieces {
                                        let (lo, hi) = p.bounds();
                                        ui.label(&p.name);
                                        ui.label(format!("{:.1} x {:.1} cm", (hi.x - lo.x) / 10.0, (hi.y - lo.y) / 10.0));
                                        ui.end_row();
                                    }
                                });
                            });
                            for n in &i.notes {
                                ui.label(n);
                            }
                        }
                        Err(e) => {
                            ui.label(e.to_string());
                        }
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| (ui.add_enabled(found.is_ok(), accent("Import")).clicked(), ui.button("Cancel").clicked())).inner
                });
                let close = r.should_close();
                if r.inner.0
                    && let Ok(i) = found
                {
                    let n = i.pieces.len();
                    self.add_pieces(i.pieces);
                    self.say(format!("Imported {n} piece{} from {name}. Place them on the mannequin, then sew.", if n == 1 { "" } else { "s" }));
                    return None;
                }
                (!r.inner.1 && !close).then_some(Import::Dxf { name, drawing, unit })
            }
        }
    }

    pub fn import_image(&mut self) -> Option<u32> {
        let path = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg"]).pick_file()?;
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.say(format!("Could not read {}: {e}", file_name(&path)));
                return None;
            }
        };
        if image::load_from_memory(&bytes).is_err() {
            self.say(format!("{} is not a PNG or JPEG image", file_name(&path)));
            return None;
        }
        let id = self.doc.fresh_id();
        self.assets.push(Asset { id, name: file_name(&path), bytes });
        Some(id)
    }

    fn export(&mut self, kind: Export) {
        let (label, ext) = match kind {
            Export::Svg => ("SVG pattern, 1:1", "svg"),
            Export::Pdf => ("PDF pattern, 1:1", "pdf"),
            Export::Dxf => ("DXF pattern, mm", "dxf"),
            Export::Obj => ("OBJ mesh", "obj"),
            Export::Glb => ("GLB mesh", "glb"),
            Export::Png => ("PNG image", "png"),
        };
        if self.doc.pieces.is_empty() {
            self.say("There is nothing to export yet.");
            return;
        }
        let d = rfd::FileDialog::new().add_filter(label, &[ext]).set_file_name(format!("{}.{ext}", self.doc.name));
        let Some(path) = d.save_file().map(|p| p.with_extension(ext)) else { return };
        let scene = gsp_io::mesh3d::Scene {
            project: &self.doc,
            garment: &self.garment,
            pos: &self.pos,
            assets: &self.assets,
            body: self.export_body.then_some(&*self.body),
        };
        let write = |b: &[u8]| std::fs::write(&path, b).map_err(|e| e.to_string());
        let done = match kind {
            Export::Svg => write(pattern2d::svg(&self.doc).as_bytes()),
            Export::Pdf => write(&pattern2d::pdf(&self.doc)),
            Export::Dxf => write(pattern2d::dxf(&self.doc).as_bytes()),
            Export::Glb => write(&scene.glb()),
            Export::Obj => scene.write_obj(&path).map_err(|e| e.to_string()),
            Export::Png => {
                let size = [2400, 3000];
                let mut v = self.scene_view(size[0] as f32 / size[1] as f32);
                v.show_floor &= self.shown.floor;
                self.renderer.picture(size, &v).and_then(|i| i.save(&path).map_err(|e| e.to_string()))
            }
        };
        match done {
            Ok(()) => self.say(format!("Exported {}", file_name(&path))),
            Err(e) => self.say(format!("Export failed: {e}")),
        }
    }

    // ---- editing ----

    fn step_history(&mut self, back: bool) {
        self.canvas.cancel();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(p) = from.pop() {
            to.push(std::mem::replace(&mut self.doc, p));
            self.settled = self.doc.clone();
            self.looks_dirty = true;
            self.check_selection();
        }
    }

    /// Clears a selection that points at something no longer there.
    fn check_selection(&mut self) {
        let ok = match self.sel {
            Sel::None => true,
            Sel::Piece(p) => self.doc.piece(p).is_some(),
            Sel::Edge(p, n) | Sel::Node(p, n) => self.doc.piece(p).is_some_and(|p| p.index_of(n).is_some()),
            Sel::Seam(s) => self.doc.seams.iter().any(|x| x.id == s),
        };
        if !ok {
            self.sel = Sel::None;
        }
    }

    pub fn delete_selected(&mut self) {
        match self.sel {
            Sel::Piece(p) => self.doc.remove_piece(p),
            Sel::Seam(s) => self.doc.seams.retain(|x| x.id != s),
            Sel::Node(p, n) => {
                if !self.doc.delete_node(p, n) {
                    self.say("A piece needs at least three points.");
                    return;
                }
                self.sel = Sel::Piece(p);
            }
            Sel::Edge(..) => {
                self.say("Select a point, seam or piece to delete.");
                return;
            }
            Sel::None => return,
        }
        self.check_selection();
    }

    fn auto_sew(&mut self) {
        let found = gsp_core::garment::auto_seams(&self.doc, &self.body);
        let n = found.len();
        for (a, b) in found {
            self.doc.sew(vec![a], vec![b]);
        }
        self.say(match n {
            0 => "No matching unsewn edges were found.".into(),
            1 => "Added 1 seam. Check it before you simulate.".to_string(),
            _ => format!("Added {n} seams. Check them before you simulate."),
        });
    }

    // ---- simulation ----

    pub fn set_running(&mut self, on: bool) {
        self.running = on && !self.garment.is_empty();
        self.sim.send(Command::Run(self.running));
    }

    /// Puts every piece back where it is arranged.
    pub fn rearrange(&mut self) {
        self.set_running(false);
        self.draped = false;
        self.rebuild();
    }

    fn load_solver(&mut self) {
        self.generation += 1;
        self.inspect.health.clear();
        self.stats = Stats { particles: self.garment.len(), ..Default::default() };
        self.sent = self.doc.sim;
        self.cloth_dirty = true;
        self.sim.send(Command::Load(Load {
            generation: self.generation,
            project: Box::new(self.doc.clone()),
            garment: self.garment.clone(),
            body: self.body.clone(),
            pos: self.pos.clone(),
        }));
    }

    fn rebuild(&mut self) {
        let (g, errors) = Garment::build(&self.doc, self.doc.sim.spacing.clamp(4.0, 60.0));
        self.problems = errors.iter().map(|e| e.to_string()).collect();
        self.pos = if self.draped { g.carry_over(&self.doc, &self.body, &self.garment, &self.pos) } else { g.arrange(&self.doc, &self.body) };
        self.garment = Arc::new(g);
        self.built = self.doc.clone();
        self.built_at = Instant::now();
        self.held = None;
        self.load_solver();
    }

    /// Whether the solver needs new geometry, as opposed to a new colour or a moved 2D layout.
    fn stale(&self) -> bool {
        let (a, b) = (&self.doc, &self.built);
        a.seams != b.seams
            || a.sim.spacing != b.sim.spacing
            || a.pieces.len() != b.pieces.len()
            || a.fabrics.len() != b.fabrics.len()
            || a.fabrics.iter().zip(&b.fabrics).any(|(x, y)| x.physics != y.physics)
            || a.pieces
                .iter()
                .zip(&b.pieces)
                .any(|(x, y)| x.id != y.id || x.nodes != y.nodes || x.placement != y.placement || x.fabric != y.fabric || x.grain_deg != y.grain_deg)
    }

    /// Reacts to whatever changed since the last frame.
    fn sync(&mut self, ctx: &egui::Context) {
        let down = ctx.input(|i| i.pointer.any_down());
        let typing = ctx.egui_wants_keyboard_input();
        if self.doc != self.settled {
            if self.doc.fabrics != self.settled.fabrics || self.doc.pieces.iter().map(|p| p.fabric).ne(self.settled.pieces.iter().map(|p| p.fabric)) {
                self.looks_dirty = true;
                self.cloth_dirty = true;
            }
            if !down && !typing {
                self.undo.push(std::mem::replace(&mut self.settled, self.doc.clone()));
                if self.undo.len() > 200 {
                    self.undo.remove(0);
                }
                self.redo.clear();
            }
        }
        // While a point is being dragged, follow at a few updates a second.
        if self.stale() {
            if !down || self.built_at.elapsed() > Duration::from_millis(180) {
                self.rebuild();
            } else {
                ctx.request_repaint_after(Duration::from_millis(60));
            }
        }
        if self.doc.sim != self.sent {
            self.sent = self.doc.sim;
            self.sim.send(Command::Settings(self.sent));
        }
        if let Some((a, b)) = self.body_job.as_ref().and_then(|j| j.try_recv().ok()) {
            self.body_job = None;
            self.body = Arc::new(b);
            self.body_of = a;
            self.body_dirty = true;
            self.rebuild();
        }
        if self.body_of != self.doc.avatar && self.body_job.is_none() && !down {
            let (tx, rx) = channel();
            let (a, ctx) = (self.doc.avatar, ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send((a, Body::build(&a)));
                ctx.request_repaint();
            });
            self.body_job = Some(rx);
        }
        if (self.running || self.inspect.mode == crate::inspect::Mode::Constraints)
            && let Ok(mut s) = self.sim.shared.lock()
            && s.generation == self.generation
            && s.pos.len() == self.pos.len()
        {
            if s.unstable {
                s.unstable = false;
                self.running = false;
                self.note = Some(("Simulation stopped: the cloth became unstable. Check the seams, or raise the substeps.".into(), Instant::now()));
            }
            if s.health != self.inspect.health {
                self.inspect.health.clone_from(&s.health);
                self.cloth_dirty = true;
            }
            if s.stats != self.stats {
                self.pos.clone_from(&s.pos);
                self.stats = s.stats;
                self.draped = true;
                self.cloth_dirty = true;
            }
        }
        if self.autosave_at.elapsed() > Duration::from_secs(45) {
            self.autosave_at = Instant::now();
            if self.dirty() && self.doc != self.autosaved && !self.recover {
                let ok =
                    std::fs::create_dir_all(crate::prefs::dir()).map_err(gsp_io::Error::from).and_then(|()| store::save(&autosave_path(), &self.snapshot()));
                match ok {
                    Ok(()) => self.autosaved = self.doc.clone(),
                    Err(e) => self.say(format!("Autosave failed: {e}")),
                }
            }
        }
        if self.dirty() {
            ctx.request_repaint_after(Duration::from_secs(46));
        }
        if self.prefs != self.saved_prefs {
            self.prefs.store();
            self.saved_prefs = self.prefs.clone();
        }
    }

    // ---- window ----

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.ask.is_some() || self.shirt.is_some() || self.import.is_some() || self.recover {
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        let cmd = Modifiers::COMMAND;
        if hit(cmd | Modifiers::SHIFT, Key::S) {
            self.save_as();
        } else if hit(cmd, Key::S) {
            self.save();
        } else if hit(cmd, Key::O) {
            self.request(Next::OpenDialog);
        } else if hit(cmd, Key::N) {
            self.request(Next::New);
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if hit(cmd | Modifiers::SHIFT, Key::Z) || hit(cmd, Key::Y) {
            self.step_history(false);
        } else if hit(cmd, Key::Z) {
            self.step_history(true);
        } else if hit(cmd, Key::D) {
            self.duplicate(false);
        }
        if self.home {
            return;
        }
        for (t, _, _, k) in TOOLS {
            if hit(Modifiers::NONE, k) {
                self.set_tool(t);
            }
        }
        if hit(Modifiers::NONE, Key::Space) {
            self.set_running(!self.running);
        }
        if hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace) {
            self.delete_selected();
        }
        if hit(Modifiers::NONE, Key::Escape) && !self.canvas.cancel() {
            self.set_tool(Tool::Select);
        }
    }

    fn set_tool(&mut self, t: Tool) {
        self.canvas.cancel();
        self.tool = t;
    }

    pub fn duplicate(&mut self, mirror: bool) {
        if let Some(n) = self.sel.piece().and_then(|p| self.doc.duplicate_piece(p)) {
            if mirror && let Some(p) = self.doc.piece_mut(n) {
                p.mirror();
            }
            self.sel = Sel::Piece(n);
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui.button("New project").clicked() {
                    self.request(Next::New);
                }
                if ui.button("Open…").clicked() {
                    self.request(Next::OpenDialog);
                }
                ui.menu_button("Open recent", |ui| {
                    if self.prefs.recent.is_empty() {
                        ui.weak("No recent projects");
                    }
                    for p in self.prefs.recent.clone() {
                        if ui.button(file_name(&p)).on_hover_text(p.display().to_string()).clicked() {
                            self.request(Next::Open(p));
                        }
                    }
                });
                ui.separator();
                if ui.button("Save").clicked() {
                    self.save();
                }
                if ui.button("Save as…").clicked() {
                    self.save_as();
                }
                ui.separator();
                ui.menu_button("Import pattern", |ui| {
                    if ui.button("DXF from CLO3D or another CAD…").on_hover_text("AAMA, ASTM or plain DXF").clicked() {
                        self.import_cad();
                    }
                    if ui.button("SVG…").clicked() {
                        self.import_svg();
                    }
                });
                ui.menu_button("Export", |ui| {
                    ui.weak("Pattern, true size");
                    for (n, k) in [("SVG…", Export::Svg), ("PDF…", Export::Pdf), ("DXF…", Export::Dxf)] {
                        if ui.button(n).clicked() {
                            self.export(k);
                        }
                    }
                    ui.separator();
                    ui.weak("Garment");
                    for (n, k) in [("OBJ…", Export::Obj), ("GLB…", Export::Glb), ("PNG image…", Export::Png)] {
                        if ui.button(n).clicked() {
                            self.export(k);
                        }
                    }
                    ui.checkbox(&mut self.export_body, "Include mannequin in meshes");
                });
                ui.separator();
                if ui.button("Quit").clicked() {
                    self.request(Next::Quit);
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("Undo")).clicked() {
                    self.step_history(true);
                }
                if ui.add_enabled(!self.redo.is_empty(), egui::Button::new("Redo")).clicked() {
                    self.step_history(false);
                }
                ui.separator();
                let piece = self.sel.piece().is_some();
                if ui.add_enabled(piece, egui::Button::new("Duplicate piece")).clicked() {
                    self.duplicate(false);
                }
                if ui.add_enabled(piece, egui::Button::new("Duplicate mirrored")).clicked() {
                    self.duplicate(true);
                }
                if ui.add_enabled(self.sel != Sel::None, egui::Button::new("Delete selection")).clicked() {
                    self.delete_selected();
                }
            });
            ui.menu_button("Garment", |ui| {
                if ui.button("T-shirt…").clicked() {
                    self.request(Next::Shirt);
                }
                ui.separator();
                if ui.button("Sew matching edges").clicked() {
                    self.auto_sew();
                }
                if ui.button("Remove all seams").clicked() {
                    self.doc.seams.clear();
                    self.check_selection();
                }
                if ui.button("Rearrange pieces").clicked() {
                    self.rearrange();
                }
            });
            ui.menu_button("View", |ui| {
                let p = &mut self.prefs;
                ui.checkbox(&mut p.show_3d, "3D garment window");
                ui.checkbox(&mut p.show_2d, "2D pattern window");
                ui.checkbox(&mut p.show_list, "Object list");
                ui.checkbox(&mut p.show_props, "Properties");
                ui.checkbox(&mut p.swap, "2D window on the left");
                ui.separator();
                if ui.checkbox(&mut p.dark, "Dark theme").changed() {
                    theme::apply(ui.ctx(), p.dark);
                    self.cloth_dirty = true;
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if icon_button(ui, Icon::New, "New project (Ctrl+N)", false, true).clicked() {
                self.request(Next::New);
            }
            if icon_button(ui, Icon::Open, "Open (Ctrl+O)", false, true).clicked() {
                self.request(Next::OpenDialog);
            }
            if icon_button(ui, Icon::Save, "Save (Ctrl+S)", false, true).clicked() {
                self.save();
            }
            ui.separator();
            if icon_button(ui, Icon::Undo, "Undo (Ctrl+Z)", false, !self.undo.is_empty()).clicked() {
                self.step_history(true);
            }
            if icon_button(ui, Icon::Redo, "Redo (Ctrl+Y)", false, !self.redo.is_empty()).clicked() {
                self.step_history(false);
            }
            ui.separator();
            for (i, (t, icon, name, _)) in TOOLS.into_iter().enumerate() {
                if i == 6 {
                    ui.separator();
                }
                if icon_button(ui, icon, name, self.tool == t, true).clicked() {
                    self.set_tool(t);
                }
            }
            ui.separator();
            if icon_button(ui, Icon::Fit, "Fit pattern to window", false, true).clicked() {
                self.canvas.fit = true;
            }
            ui.separator();
            let (icon, text) = if self.running { (Icon::Pause, "Pause") } else { (Icon::Play, "Simulate") };
            let b = egui::Button::new(RichText::new(format!("      {text}")).strong().color(egui::Color32::WHITE))
                .fill(palette(false).accent)
                .min_size(vec2(98.0, 30.0));
            let r = ui.add_enabled(!self.garment.is_empty(), b).on_hover_text("Space");
            theme::paint(ui.painter(), egui::Rect::from_center_size(r.rect.left_center() + vec2(16.0, 0.0), vec2(16.0, 16.0)), icon, egui::Color32::WHITE);
            if r.clicked() {
                self.set_running(!self.running);
            }
            if icon_button(ui, Icon::Reset, "Put pieces back where they started", false, self.draped).clicked() {
                self.rearrange();
            }
        });
    }

    fn status(&mut self, ui: &mut Ui) {
        let pal = palette(self.prefs.dark);
        ui.horizontal(|ui| {
            if self.note.as_ref().is_some_and(|n| n.1.elapsed() > Duration::from_secs(8)) {
                self.note = None;
            }
            let bad = self.problems.first().map(|p| (p.clone(), true));
            let note = self.note.as_ref().map(|n| (n.0.clone(), false));
            if let Some((text, warn)) = note.or(bad) {
                ui.colored_label(if warn { pal.warn } else { ui.visuals().text_color() }, text);
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            } else if !self.home {
                ui.weak(format!("{} pieces, {} seams", self.doc.pieces.len(), self.doc.seams.len()));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.body_job.is_some() {
                    ui.weak("Updating mannequin…");
                }
                if self.draped && self.stats.time > 0.0 {
                    let s = &self.stats;
                    ui.weak(format!("{} particles   {:.0} ms per frame   seams within {:.1} mm", s.particles, s.frame_ms, s.seam_gap)).on_hover_text(format!(
                        "Main fabric: 95 % stretched under {:.1}%, {:.1}% of it beyond its limit\nSolver error {:.1}% strain\nMean seam gap {:.2} mm\nDeepest contact {:.2} mm\nMean speed {:.0} mm/s",
                        s.stretch, s.over, s.error, s.seam_mean, s.depth, s.speed
                    ));
                }
            });
        });
    }

    fn start_screen(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.16).max(20.0));
            ui.label(RichText::new("Garment Studio Pro").size(30.0).strong());
            ui.add_space(4.0);
            ui.weak("Draft it flat, sew it, see it worn.");
            ui.add_space(26.0);
            let size = vec2(300.0, 38.0);
            let main = egui::Button::new(RichText::new("Start with a T-shirt").strong().color(egui::Color32::WHITE)).fill(palette(false).accent).min_size(size);
            if ui.add(main).clicked() {
                self.request(Next::Shirt);
            }
            if ui.add(egui::Button::new("Blank project").min_size(size)).clicked() {
                self.request(Next::New);
            }
            if ui.add(egui::Button::new("Open a project…").min_size(size)).clicked() {
                self.request(Next::OpenDialog);
            }
            if ui.add(egui::Button::new("Import a CLO3D or DXF pattern…").min_size(size)).clicked() {
                self.import_cad();
            }
            ui.add_space(22.0);
            if !self.prefs.recent.is_empty() {
                ui.label(RichText::new("Recent").strong());
                for p in self.prefs.recent.clone() {
                    let folder = p.parent().map(|d| d.display().to_string()).unwrap_or_default();
                    let there = p.exists();
                    let hover = if there { folder } else { format!("Missing: {}", p.display()) };
                    if ui.add_enabled(there, egui::Button::new(file_name(&p)).frame(false)).on_hover_text(&hover).on_disabled_hover_text(hover).clicked() {
                        self.request(Next::Open(p));
                    }
                }
            }
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(20);
        if self.recover {
            let r = egui::Modal::new(egui::Id::unique("recover")).frame(frame).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.heading("Recover unsaved work?");
                ui.label("Garment Studio Pro closed before your last changes were saved. A recovery copy is available.");
                ui.add_space(8.0);
                ui.horizontal(|ui| (ui.button("Recover").clicked(), ui.button("Discard it").clicked())).inner
            });
            if r.inner.0 {
                self.recover = false;
                match store::load(&autosave_path()) {
                    Ok(s) => {
                        self.replace(s, None);
                        self.clean = Project::default();
                        self.say("Recovered. Save the project to keep it.");
                    }
                    Err(e) => self.say(format!("The recovery copy could not be read: {e}")),
                }
            } else if r.inner.1 {
                self.recover = false;
                let _ = std::fs::remove_file(autosave_path());
            }
            return;
        }
        if let Some(next) = self.ask.clone() {
            let r = egui::Modal::new(egui::Id::unique("unsaved")).frame(frame).show(ctx, |ui| {
                ui.set_width(380.0);
                ui.heading("Save your changes?");
                ui.label(format!("“{}” has changes that are not saved.", self.doc.name));
                ui.add_space(8.0);
                ui.horizontal(|ui| (ui.button("Save").clicked(), ui.button("Don't save").clicked(), ui.button("Cancel").clicked())).inner
            });
            let (save, drop, cancel) = r.inner;
            if cancel || r.should_close() {
                self.ask = None;
            } else if drop {
                self.ask = None;
                self.proceed(next);
            } else if save {
                self.ask = None;
                if self.save() {
                    self.proceed(next);
                }
            }
            return;
        }
        if let Some(job) = self.import.take() {
            self.import = self.import_dialog(ctx, job);
            return;
        }
        if let Some(mut t) = self.shirt {
            let r = egui::Modal::new(egui::Id::unique("shirt")).frame(frame).show(ctx, |ui| {
                ui.set_width(340.0);
                ui.heading("New T-shirt");
                ui.weak("Finished measurements. The defaults are a regular men's M.");
                ui.add_space(6.0);
                egui::Grid::new("shirt-grid").num_columns(2).spacing([24.0, 8.0]).show(ui, |ui| {
                    let mut row = |name: &str, v: &mut f64, lo: f64, hi: f64| {
                        let l = ui.label(name);
                        ui.add(egui::DragValue::new(v).range(lo..=hi).speed(1.0).suffix(" mm").max_decimals(1)).labelled_by(l.id);
                        ui.end_row();
                    };
                    row("Chest width, side to side", &mut t.half_chest, 340.0, 900.0);
                    row("Length from the shoulder", &mut t.length, 400.0, 1100.0);
                    let widest = t.half_chest - 20.0;
                    row("Shoulder width", &mut t.shoulder, 300.0, widest);
                    let widest = t.shoulder - 100.0;
                    row("Neck width", &mut t.neck_width, 130.0, widest.min(300.0));
                    row("Neck depth", &mut t.neck_drop, 40.0, 220.0);
                    row("Armhole depth", &mut t.armhole, 150.0, 320.0);
                    row("Sleeve length", &mut t.sleeve, 130.0, 620.0);
                    row("Neckband height", &mut t.band, 10.0, 60.0);
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let b = egui::Button::new(RichText::new("Create").color(egui::Color32::WHITE)).fill(palette(false).accent);
                    (ui.add(b).clicked(), ui.button("Cancel").clicked())
                })
                .inner
            });
            self.shirt = Some(t);
            if r.inner.0 {
                self.shirt = None;
                self.make_shirt(&t);
            } else if r.inner.1 || r.should_close() {
                self.shirt = None;
            }
        }
    }
}

/// Project files of CLO3D and Marvelous Designer.
fn is_clo(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["zprj", "zpac", "pac"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting && self.dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.ask = Some(Next::Quit);
        }
        self.shortcuts(&ctx);
        egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
        if self.home {
            egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
            egui::CentralPanel::default_margins().show(ui, |ui| self.start_screen(ui));
        } else {
            egui::Panel::top("tools").show(ui, |ui| self.toolbar(ui));
            egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
            if self.prefs.show_list {
                egui::Panel::left("list").default_size(170.0).size_range(130.0..=320.0).show(ui, |ui| self.list_ui(ui));
            }
            if self.prefs.show_props {
                egui::Panel::right("props").default_size(292.0).size_range(250.0..=420.0).show(ui, |ui| self.props_ui(ui));
            }
            let (two, three) = (self.prefs.show_2d, self.prefs.show_3d);
            let swap = self.prefs.swap;
            if two && three {
                let half = ui.available_width() * 0.46;
                egui::Panel::left("split")
                    .frame(egui::Frame::NONE)
                    .default_size(half)
                    .min_size(220.0)
                    .max_size(ui.available_width() - 220.0)
                    .show(ui, |ui| if swap { self.canvas_ui(ui) } else { self.view3d_ui(ui) });
            }
            egui::CentralPanel::no_frame().show(ui, |ui| match (two, three) {
                (true, false) => self.canvas_ui(ui),
                (false, true) => self.view3d_ui(ui),
                (true, true) if swap => self.view3d_ui(ui),
                (true, true) => self.canvas_ui(ui),
                _ => {
                    ui.centered_and_justified(|ui| ui.weak("Both windows are hidden. Turn one on in the View menu."));
                }
            });
        }
        self.dialogs(&ctx);
        self.sync(&ctx);
        let title = format!("{}{} - Garment Studio Pro", if self.dirty() { "*" } else { "" }, self.doc.name);
        if ctx.input(|i| i.viewport().title.as_ref() != Some(&title)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        if self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self) {
        // A normal exit means the user already decided what to keep.
        if !self.recover {
            let _ = std::fs::remove_file(autosave_path());
        }
        self.prefs.store();
    }
}
