use eframe::egui;
use glam::Vec3;
use orcaview_core::OrcaResult;
use orcaview_worker::{ChargeSet, JobId};

use crate::app::OrcaViewApp;
use crate::orbital_ui::{draw_orbital_tab, OrbitalKey, OrbitalView};

const HARTREE_TO_KCAL: f64 = 627.5094740631;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultsTab {
    Trajectory,
    Frequencies,
    Orbitals,
    Properties,
}

/// Data from the property file next to the `.out`.
#[derive(Debug, Clone, Default)]
pub enum PropertyFile {
    #[default]
    NotRead,
    Reading(JobId),
    Read,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct ResultsViewState {
    pub result: OrcaResult,
    pub tab: ResultsTab,
    pub current_frame: usize,
    pub selected_mode: Option<usize>,
    pub playing_vibration: bool,
    pub vib_phase: f32,
    pub vib_amplitude: f32,
    pub vib_speed: f32,
    pub show_charge_labels: bool,
    pub show_dipole: bool,
    /// The `.out` this came from; its folder may hold orbitals and the property file.
    pub source_path: Option<String>,
    /// Mulliken and Löwdin from the `.out`, then whatever the property file adds.
    pub charge_sets: Vec<ChargeSet>,
    pub charge_set: usize,
    pub show_spin: bool,
    pub property_file: PropertyFile,
    pub orbitals: OrbitalView,
    /// Cached equilibrium coordinates of the active frame before applying vibrational displacement.
    pub equilibrium_positions: Vec<Vec3>,
}

impl ResultsViewState {
    pub fn from_result(result: OrcaResult) -> Self {
        let last = result.frames.len().saturating_sub(1);
        let equilibrium_positions = result
            .frames
            .get(last)
            .map(|f| f.structure.atoms().iter().map(|a| a.position).collect())
            .unwrap_or_default();
        let tab = if result.frames.len() <= 1 && !result.vibrations.is_empty() {
            ResultsTab::Frequencies
        } else {
            ResultsTab::Trajectory
        };
        let charge_sets = [
            ("Mulliken", &result.mulliken_charges, &result.mulliken_spins),
            ("Löwdin", &result.loewdin_charges, &result.loewdin_spins),
        ]
        .into_iter()
        .filter(|(_, charges, _)| !charges.is_empty())
        .map(|(name, charges, spins)| ChargeSet {
            name: name.into(),
            charges: charges.clone(),
            spins: spins.clone(),
        })
        .collect();
        Self {
            result,
            tab,
            current_frame: last,
            selected_mode: None,
            playing_vibration: false,
            vib_phase: 0.0,
            vib_amplitude: 0.45,
            vib_speed: 4.5,
            show_charge_labels: false,
            show_dipole: false,
            source_path: None,
            charge_sets,
            charge_set: 0,
            show_spin: false,
            property_file: PropertyFile::NotRead,
            orbitals: OrbitalView::default(),
            equilibrium_positions,
        }
    }

    /// Selected values per atom: charges, or spin populations if those are shown.
    fn atom_values(&self) -> &[f64] {
        match self.charge_sets.get(self.charge_set) {
            Some(set) if self.show_spin && !set.spins.is_empty() => &set.spins,
            Some(set) => &set.charges,
            None => &[],
        }
    }
}

impl OrcaViewApp {
    pub fn select_result_frame(&mut self, frame_idx: usize) {
        let Some(res_state) = self.orca_results.as_mut() else {
            return;
        };
        if frame_idx >= res_state.result.frames.len() {
            return;
        }
        res_state.playing_vibration = false;
        if frame_idx + 1 != res_state.result.frames.len() {
            self.hide_orbital();
        }
        let Some(res_state) = self.orca_results.as_mut() else {
            return;
        };
        res_state.current_frame = frame_idx;
        let frame = &res_state.result.frames[frame_idx];
        self.structure = frame.structure.clone();
        res_state.equilibrium_positions = self
            .structure
            .atoms()
            .iter()
            .map(|a| a.position)
            .collect();
        self.instances_dirty = true;
    }

