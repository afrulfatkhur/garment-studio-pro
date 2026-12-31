//! Object list and property panels.

use crate::app::{App, Sel};
use crate::canvas::seam_color;
use crate::theme::palette;
use eframe::egui::{self, CollapsingHeader, DragValue, Grid, RichText, Slider, Ui};
use gsp_core::fabric::{PRESETS, Weave};
use gsp_core::garment::Anchor;
use gsp_core::sewing::{side_length, validate};
use gsp_core::{Avatar, Fabric, Sex};

fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let l = ui.label(name);
    let r = add(ui).labelled_by(l.id);
    ui.end_row();
    r
}

fn grid(ui: &mut Ui, id: &str, add: impl FnOnce(&mut Ui)) {
    Grid::new(id).num_columns(2).spacing([12.0, 6.0]).min_col_width(92.0).show(ui, add);
}

fn mm(v: &mut f64) -> DragValue<'_> {
    DragValue::new(v).suffix(" mm").speed(0.5).max_decimals(2)
}

/// For numbers that span several powers of ten: dragging changes them by a share of their size.
fn wide<'a>(v: &'a mut f32, lo: f32, hi: f32, unit: &str) -> DragValue<'a> {
    let speed = (*v * 0.01).max(0.01);
    DragValue::new(v).range(lo..=hi).suffix(unit).speed(speed).max_decimals(1)
}

fn section(ui: &mut Ui, name: &str, open: bool, add: impl FnOnce(&mut Ui)) {
    CollapsingHeader::new(RichText::new(name).strong()).default_open(open).show(ui, add);
    ui.add_space(2.0);
}

