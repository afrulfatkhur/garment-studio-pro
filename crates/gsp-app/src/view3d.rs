//! The 3D garment window: camera, picking and preparing geometry for the renderer.

use crate::app::{App, Sel};
use crate::canvas::seam_color;
use crate::inspect::Mode;
use crate::render::{LineVertex, Vertex, View};
use crate::theme::{caption, palette};
use eframe::egui::{self, Align2, PointerButton, Rect, Sense, Ui, vec2};
use glam::{Mat4, Vec3};
use gsp_core::Garment;
use gsp_core::garment::{closed_seams, smooth_normals};
use gsp_sim::Command;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub target: Vec3,
    pub ortho: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { yaw: 0.45, pitch: 0.10, dist: 2.7, target: Vec3::new(0.0, 1.12, 0.0), ortho: false }
    }
}

const FOV: f32 = 0.55;

impl Camera {
    pub fn dir(&self) -> Vec3 {
        Vec3::new(self.yaw.sin() * self.pitch.cos(), self.pitch.sin(), self.yaw.cos() * self.pitch.cos())
    }
    pub fn eye(&self) -> Vec3 {
        self.target + self.dir() * self.dist
    }
    fn view(&self) -> Mat4 {
        // Looking straight down needs another "up".
        let up = if self.pitch.abs() > 1.55 { Vec3::new(-self.yaw.sin(), 0.0, -self.yaw.cos()) } else { Vec3::Y };
        Mat4::look_at_rh(self.eye(), self.target, up)
    }
    pub fn matrix(&self, aspect: f32) -> Mat4 {
        let p = if self.ortho {
            let h = self.dist * (FOV * 0.5).tan();
            Mat4::orthographic_rh(-h * aspect, h * aspect, -h, h, -10.0, 20.0)
        } else {
            Mat4::perspective_rh(FOV, aspect, 0.05, 30.0)
        };
        p * self.view()
    }
    /// Ray through normalised device coordinates as (origin, direction).
    pub fn ray(&self, aspect: f32, x: f32, y: f32) -> (Vec3, Vec3) {
        let inv = self.matrix(aspect).inverse();
        let (a, b) = (inv.project_point3(Vec3::new(x, y, 0.0)), inv.project_point3(Vec3::new(x, y, 1.0)));
        (a, (b - a).normalize())
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shown {
    pub body: bool,
    pub cloth: bool,
    pub floor: bool,
    pub grid: bool,
    pub wire: bool,
    pub points: bool,
    pub light: f32,
    pub ambient: f32,
    pub light_yaw: f32,
}

impl Default for Shown {
    fn default() -> Self {
        Shown { body: true, cloth: true, floor: true, grid: true, wire: false, points: false, light: 1.15, ambient: 0.62, light_yaw: -35.0 }
    }
}

/// Splits every triangle in four and rounds it towards its vertex normals (Phong tessellation).
/// The solver's mesh stays as it is; only the picture gets smoother.
pub fn cloth_vertices(g: &Garment, pos: &[Vec3], glow: impl Fn(u32) -> bool) -> (Vec<Vertex>, Vec<u32>, Vec<std::ops::Range<u32>>) {
    let normals = smooth_normals(g, pos);
    let pos = &closed_seams(g, pos);
    let (mut v, mut idx, mut ranges) = (Vec::with_capacity(pos.len() * 4), vec![], vec![]);
    for (mi, m) in g.meshes.iter().enumerate() {
        let (base, first, from) = (g.start[mi] as usize, v.len() as u32, idx.len() as u32);
        let glow = if glow(m.piece) { 1.0 } else { 0.0 };
        for (i, uv) in m.uv.iter().enumerate() {
            v.push(Vertex { pos: pos[base + i].to_array(), normal: normals[base + i].to_array(), uv: uv.as_vec2().to_array(), glow, ..Default::default() });
        }
        // Rim edges stay straight, or the two sides of a seam would bulge apart.
        let mut rim: HashSet<(u32, u32)> = HashSet::new();
        for (_, e) in &m.edges {
            rim.extend(e.windows(2).map(|w| (w[0].min(w[1]), w[0].max(w[1]))));
        }
        let mut mids: HashMap<(u32, u32), u32> = HashMap::with_capacity(m.tris.len() * 3 / 2);
        for t in &m.tris {
            let e: [u32; 3] = std::array::from_fn(|k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *mids.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let (pa, pb) = (pos[base + a as usize], pos[base + b as usize]);
                    let (na, nb) = (normals[base + a as usize], normals[base + b as usize]);
                    let mid = (pa + pb) * 0.5;
                    let round = if rim.contains(&(a.min(b), a.max(b))) { 0.0 } else { 0.75 };
                    let bulge = (na * (pa - mid).dot(na) + nb * (pb - mid).dot(nb)) * 0.5;
                    let uv = ((m.uv[a as usize] + m.uv[b as usize]) * 0.5).as_vec2();
                    v.push(Vertex {
                        pos: (mid + bulge * round).to_array(),
                        normal: (na + nb).normalize_or(na).to_array(),
                        uv: uv.to_array(),
                        glow,
                        ..Default::default()
                    });
                    v.len() as u32 - 1
                })
            });
            let [a, b, c] = t.map(|i| i + first);
            idx.extend([a, e[0], e[2], e[0], b, e[1], e[2], e[1], c, e[0], e[1], e[2]]);
        }
        ranges.push(from..idx.len() as u32);
    }
    (v, idx, ranges)
}