    pub fn stop_vibration_animation(&mut self) {
        let Some(res_state) = self.orca_results.as_mut() else {
            return;
        };
        if res_state.playing_vibration || res_state.vib_phase != 0.0 {
            res_state.playing_vibration = false;
            res_state.vib_phase = 0.0;
            // Restore exact equilibrium geometry
            let ids: Vec<_> = self.structure.atoms().iter().map(|a| a.id).collect();
            for (id, &eq_pos) in ids.into_iter().zip(res_state.equilibrium_positions.iter()) {
                if let Some(a) = self.structure.atom_mut(id) {
                    a.position = eq_pos;
                }
            }
            self.instances_dirty = true;
        }
    }

    /// Advance vibrational animation each frame when playing.
    pub fn tick_vibration_animation(&mut self, ctx: &egui::Context) {
        let Some(res_state) = self.orca_results.as_mut() else {
            return;
        };
        if !res_state.playing_vibration {
            return;
        }
        let Some(mode_idx) = res_state.selected_mode else {
            res_state.playing_vibration = false;
            return;
        };
        let Some(mode) = res_state.result.vibrations.get(mode_idx) else {
            res_state.playing_vibration = false;
            return;
        };
        if mode.displacements.len() != res_state.equilibrium_positions.len() {
            res_state.playing_vibration = false;
            return;
        }

        let dt = ctx.input(|i| i.stable_dt).min(0.05);
        res_state.vib_phase = (res_state.vib_phase + dt * res_state.vib_speed) % std::f32::consts::TAU;
        let scale = res_state.vib_phase.sin() * res_state.vib_amplitude;

        let ids: Vec<_> = self.structure.atoms().iter().map(|a| a.id).collect();
        for ((id, &eq_pos), &disp) in ids
            .into_iter()
            .zip(res_state.equilibrium_positions.iter())
            .zip(mode.displacements.iter())
        {
            if let Some(a) = self.structure.atom_mut(id) {
                a.position = eq_pos + disp * scale;
            }
        }
        self.instances_dirty = true;
        ctx.request_repaint();
    }

    pub fn draw_results_panel(&mut self, ctx: &egui::Context) {
        if !self.show_results_panel {
            return;
        }

        let mut open = self.show_results_panel;
        let mut frame_to_select: Option<usize> = None;
        let mut stop_vib_requested = false;
        let mut start_vib_mode: Option<usize> = None;
        let mut detach_editable = false;
        let mut orbital_wanted: Option<OrbitalKey> = None;
        self.worker.ensure_env(ctx);
        let cannot_plot = self.why_no_orbitals();
        self.read_property_file_if_needed(ctx);

        egui::Window::new("ORCA Results")
            .open(&mut open)
            .resizable(true)
            .default_width(480.0)
            .default_height(420.0)
            .show(ctx, |ui| {
                let Some(res_state) = self.orca_results.as_mut() else {
                    ui.label("尚未载入 ORCA 结果文件。");
                    ui.small("可拖入 .out 或 _trj.xyz 文件，或从 File 菜单打开内置样例 butane_opt_freq.out。");
                    return;
                };

                // Status header
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(&res_state.result.title).strong());
                    if res_state.result.terminated_normally {
                        ui.colored_label(
                            egui::Color32::from_rgb(100, 220, 130),
                            "● 正常结束",
                        );
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(245, 195, 65),
                            "● 未完成 / 中断",
                        );
                    }
                    if res_state.result.optimization_converged {
                        ui.colored_label(
                            egui::Color32::from_rgb(110, 200, 255),
                            "✓ 优化收敛",
                        );
                    }
                });

                for miss in &res_state.result.missing_items {
                    ui.colored_label(egui::Color32::from_rgb(245, 200, 70), format!("⚠ {miss}"));
                }

