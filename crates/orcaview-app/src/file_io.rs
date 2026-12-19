use std::path::{Path, PathBuf};

use eframe::egui;
use orcaview_core::{
    format_export_loss_warning, io, CameraSnapshot, ProjectFile, StructureVersion,
    PROJECT_SCHEMA_VERSION,
};
use orcaview_render::{QmmmViewScope, RenderPreset};

use crate::app::OrcaViewApp;

#[derive(Debug, Clone)]
pub enum PendingFileAction {
    NewBlank,
    OpenPath(String),
}

#[derive(Debug, Clone)]
pub struct FileIoState {
    pub current_path: Option<String>,
    pub saved_version: StructureVersion,
    pub recent_files: Vec<String>,
    pub show_open_dialog: bool,
    pub open_path_input: String,
    pub show_save_as_dialog: bool,
    pub save_path_input: String,
    pub pending_unsaved_action: Option<PendingFileAction>,
}

impl Default for FileIoState {
    fn default() -> Self {
        Self {
            current_path: None,
            saved_version: StructureVersion(1),
            recent_files: Vec::new(),
            show_open_dialog: false,
            open_path_input: String::new(),
            show_save_as_dialog: false,
            save_path_input: "./saved_molecule.xyz".into(),
            pending_unsaved_action: None,
        }
    }
}

impl FileIoState {
    pub fn record_recent(&mut self, path: &str) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return;
        }
        self.recent_files.retain(|p| p != trimmed);
        self.recent_files.insert(0, trimmed.to_string());
        self.recent_files.truncate(8);
    }
}

impl OrcaViewApp {
    pub fn has_unsaved_changes(&self) -> bool {
        self.structure.version != self.file_io.saved_version && self.structure.atom_count() > 0
    }

    /// Request opening a path or creating a blank canvas, prompting first if unsaved edits exist.
    pub fn request_file_action(&mut self, action: PendingFileAction) {
        if self.has_unsaved_changes() {
            self.file_io.pending_unsaved_action = Some(action);
        } else {
            self.execute_file_action(action);
        }
    }

    pub fn execute_file_action(&mut self, action: PendingFileAction) {
        let recent = self.file_io.recent_files.clone();
        let gpu_info = self.gpu_info.clone();
        match action {
            PendingFileAction::NewBlank => {
                *self = Self::new(None);
                self.gpu_info = gpu_info;
                self.file_io.recent_files = recent;
                self.show_builder_panel = true;
            }
            PendingFileAction::OpenPath(path) => {
                self.open_path_in_place(&path, recent);
                self.gpu_info = gpu_info;
            }
        }
    }

    /// Load any supported file (`.orcaview.json`, `.inp`, `.out`, `_trj.xyz`, `.cube`,
    /// `.xyz`, `.pdb`, `.cif`, `.mol2`) into the app while preserving recent-files history.
    pub fn open_path_in_place(&mut self, path: &str, mut recent: Vec<String>) {
        let p = Path::new(path);
        if !p.exists() {
            self.status_hint = format!("文件不存在或已移动: {path}");
            return;
        }

        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".orcaview.json") {
            match ProjectFile::load_from_path(p) {
                Ok(proj) => {
                    self.apply_project_file(proj, path);
                    self.file_io.recent_files = recent;
                    self.file_io.record_recent(path);
                }
                Err(err) => {
                    self.status_hint = format!("打开项目失败: {err}");
                }
            }
            return;
        }

        if lower.ends_with(".inp") {
            match std::fs::read_to_string(p) {
                Ok(content) => {
                    let stem = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("orca_job");
                    match io::orca_inp::parse_orca_inp(&content, stem, p.parent()) {
                        Ok(parsed) => {
                            *self = Self::new(None);
                            self.structure = parsed.structure;
                            self.orca_job = parsed.job;
                            self.qmmm = parsed.qmmm;
                            self.camera.frame_structure(&self.structure);
                            self.display = orcaview_render::default_display_for(&self.structure);
                            self.file_io.current_path = Some(path.to_string());
                            self.file_io.saved_version = self.structure.version;
                            self.file_io.save_path_input = path.to_string();
                            self.file_io.recent_files = recent;
                            self.file_io.record_recent(path);
                            self.show_job_setup = true;
                            self.instances_dirty = true;
                            self.status_hint = if parsed.notes.is_empty() {
                                format!(
                                    "已导入 ORCA .inp: {path} ({} atoms)",
                                    self.structure.atom_count()
                                )
                            } else {
                                format!("已导入 .inp（{}）", parsed.notes.join("; "))
                            };
                        }
                        Err(err) => {
                            self.status_hint = format!("ORCA .inp 解析失败: {err}");
                        }
                    }
                }
                Err(err) => {
                    self.status_hint = format!("读取失败: {err}");
                }
            }
            return;
        }