impl App {
    pub fn light_dir(&self) -> Vec3 {
        let y = self.shown.light_yaw.to_radians() + self.camera.yaw;
        Vec3::new(y.sin() * 0.75, 0.85, y.cos() * 0.75).normalize()
    }

    pub fn scene_view(&self, aspect: f32) -> View {
        View {
            view_proj: self.camera.matrix(aspect),
            eye: if self.camera.ortho { self.camera.dir() } else { self.camera.eye() },
            perspective: !self.camera.ortho,
            light_dir: self.light_dir(),
            light: self.shown.light,
            ambient: self.shown.ambient,
            background: palette(self.prefs.dark).sky,
            show_body: self.shown.body,
            show_cloth: self.shown.cloth && self.inspect.mode != Mode::Wireframe,
            show_floor: self.shown.floor && self.camera.pitch > 0.0,
        }
    }

    /// Pushes changed geometry to the GPU.
    pub fn upload_scene(&mut self) {
        if self.body_dirty {
            self.body_dirty = false;
            let v: Vec<_> =
                self.body.verts.iter().zip(&self.body.normals).map(|(p, n)| Vertex { pos: p.to_array(), normal: n.to_array(), ..Default::default() }).collect();
            self.renderer.set_body(&v, self.body.tris.as_flattened());
        }
        if self.looks_dirty {
            self.looks_dirty = false;
            self.renderer.set_fabrics(&self.doc.fabrics, &self.assets);
        }
        if !self.cloth_dirty {
            return;
        }
        self.cloth_dirty = false;
        let g = self.garment.clone();
        if self.pos.len() != g.len() {
            return;
        }
        let picked = self.sel.piece();
        let (v, i, ranges) = if self.inspect.mode.measures() { self.measured_vertices(&g) } else { cloth_vertices(&g, &self.pos, |p| Some(p) == picked) };
        let fabric = |p: u32| self.doc.piece(p).map_or(0, |p| p.fabric);
        let draws = g.meshes.iter().zip(ranges).map(|(m, r)| (fabric(m.piece), r)).collect();
        self.renderer.set_cloth(&v, &i, draws);
        self.renderer.set_lines(&self.scene_lines(&g));
    }