                ui.separator();
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut res_state.tab,
                        ResultsTab::Trajectory,
                        format!("优化 / 扫描轨迹 ({})", res_state.result.frames.len()),
                    );
                    ui.selectable_value(
                        &mut res_state.tab,
                        ResultsTab::Frequencies,
                        format!("振动频率 ({})", res_state.result.vibrations.len()),
                    );
                    ui.selectable_value(&mut res_state.tab, ResultsTab::Orbitals, "分子轨道");
                    ui.selectable_value(
                        &mut res_state.tab,
                        ResultsTab::Properties,
                        "电荷 / 键级 / 热力学",
                    );
                });
                ui.separator();

                match res_state.tab {
                    ResultsTab::Trajectory => {
                        let n_frames = res_state.result.frames.len();
                        let min_e = res_state.result.min_energy_hartree();

                        // Interactive vector energy plot (zero extra crate dependency)
                        let energies: Vec<Option<f64>> = res_state
                            .result
                            .frames
                            .iter()
                            .map(|f| f.energy_hartree)
                            .collect();
                        if let Some(clicked_idx) = draw_energy_curve(
                            ui,
                            &energies,
                            res_state.current_frame,
                            min_e,
                        ) {
                            frame_to_select = Some(clicked_idx);
                        }

                        ui.add_space(6.0);
                        let cur = res_state.current_frame;
                        if let Some(f) = res_state.result.frames.get(cur) {
                            let e_str = match (f.energy_hartree, min_e) {
                                (Some(e), Some(m)) => format!(
                                    "E = {:.6} Eh   (ΔE = {:+.2} kcal/mol)",
                                    e,
                                    (e - m) * HARTREE_TO_KCAL
                                ),
                                (Some(e), None) => format!("E = {:.6} Eh", e),
                                (None, _) => "无能量记录".into(),
                            };
                            ui.monospace(format!("帧 {}/{}   {e_str}", cur + 1, n_frames));
                        }

                        ui.horizontal(|ui| {
                            if ui.add_enabled(cur > 0, egui::Button::new("◀ 上一帧")).clicked()
                            {
                                frame_to_select = Some(cur - 1);
                            }
                            let mut slider_idx = cur;
                            if n_frames > 1
                                && ui
                                    .add(
                                        egui::Slider::new(&mut slider_idx, 0..=(n_frames - 1))
                                            .show_value(false),
                                    )
                                    .changed()
                            {
                                frame_to_select = Some(slider_idx);
                            }
                            if ui
                                .add_enabled(cur + 1 < n_frames, egui::Button::new("下一帧 ▶"))
                                .clicked()
                            {
                                frame_to_select = Some(cur + 1);
                            }
                        });

                        ui.horizontal(|ui| {
                            if ui.button("从当前帧创建可编辑结构").clicked() {
                                detach_editable = true;
                            }
                        });
                    }
                    ResultsTab::Frequencies => {
                        if res_state.result.vibrations.is_empty() {
                            ui.label("该输出文件不包含振动频率数据。");
                        } else {
                            let n_imag = res_state
                                .result
                                .vibrations
                                .iter()
                                .filter(|m| m.is_imaginary())
                                .count();
                            if n_imag > 0 {
                                ui.colored_label(
                                    egui::Color32::from_rgb(255, 110, 110),
                                    format!("检测到 {n_imag} 个虚频（过渡态/鞍点特征）"),
                                );
                            } else {
                                ui.colored_label(
                                    egui::Color32::from_rgb(100, 220, 130),
                                    "无虚频（局部极小点）",
                                );
                            }

                            ui.horizontal(|ui| {
                                ui.label("振幅");
                                ui.add(
                                    egui::Slider::new(&mut res_state.vib_amplitude, 0.1..=1.5)
                                        .step_by(0.05),
                                );
                                ui.label("速度");
                                ui.add(
                                    egui::Slider::new(&mut res_state.vib_speed, 1.0..=12.0)
                                        .step_by(0.5),
                                );
                            });

                            ui.horizontal(|ui| {
                                if res_state.playing_vibration {
                                    if ui.button("⏹ 停止并恢复平衡构型").clicked() {
                                        stop_vib_requested = true;
                                    }
                                } else if let Some(sel) = res_state.selected_mode {
                                    let has_disp = res_state
                                        .result
                                        .vibrations
                                        .get(sel)
                                        .is_some_and(|m| !m.displacements.is_empty());
                                    if ui
                                        .add_enabled(has_disp, egui::Button::new("▶ 播放选中振动"))
                                        .clicked()
                                    {
                                        start_vib_mode = Some(sel);
                                    }
                                }
                            });

                            ui.separator();
                            // Lorentzian-broadened IR spectrum preview (4000 -> 0 cm^-1)
                            draw_ir_spectrum(
                                ui,
                                &res_state.result.vibrations,
                                res_state.selected_mode,
                            );
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical()
                                .id_salt("orca_freq_table_scroll")
                                .max_height(180.0)
                                .show(ui, |ui| {
                                    for (i, mode) in res_state.result.vibrations.iter().enumerate()
                                    {
                                        let selected = res_state.selected_mode == Some(i);
                                        let ir_str = mode
                                            .ir_intensity
                                            .map(|v| format!("IR {v:>6.2}"))
                                            .unwrap_or_else(|| "IR    --".into());
                                        let tag = if mode.is_imaginary() {
                                            " [虚频]"
                                        } else {
                                            ""
                                        };
                                        let label = format!(
                                            "Mode {:>3}   {:>9.2} cm⁻¹   {ir_str}{tag}",
                                            mode.index, mode.frequency_cm1
                                        );
                                        let rich = if mode.is_imaginary() {
                                            egui::RichText::new(label)
                                                .monospace()
                                                .color(egui::Color32::from_rgb(255, 110, 110))
                                        } else {
                                            egui::RichText::new(label).monospace()
                                        };
                                        if ui.selectable_label(selected, rich).clicked() {
                                            res_state.selected_mode = Some(i);
                                            if !mode.displacements.is_empty() {
                                                start_vib_mode = Some(i);
                                            } else {
                                                stop_vib_requested = true;
                                            }
                                        }
                                    }
                                });
                        }
                    }
                    ResultsTab::Orbitals => {
                        orbital_wanted = draw_orbital_tab(
                            ui,
                            res_state,
                            cannot_plot.as_deref(),
                            &mut self.show_surface_panel,
                        );
                    }
                    ResultsTab::Properties => {
                        if let Some(d) = res_state.result.dipole_debye {
                            ui.monospace(format!("偶极矩 (Dipole Magnitude): {d:.4} Debye"));
                        }
                        if let Some([x, y, z]) = res_state.result.dipole_vector_debye {
                            ui.horizontal(|ui| {
                                ui.monospace(format!("  ({x:.4}, {y:.4}, {z:.4})"));
                                ui.checkbox(&mut res_state.show_dipole, "在画布画箭头")
                                    .on_hover_text("由负电荷指向正电荷，1 Å 代表 1 Debye");
                            });
                        }
                        if let Some(s2) = res_state.result.s_squared {
                            let s = f64::from(self.structure.multiplicity.max(1) - 1) / 2.0;
                            ui.monospace(format!("<S²> = {s2:.4}（纯自旋态 {:.4}）", s * (s + 1.0)));
                        }
                        if let Some(th) = &res_state.result.thermochemistry {
                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("热力学能量汇总 (Hartree)").strong());
                            if let Some(v) = th.zero_point_energy_eh {
                                ui.monospace(format!("  Zero Point Energy : {v:>14.6} Eh"));
                            }
                            if let Some(v) = th.thermal_energy_eh {
                                ui.monospace(format!("  Thermal Energy    : {v:>14.6} Eh"));
                            }
                            if let Some(v) = th.enthalpy_eh {
                                ui.monospace(format!("  Total Enthalpy    : {v:>14.6} Eh"));
                            }
                            if let Some(v) = th.gibbs_free_energy_eh {
                                ui.monospace(format!("  Gibbs Free Energy : {v:>14.6} Eh"));
                            }
                        }

                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("原子电荷").strong());
                            for (i, set) in res_state.charge_sets.iter().enumerate() {
                                ui.selectable_value(&mut res_state.charge_set, i, &set.name);
                            }
                            let has_spin = res_state
                                .charge_sets
                                .get(res_state.charge_set)
                                .is_some_and(|set| !set.spins.is_empty());
                            if has_spin {
                                ui.checkbox(&mut res_state.show_spin, "显示自旋布居");
                            }
                            if !res_state.charge_sets.is_empty() {
                                ui.checkbox(&mut res_state.show_charge_labels, "在 3D 画布标注");
                            }
                        });
                        match &res_state.property_file {
                            PropertyFile::Reading(_) => {
                                ui.small("正在通过 OPI 读取 property 文件…");
                            }
                            PropertyFile::Failed(err) => {
                                ui.small(format!("仅使用 .out 中的数据：{err}"));
                            }
                            PropertyFile::NotRead | PropertyFile::Read => {}
                        }
                        let charges = res_state.atom_values();
                        if charges.is_empty() {
                            ui.small("该输出文件未包含 Mulliken / Löwdin 原子电荷。");
                        } else {
                            egui::ScrollArea::vertical()
                                .id_salt("orca_charges_scroll")
                                .max_height(130.0)
                                .show(ui, |ui| {
                                    for (idx, &q) in charges.iter().enumerate() {
                                        let sym = self
                                            .structure
                                            .atoms()
                                            .get(idx)
                                            .map(|a| a.element.symbol())
                                            .unwrap_or("?");
                                        let color = if q > 0.15 {
                                            egui::Color32::from_rgb(120, 185, 255)
                                        } else if q < -0.15 {
                                            egui::Color32::from_rgb(255, 130, 130)
                                        } else {
                                            egui::Color32::LIGHT_GRAY
                                        };
                                        ui.colored_label(
                                            color,
                                            egui::RichText::new(format!(
                                                "  #{idx:<3} {sym:<2}   {q:+.4}"
                                            ))
                                            .monospace(),
                                        );
                                    }
                                });
                        }

                        if !res_state.result.mayer_bonds.is_empty() {
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!(
                                    "Mayer 键级 ({})",
                                    res_state.result.mayer_bonds.len()
                                ))
                                .strong(),
                            );
                            egui::ScrollArea::vertical()
                                .id_salt("orca_mayer_scroll")
                                .max_height(110.0)
                                .show(ui, |ui| {
                                    for &(ia, ib, bo) in &res_state.result.mayer_bonds {
                                        ui.monospace(format!("  #{ia} — #{ib}   BO = {bo:.4}"));
                                    }
                                });
                        }

                        if !res_state.result.uv_vis_peaks.is_empty() {
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!(
                                    "UV-Vis / TDDFT 吸收光谱 ({} 激发态)",
                                    res_state.result.uv_vis_peaks.len()
                                ))
                                .strong(),
                            );
                            draw_uv_vis_spectrum(ui, &res_state.result.uv_vis_peaks);
                            egui::ScrollArea::vertical()
                                .id_salt("orca_uvvis_scroll")
                                .max_height(90.0)
                                .show(ui, |ui| {
                                    for p in &res_state.result.uv_vis_peaks {
                                        ui.monospace(format!(
                                            "  S{:<2}  {:>6.1} nm  ({:.2} eV)   f = {:.4}",
                                            p.state, p.wavelength_nm, p.energy_ev, p.osc_strength
                                        ));
                                    }
                                });
                        }
                    }
                }
            });

        if !open {
            stop_vib_requested = true;
        }
        self.show_results_panel = open;

        if stop_vib_requested {
            self.stop_vibration_animation();
        }
        if let Some(key) = orbital_wanted {
            self.request_orbital(ctx, key);
        }
        if let Some(idx) = frame_to_select {
            self.select_result_frame(idx);
        }
        if let Some(mode_idx) = start_vib_mode {
            self.hide_orbital();
            if let Some(res_state) = self.orca_results.as_mut() {
                res_state.selected_mode = Some(mode_idx);
                res_state.playing_vibration = true;
            }
        }
        if detach_editable {
            self.stop_vibration_animation();
            self.orca_results = None;
            self.show_results_panel = false;
            self.status_hint = "已从结果帧分离为独立可编辑结构".into();
        }
    }

    /// Draw atomic partial charge labels directly over atoms when toggled in Results.
    pub fn draw_charge_overlays(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(res_state) = &self.orca_results else {
            return;
        };
        if !res_state.show_charge_labels {
            return;
        }
        let charges = res_state.atom_values();
        let painter = ui.painter_at(rect);
        for (atom, &q) in self.structure.atoms().iter().zip(charges.iter()) {
            if let Some(pos) = self.project_to_screen(atom.position, rect) {
                let color = if q > 0.10 {
                    egui::Color32::from_rgb(120, 195, 255)
                } else if q < -0.10 {
                    egui::Color32::from_rgb(255, 130, 130)
                } else {
                    egui::Color32::from_rgb(220, 220, 220)
                };
                painter.text(
                    pos + egui::vec2(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{q:+.2}"),
                    egui::FontId::monospace(10.5),
                    color,
                );
            }
        }
    }
}

