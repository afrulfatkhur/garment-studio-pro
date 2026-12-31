//! Ways of looking at the cloth that show what the solver is doing: strain maps, limits, seams.

use crate::app::App;
use crate::render::{LineVertex, Vertex};
use crate::theme::palette;
use eframe::egui::{self, Align2, Color32, DragValue, FontId, Grid, Rect, RichText, Ui, pos2, vec2};
use glam::Vec3;
use gsp_core::Garment;
use gsp_sim::Health;
use gsp_sim::strain::{PieceStrain, Strain, by_piece, field};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Material,
    Wireframe,
    Strain,
    Constraints,
}

impl Mode {
    pub const ALL: [(Mode, &str, &str); 4] = [
        (Mode::Material, "Material", "The fabric as it looks"),
        (Mode::Wireframe, "Wireframe", "Only the simulation mesh"),
        (Mode::Strain, "Strain", "How far the cloth is stretched or sheared"),
        (Mode::Constraints, "Constraints", "Where cloth is beyond its limit, seams are open, or the solver is off"),
    ];
    /// Whether the strain table and colours are needed.
    pub fn measures(self) -> bool {
        matches!(self, Mode::Strain | Mode::Constraints)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    Warp,
    Weft,
    Shear,
    /// Warp or weft, whichever is larger, as a share of the fabric's limit.
    Limit,
}

impl Measure {
    const ALL: [(Measure, &str, &str); 4] = [
        (Measure::Warp, "Warp", "Along the grain"),
        (Measure::Weft, "Weft", "Across the grain"),
        (Measure::Shear, "Shear", "Change of the angle between warp and weft"),
        (Measure::Limit, "Maximum", "The larger of warp and weft, as a share of the fabric's own limit"),
    ];
    fn unit(self) -> &'static str {
        if self == Measure::Shear { "°" } else { "%" }
    }
    fn value(self, s: &Strain, limit: f32) -> f32 {
        match self {
            Measure::Warp => s.warp * 100.0,
            Measure::Weft => s.weft * 100.0,
            Measure::Shear => s.shear.abs().to_degrees(),
            Measure::Limit => s.warp.max(s.weft).max(0.0) / limit.max(1e-4) * 100.0,
        }
    }
    fn signed(self) -> bool {
        matches!(self, Measure::Warp | Measure::Weft)
    }
}

pub struct Inspect {
    pub mode: Mode,
    pub measure: Measure,
    /// Ends of the colour scales: percent, degrees, share of the limit.
    percent: f32,
    degrees: f32,
    pub health: Vec<Health>,
    rows: Vec<PieceStrain>,
    counted: Option<Instant>,
}

impl Default for Inspect {
    fn default() -> Self {
        Inspect { mode: Mode::Material, measure: Measure::Warp, percent: 5.0, degrees: 15.0, health: vec![], rows: vec![], counted: None }
    }
}

type Rgb = [f32; 3];

/// Mixes along evenly spaced stops.
fn ramp(stops: &[Rgb], t: f32) -> Rgb {
    let x = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (x as usize).min(stops.len() - 2);
    std::array::from_fn(|k| stops[i][k] + (stops[i + 1][k] - stops[i][k]) * (x - i as f32))
}

/// Blue for pushed together, pale for at rest, red for stretched. Safe for the common kinds of colour blindness.
const DIVERGING: [Rgb; 5] = [[0.13, 0.29, 0.62], [0.47, 0.66, 0.86], [0.93, 0.93, 0.91], [0.95, 0.58, 0.38], [0.70, 0.09, 0.13]];
const RISING: [Rgb; 5] = [[0.93, 0.93, 0.91], [0.99, 0.83, 0.47], [0.96, 0.55, 0.24], [0.82, 0.20, 0.16], [0.45, 0.02, 0.12]];
/// Beyond the end of the scale.
const BEYOND: Rgb = [0.45, 0.10, 0.70];

