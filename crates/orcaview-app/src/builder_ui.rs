use eframe::egui;
use glam::Vec3;
use orcaview_core::{
    add_missing_hydrogens, add_single_atom, attach_fragment, mirror_atoms,
    rotate_atoms_around_centroid, translate_atoms, AtomId, BondOrder, EditDelta, Element,
    FragmentPreset,
};

use crate::app::OrcaViewApp;

/// Clickable periodic table; returns the element picked in this frame.
pub fn periodic_table(ui: &mut egui::Ui) -> Option<Element> {
    const CELL: egui::Vec2 = egui::vec2(28.0, 24.0);
    let mut cells = [[None; 18]; 9];
    for el in Element::all() {
        let (row, col) = el.table_position();
        cells[row][col] = Some(el);
    }
    let mut picked = None;
    egui::Grid::new("periodic_table")
        .spacing([2.0, 2.0])
        .min_col_width(CELL.x)
        .show(ui, |ui| {
            for row in cells {
                for cell in row {
                    let Some(el) = cell else {
                        ui.label("");
                        continue;
                    };
                    let [r, g, b] = el.cpk_color();
                    let fill = egui::Color32::from_rgb(
                        (r * 255.0) as u8,
                        (g * 255.0) as u8,
                        (b * 255.0) as u8,
                    );
                    let dark = 0.299 * r + 0.587 * g + 0.114 * b < 0.5;
                    let ink = if dark { egui::Color32::WHITE } else { egui::Color32::BLACK };
                    let text = egui::RichText::new(el.symbol()).color(ink);
                    let button = egui::Button::new(text).fill(fill).min_size(CELL);
                    if ui.add(button).on_hover_text(format!("Z = {}", el.0)).clicked() {
                        picked = Some(el);
                    }
                }
                ui.end_row();
            }
        });
    picked
}

impl OrcaViewApp {
    /// Delete the given atoms with full Undo/Redo support.
    pub fn delete_atoms_undoable(&mut self, ids: &[AtomId]) {
        if ids.is_empty() {
            return;
        }
        let before = self.structure.clone();
        let removed = self.structure.remove_atoms(ids);
        if removed > 0 {
            let after = self.structure.clone();
            self.undo.push(EditDelta::ReplaceStructure {
                label: format!("删除 {removed} 个原子"),
                before,
                after,
            });
            for &id in ids {
                self.qmmm.qm_atoms.remove(&id);
                self.qmmm.active_atoms.remove(&id);
            }
            self.selection.clear();
            self.instances_dirty = true;
            self.status_hint = format!("已删除 {removed} 个原子 (Ctrl+Z 可撤销)");
        }
    }

    /// Auto-add missing hydrogens to selected atoms (or whole molecule if nothing selected).
    pub fn auto_add_hydrogens_undoable(&mut self) {
        let before = self.structure.clone();
        let subset = if self.selection.is_empty() {
            None
        } else {
            Some(self.selection.ordered().to_vec())
        };
        let added = add_missing_hydrogens(&mut self.structure, subset.as_deref());
        if added > 0 {
            let after = self.structure.clone();
            self.undo.push(EditDelta::ReplaceStructure {
                label: format!("自动补氢 (+{added} H)"),
                before,
                after,
            });
            self.instances_dirty = true;
            self.status_hint = format!("已自动补全 {added} 个氢原子");
        } else {
            self.status_hint = "所选范围无需补氢（价态已饱和）".into();
        }
    }

    /// Attach a functional group or ring fragment to the first selected atom (or freely if none).
    pub fn attach_fragment_undoable(&mut self, preset: FragmentPreset) {
        let before = self.structure.clone();
        let was_empty = before.atom_count() == 0;
        let target = self.selection.ordered().first().copied();
        let created = attach_fragment(&mut self.structure, target, preset);
        if !created.is_empty() {
            let after = self.structure.clone();
            self.undo.push(EditDelta::ReplaceStructure {
                label: format!("添加片段 {}", preset.label()),
                before,
                after,
            });
            if was_empty {
                self.camera.frame_structure(&self.structure);
            }
            self.selection.clear();
            self.instances_dirty = true;
            self.status_hint = format!("已添加 {} ({} 原子)", preset.label(), created.len());
        }
    }