/// Arrow for the dipole moment, starting at the centre of the molecule.
impl OrcaViewApp {
    pub fn draw_dipole_overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let Some(state) = self.orca_results.as_ref().filter(|s| s.show_dipole) else {
            return;
        };
        let Some(dipole) = state.result.dipole_vector_debye else {
            return;
        };
        let start = self.structure.centroid();
        let end = start + Vec3::from_array(dipole.map(|v| v as f32));
        if let (Some(a), Some(b)) = (
            self.project_to_screen(start, rect),
            self.project_to_screen(end, rect),
        ) {
            let stroke = egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(255, 210, 80));
            ui.painter_at(rect).arrow(a, b - a, stroke);
        }
    }
}

/// Interactive vector energy plot rendered directly with `egui::Painter`.
/// Returns `Some(frame_idx)` if the user clicks or drags on the plot.
fn draw_energy_curve(
    ui: &mut egui::Ui,
    energies: &[Option<f64>],
    current_frame: usize,
    min_energy: Option<f64>,
) -> Option<usize> {
    let desired = egui::vec2(ui.available_width().max(260.0), 165.0);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(24, 28, 34));
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(60, 68, 82)),
    );

    let pad_l = 48.0;
    let pad_r = 14.0;
    let pad_t = 14.0;
    let pad_b = 22.0;
    let plot = egui::Rect::from_min_max(
        egui::pos2(rect.left() + pad_l, rect.top() + pad_t),
        egui::pos2(rect.right() - pad_r, rect.bottom() - pad_b),
    );

    let valid: Vec<(usize, f64)> = energies
        .iter()
        .enumerate()
        .filter_map(|(i, e)| e.map(|v| (i, v)))
        .collect();

    if valid.is_empty() {
        painter.text(
            plot.center(),
            egui::Align2::CENTER_CENTER,
            "无能量数据可绘制",
            egui::FontId::proportional(12.0),
            egui::Color32::GRAY,
        );
        return None;
    }

    let base_e = min_energy.unwrap_or(valid[0].1);
    let rel_kcal: Vec<(usize, f64)> = valid
        .iter()
        .map(|&(i, e)| (i, (e - base_e) * HARTREE_TO_KCAL))
        .collect();
    let y_max = rel_kcal
        .iter()
        .map(|&(_, y)| y)
        .fold(0.0_f64, f64::max)
        .max(0.5);

    // Horizontal grid lines
    for step in 0..=3 {
        let frac = step as f32 / 3.0;
        let y = plot.bottom() - frac * plot.height();
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(90, 100, 120, 60)),
        );
        let val = y_max * frac as f64;
        painter.text(
            egui::pos2(plot.left() - 5.0, y),
            egui::Align2::RIGHT_CENTER,
            format!("{val:.1}"),
            egui::FontId::monospace(10.0),
            egui::Color32::from_rgb(160, 170, 185),
        );
    }
    painter.text(
        egui::pos2(rect.left() + 6.0, rect.top() + 8.0),
        egui::Align2::LEFT_TOP,
        "ΔE (kcal/mol)",
        egui::FontId::proportional(10.0),
        egui::Color32::from_rgb(160, 170, 185),
    );

    let n = energies.len().max(1);
    let to_screen = |idx: usize, y_val: f64| -> egui::Pos2 {
        let x_frac = if n <= 1 {
            0.5
        } else {
            idx as f32 / (n - 1) as f32
        };
        let y_frac = (y_val / y_max).clamp(0.0, 1.0) as f32;
        egui::pos2(
            plot.left() + x_frac * plot.width(),
            plot.bottom() - y_frac * plot.height(),
        )
    };

    let pts: Vec<egui::Pos2> = rel_kcal.iter().map(|&(i, y)| to_screen(i, y)).collect();
    if pts.len() >= 2 {
        painter.add(egui::Shape::line(
            pts.clone(),
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(80, 185, 255)),
        ));
    }

    for (&(idx, _), &pt) in rel_kcal.iter().zip(pts.iter()) {
        let is_cur = idx == current_frame;
        painter.circle_filled(
            pt,
            if is_cur { 5.5 } else { 3.5 },
            if is_cur {
                egui::Color32::from_rgb(255, 205, 50)
            } else {
                egui::Color32::from_rgb(110, 205, 255)
            },
        );
    }

    // Click or drag to scrub frame index
    if (resp.clicked() || resp.dragged()) && n > 1 {
        if let Some(pos) = resp.interact_pointer_pos() {
            let frac = ((pos.x - plot.left()) / plot.width().max(1.0)).clamp(0.0, 1.0);
            let chosen = (frac * (n - 1) as f32).round() as usize;
            return Some(chosen.min(n - 1));
        }
    }

    None
}

