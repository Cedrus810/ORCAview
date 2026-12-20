use eframe::egui;
use orcaview_core::{AtomId, GeometryReport, PinnedMeasurement, StructureVersion};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryTab {
    Pinned,
    Bonds,
    Angles,
    Dihedrals,
    Valence,
}

#[derive(Debug, Clone)]
pub struct GeometryInspectorState {
    pub tab: GeometryTab,
    pub heavy_dihedrals_only: bool,
    pub show_overlays: bool,
    pub pinned: Vec<PinnedMeasurement>,
    cached_version: StructureVersion,
    cached_heavy_only: bool,
    cached_report: GeometryReport,
}

impl Default for GeometryInspectorState {
    fn default() -> Self {
        Self {
            tab: GeometryTab::Bonds,
            heavy_dihedrals_only: true,
            show_overlays: true,
            pinned: Vec::new(),
            cached_version: StructureVersion(0),
            cached_heavy_only: true,
            cached_report: GeometryReport::default(),
        }
    }
}

impl OrcaViewApp {
    /// Pin the currently selected 2/3/4 atoms as a persistent 3D viewport measurement overlay.
    pub fn pin_current_selection_measurement(&mut self) {
        let item = match self.selection.ordered() {
            &[a, b] => Some(PinnedMeasurement::Distance(a, b)),
            &[a, b, c] => Some(PinnedMeasurement::Angle(a, b, c)),
            &[a, b, c, d] => Some(PinnedMeasurement::Dihedral(a, b, c, d)),
            _ => None,
        };
        if let Some(m) = item {
            let kind = m.kind_label();
            if !self.geometry_inspector.pinned.contains(&m) {
                self.geometry_inspector.pinned.push(m);
                self.geometry_inspector.show_overlays = true;
                self.status_hint = format!("已固定{kind}标注到 3D 画布");
            } else {
                self.status_hint = format!("该{kind}标注已存在");
            }
        }
    }

    fn atom_short_label(&self, id: AtomId) -> String {
        let idx = self.structure.orca_index(id).unwrap_or(0);
        let sym = self
            .structure
            .atom(id)
            .map(|a| a.element.symbol())
            .unwrap_or("?");
        format!("{sym}{idx}")
    }

    fn select_atom_sequence(&mut self, ids: &[AtomId]) {
        self.selection.clear();
        for &id in ids {
            self.selection.toggle(id);
        }
        self.instances_dirty = true;
    }

    /// Draw live 3D measurement lines and floating numeric pills over the viewport.
    pub fn draw_pinned_measurement_overlays(&self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.geometry_inspector.show_overlays || self.geometry_inspector.pinned.is_empty() {
            return;
        }
        let painter = ui.painter_at(rect);

        for m in &self.geometry_inspector.pinned {
            let Some(text) = m.format_value(&self.structure) else {
                continue;
            };
            match *m {
                PinnedMeasurement::Distance(a, b) => {
                    let (Some(aa), Some(ab)) = (self.structure.atom(a), self.structure.atom(b)) else {
                        continue;
                    };
                    let (Some(pa), Some(pb)) = (
                        self.project_to_screen(aa.position, rect),
                        self.project_to_screen(ab.position, rect),
                    ) else {
                        continue;
                    };
                    let color = egui::Color32::from_rgb(70, 225, 255);
                    draw_dashed_line(&painter, pa, pb, color);
                    let mid = egui::pos2((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5 - 12.0);
                    draw_pill_label(&painter, mid, &text, color);
                }
                PinnedMeasurement::Angle(a, b, c) => {
                    let (Some(aa), Some(ab), Some(ac)) = (
                        self.structure.atom(a),
                        self.structure.atom(b),
                        self.structure.atom(c),
                    ) else {
                        continue;
                    };
                    let (Some(pa), Some(pb), Some(pc)) = (
                        self.project_to_screen(aa.position, rect),
                        self.project_to_screen(ab.position, rect),
                        self.project_to_screen(ac.position, rect),
                    ) else {
                        continue;
                    };
                    let color = egui::Color32::from_rgb(255, 210, 65);
                    draw_dashed_line(&painter, pa, pb, color);
                    draw_dashed_line(&painter, pb, pc, color);
                    let dir = ((pa - pb).normalized() + (pc - pb).normalized()).normalized();
                    let label_pos = pb + dir * 24.0;
                    draw_pill_label(&painter, label_pos, &text, color);
                }
                PinnedMeasurement::Dihedral(a, b, c, d) => {
                    let (Some(aa), Some(ab), Some(ac), Some(ad)) = (
                        self.structure.atom(a),
                        self.structure.atom(b),
                        self.structure.atom(c),
                        self.structure.atom(d),
                    ) else {
                        continue;
                    };
                    let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                        self.project_to_screen(aa.position, rect),
                        self.project_to_screen(ab.position, rect),
                        self.project_to_screen(ac.position, rect),
                        self.project_to_screen(ad.position, rect),
                    ) else {
                        continue;
                    };
                    let color = egui::Color32::from_rgb(235, 115, 255);
                    draw_dashed_line(&painter, pa, pb, color);
                    painter.line_segment([pb, pc], egui::Stroke::new(2.2_f32, color));
                    draw_dashed_line(&painter, pc, pd, color);
                    let mid = egui::pos2((pb.x + pc.x) * 0.5, (pb.y + pc.y) * 0.5 - 14.0);
                    draw_pill_label(&painter, mid, &text, color);
                }
            }
        }
    }