const FINE: Rgb = [0.80, 0.81, 0.82];
const OVER: Rgb = [0.86, 0.15, 0.12];
const SET: Rgb = [0.56, 0.22, 0.78];
const OFF: Rgb = [0.20, 0.47, 0.86];
/// Solver error worth pointing out, as strain.
const ERROR: f32 = 0.03;
const PERMANENT: f32 = 0.002;

impl Inspect {
    fn end(&self) -> f32 {
        match self.measure {
            Measure::Shear => self.degrees,
            Measure::Limit => 100.0,
            _ => self.percent,
        }
    }

    fn color(&self, v: f32) -> Rgb {
        let t = v / self.end();
        if t > 1.0 {
            BEYOND
        } else if self.measure.signed() {
            ramp(&DIVERGING, t * 0.5 + 0.5)
        } else {
            ramp(&RISING, t)
        }
    }
}

/// What is wrong with a triangle, worst first.
fn fault(s: &Strain, limit: f32, h: Option<&Health>) -> Option<Rgb> {
    if s.warp.max(s.weft) > limit {
        Some(OVER)
    } else if h.is_some_and(|h| h.set > PERMANENT) {
        Some(SET)
    } else if h.is_some_and(|h| h.error > ERROR) {
        Some(OFF)
    } else {
        None
    }
}

fn gap_color(mm: f32) -> [f32; 4] {
    if mm < 1.0 {
        [0.10, 0.60, 0.33, 1.0]
    } else if mm < 3.0 {
        [0.93, 0.55, 0.10, 1.0]
    } else {
        [0.86, 0.10, 0.10, 1.0]
    }
}