/// Lorentzian-broadened IR stick & curve spectrum (classic 4000 -> 0 cm^-1 reversed x-axis).
fn draw_ir_spectrum(
    ui: &mut egui::Ui,
    modes: &[orcaview_core::VibrationalMode],
    selected_mode: Option<usize>,
) {
    let desired = egui::vec2(ui.available_width().max(260.0), 110.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(24, 28, 34));
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(60, 68, 82)),
    );

    let plot = rect.shrink2(egui::vec2(10.0, 14.0));
    let x_max = 4000.0_f64;
    let gamma = 35.0_f64;
    let n_bins = 160usize;
    let mut curve = vec![0.0_f64; n_bins];
    for (b, y_out) in curve.iter_mut().enumerate() {
        // Reversed IR convention: left = 4000 cm^-1, right = 0 cm^-1
        let wn = x_max * (1.0 - b as f64 / (n_bins - 1) as f64);
        let mut sum = 0.0;
        for m in modes {
            if m.frequency_cm1 <= 0.0 {
                continue;
            }
            let inten = m.ir_intensity.unwrap_or(1.0).max(0.0);
            let dw = wn - m.frequency_cm1;
            sum += inten * (gamma * gamma) / (dw * dw + gamma * gamma);
        }
        *y_out = sum;
    }
    let y_max = curve.iter().copied().fold(0.0_f64, f64::max).max(1.0);

    let pts: Vec<egui::Pos2> = curve
        .iter()
        .enumerate()
        .map(|(b, &v)| {
            let x = plot.left() + (b as f32 / (n_bins - 1) as f32) * plot.width();
            let y = plot.bottom() - ((v / y_max) as f32) * plot.height();
            egui::pos2(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(
        pts,
        egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(100, 210, 255)),
    ));

    // Stick markers (highlight selected mode in gold)
    for (i, m) in modes.iter().enumerate() {
        if m.frequency_cm1 <= 0.0 || m.frequency_cm1 > x_max {
            continue;
        }
        let frac = (1.0 - m.frequency_cm1 / x_max) as f32;
        let x = plot.left() + frac * plot.width();
        let h = ((m.ir_intensity.unwrap_or(1.0) / y_max).clamp(0.05, 1.0) as f32) * plot.height();
        let is_sel = selected_mode == Some(i);
        let col = if is_sel {
            egui::Color32::from_rgb(255, 205, 50)
        } else {
            egui::Color32::from_rgba_unmultiplied(150, 200, 255, 110)
        };
        painter.line_segment(
            [egui::pos2(x, plot.bottom()), egui::pos2(x, plot.bottom() - h)],
            egui::Stroke::new(if is_sel { 2.2 } else { 1.0_f32 }, col),
        );
    }

    painter.text(
        egui::pos2(rect.left() + 6.0, rect.top() + 3.0),
        egui::Align2::LEFT_TOP,
        "IR Spectrum (4000 → 0 cm⁻¹)",
        egui::FontId::proportional(10.0),
        egui::Color32::from_rgb(160, 170, 185),
    );
}