    /// Add a single atom freely or bonded to the selected atom.
    pub fn add_element_undoable(&mut self, element: Element) {
        let before = self.structure.clone();
        let was_empty = before.atom_count() == 0;
        let target = self.selection.ordered().first().copied();
        let new_id = add_single_atom(&mut self.structure, target, element);
        let after = self.structure.clone();
        self.undo.push(EditDelta::ReplaceStructure {
            label: format!("添加原子 {}", element.symbol()),
            before,
            after,
        });
        if was_empty {
            self.camera.frame_structure(&self.structure);
        }
        self.selection.select_single(new_id);
        self.instances_dirty = true;
        self.status_hint = format!("已添加 {}", element.symbol());
    }

    /// Set bond order (or remove bond if `order = None`) between the two selected atoms.
    pub fn edit_bond_between_selected(&mut self, order: Option<BondOrder>) {
        let &[a, b] = self.selection.ordered() else {
            return;
        };
        let before = self.structure.clone();
        let changed = match order {
            Some(ord) => self.structure.set_or_add_bond(a, b, ord),
            None => self.structure.remove_bond(a, b),
        };
        if changed {
            let after = self.structure.clone();
            let label = match order {
                Some(ord) => format!("设置键级 {ord:?}"),
                None => "断开化学键".into(),
            };
            self.undo.push(EditDelta::ReplaceStructure {
                label: label.clone(),
                before,
                after,
            });
            self.instances_dirty = true;
            self.status_hint = label;
        }
    }