        // Delegate other formats to `Self::new` and preserve recent files list.
        let mut next = Self::new(Some(path.to_string()));
        recent.retain(|r| r != path);
        recent.insert(0, path.to_string());
        recent.truncate(8);
        next.file_io.recent_files = recent;
        next.file_io.current_path = Some(path.to_string());
        next.file_io.saved_version = next.structure.version;
        next.file_io.save_path_input = path.to_string();
        *self = next;
    }

    fn apply_project_file(&mut self, proj: ProjectFile, path: &str) {
        self.structure = proj.structure;
        self.camera = proj.camera.into_camera();
        self.selection = proj.selection;
        self.qmmm = proj.qmmm;
        self.orca_job = proj.orca_job;
        self.geometry_inspector.pinned = proj.pinned_measurements;
        self.display.preset = match proj.display_preset.as_str() {
            "Sticks" => RenderPreset::Sticks,
            "ThinSticks" => RenderPreset::ThinSticks,
            "QmmmLayered" => RenderPreset::QmmmLayered,
            _ => RenderPreset::BallAndStick,
        };
        self.display.scope = match proj.display_scope.as_str() {
            "QmAndPocket" => QmmmViewScope::QmAndPocket,
            "QmOnly" => QmmmViewScope::QmOnly,
            _ => QmmmViewScope::AllEnvironment,
        };
        self.display.show_solvent = proj.show_solvent;
        self.display.show_cartoon = proj.show_cartoon;
        self.file_io.current_path = Some(path.to_string());
        self.file_io.saved_version = self.structure.version;
        self.file_io.save_path_input = path.to_string();
        self.orca_results = None;
        self.surface_state = None;
        self.instances_dirty = true;
        self.status_hint = format!(
            "已恢复项目 {path} ({} atoms, QM {} 原子, {} 约束)",
            self.structure.atom_count(),
            self.qmmm.qm_atoms.len(),
            self.orca_job.constraints.len()
        );
    }

    /// Save to the current path (if writable format), otherwise open Save As dialog.
    pub fn save_current_or_prompt(&mut self) {
        if let Some(path) = self.file_io.current_path.clone() {
            let low = path.to_ascii_lowercase();
            if low.ends_with(".xyz")
                || low.ends_with(".pdb")
                || low.ends_with(".mol2")
                || low.ends_with(".inp")
                || low.ends_with(".orcaview.json")
            {
                self.save_to_path(&path);
                return;
            }
        }
        self.file_io.show_save_as_dialog = true;
    }

    pub fn save_to_path(&mut self, path_str: &str) {
        let trimmed = path_str.trim();
        if trimmed.is_empty() {
            self.status_hint = "请输入有效的保存路径".into();
            return;
        }
        let path = PathBuf::from(trimmed);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(err) = std::fs::create_dir_all(parent) {
                    self.status_hint = format!("创建目录失败: {err}");
                    return;
                }
            }
        }

        let lower = trimmed.to_ascii_lowercase();
        let write_res: std::io::Result<()> = if lower.ends_with(".orcaview.json") {
            let proj = ProjectFile {
                schema_version: PROJECT_SCHEMA_VERSION,
                structure: self.structure.clone(),
                camera: CameraSnapshot::from(&self.camera),
                selection: self.selection.clone(),
                qmmm: self.qmmm.clone(),
                orca_job: self.orca_job.clone(),
                pinned_measurements: self.geometry_inspector.pinned.clone(),
                display_preset: format!("{:?}", self.display.preset),
                display_scope: format!("{:?}", self.display.scope),
                show_solvent: self.display.show_solvent,
                show_cartoon: self.display.show_cartoon,
            };
            proj.save_to_path(&path)
        } else if lower.ends_with(".pdb") {
            std::fs::write(&path, io::pdb::write_pdb(&self.structure))
        } else if lower.ends_with(".mol2") {
            std::fs::write(&path, io::mol2::write_mol2(&self.structure))
        } else if lower.ends_with(".inp") {
            std::fs::write(
                &path,
                self.orca_job
                    .render_orca_input(&self.structure, &self.qmmm),
            )
        } else {
            // Default to XYZ
            std::fs::write(&path, io::xyz::write_xyz(&self.structure))
        };

        match write_res {
            Ok(()) => {
                self.file_io.current_path = Some(trimmed.to_string());
                self.file_io.saved_version = self.structure.version;
                self.file_io.record_recent(trimmed);
                self.status_hint = format!("已保存: {trimmed}");
            }
            Err(err) => {
                self.status_hint = format!("保存失败: {err}");
            }
        }
    }

    pub fn draw_file_dialogs(&mut self, ctx: &egui::Context) {
        // 1. Open File / Project modal window
        if self.file_io.show_open_dialog {
            let mut open = self.file_io.show_open_dialog;
            let mut confirmed_path: Option<String> = None;
            egui::Window::new("打开文件 / 项目")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(440.0)
                .show(ctx, |ui| {
                    ui.label("支持: .orcaview.json, .xyz, .pdb, .cif, .mol2, .inp, .out, _trj.xyz, .cube");
                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.file_io.open_path_input)
                                .desired_width(330.0)
                                .hint_text("输入文件路径，或直接拖入主窗口"),
                        );
                        if ui.button("打开").clicked()
                            || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            let p = self.file_io.open_path_input.trim().to_string();
                            if !p.is_empty() {
                                confirmed_path = Some(p);
                            }
                        }
                    });
                });
            self.file_io.show_open_dialog = open;
            if let Some(p) = confirmed_path {
                self.file_io.show_open_dialog = false;
                self.request_file_action(PendingFileAction::OpenPath(p));
            }
        }

        // 2. Save As / Export dialog with lossy-format warnings
        if self.file_io.show_save_as_dialog {
            let mut open = self.file_io.show_save_as_dialog;
            let mut do_save: Option<String> = None;
            egui::Window::new("保存 / 另存为")
                .open(&mut open)
                .collapsible(false)
                .resizable(true)
                .default_width(460.0)
                .show(ctx, |ui| {
                    ui.label("快速切换保存格式:");
                    ui.horizontal_wrapped(|ui| {
                        let stem = self.orca_job.sanitized_job_name();
                        for (label, ext) in [
                            ("完整项目 (.orcaview.json)", ".orcaview.json"),
                            ("XYZ 坐标 (.xyz)", ".xyz"),
                            ("PDB 蛋白 (.pdb)", ".pdb"),
                            ("MOL2 键级 (.mol2)", ".mol2"),
                            ("ORCA 输入 (.inp)", ".inp"),
                        ] {
                            if ui.small_button(label).clicked() {
                                self.file_io.save_path_input = format!("./{stem}{ext}");
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("路径");
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.file_io.save_path_input)
                                .desired_width(330.0),
                        );
                        if ui.button("保存").clicked()
                            || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                        {
                            do_save = Some(self.file_io.save_path_input.clone());
                        }
                    });

                    let ext = Path::new(self.file_io.save_path_input.trim())
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if let Some(warn) = format_export_loss_warning(&ext) {
                        ui.colored_label(egui::Color32::from_rgb(245, 200, 70), warn);
                    } else if self
                        .file_io
                        .save_path_input
                        .to_ascii_lowercase()
                        .ends_with(".orcaview.json")
                    {
                        ui.colored_label(
                            egui::Color32::from_rgb(100, 220, 130),
                            "✓ 无损保存：包含结构、稳定原子 ID、视角、选择、QM/MM 分区、画布标注与 ORCA Job Setup。",
                        );
                    }
                });
            self.file_io.show_save_as_dialog = open;
            if let Some(p) = do_save {
                self.file_io.show_save_as_dialog = false;
                self.save_to_path(&p);
            }
        }

        // 3. Unsaved-changes guard modal
        if let Some(pending) = self.file_io.pending_unsaved_action.clone() {
            let mut clear_pending = false;
            let mut execute_after = false;
            let mut open_save_first = false;
            egui::Window::new("未保存修改提醒")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("当前结构有未保存的修改，是否先保存？");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("先另存为...").clicked() {
                            open_save_first = true;
                            clear_pending = true;
                        }
                        if ui.button("放弃修改并继续").clicked() {
                            execute_after = true;
                            clear_pending = true;
                        }
                        if ui.button("取消").clicked() {
                            clear_pending = true;
                        }
                    });
                });
            if clear_pending {
                self.file_io.pending_unsaved_action = None;
            }
            if open_save_first {
                self.file_io.show_save_as_dialog = true;
            } else if execute_after {
                self.execute_file_action(pending);
            }
        }
    }
}