    pub fn draw_geometry_panel(&mut self, ctx: &egui::Context) {
        if !self.show_geometry_panel {
            return;
        }

        // Refresh cached report only when structure version or dihedral filter changes.
        if self.geometry_inspector.cached_version != self.structure.version
            || self.geometry_inspector.cached_heavy_only
                != self.geometry_inspector.heavy_dihedrals_only
        {
            self.geometry_inspector.cached_report = GeometryReport::compute(
                &self.structure,
                self.geometry_inspector.heavy_dihedrals_only,
            );
            self.geometry_inspector.cached_version = self.structure.version;
            self.geometry_inspector.cached_heavy_only =
                self.geometry_inspector.heavy_dihedrals_only;
        }

        let mut open = self.show_geometry_panel;
        let mut select_req: Option<Vec<AtomId>> = None;
        let mut pin_req: Option<PinnedMeasurement> = None;
        let mut remove_pin: Option<usize> = None;
        let mut copy_csv = false;

        let report = self.geometry_inspector.cached_report.clone();

        egui::Window::new("几何测量与键数统计")
            .open(&mut open)
            .resizable(true)
            .default_width(470.0)
            .default_height(460.0)
            .show(ctx, |ui| {
                // Summary header
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&report.formula).strong().size(15.0));
                    ui.separator();
                    ui.label(format!("{} 原子", report.atom_count));
                    ui.label(format!("{} 键", report.bond_count));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("复制 CSV").clicked() {
                            copy_csv = true;
                        }
                        ui.checkbox(&mut self.geometry_inspector.show_overlays, "画布标注");
                    });
                });

                // Bond order breakdown
                ui.small(format!(
                    "键型分布: 单键 {}  双键 {}  三键 {}  芳香 {}  配位 {}",
                    report.single_bonds,
                    report.double_bonds,
                    report.triple_bonds,
                    report.aromatic_bonds,
                    report.coord_bonds
                ));
                if !report.element_counts.is_empty() {
                    let el_str = report
                        .element_counts
                        .iter()
                        .map(|(s, n)| format!("{s}:{n}"))
                        .collect::<Vec<_>>()
                        .join("  ");
                    ui.small(format!("元素统计: {el_str}"));
                }
                if report.truncated {
                    ui.colored_label(
                        egui::Color32::from_rgb(245, 200, 70),
                        "ℹ 结构较大，几何表格已限制显示前 2000 条记录以保持流畅。",
                    );
                }

                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.geometry_inspector.tab,
                        GeometryTab::Pinned,
                        format!("标注 ({})", self.geometry_inspector.pinned.len()),
                    );
                    ui.selectable_value(
                        &mut self.geometry_inspector.tab,
                        GeometryTab::Bonds,
                        format!("键长 ({})", report.bonds.len()),
                    );
                    ui.selectable_value(
                        &mut self.geometry_inspector.tab,
                        GeometryTab::Angles,
                        format!("键角 ({})", report.angles.len()),
                    );
                    ui.selectable_value(
                        &mut self.geometry_inspector.tab,
                        GeometryTab::Dihedrals,
                        format!("二面角 ({})", report.dihedrals.len()),
                    );
                    ui.selectable_value(
                        &mut self.geometry_inspector.tab,
                        GeometryTab::Valence,
                        format!("原子键数 ({})", report.atom_valences.len()),
                    );
                });
                ui.separator();

                match self.geometry_inspector.tab {
                    GeometryTab::Pinned => {
                        let sel_len = self.selection.len();
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    (2..=4).contains(&sel_len),
                                    egui::Button::new(format!("📌 固定当前选择 ({sel_len} 原子)")),
                                )
                                .clicked()
                            {
                                let m = match self.selection.ordered() {
                                    &[a, b] => Some(PinnedMeasurement::Distance(a, b)),
                                    &[a, b, c] => Some(PinnedMeasurement::Angle(a, b, c)),
                                    &[a, b, c, d] => Some(PinnedMeasurement::Dihedral(a, b, c, d)),
                                    _ => None,
                                };
                                pin_req = m;
                            }
                            if !self.geometry_inspector.pinned.is_empty()
                                && ui.button("清空标注").clicked()
                            {
                                self.geometry_inspector.pinned.clear();
                            }
                        });
                        ui.add_space(4.0);
                        if self.geometry_inspector.pinned.is_empty() {
                            ui.small("暂无画布标注。选中 2/3/4 个原子点击上方按钮或右键即可固定到 3D 画布。");
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("geom_pinned_scroll")
                                .max_height(280.0)
                                .show(ui, |ui| {
                                    for (i, m) in self.geometry_inspector.pinned.iter().enumerate()
                                    {
                                        let atoms_str = m
                                            .atom_ids()
                                            .into_iter()
                                            .map(|id| self.atom_short_label(id))
                                            .collect::<Vec<_>>()
                                            .join(" - ");
                                        let val = m
                                            .format_value(&self.structure)
                                            .unwrap_or_else(|| "失效".into());
                                        ui.horizontal(|ui| {
                                            if ui
                                                .selectable_label(
                                                    false,
                                                    egui::RichText::new(format!(
                                                        "[{}]  {:<18}  {val}",
                                                        m.kind_label(),
                                                        atoms_str
                                                    ))
                                                    .monospace(),
                                                )
                                                .clicked()
                                            {
                                                select_req = Some(m.atom_ids());
                                            }
                                            if ui.small_button("删除").clicked() {
                                                remove_pin = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                    }
                    GeometryTab::Bonds => {
                        egui::ScrollArea::vertical()
                            .id_salt("geom_bonds_scroll")
                            .max_height(310.0)
                            .show(ui, |ui| {
                                for b in &report.bonds {
                                    let la = self.atom_short_label(b.a);
                                    let lb = self.atom_short_label(b.b);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .selectable_label(
                                                false,
                                                egui::RichText::new(format!(
                                                    "{:<12} {:<10} {:>7.3} Å",
                                                    format!("{la}-{lb}"),
                                                    format!("{:?}", b.order),
                                                    b.length_angstrom
                                                ))
                                                .monospace(),
                                            )
                                            .clicked()
                                        {
                                            select_req = Some(vec![b.a, b.b]);
                                        }
                                        if ui.small_button("📌").on_hover_text("固定到画布").clicked()
                                        {
                                            pin_req = Some(PinnedMeasurement::Distance(b.a, b.b));
                                        }
                                    });
                                }
                            });
                    }
                    GeometryTab::Angles => {
                        egui::ScrollArea::vertical()
                            .id_salt("geom_angles_scroll")
                            .max_height(310.0)
                            .show(ui, |ui| {
                                for a in &report.angles {
                                    let desc = format!(
                                        "{}-{}-{}",
                                        self.atom_short_label(a.a),
                                        self.atom_short_label(a.b),
                                        self.atom_short_label(a.c)
                                    );
                                    ui.horizontal(|ui| {
                                        if ui
                                            .selectable_label(
                                                false,
                                                egui::RichText::new(format!(
                                                    "{:<18} {:>7.2}°",
                                                    desc, a.angle_deg
                                                ))
                                                .monospace(),
                                            )
                                            .clicked()
                                        {
                                            select_req = Some(vec![a.a, a.b, a.c]);
                                        }
                                        if ui.small_button("📌").on_hover_text("固定到画布").clicked()
                                        {
                                            pin_req =
                                                Some(PinnedMeasurement::Angle(a.a, a.b, a.c));
                                        }
                                    });
                                }
                            });
                    }
                    GeometryTab::Dihedrals => {
                        ui.checkbox(
                            &mut self.geometry_inspector.heavy_dihedrals_only,
                            "仅显示重原子骨架二面角（过滤氢）",
                        );
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .id_salt("geom_dihedrals_scroll")
                            .max_height(280.0)
                            .show(ui, |ui| {
                                for d in &report.dihedrals {
                                    let desc = format!(
                                        "{}-{}-{}-{}",
                                        self.atom_short_label(d.a),
                                        self.atom_short_label(d.b),
                                        self.atom_short_label(d.c),
                                        self.atom_short_label(d.d)
                                    );
                                    ui.horizontal(|ui| {
                                        if ui
                                            .selectable_label(
                                                false,
                                                egui::RichText::new(format!(
                                                    "{:<22} {:>+7.2}°",
                                                    desc, d.dihedral_deg
                                                ))
                                                .monospace(),
                                            )
                                            .clicked()
                                        {
                                            select_req = Some(vec![d.a, d.b, d.c, d.d]);
                                        }
                                        if ui.small_button("📌").on_hover_text("固定到画布").clicked()
                                        {
                                            pin_req = Some(PinnedMeasurement::Dihedral(
                                                d.a, d.b, d.c, d.d,
                                            ));
                                        }
                                    });
                                }
                            });
                    }
                    GeometryTab::Valence => {
                        egui::ScrollArea::vertical()
                            .id_salt("geom_valence_scroll")
                            .max_height(310.0)
                            .show(ui, |ui| {
                                for row in &report.atom_valences {
                                    let label = format!(
                                        "#{:<4} {:<3}  连接键数: {:<2}   键级和: {:.1}",
                                        row.orca_idx, row.symbol, row.bond_count, row.bond_order_sum
                                    );
                                    if ui
                                        .selectable_label(false, egui::RichText::new(label).monospace())
                                        .clicked()
                                    {
                                        select_req = Some(vec![row.id]);
                                    }
                                }
                            });
                    }
                }
            });

        self.show_geometry_panel = open;

        if let Some(ids) = select_req {
            self.select_atom_sequence(&ids);
        }
        if let Some(m) = pin_req {
            if !self.geometry_inspector.pinned.contains(&m) {
                self.geometry_inspector.pinned.push(m);
                self.geometry_inspector.show_overlays = true;
            }
        }
        if let Some(idx) = remove_pin {
            if idx < self.geometry_inspector.pinned.len() {
                self.geometry_inspector.pinned.remove(idx);
            }
        }
        if copy_csv {
            let csv = report.to_csv(&self.structure);
            ctx.copy_text(csv);
            self.status_hint = "已复制键长/键角/二面角 CSV 表格到剪贴板".into();
        }
    }
}