impl App {
    pub fn list_ui(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(6.0);
            ui.label(RichText::new("Pieces").strong());
            if self.doc.pieces.is_empty() {
                ui.weak("None yet");
            }
            for p in &self.doc.pieces {
                if ui.selectable_label(self.sel.piece() == Some(p.id), &p.name).clicked() {
                    self.sel = Sel::Piece(p.id);
                    self.cloth_dirty = true;
                }
            }
            ui.add_space(10.0);
            ui.label(RichText::new("Seams").strong());
            if self.doc.seams.is_empty() {
                ui.weak("None yet");
            }
            let issues = validate(&self.doc);
            let pal = palette(self.prefs.dark);
            for s in &self.doc.seams {
                let names = |side: &[gsp_core::EdgeRef]| {
                    let mut n: Vec<&str> = side.iter().filter_map(|r| self.doc.piece(r.piece)).map(|p| p.name.as_str()).collect();
                    n.dedup();
                    n.join(" + ")
                };
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(8.0, 14.0), egui::Sense::hover());
                    ui.painter().rect_filled(r.shrink2(egui::vec2(1.0, 0.0)), 2.0, seam_color(s.id, self.prefs.dark));
                    let issue = issues.iter().find(|i| i.seam == s.id);
                    let mut text = RichText::new(format!("{} / {}", names(&s.a), names(&s.b)));
                    if issue.is_some() && self.sel != Sel::Seam(s.id) {
                        text = text.color(pal.warn);
                    }
                    let mut r = ui.add(egui::Button::selectable(self.sel == Sel::Seam(s.id), text).truncate());
                    if let Some(i) = issue {
                        r = r.on_hover_text(&i.text);
                    }
                    if r.clicked() {
                        self.sel = Sel::Seam(s.id);
                    }
                });
            }
        });
    }

    pub fn props_ui(&mut self, ui: &mut Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(6.0);
            match self.sel {
                Sel::None => {
                    ui.weak("Select a piece, edge, point or seam to edit it.");
                }
                Sel::Seam(id) => self.seam_props(ui, id),
                _ => self.piece_props(ui),
            }
            ui.add_space(6.0);
            if self.inspect.mode.measures() {
                section(ui, "Strain and seams", true, |ui| self.inspect_props(ui));
            }
            self.fabric_props(ui);
            section(ui, "Simulation", true, |ui| self.sim_props(ui));
            section(ui, "Mannequin", false, |ui| self.avatar_props(ui));
            section(ui, "3D view", false, |ui| self.view_props(ui));
            section(ui, "2D view", false, |ui| {
                ui.checkbox(&mut self.canvas.snap, "Snap to 5 mm");
                ui.checkbox(&mut self.canvas.show_cut, "Show seam allowance");
                ui.checkbox(&mut self.canvas.show_seams, "Show seams");
            });
        });
    }

    fn piece_props(&mut self, ui: &mut Ui) {
        let sel = self.sel;
        let Some(id) = sel.piece() else { return };
        let Some(p) = self.doc.piece_mut(id) else { return };
        let mut delete = false;
        if let Sel::Node(_, n) = sel
            && let Some(i) = p.index_of(n)
        {
            section(ui, "Point", true, |ui| {
                grid(ui, "node", |ui| {
                    row(ui, "X", |ui| ui.add(mm(&mut p.nodes[i].p.x)));
                    row(ui, "Y", |ui| ui.add(mm(&mut p.nodes[i].p.y)));
                });
                delete = ui.button("Delete point").clicked();
            });
        }
        if let Sel::Edge(_, e) = sel
            && let Some(c) = p.edge(e)
        {
            section(ui, "Edge", true, |ui| {
                grid(ui, "edge", |ui| {
                    let mut len = c.length();
                    if row(ui, "Length", |ui| ui.add(mm(&mut len).range(1.0..=5000.0))).changed() {
                        p.set_edge_length(e, len);
                    }
                    let mut by = 0.0;
                    if row(ui, "Move outwards", |ui| ui.add(mm(&mut by))).changed() {
                        p.offset_edge(e, by);
                    }
                });
                let mut curved = !c.is_line();
                if ui.checkbox(&mut curved, "Curved").changed() {
                    p.set_curved(e, curved);
                }
            });
        }
        let mut copy = None;
        section(ui, "Piece", true, |ui| {
            grid(ui, "piece", |ui| {
                row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(130.0)));
                let (lo, hi) = p.bounds();
                let size = hi - lo;
                let (mut w, mut h) = (size.x, size.y);
                if row(ui, "Width", |ui| ui.add(mm(&mut w).range(5.0..=5000.0))).changed() {
                    p.scale(glam::DVec2::new(w / size.x, 1.0));
                }
                if row(ui, "Height", |ui| ui.add(mm(&mut h).range(5.0..=5000.0))).changed() {
                    p.scale(glam::DVec2::new(1.0, h / size.y));
                }
                row(ui, "Outline", |ui| ui.label(format!("{:.1} mm", p.perimeter())));
                row(ui, "Area", |ui| ui.label(format!("{:.0} cm²", p.area() / 100.0)));
                row(ui, "Allowance", |ui| ui.add(mm(&mut p.seam_allowance).range(0.0..=60.0)));
                row(ui, "Grainline", |ui| ui.add(DragValue::new(&mut p.grain_deg).suffix("°").speed(1.0).max_decimals(1)));
                let mut turn = 0.0;
                if row(ui, "Rotate by", |ui| ui.add(DragValue::new(&mut turn).suffix("°").speed(1.0))).changed() {
                    p.rotate(turn);
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("Mirror").clicked() {
                    p.mirror();
                }
                if ui.button("Turn 90°").clicked() {
                    p.rotate(90.0);
                }
                if ui.button("Duplicate").clicked() {
                    copy = Some(false);
                }
                if ui.button("Duplicate mirrored").clicked() {
                    copy = Some(true);
                }
                if !p.notches.is_empty() && ui.button("Clear notches").clicked() {
                    p.notches.clear();
                }
                if !p.internal.is_empty() && ui.button("Clear internal lines").clicked() {
                    p.internal.clear();
                }
            });
        });
        let mut again = false;
        section(ui, "Placement on the body", false, |ui| {
            let q = &mut p.placement;
            let before = *q;
            grid(ui, "place", |ui| {
                row(ui, "Around", |ui| {
                    egui::ComboBox::from_id_salt("anchor")
                        .selected_text(anchor_name(q.anchor))
                        .show_ui(ui, |ui| {
                            for a in Anchor::ALL {
                                ui.selectable_value(&mut q.anchor, a, anchor_name(a));
                            }
                        })
                        .response
                });
                row(ui, "Angle", |ui| ui.add(DragValue::new(&mut q.around).suffix("°").speed(1.0).range(-360.0..=360.0)));
                row(ui, "Along", |ui| ui.add(DragValue::new(&mut q.along).suffix(" mm")));
                row(ui, "Distance", |ui| ui.add(DragValue::new(&mut q.distance).suffix(" mm").range(0.0..=1000.0)));
                row(ui, "Wrap radius", |ui| ui.add(DragValue::new(&mut q.wrap).suffix(" mm").range(0.0..=2000.0)));
            });
            ui.weak("A radius of 0 keeps the piece flat.");
            again = *q != before && self.draped;
        });
        if again {
            self.rearrange();
        }
        if delete {
            self.delete_selected();
        }
        if let Some(m) = copy {
            self.duplicate(m);
        }
    }

    fn seam_props(&mut self, ui: &mut Ui, id: u32) {
        let Some(s) = self.doc.seams.iter().find(|s| s.id == id) else { return };
        let (a, b) = (side_length(&self.doc, &s.a), side_length(&self.doc, &s.b));
        let issue = validate(&self.doc).into_iter().find(|i| i.seam == id);
        let warn = palette(self.prefs.dark).warn;
        section(ui, "Seam", true, |ui| {
            grid(ui, "seam", |ui| {
                row(ui, "Side one", |ui| ui.label(format!("{a:.1} mm")));
                row(ui, "Side two", |ui| ui.label(format!("{b:.1} mm")));
                row(ui, "Difference", |ui| ui.label(format!("{:+.1} mm", b - a)));
            });
            if let Some(i) = issue {
                ui.colored_label(warn, i.text);
            }
            ui.horizontal(|ui| {
                if ui.button("Reverse direction").clicked()
                    && let Some(s) = self.doc.seams.iter_mut().find(|s| s.id == id)
                {
                    s.reverse();
                }
                if ui.button("Delete seam").clicked() {
                    self.delete_selected();
                }
            });
        });
    }

    fn fabric_props(&mut self, ui: &mut Ui) {
        if self.doc.fabrics.is_empty() {
            return;
        }
        let piece = self.sel.piece();
        let mut id = piece.and_then(|p| self.doc.piece(p)).map_or(self.shown_fabric(), |p| p.fabric);
        let (mut load_texture, mut load_normal) = (false, false);
        section(ui, "Fabric", true, |ui| {
            let was = id;
            let name = self.doc.fabric(id).map_or(String::new(), |f| f.name.clone());
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("fabric").width(150.0).selected_text(name).show_ui(ui, |ui| {
                    for f in &self.doc.fabrics {
                        ui.selectable_value(&mut id, f.id, &f.name);
                    }
                });
                if ui.button("Use on all").on_hover_text("Give every piece this fabric").clicked() {
                    self.doc.pieces.iter_mut().for_each(|p| p.fabric = id);
                }
            });
            if id != was {
                match piece.and_then(|p| self.doc.piece_mut(p)) {
                    Some(p) => p.fabric = id,
                    None => self.fabric_shown = id,
                }
            }
            let Some(f) = self.doc.fabrics.iter_mut().find(|f| f.id == id) else { return };
            grid(ui, "fabric", |ui| {
                row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(130.0)));
                row(ui, "Start from", |ui| {
                    egui::ComboBox::from_id_salt("preset")
                        .selected_text("Preset…")
                        .show_ui(ui, |ui| {
                            for n in PRESETS {
                                if ui.button(n).clicked()
                                    && let Some(p) = Fabric::from_preset(f.id, n)
                                {
                                    (f.physics, f.look) = (p.physics, p.look);
                                }
                            }
                        })
                        .response
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Look").strong());
            let l = &mut f.look;
            grid(ui, "look", |ui| {
                row(ui, "Colour", |ui| {
                    let mut c = l.color.map(|c| (c * 255.0).round() as u8);
                    let r = ui.color_edit_button_srgb(&mut c);
                    if r.changed() {
                        l.color = c.map(|c| c as f32 / 255.0);
                    }
                    r
                });
                row(ui, "Surface", |ui| {
                    egui::ComboBox::from_id_salt("weave")
                        .selected_text(format!("{:?}", l.weave))
                        .show_ui(ui, |ui| {
                            for w in Weave::ALL {
                                ui.selectable_value(&mut l.weave, w, format!("{w:?}"));
                            }
                        })
                        .response
                });
                row(ui, "Relief", |ui| ui.add(Slider::new(&mut l.relief, 0.0..=2.0)));
                row(ui, "Roughness", |ui| ui.add(Slider::new(&mut l.roughness, 0.05..=1.0)));
                row(ui, "Metallic", |ui| ui.add(Slider::new(&mut l.metallic, 0.0..=1.0)));
                row(ui, "Sheen", |ui| ui.add(Slider::new(&mut l.sheen, 0.0..=1.0)));
                row(ui, "Opacity", |ui| ui.add(Slider::new(&mut l.opacity, 0.05..=1.0)));
                for (name, slot, load) in [("Texture", &mut l.texture, &mut load_texture), ("Normal map", &mut l.normal_map, &mut load_normal)] {
                    row(ui, name, |ui| {
                        ui.horizontal(|ui| {
                            let r = ui.button(if slot.is_some() { "Replace…" } else { "Import…" });
                            *load = r.clicked();
                            if slot.is_some() && ui.button("Remove").clicked() {
                                *slot = None;
                            }
                            r
                        })
                        .inner
                    });
                }
                row(ui, "Repeat width", |ui| ui.add(DragValue::new(&mut l.texture_mm).suffix(" mm").range(1.0..=5000.0)));
            });
            ui.add_space(4.0);
            ui.label(RichText::new("Behaviour").strong());
            let q = &mut f.physics;
            grid(ui, "physics", |ui| {
                let s = |v, lo: f32, hi: f32, unit: &'static str| DragValue::new(v).range(lo..=hi).suffix(unit).speed((hi - lo) / 400.0).max_decimals(2);
                row(ui, "Warp stiffness", |ui| ui.add(wide(&mut q.warp, 50.0, 60000.0, " N/m")).on_hover_text("Resistance to stretching along the grain"));
                row(ui, "Weft stiffness", |ui| ui.add(wide(&mut q.weft, 50.0, 60000.0, " N/m")).on_hover_text("Resistance to stretching across the grain"));
                row(ui, "Shear stiffness", |ui| ui.add(wide(&mut q.shear, 5.0, 20000.0, " N/m")).on_hover_text("Resistance to leaning on the bias"));
                row(ui, "Bending, warp", |ui| ui.add(wide(&mut q.bend_warp, 0.1, 2000.0, " µN·m")));
                row(ui, "Bending, weft", |ui| ui.add(wide(&mut q.bend_weft, 0.1, 2000.0, " µN·m")));
                row(ui, "Narrowing", |ui| ui.add(s(&mut q.poisson, 0.0, 0.49, "")))
                    .on_hover_text("Poisson ratio: how much a pull one way narrows the other way");
                row(ui, "Weight", |ui| ui.add(s(&mut q.density, 20.0, 1200.0, " g/m²")));
                row(ui, "Thickness", |ui| ui.add(s(&mut q.thickness, 0.05, 6.0, " mm")));
                row(ui, "Damping", |ui| ui.add(s(&mut q.damping, 0.0, 1.0, "")));
                row(ui, "Friction", |ui| ui.add(s(&mut q.friction, 0.0, 1.0, "")));
                row(ui, "Elastic limit", |ui| {
                    ui.add(s(&mut q.max_stretch, 0.5, 150.0, "%")).on_hover_text("Beyond this the yarns are straight and the cloth resists much harder")
                });
                row(ui, "Stays stretched", |ui| {
                    ui.add(s(&mut q.yield_stretch, 0.0, 200.0, "%")).on_hover_text("Stretch beyond this is partly permanent. 0 means never.")
                });
            });
            ui.weak("Presets are typical values, not laboratory measurements.");
        });
        for (wanted, normal) in [(load_texture, false), (load_normal, true)] {
            if wanted
                && let Some(a) = self.import_image()
                && let Some(f) = self.doc.fabrics.iter_mut().find(|f| f.id == id)
            {
                *(if normal { &mut f.look.normal_map } else { &mut f.look.texture }) = Some(a);
            }
        }
    }

    fn shown_fabric(&self) -> u32 {
        if self.doc.fabric(self.fabric_shown).is_some() { self.fabric_shown } else { self.doc.fabrics.first().map_or(0, |f| f.id) }
    }

    fn sim_props(&mut self, ui: &mut Ui) {
        let s = &mut self.doc.sim;
        ui.horizontal(|ui| {
            for (name, spacing, sub, tip) in
                [("Draft", 22.0, 14, "Fast, for fitting"), ("Normal", 14.0, 20, "Balanced"), ("Fine", 9.0, 20, "Slower, finer folds")]
            {
                let on = s.spacing == spacing && s.substeps == sub;
                if ui.selectable_label(on, name).on_hover_text(tip).clicked() {
                    (s.spacing, s.substeps) = (spacing, sub);
                }
            }
        });
        grid(ui, "sim", |ui| {
            row(ui, "Particle distance", |ui| ui.add(mm(&mut s.spacing).range(5.0..=40.0)));
            row(ui, "Substeps", |ui| ui.add(DragValue::new(&mut s.substeps).range(4..=80)));
            row(ui, "Iterations", |ui| ui.add(DragValue::new(&mut s.iterations).range(1..=10)));
            row(ui, "Gravity", |ui| ui.add(DragValue::new(&mut s.gravity).range(0.0..=30.0).speed(0.05).suffix(" m/s²")));
            row(ui, "Damping", |ui| ui.add(DragValue::new(&mut s.damping).range(0.0..=20.0).speed(0.05)));
            row(ui, "Gap to skin", |ui| ui.add(DragValue::new(&mut s.skin_gap).range(1.0..=15.0).speed(0.1).suffix(" mm")));
            row(ui, "Wind sideways", |ui| ui.add(DragValue::new(&mut s.wind[0]).range(-20.0..=20.0).speed(0.1).suffix(" m/s")));
            row(ui, "Wind to front", |ui| ui.add(DragValue::new(&mut s.wind[2]).range(-20.0..=20.0).speed(0.1).suffix(" m/s")));
        });
        ui.checkbox(&mut s.self_collision, "Cloth collides with itself");
    }

    fn avatar_props(&mut self, ui: &mut Ui) {
        let a = &mut self.doc.avatar;
        ui.horizontal(|ui| {
            for (s, n) in [(Sex::Male, "Male"), (Sex::Female, "Female")] {
                if ui.selectable_label(a.sex == s, n).clicked() && a.sex != s {
                    *a = Avatar::default_for(s);
                }
            }
        });
        grid(ui, "avatar", |ui| {
            for (n, v, lo, hi) in [
                ("Height", &mut a.height, 1400., 2100.),
                ("Chest", &mut a.chest, 700., 1500.),
                ("Waist", &mut a.waist, 520., 1450.),
                ("Hip", &mut a.hip, 720., 1500.),
                ("Shoulder", &mut a.shoulder, 320., 560.),
                ("Neck", &mut a.neck, 280., 500.),
                ("Arm length", &mut a.arm, 430., 760.),
                ("Leg length", &mut a.leg, 600., 1050.),
            ] {
                row(ui, n, |ui| ui.add(DragValue::new(v).range(lo..=hi).speed(1.0).suffix(" mm").max_decimals(0)));
            }
        });
        // Legs longer than half the body would leave no room for a torso.
        a.leg = a.leg.min(a.height * 0.53);
    }

    fn view_props(&mut self, ui: &mut Ui) {
        let s = &mut self.shown;
        let was = (s.wire, s.points, s.grid, s.cloth);
        ui.checkbox(&mut s.body, "Mannequin");
        ui.checkbox(&mut s.cloth, "Garment");
        ui.checkbox(&mut s.floor, "Floor shadow");
        ui.checkbox(&mut s.grid, "Grid and axes");
        ui.checkbox(&mut s.wire, "Wireframe");
        ui.checkbox(&mut s.points, "Particles");
        grid(ui, "light", |ui| {
            row(ui, "Main light", |ui| ui.add(Slider::new(&mut s.light, 0.0..=3.0)));
            row(ui, "Fill light", |ui| ui.add(Slider::new(&mut s.ambient, 0.0..=2.0)));
            row(ui, "Light angle", |ui| ui.add(Slider::new(&mut s.light_yaw, -180.0..=180.0).suffix("°")));
        });
        if (s.wire, s.points, s.grid, s.cloth) != was {
            self.cloth_dirty = true;
        }
    }
}

fn anchor_name(a: Anchor) -> &'static str {
    match a {
        Anchor::Chest => "Chest",
        Anchor::Hip => "Hips",
        Anchor::Neck => "Neck",
        Anchor::LeftArm => "Left arm",
        Anchor::RightArm => "Right arm",
        Anchor::LeftLeg => "Left leg",
        Anchor::RightLeg => "Right leg",
    }
}
