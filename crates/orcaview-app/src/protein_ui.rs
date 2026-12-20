use std::collections::{BTreeMap, HashSet};

use eframe::egui;
use glam::Vec3;
use orcaview_core::query::{is_ligand, is_solvent};
use orcaview_core::{AtomId, Element, ResidueKey, TrackballCamera};
use orcaview_render::{QmmmViewScope, RenderPreset};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone, Default)]
pub struct ProteinViewState {
    pub show_sequence_bar: bool,
    pub show_noncovalent_lines: bool,
    /// Saved overview camera & scope before entering "Focus Pocket", so "Return to Overview"
    /// restores the exact previous viewpoint.
    pub overview_camera: Option<TrackballCamera>,
    pub focused_ligand_label: Option<String>,
}

impl OrcaViewApp {
    /// Focus camera and view scope onto a specific ligand residue, saving overview camera first.
    pub fn focus_pocket_on_residue(&mut self, res: &ResidueKey) {
        let mut pts = Vec::new();
        let mut ids = Vec::new();
        for atom in self.structure.atoms() {
            if atom.residue.as_ref() == Some(res) {
                pts.push(atom.position);
                ids.push(atom.id);
            }
        }
        if pts.is_empty() {
            return;
        }
        if self.protein_view.overview_camera.is_none() {
            self.protein_view.overview_camera = Some(self.camera.clone());
        }
        let center: Vec3 = pts.iter().copied().sum::<Vec3>() / (pts.len() as f32);
        let max_r = pts
            .iter()
            .map(|p| p.distance(center))
            .fold(2.5_f32, f32::max);
        self.camera.target = center;
        self.camera.distance = (max_r / (self.camera.fov_y_radians * 0.5).sin()).max(7.5) * 1.65;

        self.display.preset = RenderPreset::QmmmLayered;
        self.display.scope = QmmmViewScope::QmAndPocket;
        self.protein_view.focused_ligand_label =
            Some(format!("{} / {} {}", res.chain_id, res.res_name, res.res_seq));

        self.selection.clear();
        for id in ids {
            self.selection.toggle(id);
        }
        self.instances_dirty = true;
        self.status_hint = format!(
            "已聚焦口袋: {} / {} {}",
            res.chain_id, res.res_name, res.res_seq
        );
    }

    /// Restore the saved full-protein overview camera and scope.
    pub fn return_to_overview(&mut self) {
        if let Some(cam) = self.protein_view.overview_camera.take() {
            self.camera = cam;
        } else {
            self.camera.frame_structure(&self.structure);
        }
        self.protein_view.focused_ligand_label = None;
        self.display.scope = QmmmViewScope::AllEnvironment;
        self.instances_dirty = true;
        self.status_hint = "已返回全貌视角".into();
    }

