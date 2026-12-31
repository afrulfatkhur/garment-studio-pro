//! The 2D pattern window.

use crate::app::{App, Sel, Tool};
use crate::theme::{Palette, caption, palette};
use eframe::egui::{self, Align2, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Ui, vec2};
use glam::DVec2;
use gsp_core::pattern::{Notch, polygon_area};
use gsp_core::{EdgeRef, Piece, Project};

/// Pick radius in screen pixels.
const GRAB: f64 = 8.0;

#[derive(Clone, Copy, Debug)]
struct Hit {
    piece: u32,
    edge: u32,
    t: f64,
}

#[derive(Clone, Debug)]
enum Drag {
    None,
    Pan,
    Piece(u32, DVec2),
    Nodes(u32, Vec<(u32, DVec2)>),
    /// Piece, node, and whether it is the handle towards the next point.
    Handle(u32, u32, bool),
}

pub struct Canvas {
    center: DVec2,
    /// Pixels per millimetre.
    zoom: f64,
    pub fit: bool,
    pub snap: bool,
    pub show_cut: bool,
    pub show_seams: bool,
    drag: Drag,
    from: DVec2,
    pen: Vec<DVec2>,
    sew: (Vec<EdgeRef>, Vec<EdgeRef>),
    second_side: bool,
    free_start: Option<Hit>,
    line_piece: Option<u32>,
    measure: (Option<DVec2>, Option<DVec2>),
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            center: DVec2::ZERO,
            zoom: 0.4,
            fit: true,
            snap: false,
            show_cut: true,
            show_seams: true,
            drag: Drag::None,
            from: DVec2::ZERO,
            pen: vec![],
            sew: (vec![], vec![]),
            second_side: false,
            free_start: None,
            line_piece: None,
            measure: (None, None),
        }
    }
}

impl Canvas {
    /// Drops any half-finished tool action. Returns whether there was one.
    pub fn cancel(&mut self) -> bool {
        let busy = !self.pen.is_empty() || !self.sew.0.is_empty() || self.free_start.is_some() || self.measure.0.is_some();
        self.pen.clear();
        self.sew = (vec![], vec![]);
        self.second_side = false;
        self.free_start = None;
        self.line_piece = None;
        self.measure = (None, None);
        busy
    }

    pub fn hint(&self, tool: Tool) -> &'static str {
        match tool {
            Tool::Select => "Drag a piece, edge, point or handle. Double-click an edge to curve it.",
            Tool::Pen if self.pen.is_empty() => "Click to place the first corner.",
            Tool::Pen => "Click to add corners. Click the first corner or press Enter to close.",
            Tool::Point => "Click an edge to add a point.",
            Tool::Sew if self.sew.0.is_empty() => "Click the first edge near the end that should meet.",
            Tool::Sew => "Click the matching edge, near the end that meets the first one.",
            Tool::FreeSew if self.free_start.is_some() => "Click where this stretch ends, on the same edge.",
            Tool::FreeSew if self.sew.0.is_empty() => "Click where the first stretch starts.",
            Tool::FreeSew => "Click where the matching stretch starts.",
            Tool::ManySew if !self.second_side => "Click the edges of side one in order, then press Enter.",
            Tool::ManySew => "Click the edges of side two in order, then press Enter to sew.",
            Tool::Notch => "Click an edge to add a notch.",
            Tool::Line => "Click points inside a piece, then press Enter.",
            Tool::Measure => "Click two points.",
        }
    }
}

/// Points along part of an edge, in piece coordinates.
pub fn stretch(p: &Piece, r: &EdgeRef) -> Vec<DVec2> {
    let Some(c) = p.edge(r.edge) else { return vec![] };
    let n = if c.is_line() { 1 } else { 24 };
    c.params_at((0..=n).map(|i| r.a + (r.b - r.a) * i as f64 / n as f64)).into_iter().map(|t| c.at(t)).collect()
}

/// Distinct, stable colour per seam.
pub fn seam_color(id: u32, dark: bool) -> Color32 {
    let h = (id as f32 * 0.618_034).fract();
    egui::ecolor::Hsva::new(h, if dark { 0.60 } else { 0.85 }, if dark { 0.95 } else { 0.72 }, 1.0).into()
}