    fn scene_lines(&self, g: &Garment) -> Vec<LineVertex> {
        let mut out = vec![];
        let mut line = |a: Vec3, b: Vec3, color: [f32; 4]| out.extend([a, b].map(|p| LineVertex { pos: p.to_array(), color }));
        let dark = self.prefs.dark;
        if self.shown.grid {
            let ink = if dark { 0.75 } else { 0.25 };
            for i in -10..=10 {
                let x = i as f32 * 0.1;
                let c = [ink, ink, ink, if i % 5 == 0 { 0.22 } else { 0.09 }];
                line(Vec3::new(x, 0.0, -1.0), Vec3::new(x, 0.0, 1.0), c);
                line(Vec3::new(-1.0, 0.0, x), Vec3::new(1.0, 0.0, x), c);
            }
            let o = Vec3::new(-1.0, 0.001, 1.0);
            for (d, c) in [(Vec3::X, [0.85, 0.25, 0.2, 1.0]), (Vec3::Y, [0.25, 0.65, 0.25, 1.0]), (Vec3::Z, [0.2, 0.4, 0.9, 1.0])] {
                line(o, o + d * 0.15, c);
            }
        }
        if !self.shown.cloth {
            return out;
        }
        let ink = if dark { [1.0, 1.0, 1.0, 0.35] } else { [0.05, 0.08, 0.12, 0.40] };
        for (i, m) in g.meshes.iter().enumerate() {
            let p = &self.pos[g.range(i)];
            if self.shown.wire || self.inspect.mode == Mode::Wireframe {
                for t in &m.tris {
                    for k in 0..3 {
                        let (a, b) = (t[k], t[(k + 1) % 3]);
                        if a < b {
                            line(p[a as usize], p[b as usize], ink);
                        }
                    }
                }
            }
            if self.shown.points {
                for q in p {
                    let s = 0.0014;
                    line(*q - Vec3::X * s, *q + Vec3::X * s, [0.15, 0.4, 0.95, 1.0]);
                    line(*q - Vec3::Y * s, *q + Vec3::Y * s, [0.15, 0.4, 0.95, 1.0]);
                }
            }
        }
        // Threads show how arranged pieces will be joined; once sewn there is nothing left to see.
        if !self.draped {
            for (k, s) in g.stitches.iter().enumerate().filter(|(k, _)| k % 2 == 0) {
                let c = seam_color(k as u32 / 400 + 3, dark).to_normalized_gamma_f32();
                line(self.pos[s.v as usize], self.pos[s.a as usize].lerp(self.pos[s.b as usize], s.w), [c[0], c[1], c[2], 0.55]);
            }
        }
        if self.draped && self.inspect.mode == Mode::Constraints {
            self.seam_lines(g, &mut out);
        }
        out
    }

    /// Nearest cloth triangle under a ray: (distance, piece, closest particle, mesh and triangle).
    fn pick3d(&self, o: Vec3, d: Vec3) -> Option<(f32, u32, u32, [usize; 2])> {
        if self.pos.len() != self.garment.len() || !self.shown.cloth {
            return None;
        }
        let mut best: Option<(f32, u32, u32, [usize; 2])> = None;
        for (i, m) in self.garment.meshes.iter().enumerate() {
            let base = self.garment.start[i];
            for (k, t) in m.tris.iter().enumerate() {
                let at_tri = [i, k];
                let v = t.map(|k| self.pos[(k + base) as usize]);
                let (e1, e2) = (v[1] - v[0], v[2] - v[0]);
                let h = d.cross(e2);
                let det = e1.dot(h);
                if det.abs() < 1e-12 {
                    continue;
                }
                let s = o - v[0];
                let u = s.dot(h) / det;
                let q = s.cross(e1);
                let w = d.dot(q) / det;
                let dist = e2.dot(q) / det;
                if u >= 0.0 && w >= 0.0 && u + w <= 1.0 && dist > 0.0 && best.is_none_or(|b| dist < b.0) {
                    let at = o + d * dist;
                    let k = (0..3).min_by(|a, b| v[*a].distance_squared(at).total_cmp(&v[*b].distance_squared(at))).unwrap_or(0);
                    best = Some((dist, m.piece, base + t[k], at_tri));
                }
            }
        }
        best
    }

