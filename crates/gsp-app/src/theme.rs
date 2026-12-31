//! Colours, spacing and the icon set. Icons are drawn here, so none are borrowed.

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Response, Stroke, Ui, Vec2, vec2};

#[derive(Clone, Copy)]
pub struct Palette {
    pub canvas: Color32,
    pub grid: Color32,
    pub grid_major: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub warn: Color32,
    pub sky: [f32; 4],
}

pub fn palette(dark: bool) -> Palette {
    let c = Color32::from_rgb;
    if dark {
        Palette {
            canvas: c(30, 33, 39),
            grid: c(38, 42, 49),
            grid_major: c(50, 55, 64),
            ink: c(226, 230, 236),
            muted: c(140, 148, 160),
            accent: c(96, 150, 255),
            warn: c(245, 158, 66),
            sky: [0.150, 0.163, 0.185, 1.0],
        }
    } else {
        Palette {
            canvas: c(250, 250, 248),
            grid: c(238, 239, 238),
            grid_major: c(222, 224, 225),
            ink: c(28, 36, 48),
            muted: c(110, 120, 134),
            accent: c(37, 99, 235),
            warn: c(194, 92, 10),
            sky: [0.885, 0.895, 0.910, 1.0],
        }
    }
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let p = palette(dark);
    let c = Color32::from_rgb;
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(9.0, 4.0);
        s.spacing.interact_size.y = 24.0;
        s.spacing.slider_width = 120.0;
        s.spacing.window_margin = egui::Margin::same(16);
        let v = &mut s.visuals;
        v.panel_fill = if dark { c(24, 27, 32) } else { c(244, 245, 247) };
        v.window_fill = if dark { c(32, 36, 42) } else { c(255, 255, 255) };
        v.extreme_bg_color = if dark { c(17, 19, 23) } else { c(255, 255, 255) };
        v.selection.bg_fill = p.accent;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        v.hyperlink_color = p.accent;
        let r = CornerRadius::same(5);
        let w = &mut v.widgets;
        for x in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            x.corner_radius = r;
            x.fg_stroke.color = p.ink;
        }
        w.noninteractive.bg_stroke.color = if dark { c(48, 53, 61) } else { c(221, 224, 229) };
        w.inactive.weak_bg_fill = if dark { c(42, 47, 55) } else { c(230, 233, 238) };
        w.inactive.bg_fill = w.inactive.weak_bg_fill;
        w.hovered.weak_bg_fill = if dark { c(54, 60, 70) } else { c(218, 223, 231) };
    });
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    New,
    Open,
    Save,
    Undo,
    Redo,
    Select,
    Pen,
    Point,
    Sew,
    FreeSew,
    ManySew,
    Notch,
    Line,
    Measure,
    Play,
    Pause,
    Reset,
    Fit,
}