/// Splits a simple counter-clockwise polygon into triangles by clipping ears.
fn ears(poly: &[DVec2]) -> Vec<[u32; 3]> {
    let mut left: Vec<u32> = (0..poly.len() as u32).collect();
    let mut out = vec![];
    while left.len() > 2 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let [a, b, c] = [left[(i + n - 1) % n], left[i], left[(i + 1) % n]].map(|k| poly[k as usize]);
            (b - a).perp_dot(c - b) > 0.0
                && left.iter().all(|&k| {
                    let q = poly[k as usize];
                    q == a || q == b || q == c || !((b - a).perp_dot(q - a) >= 0.0 && (c - b).perp_dot(q - b) >= 0.0 && (a - c).perp_dot(q - c) >= 0.0)
                })
        });
        // A crossing outline has no ear left; what is already clipped is still worth showing.
        let Some(i) = ear else { break };
        out.push([left[(i + n - 1) % n], left[i], left[(i + 1) % n]]);
        left.remove(i);
    }
    out
}

fn nearest(doc: &Project, q: DVec2, reach: f64) -> Option<Hit> {
    doc.pieces
        .iter()
        .filter_map(|p| p.nearest_edge(q - p.pos).map(|e| (p.id, e)))
        .filter(|(_, e)| e.3 < reach)
        .min_by(|a, b| a.1.3.total_cmp(&b.1.3))
        .map(|(piece, e)| Hit { piece, edge: e.0, t: e.1 })
}

/// The whole edge, walked from the end nearest to where it was clicked.
fn oriented(h: Hit) -> EdgeRef {
    let r = EdgeRef::whole(h.piece, h.edge);
    if h.t > 0.5 { r.flipped() } else { r }
}

