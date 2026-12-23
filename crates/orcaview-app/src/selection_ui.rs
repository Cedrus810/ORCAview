//! Named selections and the preview of link atoms.

use std::collections::HashSet;
use std::path::Path;

use eframe::egui;
use orcaview_core::{link_atoms, AtomId, LinkAtom, NamedSelection, OrcaffBondLengths};

use crate::app::OrcaViewApp;

const LINK_COLOR: egui::Color32 = egui::Color32::from_rgb(120, 240, 255);

#[derive(Debug, Clone, Default)]
pub struct SelectionPanelState {
    pub show: bool,
    pub name_input: String,
}

#[derive(Debug, Clone, Default)]
pub struct LinkPreview {
    pub show: bool,
    /// Force field file the lengths below were read from.
    path: Option<String>,
    lengths: Option<OrcaffBondLengths>,
}

enum SelectionAction {
    Select,
    Add,
    Intersect,
    Subtract,
    Overwrite,
    Delete,
}

impl OrcaViewApp {
    pub fn draw_selection_panel(&mut self, ctx: &egui::Context) {
        if !self.selection_panel.show {
            return;
        }
        let mut open = true;
        let mut action: Option<(usize, SelectionAction)> = None;
        egui::Window::new("命名选择集")
            .open(&mut open)
            .resizable(true)
            .default_width(400.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(format!("当前选中 {} 个原子", self.selection.len()));
                    let any = !self.selection.is_empty();
                    if ui
                        .add_enabled(any, egui::Button::new("扩展到整残基"))
                        .clicked()
                    {
                        self.selection.expand_to_residues(&self.structure);
                        self.instances_dirty = true;
                    }
                    if ui.add_enabled(any, egui::Button::new("仅侧链")).clicked() {
                        self.selection.restrict_to_sidechains(&self.structure);
                        self.instances_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.selection_panel.name_input)
                            .desired_width(180.0)
                            .hint_text("名称，例如 活性位点"),
                    );
                    let name = self.selection_panel.name_input.trim().to_string();
                    let ready = !name.is_empty() && !self.selection.is_empty();
                    if ui
                        .add_enabled(ready, egui::Button::new("保存当前选择"))
                        .on_disabled_hover_text("需要先选中原子并填写名称")
                        .clicked()
                    {
                        self.save_named_selection(name);
                        self.selection_panel.name_input.clear();
                    }
                });
                ui.separator();
                if self.named_selections.is_empty() {
                    ui.small("还没有保存选择集。保存为 .orcaview.json 项目时会一并保存。");
                }
                egui::ScrollArea::vertical()
                    .id_salt("named_selection_scroll")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (i, named) in self.named_selections.iter().enumerate() {
                            let count = named.existing(&self.structure).len();
                            ui.horizontal(|ui| {
                                let label = format!("{}（{count}）", named.name);
                                let mut button = |text: &str, hint: &str, kind| {
                                    if ui.small_button(text).on_hover_text(hint).clicked() {
                                        action = Some((i, kind));
                                    }
                                };
                                button(&label, "选中这些原子", SelectionAction::Select);
                                button("并", "加入当前选择", SelectionAction::Add);
                                button("交", "只留下两者共有的原子", SelectionAction::Intersect);
                                button("差", "从当前选择中去掉", SelectionAction::Subtract);
                                button("更新", "改存为当前选择", SelectionAction::Overwrite);
                                button("删除", "只删除名称，不删原子", SelectionAction::Delete);
                            });
                        }
                    });
            });
        self.selection_panel.show = open;
        if let Some((index, action)) = action {
            self.apply_selection_action(index, action);
        }
    }

    /// Saving under an existing name replaces it.
    fn save_named_selection(&mut self, name: String) {
        let atoms = self.selection.ordered().to_vec();
        self.status_hint = format!("已保存选择集 {name}（{} 个原子）", atoms.len());
        match self.named_selections.iter_mut().find(|n| n.name == name) {
            Some(named) => named.atoms = atoms,
            None => self.named_selections.push(NamedSelection { name, atoms }),
        }
    }

    fn apply_selection_action(&mut self, index: usize, action: SelectionAction) {
        let atoms = self.named_selections[index].existing(&self.structure);
        let as_set = |atoms: &[AtomId]| atoms.iter().copied().collect::<HashSet<_>>();
        match action {
            SelectionAction::Select => self.selection.set(atoms),
            SelectionAction::Add => self.selection.extend(atoms),
            SelectionAction::Intersect => self.selection.retain_in(&as_set(&atoms)),
            SelectionAction::Subtract => self.selection.remove_all(&as_set(&atoms)),
            SelectionAction::Overwrite => {
                self.named_selections[index].atoms = self.selection.ordered().to_vec();
            }
            SelectionAction::Delete => {
                self.named_selections.remove(index);
            }
        }
        self.instances_dirty = true;
    }

    /// Link atoms for the current partition, using the bound ORCAFF file when it is readable.
    pub fn preview_link_atoms(&mut self) -> Vec<LinkAtom> {
        if self.link_preview.path != self.qmmm.orcaff_path {
            self.link_preview.path = self.qmmm.orcaff_path.clone();
            self.link_preview.lengths = self
                .qmmm
                .orcaff_path
                .as_ref()
                .and_then(|path| {
                    // The path in an input file is relative to that file.
                    let folder = self.file_io.current_path.as_deref().map(Path::new);
                    let beside = folder.and_then(Path::parent).map(|dir| dir.join(path));
                    std::fs::read_to_string(path)
                        .or_else(|err| beside.map_or(Err(err), std::fs::read_to_string))
                        .ok()
                })
                .map(|text| OrcaffBondLengths::parse(&text))
                .filter(|lengths| !lengths.is_empty());
        }
        link_atoms(&self.structure, &self.qmmm, self.link_preview.lengths.as_ref())
    }

    pub fn draw_link_atom_overlay(&mut self, ui: &egui::Ui, rect: egui::Rect) {
        if !self.link_preview.show || self.qmmm.qm_atoms.is_empty() {
            return;
        }
        let painter = ui.painter_at(rect);
        for link in self.preview_link_atoms() {
            let Some(qm) = self.structure.atom(link.qm_atom) else {
                continue;
            };
            if let (Some(from), Some(to)) = (
                self.project_to_screen(qm.position, rect),
                self.project_to_screen(link.position, rect),
            ) {
                painter.line_segment([from, to], egui::Stroke::new(3.0_f32, LINK_COLOR));
                painter.circle_filled(to, 8.0, LINK_COLOR);
                painter.text(
                    to,
                    egui::Align2::CENTER_CENTER,
                    "H",
                    egui::FontId::proportional(11.0),
                    egui::Color32::BLACK,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_selections_survive_a_project_round_trip() {
        let mut app = OrcaViewApp::new(None);
        let pdb = include_str!("../../../samples/mini_pocket.pdb");
        app.structure = orcaview_core::io::pdb::parse_pdb(pdb, "mini_pocket").unwrap();
        let ids: Vec<AtomId> = app.structure.atoms().iter().map(|a| a.id).collect();
        app.selection.set([ids[2], ids[0]]);
        app.save_named_selection("口袋".into());
        app.selection.set([ids[0], ids[1]]);
        app.apply_selection_action(0, SelectionAction::Intersect);
        assert_eq!(app.selection.ordered(), [ids[0]]);

        let path = std::env::temp_dir().join(format!("sel_{}.orcaview.json", std::process::id()));
        let path = path.to_str().unwrap().to_string();
        assert!(app.save_to_path(&path));
        app.structure.remove_atoms(&[ids[2]]);
        assert_eq!(app.named_selections[0].existing(&app.structure), [ids[0]]);

        app.open_path_in_place(&path, Vec::new());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(app.named_selections[0].name, "口袋");
        assert_eq!(app.named_selections[0].atoms, [ids[2], ids[0]]);
        assert_eq!(app.named_selections[0].existing(&app.structure).len(), 2);
    }
}