/// Strokes on a 24 by 24 grid.
fn strokes(i: Icon) -> &'static [&'static [(f32, f32)]] {
    match i {
        Icon::New => &[&[(6., 3.), (14., 3.), (18., 7.), (18., 21.), (6., 21.), (6., 3.)], &[(12., 10.), (12., 16.)], &[(9., 13.), (15., 13.)]],
        Icon::Open => &[&[(3., 19.), (3., 6.), (9., 6.), (11., 8.), (19., 8.), (19., 11.)], &[(3., 19.), (6., 11.), (22., 11.), (19., 19.), (3., 19.)]],
        Icon::Save => &[
            &[(4., 4.), (17., 4.), (20., 7.), (20., 20.), (4., 20.), (4., 4.)],
            &[(8., 4.), (8., 9.), (15., 9.), (15., 4.)],
            &[(8., 20.), (8., 14.), (16., 14.), (16., 20.)],
        ],
        Icon::Undo => &[&[(9., 5.), (4., 10.), (9., 15.)], &[(4., 10.), (15., 10.), (19., 12.), (20., 16.), (18., 19.), (13., 20.)]],
        Icon::Redo => &[&[(15., 5.), (20., 10.), (15., 15.)], &[(20., 10.), (9., 10.), (5., 12.), (4., 16.), (6., 19.), (11., 20.)]],
        Icon::Select => &[&[(5., 3.), (19., 12.), (12., 13.5), (9., 20.), (5., 3.)]],
        Icon::Pen => &[
            &[(4., 18.), (7., 5.), (18., 7.), (20., 19.)],
            &[(2.5, 16.5), (5.5, 16.5), (5.5, 19.5), (2.5, 19.5), (2.5, 16.5)],
            &[(18.5, 17.5), (21.5, 17.5), (21.5, 20.5), (18.5, 20.5), (18.5, 17.5)],
        ],
        Icon::Point => &[
            &[(2., 18.), (8., 12.)],
            &[(14., 12.), (22., 17.)],
            &[(8., 9.), (14., 9.), (14., 15.), (8., 15.), (8., 9.)],
            &[(19., 3.), (19., 9.)],
            &[(16., 6.), (22., 6.)],
        ],
        Icon::Sew => &[&[(6., 3.), (6., 21.)], &[(18., 3.), (18., 21.)], &[(6., 6.), (18., 6.)], &[(6., 12.), (18., 12.)], &[(6., 18.), (18., 18.)]],
        Icon::FreeSew => {
            &[&[(5., 3.), (7., 9.), (5., 15.), (7., 21.)], &[(19., 3.), (17., 9.), (19., 15.), (17., 21.)], &[(7., 9.), (17., 9.)], &[(5., 15.), (19., 15.)]]
        }
        Icon::ManySew => &[
            &[(6., 3.), (6., 10.)],
            &[(6., 14.), (6., 21.)],
            &[(18., 3.), (18., 21.)],
            &[(6., 5.), (18., 7.)],
            &[(6., 10.), (18., 12.)],
            &[(6., 14.), (18., 12.)],
            &[(6., 19.), (18., 17.)],
        ],
        Icon::Notch => &[&[(2., 16.), (9., 16.), (12., 7.), (15., 16.), (22., 16.)]],
        Icon::Line => &[&[(4., 20.), (8., 16.)], &[(10., 14.), (14., 10.)], &[(16., 8.), (20., 4.)]],
        Icon::Measure => {
            &[&[(3., 15.), (15., 3.), (21., 9.), (9., 21.), (3., 15.)], &[(7., 11.), (9., 13.)], &[(10., 8.), (13., 11.)], &[(13., 5.), (15., 7.)]]
        }
        Icon::Play => &[&[(7., 4.), (19., 12.), (7., 20.), (7., 4.)]],
        Icon::Pause => &[&[(8., 5.), (8., 19.)], &[(16., 5.), (16., 19.)]],
        Icon::Reset => &[&[(5., 5.), (5., 10.), (10., 10.)], &[(5., 10.), (9., 5.5), (14., 5.), (18.5, 8.), (19.5, 13.), (17., 17.5), (12., 19.5), (7., 17.5)]],
        Icon::Fit => {
            &[&[(4., 9.), (4., 4.), (9., 4.)], &[(15., 4.), (20., 4.), (20., 9.)], &[(20., 15.), (20., 20.), (15., 20.)], &[(9., 20.), (4., 20.), (4., 15.)]]
        }
    }
}

pub fn paint(p: &egui::Painter, r: Rect, i: Icon, color: Color32) {
    let at = |(x, y): (f32, f32)| Pos2::new(r.left() + x / 24.0 * r.width(), r.top() + y / 24.0 * r.height());
    for s in strokes(i) {
        p.add(egui::Shape::line(s.iter().copied().map(at).collect(), Stroke::new(1.6, color)));
    }
}

/// Icon button with a tooltip; `name` is also what assistive technology reads.
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, on: bool, enabled: bool) -> Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(30.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name));
    let v = ui.visuals();
    let (fill, ink) = match (on, resp.hovered() && enabled) {
        (true, _) => (v.selection.bg_fill, Color32::WHITE),
        (_, true) => (v.widgets.hovered.weak_bg_fill, v.text_color()),
        _ => (Color32::TRANSPARENT, v.text_color().gamma_multiply(if enabled { 1.0 } else { 0.3 })),
    };
    ui.painter().rect_filled(r, 6.0, fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(r, 6.0, Stroke::new(1.5, v.selection.bg_fill), egui::StrokeKind::Inside);
    }
    paint(ui.painter(), r.shrink(6.5), icon, ink);
    resp.on_hover_text(name)
}

/// Small caption on a backing plate, readable over any picture.
pub fn caption(ui: &Ui, at: Pos2, align: egui::Align2, text: &str) {
    let v = ui.visuals();
    let g = ui.painter().layout_no_wrap(text.into(), egui::FontId::proportional(12.5), v.text_color());
    let r = align.anchor_size(at, g.size() + vec2(14.0, 6.0));
    ui.painter().rect_filled(r, 5.0, v.panel_fill.gamma_multiply(0.86));
    ui.painter().galley(r.min + vec2(7.0, 3.0), g, v.text_color());
}