impl App {
    pub fn canvas_ui(&mut self, ui: &mut Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "2D pattern window"));
        let pal = palette(self.prefs.dark);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, pal.canvas);

        if self.canvas.fit && rect.width() > 50.0 {
            self.canvas.fit = false;
            let (lo, hi) = self.doc.pieces.iter().fold((DVec2::MAX, DVec2::MIN), |(lo, hi), p| {
                let b = p.bounds();
                (lo.min(b.0 + p.pos), hi.max(b.1 + p.pos))
            });
            let (lo, hi) = if self.doc.pieces.is_empty() { (DVec2::ZERO, DVec2::splat(800.0)) } else { (lo, hi) };
            self.canvas.center = (lo + hi) * 0.5;
            let size = (hi - lo).max(DVec2::splat(50.0));
            self.canvas.zoom = ((rect.width() as f64 - 60.0) / size.x).min((rect.height() as f64 - 90.0) / size.y).clamp(0.02, 20.0);
        }

        // Pan and zoom.
        if resp.dragged_by(PointerButton::Middle) || resp.dragged_by(PointerButton::Secondary) || matches!(self.canvas.drag, Drag::Pan) {
            let d = ui.input(|i| i.pointer.delta());
            self.canvas.center -= DVec2::new(d.x as f64, -d.y as f64) / self.canvas.zoom;
        }
        if let Some(at) = resp.hover_pos() {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y) as f64;
            let pinch = ui.input(|i| i.zoom_delta()) as f64;
            let k = (scroll * 0.0022).exp() * pinch;
            if k != 1.0 {
                let before = self.to_mm(rect, at);
                self.canvas.zoom = (self.canvas.zoom * k).clamp(0.02, 40.0);
                let after = self.to_mm(rect, at);
                self.canvas.center += before - after;
            }
        }

        self.grid(&painter, rect, &pal);
        let mouse = resp.hover_pos().map(|p| self.to_mm(rect, p));
        if let Some(q) = mouse {
            self.canvas_input(ui, &resp, q);
        }
        if resp.drag_stopped() {
            self.canvas.drag = Drag::None;
        }
        let hover = mouse.and_then(|q| nearest(&self.doc, q, GRAB / self.canvas.zoom));
        self.draw_pieces(&painter, rect, &pal, hover);
        self.draw_tool(&painter, rect, &pal, mouse);

        if self.doc.pieces.is_empty() && self.canvas.pen.is_empty() {
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "No pattern pieces yet.\nPick the Pen tool and click to draft one, or use Garment > T-shirt.",
                FontId::proportional(14.0),
                pal.muted,
            );
        }
        let hint = self.canvas.hint(self.tool);
        caption(ui, rect.left_bottom() + vec2(8.0, -8.0), Align2::LEFT_BOTTOM, hint);
        let scale = format!("{:.0}%", self.canvas.zoom * 25.4 / 96.0 * 100.0);
        caption(ui, rect.right_bottom() + vec2(-8.0, -8.0), Align2::RIGHT_BOTTOM, &scale);
        if resp.hovered() {
            let icon = match (&self.canvas.drag, self.tool) {
                (Drag::Pan, _) => egui::CursorIcon::Grabbing,
                (_, Tool::Select) => egui::CursorIcon::Default,
                _ => egui::CursorIcon::Crosshair,
            };
            ui.ctx().set_cursor_icon(icon);
        }
    }

    fn to_mm(&self, r: Rect, p: Pos2) -> DVec2 {
        let d = p - r.center();
        self.canvas.center + DVec2::new(d.x as f64, -d.y as f64) / self.canvas.zoom
    }
    fn to_px(&self, r: Rect, q: DVec2) -> Pos2 {
        let d = (q - self.canvas.center) * self.canvas.zoom;
        r.center() + vec2(d.x as f32, -d.y as f32)
    }
    fn snapped(&self, q: DVec2) -> DVec2 {
        if self.canvas.snap { (q / 5.0).round() * 5.0 } else { q }
    }

    fn canvas_input(&mut self, ui: &Ui, resp: &egui::Response, q: DVec2) {
        let reach = GRAB / self.canvas.zoom;
        if self.tool == Tool::Select {
            self.select_input(ui, resp, q, reach);
            return;
        }
        let enter = ui.input(|i| i.key_pressed(Key::Enter)) && !ui.ctx().egui_wants_keyboard_input();
        let click = resp.clicked();
        let hit = nearest(&self.doc, q, reach * 1.5);
        match self.tool {
            Tool::Pen => {
                let near_first = self.canvas.pen.first().is_some_and(|f| f.distance(q) < reach * 1.4);
                if enter || click && near_first && self.canvas.pen.len() > 2 {
                    self.close_pen();
                } else if click {
                    let mut at = self.snapped(q);
                    if let Some(l) = self.canvas.pen.last().filter(|_| ui.input(|i| i.modifiers.shift)) {
                        let d = at - *l;
                        at = if d.x.abs() > d.y.abs() { DVec2::new(at.x, l.y) } else { DVec2::new(l.x, at.y) };
                    }
                    self.canvas.pen.push(at);
                }
            }
            Tool::Point => {
                if let Some(h) = hit.filter(|_| click)
                    && let Some(n) = self.doc.split_edge(h.piece, h.edge, h.t)
                {
                    self.sel = Sel::Node(h.piece, n);
                }
            }
            Tool::Notch => {
                if let Some(h) = hit.filter(|_| click)
                    && let Some(p) = self.doc.piece_mut(h.piece)
                {
                    p.notches.push(Notch { edge: h.edge, t: h.t });
                    self.sel = Sel::Piece(h.piece);
                }
            }
            Tool::Sew => {
                if let Some(h) = hit.filter(|_| click) {
                    let r = oriented(h);
                    if self.canvas.sew.0.is_empty() {
                        self.canvas.sew.0.push(r);
                    } else {
                        self.canvas.sew.1.push(r);
                        self.finish_sewing();
                    }
                }
            }
            Tool::FreeSew => {
                if let Some(h) = hit.filter(|_| click) {
                    match self.canvas.free_start {
                        None => self.canvas.free_start = Some(h),
                        Some(s) if (s.piece, s.edge) != (h.piece, h.edge) => self.say("Finish the stretch on the edge where it started."),
                        Some(s) if (s.t - h.t).abs() < 0.01 => self.say("That stretch is too short to sew."),
                        Some(s) => {
                            self.canvas.free_start = None;
                            let r = EdgeRef { piece: s.piece, edge: s.edge, a: s.t, b: h.t };
                            if self.canvas.sew.0.is_empty() {
                                self.canvas.sew.0.push(r);
                            } else {
                                self.canvas.sew.1.push(r);
                                self.finish_sewing();
                            }
                        }
                    }
                }
            }
            Tool::ManySew => {
                if let Some(h) = hit.filter(|_| click) {
                    let side = if self.canvas.second_side { &mut self.canvas.sew.1 } else { &mut self.canvas.sew.0 };
                    // Clicking an edge again takes it back out.
                    match side.iter().position(|r| (r.piece, r.edge) == (h.piece, h.edge)) {
                        Some(i) => drop(side.remove(i)),
                        None => side.push(oriented(h)),
                    }
                }
                if enter && !self.canvas.second_side && !self.canvas.sew.0.is_empty() {
                    self.canvas.second_side = true;
                } else if enter && !self.canvas.sew.1.is_empty() {
                    self.finish_sewing();
                }
            }
            Tool::Line => {
                if click {
                    let over = self.canvas.line_piece.or_else(|| self.doc.pieces.iter().rev().find(|p| p.contains(q - p.pos)).map(|p| p.id));
                    match over {
                        Some(id) => {
                            self.canvas.line_piece = Some(id);
                            self.canvas.pen.push(self.snapped(q));
                        }
                        None => self.say("Start an internal line inside a piece."),
                    }
                }
                if enter && self.canvas.pen.len() > 1 {
                    let pts = std::mem::take(&mut self.canvas.pen);
                    if let Some(p) = self.canvas.line_piece.take().and_then(|id| self.doc.piece_mut(id)) {
                        let o = p.pos;
                        p.internal.push(pts.into_iter().map(|q| q - o).collect());
                    }
                }
            }
            Tool::Measure => {
                if click {
                    let at = self.node_near(q, reach).unwrap_or(q);
                    self.canvas.measure = match self.canvas.measure {
                        (Some(a), None) => (Some(a), Some(at)),
                        _ => (Some(at), None),
                    };
                }
            }
            Tool::Select => {}
        }
    }

    fn node_near(&self, q: DVec2, reach: f64) -> Option<DVec2> {
        let all = self.doc.pieces.iter().flat_map(|p| p.nodes.iter().map(|n| n.p + p.pos));
        all.filter(|n| n.distance(q) < reach).min_by(|a, b| a.distance(q).total_cmp(&b.distance(q)))
    }

    fn close_pen(&mut self) {
        let pts = std::mem::take(&mut self.canvas.pen);
        if pts.len() < 3 || polygon_area(&pts).abs() < 100.0 {
            self.say("A piece needs at least three corners.");
            return;
        }
        let lo = pts.iter().fold(DVec2::MAX, |a, b| a.min(*b));
        let id = self.doc.fresh_id();
        let local: Vec<_> = pts.iter().map(|p| *p - lo).collect();
        let mut p = Piece::polygon(id, format!("Piece {}", self.doc.pieces.len() + 1), &local);
        p.pos = lo;
        p.fabric = self.doc.fabrics.first().map_or(0, |f| f.id);
        if p.self_intersects() {
            self.say("That outline crosses itself, so it was not added.");
            return;
        }
        self.doc.pieces.push(p);
        self.sel = Sel::Piece(id);
        self.tool = Tool::Select;
    }

    fn finish_sewing(&mut self) {
        let (a, b) = std::mem::take(&mut self.canvas.sew);
        self.canvas.second_side = false;
        if a.iter().any(|x| b.iter().any(|y| (x.piece, x.edge) == (y.piece, y.edge) && x.is_whole() && y.is_whole())) {
            self.say("An edge cannot be sewn to itself.");
            return;
        }
        let id = self.doc.sew(a, b);
        self.sel = Sel::Seam(id);
        if let Some(i) = gsp_core::sewing::validate(&self.doc).iter().find(|i| i.seam == id) {
            let text = i.text.clone();
            self.say(text);
        }
    }

    fn select_input(&mut self, ui: &Ui, resp: &egui::Response, q: DVec2, reach: f64) {
        let press = ui.input(|i| i.pointer.press_origin()).filter(|_| resp.drag_started_by(PointerButton::Primary)).map(|p| self.to_mm(resp.rect, p));
        if let Some(at) = press.or(resp.clicked().then_some(q)) {
            self.pick(at, reach);
            if press.is_some() {
                self.canvas.from = at;
            } else {
                self.canvas.drag = Drag::None;
            }
        }
        if resp.double_clicked()
            && let Sel::Edge(p, e) = self.sel
            && let Some(p) = self.doc.piece_mut(p)
        {
            let straight = p.edge(e).is_some_and(|c| c.is_line());
            p.set_curved(e, straight);
        }
        if !resp.dragged_by(PointerButton::Primary) {
            return;
        }
        let mut d = q - self.canvas.from;
        if ui.input(|i| i.modifiers.shift) {
            d = if d.x.abs() > d.y.abs() { DVec2::new(d.x, 0.0) } else { DVec2::new(0.0, d.y) };
        }
        let snap = self.canvas.snap;
        let fix = |v: DVec2| if snap { (v / 5.0).round() * 5.0 } else { v };
        match self.canvas.drag.clone() {
            Drag::Piece(id, start) => {
                if let Some(p) = self.doc.piece_mut(id) {
                    p.pos = fix(start + d);
                }
            }
            Drag::Nodes(id, starts) => {
                if let Some(p) = self.doc.piece_mut(id) {
                    for (n, s) in starts {
                        if let Some(i) = p.index_of(n) {
                            p.nodes[i].p = fix(s + d);
                        }
                    }
                }
            }
            Drag::Handle(id, n, out) => {
                let free = ui.input(|i| i.modifiers.alt);
                if let Some(p) = self.doc.piece_mut(id)
                    && let Some(i) = p.index_of(n)
                {
                    let o = p.pos;
                    let node = &mut p.nodes[i];
                    let h = q - o - node.p;
                    // Keep smooth points smooth unless Alt is held.
                    let (this, other) = if out { (&mut node.out, &mut node.inn) } else { (&mut node.inn, &mut node.out) };
                    let smooth = other.length() > 1e-6 && this.normalize_or_zero().dot(other.normalize_or_zero()) < -0.999;
                    *this = h;
                    if smooth && !free {
                        *other = -h.normalize_or_zero() * other.length();
                    }
                }
            }
            Drag::Pan | Drag::None => {}
        }
    }

    /// Selects what is under the pointer and prepares to drag it.
    fn pick(&mut self, q: DVec2, reach: f64) {
        let near = |a: DVec2| a.distance(q) < reach;
        // Handles first, but only those that are visible.
        if let Some(id) = self.sel.piece()
            && let Some(p) = self.doc.piece(id)
        {
            for (i, n) in p.nodes.iter().enumerate() {
                for (h, out) in [(n.out, true), (n.inn, false)] {
                    if h.length() > 1e-6 && self.handle_shown(p, i, out) && near(p.pos + n.p + h) {
                        self.canvas.drag = Drag::Handle(id, n.id, out);
                        return;
                    }
                }
            }
        }
        for p in self.doc.pieces.iter().rev() {
            if let Some(n) = p.nodes.iter().find(|n| near(p.pos + n.p)) {
                self.sel = Sel::Node(p.id, n.id);
                self.canvas.drag = Drag::Nodes(p.id, vec![(n.id, n.p)]);
                return;
            }
        }
        if let Some(h) = nearest(&self.doc, q, reach * 0.8)
            && let Some(p) = self.doc.piece(h.piece)
            && let Some(i) = p.index_of(h.edge)
        {
            let j = (i + 1) % p.nodes.len();
            self.sel = Sel::Edge(h.piece, h.edge);
            self.canvas.drag = Drag::Nodes(h.piece, vec![(p.nodes[i].id, p.nodes[i].p), (p.nodes[j].id, p.nodes[j].p)]);
            return;
        }
        if let Some(p) = self.doc.pieces.iter().rev().find(|p| p.contains(q - p.pos)) {
            self.sel = Sel::Piece(p.id);
            self.canvas.drag = Drag::Piece(p.id, p.pos);
            return;
        }
        self.sel = Sel::None;
        self.canvas.drag = Drag::Pan;
    }

    fn handle_shown(&self, p: &Piece, i: usize, out: bool) -> bool {
        let n = p.nodes.len();
        let edge = if out { p.nodes[i].id } else { p.nodes[(i + n - 1) % n].id };
        match self.sel {
            Sel::Node(a, b) => a == p.id && (b == p.nodes[i].id || p.index_of(b).is_some_and(|k| (out && k == (i + 1) % n) || (!out && k == (i + n - 1) % n))),
            Sel::Edge(a, e) => a == p.id && e == edge,
            _ => false,
        }
    }

    fn grid(&self, painter: &egui::Painter, r: Rect, pal: &Palette) {
        let steps = [10.0, 50.0, 100.0, 500.0, 1000.0];
        let step = steps.into_iter().find(|s| s * self.canvas.zoom > 14.0).unwrap_or(5000.0);
        let (a, b) = (self.to_mm(r, r.left_bottom()), self.to_mm(r, r.right_top()));
        for major in [false, true] {
            let s = if major { step * 5.0 } else { step };
            let stroke = Stroke::new(1.0, if major { pal.grid_major } else { pal.grid });
            for i in (a.x / s).ceil() as i64..=(b.x / s) as i64 {
                painter.vline(self.to_px(r, DVec2::new(i as f64 * s, 0.0)).x, r.y_range(), stroke);
            }
            for i in (a.y / s).ceil() as i64..=(b.y / s).floor() as i64 {
                painter.hline(r.x_range(), self.to_px(r, DVec2::new(0.0, i as f64 * s)).y, stroke);
            }
        }
    }

    fn draw_pieces(&self, painter: &egui::Painter, r: Rect, pal: &Palette, hover: Option<Hit>) {
        for p in &self.doc.pieces {
            let at = |q: DVec2| self.to_px(r, q + p.pos);
            let poly = p.flatten(20);
            let picked = self.sel.piece() == Some(p.id);
            let col = self.doc.fabric(p.fabric).map_or([0.8; 3], |f| f.look.color);
            let tint = Color32::from_rgb((col[0] * 255.0) as u8, (col[1] * 255.0) as u8, (col[2] * 255.0) as u8);
            let fill = tint.lerp_to_gamma(pal.canvas, if picked { 0.45 } else { 0.62 });
            let mut m = egui::Mesh::default();
            for q in &poly {
                m.colored_vertex(at(*q), fill);
            }
            for t in ears(&poly) {
                m.add_triangle(t[0], t[1], t[2]);
            }
            painter.add(m);
            let line: Vec<Pos2> = poly.iter().map(|q| at(*q)).collect();
            let bad = p.self_intersects() || polygon_area(&poly) < 0.0;
            let (w, c) = if bad {
                (2.0, pal.warn)
            } else if picked {
                (1.8, pal.accent)
            } else {
                (1.3, pal.ink)
            };
            painter.add(Shape::closed_line(line, Stroke::new(w, c)));
            if self.canvas.show_cut && p.seam_allowance > 0.0 && !bad {
                let mut cut: Vec<Pos2> = p.cut_line().iter().map(|q| at(*q)).collect();
                cut.extend(cut.first().copied());
                painter.extend(Shape::dashed_line(&cut, Stroke::new(1.0, pal.muted), 6.0, 4.0));
            }
            for l in &p.internal {
                painter.extend(Shape::dashed_line(&l.iter().map(|q| at(*q)).collect::<Vec<_>>(), Stroke::new(1.0, pal.ink), 3.0, 3.0));
            }
            for n in &p.notches {
                if let Some(c) = p.edge(n.edge) {
                    let t = c.params_at([n.t])[0];
                    let d = (c.at((t + 0.002).min(1.0)) - c.at((t - 0.002).max(0.0))).normalize_or_zero();
                    let q = c.at(t);
                    painter.line_segment([at(q), at(q + DVec2::new(d.y, -d.x) * p.seam_allowance.max(6.0))], Stroke::new(2.0, pal.ink));
                }
            }
            self.draw_grain(painter, p, &at, pal);
            let size = (p.bounds().1 - p.bounds().0) * self.canvas.zoom;
            let name = painter.layout_no_wrap(p.name.clone(), FontId::proportional(13.0), pal.ink);
            // Beside the grainline if it fits, otherwise only when there is room above the piece.
            if size.y > 24.0 && (name.size().x + 12.0) * 2.0 < size.x as f32 {
                painter.galley(at(p.center()) + vec2(8.0, -8.0), name, pal.ink);
            } else if name.size().x < size.x as f32 {
                let top = at(DVec2::new(p.center().x, p.bounds().1.y));
                painter.galley(top - vec2(name.size().x / 2.0, 26.0), name, pal.ink);
            }
        }
        if self.canvas.show_seams {
            for s in &self.doc.seams {
                let picked = self.sel == Sel::Seam(s.id);
                let c = if picked { pal.accent } else { seam_color(s.id, self.prefs.dark) };
                self.draw_side(painter, r, &s.a, c, if picked { 5.0 } else { 3.0 });
                self.draw_side(painter, r, &s.b, c, if picked { 5.0 } else { 3.0 });
                if picked {
                    self.draw_links(painter, r, &s.a, &s.b, c);
                }
            }
        }
        if let Some(h) = hover
            && self.tool != Tool::Measure
            && let Some(p) = self.doc.piece(h.piece)
        {
            let pts = stretch(p, &EdgeRef::whole(h.piece, h.edge)).iter().map(|q| self.to_px(r, *q + p.pos)).collect();
            painter.add(Shape::line(pts, Stroke::new(3.0, pal.accent.gamma_multiply(0.6))));
        }
        let Some(p) = self.sel.piece().and_then(|id| self.doc.piece(id)) else { return };
        let at = |q: DVec2| self.to_px(r, q + p.pos);
        if let Sel::Edge(_, e) = self.sel
            && let Some(c) = p.edge(e)
        {
            painter.add(Shape::line(c.sample(24).iter().map(|q| at(*q)).collect(), Stroke::new(3.0, pal.accent)));
            tag(painter, at(c.point_at_length(0.5)), &format!("{:.1} mm", c.length()), pal);
        }
        for (i, n) in p.nodes.iter().enumerate() {
            for (h, out) in [(n.out, true), (n.inn, false)] {
                if h.length() > 1e-6 && self.handle_shown(p, i, out) {
                    painter.line_segment([at(n.p), at(n.p + h)], Stroke::new(1.0, pal.accent));
                    painter.circle(at(n.p + h), 4.0, pal.canvas, Stroke::new(1.5, pal.accent));
                }
            }
            let on = self.sel == Sel::Node(p.id, n.id);
            let b = Rect::from_center_size(at(n.p), vec2(8.0, 8.0));
            painter.rect(b, 1.0, if on { pal.accent } else { pal.canvas }, Stroke::new(1.5, pal.accent), egui::StrokeKind::Middle);
        }
    }

    fn draw_grain(&self, painter: &egui::Painter, p: &Piece, at: &impl Fn(DVec2) -> Pos2, pal: &Palette) {
        let d = DVec2::from_angle(p.grain_deg.to_radians());
        let (lo, hi) = p.bounds();
        let half = d * ((hi - lo) * d).length() * 0.18;
        let (a, b) = (at(p.center() - half), at(p.center() + half));
        if a.distance(b) < 24.0 {
            return;
        }
        let s = Stroke::new(1.0, pal.muted);
        painter.line_segment([a, b], s);
        let u = (b - a).normalized() * 7.0;
        for (tip, u) in [(b, u), (a, -u)] {
            painter.line_segment([tip, tip - u + u.rot90() * 0.5], s);
            painter.line_segment([tip, tip - u - u.rot90() * 0.5], s);
        }
    }

    fn draw_side(&self, painter: &egui::Painter, r: Rect, side: &[EdgeRef], c: Color32, width: f32) {
        for (i, e) in side.iter().enumerate() {
            let Some(p) = self.doc.piece(e.piece) else { continue };
            let pts: Vec<Pos2> = stretch(p, e).iter().map(|q| self.to_px(r, *q + p.pos)).collect();
            if let (0, [a, b, ..]) = (i, &pts[..]) {
                // A dot marks where matching starts, so direction is visible on both sides.
                painter.circle_filled(*a + (*b - *a).normalized() * 5.0, 3.0 + width * 0.4, c);
            }
            painter.add(Shape::line(pts, Stroke::new(width, c)));
        }
    }

    /// Thin threads between matching points of two sides.
    fn draw_links(&self, painter: &egui::Painter, r: Rect, a: &[EdgeRef], b: &[EdgeRef], c: Color32) {
        let at = |side: &[EdgeRef], f: f64| -> Option<Pos2> {
            let total = gsp_core::sewing::side_length(&self.doc, side);
            let mut left = f * total;
            for e in side {
                let len = gsp_core::sewing::ref_length(&self.doc, e);
                if left <= len + 1e-6 {
                    let p = self.doc.piece(e.piece)?;
                    let t = e.a + (e.b - e.a) * (left / len.max(1e-9)).min(1.0);
                    return Some(self.to_px(r, p.edge(e.edge)?.point_at_length(t) + p.pos));
                }
                left -= len;
            }
            None
        };
        for i in 0..=8 {
            let f = i as f64 / 8.0;
            if let (Some(x), Some(y)) = (at(a, f), at(b, f)) {
                painter.line_segment([x, y], Stroke::new(1.0, c.gamma_multiply(0.55)));
            }
        }
    }

    fn draw_tool(&self, painter: &egui::Painter, r: Rect, pal: &Palette, mouse: Option<DVec2>) {
        let px = |q: DVec2| self.to_px(r, q);
        if let Some(last) = self.canvas.pen.last() {
            let mut pts: Vec<Pos2> = self.canvas.pen.iter().map(|q| px(*q)).collect();
            if let Some(m) = mouse {
                let m = self.snapped(m);
                pts.push(px(m));
                tag(painter, px((m + *last) * 0.5), &format!("{:.1} mm", m.distance(*last)), pal);
            }
            painter.add(Shape::line(pts, Stroke::new(1.6, pal.accent)));
            for q in &self.canvas.pen {
                painter.circle(px(*q), 4.0, pal.canvas, Stroke::new(1.5, pal.accent));
            }
        }
        self.draw_side(painter, r, &self.canvas.sew.0, pal.accent, 5.0);
        self.draw_side(painter, r, &self.canvas.sew.1, pal.warn, 5.0);
        if let Some(h) = self.canvas.free_start
            && let Some(p) = self.doc.piece(h.piece)
            && let Some(c) = p.edge(h.edge)
        {
            painter.circle_filled(px(c.point_at_length(h.t) + p.pos), 5.0, pal.accent);
        }
        if let (Some(a), b) = self.canvas.measure
            && let Some(b) = b.or(mouse)
        {
            painter.line_segment([px(a), px(b)], Stroke::new(1.6, pal.accent));
            let d = (b - a).abs();
            tag(painter, px((a + b) * 0.5), &format!("{:.1} mm   ({:.1} x {:.1})", a.distance(b), d.x, d.y), pal);
        }
    }
}

fn tag(painter: &egui::Painter, at: Pos2, text: &str, pal: &Palette) {
    let g = painter.layout_no_wrap(text.into(), FontId::proportional(12.5), Color32::WHITE);
    let r = Rect::from_center_size(at + vec2(0.0, -16.0), g.size() + vec2(12.0, 6.0));
    painter.rect_filled(r, 4.0, pal.accent);
    painter.galley(r.min + vec2(6.0, 3.0), g, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ears_cover_a_concave_shape() {
        let l = [(0., 0.), (4., 0.), (4., 4.), (3., 4.), (3., 1.), (0., 1.)].map(|(x, y)| DVec2::new(x, y));
        let area: f64 = ears(&l).iter().map(|t| polygon_area(&t.map(|i| l[i as usize]))).sum();
        assert!((area - 7.0).abs() < 1e-9);
    }
}