    pub fn draw_builder_panel(&mut self, ctx: &egui::Context) {
        if !self.show_builder_panel {
            return;
        }

        let mut open = self.show_builder_panel;
        egui::Window::new("分子建模 (Builder)")
            .open(&mut open)
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                let target_hint = match self.selection.ordered() {
                    [] => "未选原子：点击将在画布放置新分子/片段".to_string(),
                    &[a] => {
                        if let Some(atom) = self.structure.atom(a) {
                            let idx = self.structure.orca_index(a).unwrap_or(0);
                            if atom.element == Element::H {
                                format!("已选 H #{idx}：接片段将替换该氢并沿键方向生长")
                            } else {
                                format!("已选 {} #{idx}：将沿空余配位方向延伸连接", atom.element.symbol())
                            }
                        } else {
                            String::new()
                        }
                    }
                    many => format!("已选 {} 个原子", many.len()),
                };
                ui.small(target_hint);
                ui.separator();

                ui.label(egui::RichText::new("添加元素").strong());
                ui.horizontal_wrapped(|ui| {
                    for el in [
                        Element::C,
                        Element::N,
                        Element::O,
                        Element::H,
                        Element::S,
                        Element::P,
                        Element::F,
                        Element::CL,
                        Element::BR,
                        Element::FE,
                        Element::ZN,
                    ] {
                        if ui.button(el.symbol()).clicked() {
                            self.add_element_undoable(el);
                        }
                    }
                    ui.menu_button("周期表…", |ui| {
                        if let Some(el) = periodic_table(ui) {
                            self.add_element_undoable(el);
                            ui.close_menu();
                        }
                    });
                });

                ui.separator();
                ui.label(egui::RichText::new("官能团与环系片段").strong());
                ui.horizontal_wrapped(|ui| {
                    for &preset in FragmentPreset::ALL {
                        if ui.button(preset.label()).clicked() {
                            self.attach_fragment_undoable(preset);
                        }
                    }
                });

                ui.separator();
                ui.label(egui::RichText::new("拓扑与补氢").strong());
                ui.horizontal_wrapped(|ui| {
                    if ui.button("一键补氢 (+H)").clicked() {
                        self.auto_add_hydrogens_undoable();
                    }
                    if ui
                        .add_enabled(!self.selection.is_empty(), egui::Button::new("删除选中 (Del)"))
                        .clicked()
                    {
                        let ids = self.selection.ordered().to_vec();
                        self.delete_atoms_undoable(&ids);
                    }
                });

                if self.selection.len() == 2 {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("双原子成键:");
                        if ui.small_button("单键").clicked() {
                            self.edit_bond_between_selected(Some(BondOrder::Single));
                        }
                        if ui.small_button("双键").clicked() {
                            self.edit_bond_between_selected(Some(BondOrder::Double));
                        }
                        if ui.small_button("三键").clicked() {
                            self.edit_bond_between_selected(Some(BondOrder::Triple));
                        }
                        if ui.small_button("芳香键").clicked() {
                            self.edit_bond_between_selected(Some(BondOrder::Aromatic));
                        }
                        if ui.small_button("断键").clicked() {
                            self.edit_bond_between_selected(None);
                        }
                    });
                }

                ui.separator();
                let scope_lbl = if self.selection.is_empty() {
                    "整体分子变换"
                } else {
                    "已选片段变换"
                };
                ui.label(egui::RichText::new(scope_lbl).strong());
                ui.horizontal_wrapped(|ui| {
                    ui.label("旋转:");
                    for (lbl, axis, deg) in [
                        ("X+15°", Vec3::X, 15.0_f32),
                        ("Y+15°", Vec3::Y, 15.0_f32),
                        ("Z+15°", Vec3::Z, 15.0_f32),
                        ("Z+90°", Vec3::Z, 90.0_f32),
                    ] {
                        if ui.small_button(lbl).clicked() {
                            let ids = self.selection.ordered().to_vec();
                            let moves =
                                rotate_atoms_around_centroid(&mut self.structure, &ids, axis, deg);
                            if !moves.is_empty() {
                                self.undo.push(EditDelta::MoveAtoms {
                                    label: format!("旋转 {lbl}"),
                                    moves,
                                });
                                self.instances_dirty = true;
                            }
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("平移 (0.5Å):");
                    for (lbl, delta) in [
                        ("+X", Vec3::new(0.5, 0.0, 0.0)),
                        ("-X", Vec3::new(-0.5, 0.0, 0.0)),
                        ("+Y", Vec3::new(0.0, 0.5, 0.0)),
                        ("-Y", Vec3::new(0.0, -0.5, 0.0)),
                        ("+Z", Vec3::new(0.0, 0.0, 0.5)),
                        ("-Z", Vec3::new(0.0, 0.0, -0.5)),
                    ] {
                        if ui.small_button(lbl).clicked() {
                            let ids = self.selection.ordered().to_vec();
                            let moves = translate_atoms(&mut self.structure, &ids, delta);
                            if !moves.is_empty() {
                                self.undo.push(EditDelta::MoveAtoms {
                                    label: format!("平移 {lbl}"),
                                    moves,
                                });
                                self.instances_dirty = true;
                            }
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("镜像 / 手性翻转:");
                    for (lbl, normal) in [("X 平面", Vec3::X), ("Y 平面", Vec3::Y), ("Z 平面", Vec3::Z)]
                    {
                        if ui.small_button(lbl).clicked() {
                            let ids = self.selection.ordered().to_vec();
                            let moves = mirror_atoms(&mut self.structure, &ids, normal);
                            if !moves.is_empty() {
                                self.undo.push(EditDelta::MoveAtoms {
                                    label: format!("镜像翻转 ({lbl})"),
                                    moves,
                                });
                                self.instances_dirty = true;
                                self.status_hint = format!("已完成 {lbl} 镜像/手性翻转");
                            }
                        }
                    }
                });
            });

        self.show_builder_panel = open;
    }
}