    /// Collapsible bottom sequence & ligand strip (only visible when toggled open).
    pub fn draw_sequence_bar(&mut self, ctx: &egui::Context) {
        if !self.protein_view.show_sequence_bar {
            return;
        }

        // Collect residues grouped by chain and identify ligands.
        let mut chains: BTreeMap<String, Vec<(ResidueKey, Vec<AtomId>, bool)>> = BTreeMap::new();
        let mut seen: BTreeMap<(String, i32, Option<char>, String), usize> = BTreeMap::new();

        for atom in self.structure.atoms() {
            if is_solvent(atom) {
                continue;
            }
            let Some(res) = &atom.residue else {
                continue;
            };
            let key = (
                res.chain_id.clone(),
                res.res_seq,
                res.ins_code,
                res.res_name.clone(),
            );
            let entry = chains.entry(res.chain_id.clone()).or_default();
            if let Some(&idx) = seen.get(&key) {
                entry[idx].1.push(atom.id);
            } else {
                let idx = entry.len();
                seen.insert(key, idx);
                entry.push((res.clone(), vec![atom.id], is_ligand(atom)));
            }
        }

        let mut focus_req: Option<ResidueKey> = None;
        let mut select_res_req: Option<(Vec<AtomId>, bool)> = None;
        let mut return_req = false;

        egui::TopBottomPanel::bottom("protein_sequence_bar")
            .resizable(true)
            .default_height(112.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if let Some(lbl) = &self.protein_view.focused_ligand_label {
                        ui.label(egui::RichText::new(format!("全貌 › {lbl} › 口袋")).strong());
                        if ui.small_button("返回全貌").clicked() {
                            return_req = true;
                        }
                        ui.separator();
                    }
                    ui.label(egui::RichText::new("配体快捷聚焦:").strong());
                    let mut any_lig = false;
                    for list in chains.values() {
                        for (res, _, is_lig) in list {
                            if *is_lig {
                                any_lig = true;
                                let btn_txt =
                                    format!("{} / {} {}", res.chain_id, res.res_name, res.res_seq);
                                if ui.small_button(btn_txt).clicked() {
                                    focus_req = Some(res.clone());
                                }
                            }
                        }
                    }
                    if !any_lig {
                        ui.small("无配体");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            self.protein_view.show_sequence_bar = false;
                        }
                        ui.checkbox(
                            &mut self.protein_view.show_noncovalent_lines,
                            "氢键/金属配位线",
                        );
                    });
                });
                ui.separator();

                if chains.is_empty() {
                    ui.small("当前结构不包含残基层级信息（适用于 PDB / mmCIF 蛋白复合物）。");
                } else {
                    let shift = ui.input(|i| i.modifiers.shift);
                    egui::ScrollArea::both()
                        .id_salt("seq_bar_scroll")
                        .show(ui, |ui| {
                            for (chain_id, residues) in &chains {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("Chain {chain_id}"))
                                            .strong()
                                            .monospace(),
                                    );
                                    for (res, ids, is_lig) in residues {
                                        let any_sel =
                                            ids.iter().any(|&id| self.selection.contains(id));
                                        let any_qm =
                                            ids.iter().any(|id| self.qmmm.qm_atoms.contains(id));
                                        let text = format!("{}{}", res.res_name, res.res_seq);
                                        let mut rich = egui::RichText::new(text).monospace();
                                        if any_qm {
                                            rich = rich.color(egui::Color32::from_rgb(70, 230, 255));
                                        } else if *is_lig {
                                            rich = rich.color(egui::Color32::from_rgb(255, 200, 90));
                                        }
                                        if ui.selectable_label(any_sel, rich).clicked() {
                                            select_res_req = Some((ids.clone(), shift));
                                        }
                                    }
                                });
                            }
                        });
                }
            });

        if return_req {
            self.return_to_overview();
        }
        if let Some(res) = focus_req {
            self.focus_pocket_on_residue(&res);
        }
        if let Some((ids, shift)) = select_res_req {
            if !shift {
                self.selection.clear();
            }
            for id in ids {
                if !self.selection.contains(id) {
                    self.selection.toggle(id);
                }
            }
            self.instances_dirty = true;
        }
    }

    /// Draw dashed non-covalent interaction lines (metal coordination < 2.65 Å and
    /// H-bond donor/acceptor N/O···N/O 2.45–3.35 Å) directly over the 3D viewport.
    pub fn draw_noncovalent_overlays(&self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.protein_view.show_noncovalent_lines {
            return;
        }
        let atoms = self.structure.atoms();
        if atoms.len() > 4000 {
            // Protect huge proteins when not focused; only inspect around selection/QM/ligands.
            return;
        }

        let bonded: HashSet<(AtomId, AtomId)> = self
            .structure
            .bonds
            .iter()
            .map(|b| if b.a < b.b { (b.a, b.b) } else { (b.b, b.a) })
            .collect();

        let painter = ui.painter_at(rect);
        for i in 0..atoms.len() {
            let a = &atoms[i];
            let a_metal = a.element.is_metal();
            let a_no = matches!(a.element, Element::N | Element::O | Element::S);
            if !a_metal && !a_no {
                continue;
            }
            for j in (i + 1)..atoms.len() {
                let b = &atoms[j];
                let b_metal = b.element.is_metal();
                let b_no = matches!(b.element, Element::N | Element::O | Element::S);
                if !(a_metal && b_no) && !(b_metal && a_no) && !(a_no && b_no) {
                    continue;
                }
                // Skip same-residue pairs for H-bonds
                if !a_metal && !b_metal && a.residue.is_some() && a.residue == b.residue {
                    continue;
                }
                let pair = if a.id < b.id {
                    (a.id, b.id)
                } else {
                    (b.id, a.id)
                };
                if bonded.contains(&pair) {
                    continue;
                }

                let d = a.position.distance(b.position);
                let color = if (a_metal || b_metal) && (1.6..=2.65).contains(&d) {
                    egui::Color32::from_rgb(80, 240, 190) // mint for metal coordination
                } else if !a_metal && !b_metal && (2.45..=3.35).contains(&d) {
                    egui::Color32::from_rgb(255, 225, 110) // warm yellow for H-bond
                } else {
                    continue;
                };

                if let (Some(pa), Some(pb)) = (
                    self.project_to_screen(a.position, rect),
                    self.project_to_screen(b.position, rect),
                ) {
                    draw_short_dash(&painter, pa, pb, color);
                    let mid = egui::pos2((pa.x + pb.x) * 0.5, (pa.y + pb.y) * 0.5 - 8.0);
                    painter.text(
                        mid,
                        egui::Align2::CENTER_CENTER,
                        format!("{d:.2} Å"),
                        egui::FontId::monospace(10.0),
                        color,
                    );
                }
            }
        }
    }
}

fn draw_short_dash(painter: &egui::Painter, a: egui::Pos2, b: egui::Pos2, color: egui::Color32) {
    let delta = b - a;
    let len = delta.length();
    if len < 1.0 {
        return;
    }
    let dir = delta / len;
    let mut t = 0.0_f32;
    while t < len {
        let p0 = a + dir * t;
        let p1 = a + dir * (t + 4.0).min(len);
        painter.line_segment([p0, p1], egui::Stroke::new(1.3_f32, color));
        t += 8.0;
    }
}