/// Gaussian-broadened UV-Vis absorption spectrum (wavelength in nm).
fn draw_uv_vis_spectrum(ui: &mut egui::Ui, peaks: &[orcaview_core::UvVisPeak]) {
    let desired = egui::vec2(ui.available_width().max(260.0), 110.0);
    let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(24, 28, 34));
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(60, 68, 82)),
    );

    let plot = rect.shrink2(egui::vec2(10.0, 14.0));
    let wl_min = peaks
        .iter()
        .map(|p| p.wavelength_nm)
        .fold(f64::INFINITY, f64::min)
        .min(200.0)
        - 40.0;
    let wl_max = peaks
        .iter()
        .map(|p| p.wavelength_nm)
        .fold(0.0_f64, f64::max)
        .max(500.0)
        + 40.0;
    let span = (wl_max - wl_min).max(50.0);
    let sigma = 18.0_f64;

    let n_bins = 160usize;
    let mut curve = vec![0.0_f64; n_bins];
    for (b, y_out) in curve.iter_mut().enumerate() {
        let wl = wl_min + (b as f64 / (n_bins - 1) as f64) * span;
        let mut sum = 0.0;
        for p in peaks {
            let d = (wl - p.wavelength_nm) / sigma;
            sum += p.osc_strength * (-0.5 * d * d).exp();
        }
        *y_out = sum;
    }
    let y_max = curve.iter().copied().fold(0.0_f64, f64::max).max(0.01);

    let pts: Vec<egui::Pos2> = curve
        .iter()
        .enumerate()
        .map(|(b, &v)| {
            let x = plot.left() + (b as f32 / (n_bins - 1) as f32) * plot.width();
            let y = plot.bottom() - ((v / y_max) as f32) * plot.height();
            egui::pos2(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(
        pts,
        egui::Stroke::new(1.6_f32, egui::Color32::from_rgb(220, 130, 255)),
    ));

    painter.text(
        egui::pos2(rect.left() + 6.0, rect.top() + 3.0),
        egui::Align2::LEFT_TOP,
        format!("UV-Vis ({:.0} – {:.0} nm)", wl_min.max(0.0), wl_max),
        egui::FontId::proportional(10.0),
        egui::Color32::from_rgb(160, 170, 185),
    );
}