    pub fn view3d_ui(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "3D garment window"));
        let aspect = rect.width() / rect.height().max(1.0);
        let ndc = |p: egui::Pos2| ((p.x - rect.center().x) / rect.width() * 2.0, -(p.y - rect.center().y) / rect.height() * 2.0);
        let (delta, shift) = ui.input(|i| (i.pointer.delta(), i.modifiers.shift));

        if resp.drag_started_by(PointerButton::Primary)
            && self.running
            && !shift
            && let Some((x, y)) = ui.input(|i| i.pointer.press_origin()).map(ndc)
        {
            let (o, d) = self.camera.ray(aspect, x, y);
            self.held = self.pick3d(o, d).map(|(_, _, v, _)| (v, self.pos[v as usize]));
        }
        if let Some((v, start)) = self.held {
            if resp.dragged()
                && let Some((x, y)) = resp.interact_pointer_pos().map(ndc)
            {
                let (o, d) = self.camera.ray(aspect, x, y);
                let n = self.camera.dir();
                self.sim.send(Command::Grab(Some((v, o + d * ((start - o).dot(n) / d.dot(n))))));
            } else {
                self.held = None;
                self.sim.send(Command::Grab(None));
            }
        } else if resp.dragged_by(PointerButton::Middle) || (shift && resp.dragged()) {
            let r = Vec3::Y.cross(self.camera.dir()).normalize_or(Vec3::X);
            let u = self.camera.dir().cross(r);
            let k = self.camera.dist * (FOV * 0.5).tan() * 2.0 / rect.height();
            self.camera.target += (-r * delta.x + u * delta.y) * k;
        } else if resp.dragged() {
            self.camera.yaw -= delta.x * 0.008;
            self.camera.pitch = (self.camera.pitch + delta.y * 0.008).clamp(-1.5, 1.5);
        }
        if resp.hovered() {
            let k = ui.input(|i| (-i.smooth_scroll_delta().y * 0.0016).exp() / i.zoom_delta());
            self.camera.dist = (self.camera.dist * k).clamp(0.25, 9.0);
        }
        if resp.clicked()
            && let Some((x, y)) = resp.interact_pointer_pos().map(ndc)
        {
            let (o, d) = self.camera.ray(aspect, x, y);
            self.sel = self.pick3d(o, d).map_or(Sel::None, |(_, p, ..)| Sel::Piece(p));
            self.cloth_dirty = true;
        }

        self.upload_scene();
        let ppp = ui.ctx().pixels_per_point();
        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let id = self.renderer.frame(size, &self.scene_view(aspect));
        ui.painter().image(id, rect, Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);

        let hint = if self.running { "Drag cloth to pull it. Drag beside it to orbit." } else { "Drag to orbit, Shift-drag to pan, scroll to zoom." };
        // The colour key needs the room.
        if !self.inspect.mode.measures() {
            caption(ui, rect.left_bottom() + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, hint);
        }
        self.view_buttons(ui, rect);
        self.inspect_bar(ui, rect);
        if self.inspect.mode.measures()
            && self.held.is_none()
            && let Some((x, y)) = resp.hover_pos().map(ndc)
        {
            let (o, d) = self.camera.ray(aspect, x, y);
            if let Some(text) = self.pick3d(o, d).and_then(|(.., [m, t])| self.reading(m, t)) {
                resp.on_hover_text_at_pointer(text);
            }
        }
    }

    fn view_buttons(&mut self, ui: &mut Ui, rect: Rect) {
        use std::f32::consts::{FRAC_PI_2, PI};
        let area = Rect::from_min_size(rect.left_top() + vec2(10.0, 10.0), vec2(rect.width() - 20.0, 26.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::left_to_right(egui::Align::Center)));
        ui.spacing_mut().item_spacing.x = 4.0;
        for (name, yaw, pitch) in [("Front", 0.0, 0.0), ("Back", PI, 0.0), ("Left", FRAC_PI_2, 0.0), ("Right", -FRAC_PI_2, 0.0), ("Top", 0.0, FRAC_PI_2)] {
            if ui.button(name).clicked() {
                (self.camera.yaw, self.camera.pitch) = (yaw, pitch);
            }
        }
        let label = if self.camera.ortho { "Orthographic" } else { "Perspective" };
        if ui.button(label).on_hover_text("Switch projection").clicked() {
            self.camera.ortho = !self.camera.ortho;
        }
    }
}