fn draw_dashed_line(painter: &egui::Painter, a: egui::Pos2, b: egui::Pos2, color: egui::Color32) {
    let delta = b - a;
    let len = delta.length();
    if len < 1.0 {
        return;
    }
    let dir = delta / len;
    let dash = 6.0_f32;
    let gap = 4.0_f32;
    let mut dist = 0.0_f32;
    while dist < len {
        let p0 = a + dir * dist;
        let p1 = a + dir * (dist + dash).min(len);
        painter.line_segment([p0, p1], egui::Stroke::new(1.6_f32, color));
        dist += dash + gap;
    }
}

fn draw_pill_label(painter: &egui::Painter, center: egui::Pos2, text: &str, border: egui::Color32) {
    let font = egui::FontId::monospace(11.5);
    let galley = painter.layout_no_wrap(text.to_string(), font, egui::Color32::WHITE);
    let pad = egui::vec2(6.0, 3.0);
    let rect = egui::Rect::from_center_size(center, galley.size() + pad * 2.0);
    painter.rect_filled(
        rect,
        4.0,
        egui::Color32::from_rgba_unmultiplied(18, 22, 28, 215),
    );
    painter.rect_stroke(rect, 4.0, egui::Stroke::new(1.0_f32, border));
    painter.galley(rect.min + pad, galley, egui::Color32::WHITE);
}