fn paint(c: Rgb) -> Color32 {
    let [r, g, b] = c.map(|x| (x * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

impl App {
    fn limit_of(&self, piece: u32) -> f32 {
        let f = self.doc.piece(piece).and_then(|p| self.doc.fabric(p.fabric)).or(self.doc.fabrics.first());
        f.map_or(0.05, |f| f.physics.max_stretch * 0.01)
    }

    /// The cloth with one flat colour per simulation triangle, so that nothing is smoothed over.
    pub fn measured_vertices(&self, g: &Garment) -> (Vec<Vertex>, Vec<u32>, Vec<std::ops::Range<u32>>) {
        let normals = gsp_core::garment::smooth_normals(g, &self.pos);
        let strains = field(&self.doc, g, &self.pos);
        let (mut v, mut ranges, mut k) = (vec![], vec![], 0);
        for (i, m) in g.meshes.iter().enumerate() {
            let (base, from, limit) = (g.start[i], v.len() as u32, self.limit_of(m.piece));
            for (t, s) in m.tris.iter().zip(&strains[i]) {
                let c = match self.inspect.mode {
                    Mode::Constraints => fault(s, limit, self.inspect.health.get(k)).unwrap_or(FINE),
                    _ => self.inspect.color(self.inspect.measure.value(s, limit)),
                };
                k += 1;
                for q in t {
                    let at = (q + base) as usize;
                    v.push(Vertex { pos: self.pos[at].to_array(), normal: normals[at].to_array(), tint: [c[0], c[1], c[2], 1.0], ..Default::default() });
                }
            }
            ranges.push(from..v.len() as u32);
        }
        let idx = (0..v.len() as u32).collect();
        (v, idx, ranges)
    }

    /// Threads across every seam gap, coloured by width, with a cross where one is open.
    pub fn seam_lines(&self, g: &Garment, out: &mut Vec<LineVertex>) {
        for s in &g.stitches {
            let (a, b) = (self.pos[s.v as usize], self.pos[s.a as usize].lerp(self.pos[s.b as usize], s.w));
            let mm = a.distance(b) * 1000.0;
            let color = gap_color(mm);
            let mut line = |a: Vec3, b: Vec3| out.extend([a, b].map(|p| LineVertex { pos: p.to_array(), color }));
            line(a, b);
            // A closed seam still shows as a small tick, so that it is clear it was checked.
            let r = if mm < 1.0 { 0.0025 } else { 0.006 };
            for d in [Vec3::X, Vec3::Y, Vec3::Z] {
                line(a - d * r, a + d * r);
            }
        }
    }

    /// Refreshes the strain table a few times a second; it costs more than a frame of drawing.
    fn count(&mut self) {
        let i = &mut self.inspect;
        let old = i.rows.len() != self.garment.meshes.len();
        if old || i.counted.is_none_or(|t| t.elapsed() > Duration::from_millis(300)) {
            i.counted = Some(Instant::now());
            i.rows = if self.pos.len() == self.garment.len() { by_piece(&self.doc, &self.garment, &self.pos) } else { vec![] };
        }
    }

    pub fn inspect_props(&mut self, ui: &mut Ui) {
        self.count();
        let pal = palette(self.prefs.dark);
        let rows = &self.inspect.rows;
        if !self.draped || rows.is_empty() {
            ui.weak("Simulate the garment first. Nothing is stretched yet.");
            return;
        }
        ui.weak("95 % of each piece is stretched less than this.");
        Grid::new("strain-table").num_columns(5).spacing([10.0, 4.0]).striped(true).show(ui, |ui| {
            for (h, tip) in [
                ("Piece", ""),
                ("Warp", "Along the grain"),
                ("Weft", "Across the grain"),
                ("Limit", "Largest strain this fabric springs back from"),
                ("Over", "Share of the piece beyond the limit"),
            ] {
                let r = ui.label(RichText::new(h).strong());
                if !tip.is_empty() {
                    r.on_hover_text(tip);
                }
            }
            ui.end_row();
            for r in rows {
                ui.label(&r.name).on_hover_text(&r.fabric);
                ui.label(format!("{:.1}%", r.warp.p95 * 100.0));
                ui.label(format!("{:.1}%", r.weft.p95 * 100.0));
                ui.label(format!("{:.0}%", r.limit * 100.0));
                let over = format!("{:.1}%", r.over * 100.0);
                if r.over > 0.05 {
                    ui.colored_label(pal.warn, over)
                } else {
                    ui.label(over)
                };
                ui.end_row();
            }
        });
        let s = &self.stats;
        ui.add_space(4.0);
        ui.label(format!("Seams: widest gap {:.2} mm, mean {:.2} mm", s.seam_gap, s.seam_mean));
        if s.time > 0.0 {
            ui.label(format!("Solver error: {:.1}% strain (95th percentile)", s.error))
                .on_hover_text("Strain that the tension in the cloth does not explain. It is not a property of the fabric; more substeps make it smaller.");
            ui.label(format!("Permanent stretch: at most {:.1}%", s.set));
        }
    }

    /// Mode buttons above the picture and the colour key inside it.
    pub fn inspect_bar(&mut self, ui: &mut Ui, rect: Rect) {
        let area = Rect::from_min_size(rect.left_top() + vec2(10.0, 40.0), vec2(rect.width() - 20.0, 26.0));
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::left_to_right(egui::Align::Center)));
        bar.spacing_mut().item_spacing.x = 4.0;
        let was = (self.inspect.mode, self.inspect.measure, self.inspect.percent, self.inspect.degrees);
        // Buttons float over the picture, so they need a face of their own.
        let pick = |ui: &mut Ui, on: bool, name: &str, tip: &str| ui.add(egui::Button::new(name).selected(on)).on_hover_text(tip).clicked();
        for (m, name, tip) in Mode::ALL {
            if pick(&mut bar, self.inspect.mode == m, name, tip) {
                self.inspect.mode = m;
            }
        }
        if self.inspect.mode == Mode::Strain {
            let area = area.translate(vec2(0.0, 30.0));
            let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::left_to_right(egui::Align::Center)));
            bar.spacing_mut().item_spacing.x = 4.0;
            for (m, name, tip) in Measure::ALL {
                if pick(&mut bar, self.inspect.measure == m, name, tip) {
                    self.inspect.measure = m;
                }
            }
            let scale = match self.inspect.measure {
                Measure::Limit => None,
                Measure::Shear => Some(DragValue::new(&mut self.inspect.degrees).range(1.0..=60.0).prefix("Scale to ").suffix("°").speed(0.2)),
                _ => Some(DragValue::new(&mut self.inspect.percent).range(0.2..=100.0).prefix("Scale to ").suffix("%").speed(0.05)),
            };
            if let Some(s) = scale {
                bar.add(s).on_hover_text("Strain at the end of the colour scale");
            }
        }
        let i = &self.inspect;
        if (i.mode, i.measure, i.percent, i.degrees) != was {
            self.cloth_dirty = true;
            self.sim.send(gsp_sim::Command::Inspect(i.mode == Mode::Constraints));
        }
        match self.inspect.mode {
            Mode::Strain => self.scale_key(ui, rect),
            Mode::Constraints => self.fault_key(ui, rect),
            _ => {}
        }
    }

    fn scale_key(&self, ui: &Ui, rect: Rect) {
        let (i, v) = (&self.inspect, ui.visuals());
        let plate = Rect::from_min_size(rect.right_bottom() - vec2(276.0, 82.0), vec2(266.0, 72.0));
        let p = ui.painter();
        p.rect_filled(plate, 5.0, v.panel_fill.gamma_multiply(0.92));
        let title = match i.measure {
            Measure::Warp => "Warp strain (along the grain)",
            Measure::Weft => "Weft strain (across the grain)",
            Measure::Shear => "Shear angle",
            Measure::Limit => "Largest strain, share of the limit",
        };
        let (font, ink) = (FontId::proportional(12.0), v.text_color());
        p.text(plate.left_top() + vec2(10.0, 7.0), Align2::LEFT_TOP, title, font.clone(), ink);
        let bar = Rect::from_min_size(plate.left_top() + vec2(10.0, 27.0), vec2(200.0, 13.0));
        const N: usize = 100;
        let (lo, hi) = (if i.measure.signed() { -i.end() } else { 0.0 }, i.end());
        for k in 0..N {
            let x = bar.left() + bar.width() * k as f32 / N as f32;
            let c = i.color(lo + (hi - lo) * (k as f32 + 0.5) / N as f32);
            p.rect_filled(Rect::from_min_size(pos2(x, bar.top()), vec2(bar.width() / N as f32 + 0.6, bar.height())), 0.0, paint(c));
        }
        let beyond = Rect::from_min_size(bar.right_top() + vec2(14.0, 0.0), vec2(28.0, 13.0));
        p.rect_filled(beyond, 0.0, paint(BEYOND));
        for (t, a) in [(0.0, Align2::LEFT_TOP), (0.5, Align2::CENTER_TOP), (1.0, Align2::RIGHT_TOP)] {
            let x: f32 = lo + (hi - lo) * t;
            let text = format!("{}{}", (x * 10.0).round() / 10.0 + 0.0, i.measure.unit());
            p.text(pos2(bar.left() + bar.width() * t, bar.bottom() + 4.0), a, text, font.clone(), ink);
        }
        p.text(pos2(beyond.center().x, bar.bottom() + 4.0), Align2::CENTER_TOP, "more", font, ink);
    }

    fn fault_key(&self, ui: &Ui, rect: Rect) {
        let rgb = |c: [f32; 4]| [c[0], c[1], c[2]];
        let mut rows = vec![
            (FINE, "Within the limit"),
            (OVER, "Beyond the fabric's limit"),
            (SET, "Permanently stretched"),
            (OFF, "Solver error above 3 % strain"),
            (rgb(gap_color(0.0)), "Seam closed, under 1 mm"),
            (rgb(gap_color(2.0)), "Seam 1 to 3 mm open"),
            (rgb(gap_color(9.0)), "Seam over 3 mm open"),
        ];
        if self.inspect.health.is_empty() {
            // Without a running solver there is nothing to compare the strain with.
            rows.retain(|r| r.0 != SET && r.0 != OFF);
        }
        let h = rows.len() as f32 * 18.0 + 12.0;
        let plate = Rect::from_min_size(rect.right_bottom() - vec2(222.0, h + 10.0), vec2(212.0, h));
        let (p, v) = (ui.painter(), ui.visuals());
        p.rect_filled(plate, 5.0, v.panel_fill.gamma_multiply(0.92));
        for (k, (c, text)) in rows.into_iter().enumerate() {
            let at = plate.left_top() + vec2(10.0, 6.0 + k as f32 * 18.0);
            p.rect_filled(Rect::from_min_size(at + vec2(0.0, 3.0), vec2(12.0, 12.0)), 2.0, paint(c));
            p.text(at + vec2(19.0, 1.0), Align2::LEFT_TOP, text, FontId::proportional(12.0), v.text_color());
        }
    }

    /// Exact numbers for the triangle under the pointer.
    pub fn reading(&self, mesh: usize, tri: usize) -> Option<String> {
        let (g, m) = (&self.garment, self.garment.meshes.get(mesh)?);
        let piece = self.doc.piece(m.piece)?;
        let grain = glam::Vec2::from_angle(piece.grain_deg.to_radians() as f32);
        let t = m.tris.get(tri)?;
        let rest = gsp_sim::strain::Rest::new(t.map(|k| (m.uv[k as usize] * 0.001).as_vec2()), grain);
        let s = rest.strain(t.map(|k| self.pos[(k + g.start[mesh]) as usize]));
        let mut out = format!(
            "{}\nWarp {:+.2}%   Weft {:+.2}%   Shear {:.1}°\nLimit {:.0}%",
            piece.name,
            s.warp * 100.0,
            s.weft * 100.0,
            s.shear.abs().to_degrees(),
            self.limit_of(m.piece) * 100.0
        );
        let before: usize = g.meshes[..mesh].iter().map(|m| m.tris.len()).sum();
        if let Some(h) = self.inspect.health.get(before + tri) {
            out += &format!("\nPermanent {:.2}%   Solver error {:.2}%", h.set * 100.0, h.error * 100.0);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_follow_the_scale() {
        let mut i = Inspect { mode: Mode::Strain, ..Default::default() };
        assert_eq!(i.color(0.0), DIVERGING[2]);
        assert_eq!(i.color(-5.0), DIVERGING[0]);
        assert_eq!(i.color(-50.0), DIVERGING[0]);
        assert_eq!(i.color(5.0), DIVERGING[4]);
        assert_eq!(i.color(5.1), BEYOND);
        i.measure = Measure::Limit;
        assert_eq!((i.color(0.0), i.color(101.0)), (RISING[0], BEYOND));
        let s = Strain { warp: 0.01, weft: 0.03, shear: -0.1 };
        assert!((Measure::Limit.value(&s, 0.06) - 50.0).abs() < 1e-3 && Measure::Shear.value(&s, 0.06) > 5.0);
    }

    #[test]
    fn the_worst_fault_wins() {
        let s = |warp| Strain { warp, ..Default::default() };
        let h = Health { error: 0.05, set: 0.01 };
        assert_eq!(fault(&s(0.04), 0.03, Some(&h)), Some(OVER));
        assert_eq!(fault(&s(0.02), 0.03, Some(&h)), Some(SET));
        assert_eq!(fault(&s(0.02), 0.03, Some(&Health { set: 0.0, ..h })), Some(OFF));
        assert_eq!(fault(&s(0.02), 0.03, None), None);
    }
}
