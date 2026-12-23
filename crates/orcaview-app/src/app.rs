use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use eframe::egui;
use eframe::egui_wgpu;
use glam::{Vec2, Vec3};
use orcaview_core::{
    camera::pick_atom_with, hill_formula, io, parse_selection_query, AtomId, BondOrder,
    CompoundWorkflow, EditDelta, Element, FragmentPreset, GeomEditKind, GeomEditSession,
    Measurement, NamedSelection, OrcaJobSpec, OrcaQmmmJobSpec, QmmmPartition, Selection, SelectionQuery, Structure,
    TrackballCamera, UndoStack,
};
use orcaview_render::{
    build_cartoon_mesh, build_styled_scene, default_display_for, AtomInstance, BondInstance,
    CameraUniform, ColorMode, DisplaySettings, IsoVertex, QmmmViewScope, RenderPreset,
    RibbonVertex, SceneGpuResources,
};

use crate::builder_ui::periodic_table;
use crate::file_io::{resolve_input_path, FileIoState, PendingFileAction};
use crate::file_picker::PendingPicker;
use crate::geometry_ui::GeometryInspectorState;
use crate::input::{GestureAction, PointerGesture, ViewportButton};
use crate::job_setup::JobSetupTab;
use crate::protein_ui::ProteinViewState;
use crate::render_export::{PendingPngExport, RenderExportSettings};
use crate::results::{ResultsTab, ResultsViewState};
use crate::selection_ui::{LinkPreview, SelectionPanelState};
use crate::surface_ui::SurfaceViewState;
use crate::worker_ui::{CleanState, WorkerHost};

struct ViewportRenderCallback {
    width: u32,
    height: u32,
    camera: CameraUniform,
    clear_color: [f64; 4],
    atoms: Option<Vec<AtomInstance>>,
    bonds: Option<Vec<BondInstance>>,
    ribbon: Option<(Vec<RibbonVertex>, Vec<u32>)>,
    isosurface: Option<(Vec<IsoVertex>, Vec<u32>)>,
    pending_export: Option<PendingPngExport>,
}

impl egui_wgpu::CallbackTrait for ViewportRenderCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen_descriptor: &egui_wgpu::ScreenDescriptor,
        egui_encoder: &mut wgpu::CommandEncoder,
        callback_resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(gpu) = callback_resources.get_mut::<SceneGpuResources>() {
            let ribbon_ref = self
                .ribbon
                .as_ref()
                .map(|(v, i)| (v.as_slice(), i.as_slice()));
            let iso_ref = self
                .isosurface
                .as_ref()
                .map(|(v, i)| (v.as_slice(), i.as_slice()));
            gpu.prepare_and_render(
                device,
                queue,
                egui_encoder,
                self.width,
                self.height,
                &self.camera,
                self.clear_color,
                self.atoms.as_deref(),
                self.bonds.as_deref(),
                ribbon_ref,
                iso_ref,
            );
            if let Some(exp) = &self.pending_export {
                let ov_opt = if exp.overlays.is_empty() {
                    None
                } else {
                    Some((&exp.raw_camera, exp.overlays.as_slice()))
                };
                let res = gpu
                    .render_offscreen_png(
                        device,
                        queue,
                        exp.width,
                        exp.height,
                        &exp.camera,
                        exp.clear_color,
                        ov_opt,
                        &exp.output_path,
                    )
                    .map(|()| {
                        format!(
                            "已导出 {}×{} PNG: {}",
                            exp.width,
                            exp.height,
                            exp.output_path.display()
                        )
                    });
                if let Ok(mut slot) = exp.result_slot.lock() {
                    *slot = Some(res);
                }
            }
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        callback_resources: &egui_wgpu::CallbackResources,
    ) {
        if let Some(gpu) = callback_resources.get::<SceneGpuResources>() {
            gpu.blit(render_pass);
        }
    }
}

#[derive(Debug, Clone)]
pub struct GpuDiagnosticsInfo {
    pub adapter_name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

impl Default for GpuDiagnosticsInfo {
    fn default() -> Self {
        Self {
            adapter_name: "Unknown".into(),
            backend: "Unknown".into(),
            device_type: "Unknown".into(),
            driver: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
struct ContextMenuState {
    screen_pos: egui::Pos2,
    /// Temporary target if user right-clicked an unselected atom (never modifies `selection`).
    temp_atom: Option<AtomId>,
}

pub struct OrcaViewApp {
    pub structure: Structure,
    pub selection: Selection,
    pub qmmm: QmmmPartition,
    pub orca_job: OrcaJobSpec,
    pub qmmm_job: OrcaQmmmJobSpec,
    pub compound_workflow: CompoundWorkflow,
    pub undo: UndoStack,
    pub camera: TrackballCamera,
    pub display: DisplaySettings,

    pub instances_dirty: bool,

    // UI transient state (never mutates calculation sets).
    pub gesture: PointerGesture,
    pub hovered_atom: Option<AtomId>,
    context_menu: Option<ContextMenuState>,
    pub geom_edit: Option<GeomEditSession>,
    pub show_qmmm_panel: bool,
    pub show_qmmm_job_generator: bool,
    pub show_compound_panel: bool,
    pub show_job_setup: bool,
    pub job_setup_tab: JobSetupTab,
    pub job_export_dir: String,
    pub orca_results: Option<ResultsViewState>,
    pub show_results_panel: bool,
    pub show_builder_panel: bool,
    pub geometry_inspector: GeometryInspectorState,
    pub show_geometry_panel: bool,
    pub file_io: FileIoState,
    /// Native Open/Save As picker that is open on its background thread.
    pub pending_picker: Option<PendingPicker>,
    pub protein_view: ProteinViewState,
    pub surface_state: Option<SurfaceViewState>,
    pub show_surface_panel: bool,
    pub render_export: RenderExportSettings,
    pub show_render_export: bool,
    pub pending_png_export: Option<PendingPngExport>,
    pub export_result_slot: Arc<Mutex<Option<Result<String, String>>>>,
    pub pocket_radius_angstrom: f32,
    pub pocket_by_residue: bool,
    pub pocket_exclude_solvent: bool,
    pub pocket_preview_active: bool,
    pub pocket_preview_atoms: HashSet<AtomId>,
    pub query_input: String,
    pub show_qmmm_input_preview: bool,
    pub orcaff_input_buf: String,
    pub orcaff_check_status: Option<String>,
    pub show_diagnostics: bool,
    pub worker: WorkerHost,
    pub clean: CleanState,
    pub named_selections: Vec<NamedSelection>,
    pub selection_panel: SelectionPanelState,
    pub link_preview: LinkPreview,
    pub gpu_info: GpuDiagnosticsInfo,
    pub last_frame_ms: f32,
    pub status_hint: String,
}

impl OrcaViewApp {
    pub fn new(initial_path: Option<String>) -> Self {
        let initial_path = initial_path.map(|path| resolve_input_path(&path));
        let mut structure = Structure::new("Untitled");
        let mut status_hint =
            "拖入 XYZ / MOL2 / PDB / ORCA .out 文件开始，或从 File 菜单打开样例".to_string();
        let mut orca_job = OrcaJobSpec::default();
        let mut qmmm_job = OrcaQmmmJobSpec::default();
        let mut orca_results: Option<ResultsViewState> = None;
        let mut show_results_panel = false;
        let mut surface_state: Option<SurfaceViewState> = None;
        let mut show_surface_panel = false;
        let mut render_export = RenderExportSettings::default();
        let mut file_io = FileIoState::default();
        if let Some(ref p) = initial_path {
            file_io.current_path = Some(p.clone());
            file_io.save_path_input = p.clone();
            file_io.record_recent(p);
        }

        if let Some(path) = initial_path {
            if let Some(stem) = std::path::Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
            {
                if !stem.is_empty() {
                    orca_job.job_name = stem.to_string();
                    qmmm_job.job_name = format!("{stem}_qmmm");
                    render_export.output_path = format!("./exports/{stem}.png");
                }
            }
            if let Some(fname) = std::path::Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
            {
                if fname.to_ascii_lowercase().ends_with(".pdb") {
                    orca_job.external_pdb_name = fname.to_string();
                }
            }
            if let Ok(content) = std::fs::read_to_string(&path) {
                let lower = path.to_ascii_lowercase();
                if lower.ends_with(".out") {
                    match io::orca_out::parse_orca_out(&content, &path) {
                        Ok(res) => {
                            let mut state = ResultsViewState::from_result(res);
                            state.source_path = Some(path.clone());
                            if let Some(frame) = state.result.frames.get(state.current_frame) {
                                structure = frame.structure.clone();
                            }
                            status_hint = format!(
                                "已载入 ORCA 结果 {path} ({} 帧, {} 振动模式)",
                                state.result.frames.len(),
                                state.result.vibrations.len()
                            );
                            orca_results = Some(state);
                            show_results_panel = true;
                        }
                        Err(err) => {
                            status_hint = format!("ORCA .out 解析失败: {err}");
                        }
                    }
                } else if lower.ends_with("_trj.xyz") {
                    match io::orca_out::parse_orca_trj_xyz(&content, &path) {
                        Ok(res) => {
                            let state = ResultsViewState::from_result(res);
                            if let Some(frame) = state.result.frames.get(state.current_frame) {
                                structure = frame.structure.clone();
                            }
                            status_hint = format!(
                                "已载入 ORCA 轨迹 {path} ({} 帧)",
                                state.result.frames.len()
                            );
                            orca_results = Some(state);
                            show_results_panel = true;
                        }
                        Err(err) => {
                            status_hint = format!("ORCA 轨迹解析失败: {err}");
                        }
                    }
                } else if lower.ends_with(".cube") || lower.ends_with(".cub") {
                    match io::cube::parse_cube(&content, &path) {
                        Ok(cube) => {
                            structure = cube.structure.clone();
                            status_hint = format!(
                                "已载入 Cube 轨道/密度 {path} ({}×{}×{})",
                                cube.dims[0], cube.dims[1], cube.dims[2]
                            );
                            surface_state = Some(SurfaceViewState::from_cube(cube));
                            show_surface_panel = true;
                        }
                        Err(err) => {
                            status_hint = format!("Cube 解析失败: {err}");
                        }
                    }
                } else {
                    let parsed = if lower.ends_with(".cif") || lower.ends_with(".mmcif") {
                        io::mmcif::parse_mmcif(&content, &path)
                    } else if lower.ends_with(".pdb") {
                        io::pdb::parse_pdb(&content, &path)
                    } else if lower.ends_with(".mol2") {
                        io::mol2::parse_mol2(&content)
                    } else {
                        io::xyz::parse_xyz(&content)
                    };
                    match parsed {
                        Ok(s) => {
                            status_hint = format!("已载入 {path} ({} atoms)", s.atom_count());
                            structure = s;
                        }
                        Err(err) => {
                            status_hint = format!("打开失败: {err}");
                        }
                    }
                }
            }
        }

        let mut camera = TrackballCamera::default();
        camera.frame_structure(&structure);
        let display = default_display_for(&structure);

        file_io.saved_version = structure.version;

        Self {
            structure,
            selection: Selection::default(),
            qmmm: QmmmPartition::new(),
            orca_job,
            qmmm_job,
            compound_workflow: CompoundWorkflow::default(),
            undo: UndoStack::default(),
            camera,
            display,
            instances_dirty: true,
            gesture: PointerGesture::Idle,
            hovered_atom: None,
            context_menu: None,
            geom_edit: None,
            show_qmmm_panel: false,
            show_qmmm_job_generator: false,
            show_compound_panel: false,
            show_job_setup: false,
            job_setup_tab: JobSetupTab::Method,
            job_export_dir: "./orca_jobs".into(),
            orca_results,
            show_results_panel,
            show_builder_panel: false,
            geometry_inspector: GeometryInspectorState::default(),
            show_geometry_panel: false,
            file_io,
            pending_picker: None,
            protein_view: ProteinViewState::default(),
            surface_state,
            show_surface_panel,
            render_export,
            show_render_export: false,
            pending_png_export: None,
            export_result_slot: Arc::new(Mutex::new(None)),
            pocket_radius_angstrom: 5.0,
            pocket_by_residue: true,
            pocket_exclude_solvent: true,
            pocket_preview_active: false,
            pocket_preview_atoms: HashSet::new(),
            query_input: "byres around 4.5 ligand and not solvent".into(),
            show_qmmm_input_preview: false,
            orcaff_input_buf: String::new(),
            orcaff_check_status: None,
            show_diagnostics: false,
            worker: WorkerHost::default(),
            clean: CleanState::default(),
            named_selections: Vec::new(),
            selection_panel: SelectionPanelState::default(),
            link_preview: LinkPreview::default(),
            gpu_info: GpuDiagnosticsInfo::default(),
            last_frame_ms: 0.0,
            status_hint,
        }
    }

    fn cancel_geom_edit(&mut self) {
        if let Some(session) = self.geom_edit.take() {
            session.restore(&mut self.structure);
            self.instances_dirty = true;
            self.status_hint = "已取消几何预览".into();
        }
    }

    fn commit_geom_edit(&mut self) {
        if let Some(session) = self.geom_edit.take() {
            let label = session.label();
            let delta = session.into_undo_delta(&self.structure);
            self.undo.push(delta);
            self.instances_dirty = true;
            self.status_hint = format!("已提交: {label}");
        }
    }

    fn start_geom_edit(&mut self, kind: GeomEditKind) {
        self.cancel_geom_edit();
        match GeomEditSession::start(&self.structure, kind, true) {
            Ok(session) => {
                self.status_hint = format!("正在{}（Esc 取消，Enter 确认）", session.label());
                self.geom_edit = Some(session);
                self.instances_dirty = true;
            }
            Err(err) => {
                self.status_hint = format!("{err}");
            }
        }
    }

    fn handle_esc(&mut self) {
        // Layered dismissal: context menu -> active geometry preview -> floating panels -> selection.
        if self.context_menu.is_some() {
            self.context_menu = None;
        } else if self.geom_edit.is_some() {
            self.cancel_geom_edit();
        } else if self.show_diagnostics {
            self.show_diagnostics = false;
        } else if self.show_render_export {
            self.show_render_export = false;
        } else if self.show_surface_panel {
            self.show_surface_panel = false;
        } else if self.show_geometry_panel {
            self.show_geometry_panel = false;
        } else if self.show_builder_panel {
            self.show_builder_panel = false;
        } else if self.show_results_panel {
            self.stop_vibration_animation();
            self.show_results_panel = false;
        } else if self.show_compound_panel {
            self.show_compound_panel = false;
        } else if self.show_qmmm_job_generator {
            self.show_qmmm_job_generator = false;
        } else if self.show_qmmm_panel {
            self.show_qmmm_panel = false;
        } else if self.show_job_setup {
            self.show_job_setup = false;
        } else if !self.selection.is_empty() {
            self.selection.clear();
            self.instances_dirty = true;
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.handle_esc();
        }
        if self.geom_edit.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.commit_geom_edit();
        }
        if !self.selection.is_empty()
            && ctx.input(|i| {
                i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace)
            })
        {
            self.cancel_geom_edit();
            let ids = self.selection.ordered().to_vec();
            self.delete_atoms_undoable(&ids);
        }
        let cmd_s = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S));
        if cmd_s {
            if ctx.input(|i| i.modifiers.shift) {
                self.start_save_as_picker();
            } else {
                self.save_current_or_prompt();
            }
        }
        let cmd_o = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O));
        if cmd_o {
            self.start_open_picker();
        }
        let cmd_z = ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z));
        let shift = ctx.input(|i| i.modifiers.shift);
        if cmd_z {
            self.cancel_geom_edit();
            if shift {
                if self.undo.redo(&mut self.structure, &mut self.qmmm) {
                    self.instances_dirty = true;
                }
            } else if self.undo.undo(&mut self.structure, &mut self.qmmm) {
                self.instances_dirty = true;
            }
        }
    }

    fn draw_menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("新建空白画布").clicked() {
                        self.request_file_action(PendingFileAction::NewBlank);
                        ui.close_menu();
                    }
                    if ui.button("打开文件 / 项目... (Ctrl+O)").clicked() {
                        self.start_open_picker();
                        ui.close_menu();
                    }
                    if ui.button("保存 (Ctrl+S)").clicked() {
                        self.save_current_or_prompt();
                        ui.close_menu();
                    }
                    if ui.button("另存为... (Ctrl+Shift+S)").clicked() {
                        self.start_save_as_picker();
                        ui.close_menu();
                    }
                    let recents = self.file_io.recent_files.clone();
                    ui.menu_button("最近打开", |ui| {
                        if recents.is_empty() {
                            ui.label("暂无记录");
                        } else {
                            for p in recents {
                                if ui.button(&p).clicked() {
                                    self.request_file_action(PendingFileAction::OpenPath(p));
                                    ui.close_menu();
                                }
                            }
                        }
                    });
                    ui.separator();
                    if ui.button("Load Sample: Butane (.xyz)").clicked() {
                        self.request_file_action(PendingFileAction::OpenPath(
                            "samples/butane.xyz".into(),
                        ));
                        ui.close_menu();
                    }
                    if ui.button("Load Sample: Helix Pocket (.pdb)").clicked() {
                        self.request_file_action(PendingFileAction::OpenPath(
                            "samples/helix_pocket.pdb".into(),
                        ));
                        ui.close_menu();
                    }
                    if ui.button("Load Sample: Mini Pocket (.pdb)").clicked() {
                        self.request_file_action(PendingFileAction::OpenPath(
                            "samples/mini_pocket.pdb".into(),
                        ));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Load Sample: Butane Opt+Freq (.out)").clicked() {
                        self.request_file_action(PendingFileAction::OpenPath(
                            "samples/butane_opt_freq.out".into(),
                        ));
                        ui.close_menu();
                    }
                    if ui.button("Load Sample: H₂O HOMO Orbital (.cube)").clicked() {
                        self.request_file_action(PendingFileAction::OpenPath(
                            "samples/h2o_homo.cube".into(),
                        ));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("导出高分辨率 PNG...").clicked() {
                        self.show_render_export = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("Edit", |ui| {
                    if ui
                        .add_enabled(self.undo.can_undo(), egui::Button::new("Undo (Ctrl+Z)"))
                        .clicked()
                    {
                        self.cancel_geom_edit();
                        self.undo.undo(&mut self.structure, &mut self.qmmm);
                        self.instances_dirty = true;
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(
                            self.undo.can_redo(),
                            egui::Button::new("Redo (Ctrl+Shift+Z)"),
                        )
                        .clicked()
                    {
                        self.cancel_geom_edit();
                        self.undo.redo(&mut self.structure, &mut self.qmmm);
                        self.instances_dirty = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("命名选择集...").clicked() {
                        self.selection_panel.show = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("View", |ui| {
                    if ui.button("Center & Fit").clicked() {
                        self.camera.frame_structure(&self.structure);
                        ui.close_menu();
                    }
                    let proj_lbl = if self.camera.orthographic {
                        "切换为透视投影 (Perspective)"
                    } else {
                        "切换为正交投影 (Orthographic)"
                    };
                    if ui.button(proj_lbl).clicked() {
                        self.camera.orthographic = !self.camera.orthographic;
                        ui.close_menu();
                    }
                    if ui
                        .checkbox(&mut self.protein_view.show_sequence_bar, "蛋白序列与配体栏")
                        .changed()
                    {
                        ui.close_menu();
                    }
                    if ui
                        .checkbox(
                            &mut self.protein_view.show_noncovalent_lines,
                            "显示氢键与金属配位线",
                        )
                        .changed()
                    {
                        ui.close_menu();
                    }
                    ui.separator();
                    self.draw_display_controls(ui);
                    ui.separator();
                    if ui.button("渲染器与图片导出...").clicked() {
                        self.show_render_export = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("Calculate", |ui| {
                    if ui.button("Job Setup...").clicked() {
                        self.show_job_setup = true;
                        ui.close_menu();
                    }
                    if ui.button("QM/MM 分区...").clicked() {
                        self.show_qmmm_panel = true;
                        ui.close_menu();
                    }
                    if ui.button("QM/MM 任务生成器...").clicked() {
                        self.show_qmmm_job_generator = true;
                        ui.close_menu();
                    }
                    if ui.button("%compound 循环/脚本工作流...").clicked() {
                        self.show_compound_panel = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("Results", |ui| {
                    if ui.button("Optimization / Scan...").clicked() {
                        self.show_results_panel = true;
                        if let Some(r) = self.orca_results.as_mut() {
                            r.tab = ResultsTab::Trajectory;
                        }
                        ui.close_menu();
                    }
                    if ui.button("Frequencies / Vibration...").clicked() {
                        self.show_results_panel = true;
                        if let Some(r) = self.orca_results.as_mut() {
                            r.tab = ResultsTab::Frequencies;
                        }
                        ui.close_menu();
                    }
                    if ui.button("分子轨道...").clicked() {
                        self.show_results_panel = true;
                        if let Some(r) = self.orca_results.as_mut() {
                            r.tab = ResultsTab::Orbitals;
                        }
                        ui.close_menu();
                    }
                    if ui.button("Orbitals / Surfaces (.cube)...").clicked() {
                        self.show_surface_panel = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("Tools", |ui| {
                    if ui.button("几何测量与键数统计...").clicked() {
                        self.show_geometry_panel = true;
                        ui.close_menu();
                    }
                    if ui.button("Clean Geometry...").clicked() {
                        self.clean.show = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("Help", |ui| {
                    if ui.button("Diagnostics...").clicked() {
                        self.show_diagnostics = true;
                        ui.close_menu();
                    }
                });
            });
        });
    }

    fn draw_toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            // Wrapped, so a narrow window grows a second row instead of clipping buttons.
            ui.horizontal_wrapped(|ui| {
                if ui.button("居中").clicked() {
                    self.camera.frame_structure(&self.structure);
                }
                ui.separator();
                if ui
                    .add_enabled(self.undo.can_undo(), egui::Button::new("撤销"))
                    .clicked()
                {
                    self.cancel_geom_edit();
                    self.undo.undo(&mut self.structure, &mut self.qmmm);
                    self.instances_dirty = true;
                }
                if ui
                    .add_enabled(self.undo.can_redo(), egui::Button::new("重做"))
                    .clicked()
                {
                    self.cancel_geom_edit();
                    self.undo.redo(&mut self.structure, &mut self.qmmm);
                    self.instances_dirty = true;
                }
                ui.separator();
                if ui.selectable_label(self.show_builder_panel, "建模").clicked() {
                    self.show_builder_panel = !self.show_builder_panel;
                }
                if ui.button("+H").on_hover_text("一键自动补氢").clicked() {
                    self.auto_add_hydrogens_undoable();
                }
                if ui.selectable_label(self.show_geometry_panel, "几何/键数").clicked() {
                    self.show_geometry_panel = !self.show_geometry_panel;
                }
                ui.separator();
                if ui.selectable_label(self.show_qmmm_panel, "QM/MM").clicked() {
                    self.show_qmmm_panel = !self.show_qmmm_panel;
                }
                if ui
                    .selectable_label(self.protein_view.show_sequence_bar, "序列/配体")
                    .clicked()
                {
                    self.protein_view.show_sequence_bar = !self.protein_view.show_sequence_bar;
                }
                if ui
                    .selectable_label(self.camera.orthographic, "正交")
                    .on_hover_text("切换正交/透视投影")
                    .clicked()
                {
                    self.camera.orthographic = !self.camera.orthographic;
                }
                if ui.selectable_label(self.show_job_setup, "Job Setup").clicked() {
                    self.show_job_setup = !self.show_job_setup;
                }
                if ui.selectable_label(self.show_results_panel, "结果").clicked() {
                    self.show_results_panel = !self.show_results_panel;
                    if !self.show_results_panel {
                        self.stop_vibration_animation();
                    }
                }
                if ui.selectable_label(self.show_surface_panel, "轨道/Cube").clicked() {
                    self.show_surface_panel = !self.show_surface_panel;
                }
                if ui.selectable_label(self.show_render_export, "渲染/导出PNG").clicked() {
                    self.show_render_export = !self.show_render_export;
                }
                ui.separator();
                for (preset, label) in [
                    (RenderPreset::BallAndStick, "球棍"),
                    (RenderPreset::Sticks, "棒状"),
                    (RenderPreset::ThinSticks, "细棍"),
                    (RenderPreset::QmmmLayered, "QM/MM分层"),
                ] {
                    if ui
                        .selectable_label(self.display.preset == preset, label)
                        .clicked()
                    {
                        self.display.preset = preset;
                        self.instances_dirty = true;
                    }
                }
                ui.separator();
                if ui
                    .toggle_value(&mut self.display.show_solvent, "显示水")
                    .changed()
                {
                    self.instances_dirty = true;
                }
                if self.display.preset == RenderPreset::QmmmLayered {
                    for (scope, label) in [
                        (QmmmViewScope::AllEnvironment, "全部"),
                        (QmmmViewScope::QmAndPocket, "口袋"),
                        (QmmmViewScope::QmOnly, "仅QM"),
                    ] {
                        if ui
                            .selectable_label(self.display.scope == scope, label)
                            .clicked()
                        {
                            self.display.scope = scope;
                            self.instances_dirty = true;
                        }
                    }
                }
                ui.separator();
                ui.menu_button("显示 ▼", |ui| self.draw_display_controls(ui));
                match self.selection.ordered() {
                    &[a, b] => {
                        ui.separator();
                        if ui.button("调整距离...").clicked() {
                            self.start_geom_edit(GeomEditKind::Distance { a, b });
                        }
                    }
                    &[a, b, c] => {
                        ui.separator();
                        if ui.button("调整键角...").clicked() {
                            self.start_geom_edit(GeomEditKind::Angle { a, b, c });
                        }
                    }
                    &[a, b, c, d] => {
                        ui.separator();
                        if ui.button("调整二面角...").clicked() {
                            self.start_geom_edit(GeomEditKind::Dihedral { a, b, c, d });
                        }
                    }
                    _ => {}
                }
            });
        });
    }

    fn draw_status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let dirty_mark = if self.has_unsaved_changes() { "*" } else { "" };
                ui.label(format!(
                    "{}{dirty_mark} ({})   {} atoms   {} bonds   Charge {}   Mult {}",
                    self.structure.title,
                    hill_formula(&self.structure),
                    self.structure.atom_count(),
                    self.structure.bonds.len(),
                    self.structure.charge,
                    self.structure.multiplicity
                ));
                ui.separator();
                if !self.qmmm.qm_atoms.is_empty() {
                    ui.label(format!(
                        "QM {}  活动 {}  跨区键 {}",
                        self.qmmm.qm_atoms.len(),
                        self.qmmm.active_atoms.len(),
                        self.qmmm.boundary_bonds(&self.structure).len()
                    ));
                    ui.separator();
                }
                if let Some(meas) = self.selection.measure(&self.structure) {
                    let text = match meas {
                        Measurement::DistanceAngstrom(d) => format!("距离: {d:.3} Å"),
                        Measurement::AngleDegrees(a) => format!("键角: {a:.2}°"),
                        Measurement::DihedralDegrees(Some(d)) => format!("二面角: {d:+.2}°"),
                        Measurement::DihedralDegrees(None) => "二面角: 共线未定义".into(),
                    };
                    ui.label(text);
                } else if !self.selection.is_empty() {
                    ui.label(format!("已选 {} 个原子", self.selection.len()));
                } else if let Some(hid) = self.hovered_atom {
                    if let Some(atom) = self.structure.atom(hid) {
                        if let Some(res) = &atom.residue {
                            ui.label(format!(
                                "{} / {} {} / {}",
                                res.chain_id, res.res_name, res.res_seq, atom.name
                            ));
                        } else {
                            ui.label(format!(
                                "{} #{}",
                                atom.element.symbol(),
                                self.structure.orca_index(hid).unwrap_or(0)
                            ));
                        }
                    }
                } else {
                    ui.label(&self.status_hint);
                }
            });
        });
    }

    fn draw_geom_edit_panel(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.geom_edit.as_ref().map(|s| s.kind) else {
            return;
        };
        let mut commit = false;
        let mut cancel = false;
        let mut toggle_side = false;
        let mut new_val = self.geom_edit.as_ref().unwrap().current_value;
        let title = self.geom_edit.as_ref().unwrap().label();

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .default_width(280.0)
            .show(ctx, |ui| {
                let (range, suffix) = match kind {
                    GeomEditKind::Distance { .. } => (0.5..=6.0, " Å"),
                    GeomEditKind::Angle { .. } => (10.0..=179.0, "°"),
                    GeomEditKind::Dihedral { .. } => (-180.0..=180.0, "°"),
                };
                ui.add(egui::Slider::new(&mut new_val, range).suffix(suffix));
                ui.horizontal(|ui| {
                    if ui.button("切换移动侧").clicked() {
                        toggle_side = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("确认 (Enter)").clicked() {
                            commit = true;
                        }
                        if ui.button("取消 (Esc)").clicked() {
                            cancel = true;
                        }
                    });
                });
            });

        if cancel {
            self.cancel_geom_edit();
        } else if commit {
            self.commit_geom_edit();
        } else if toggle_side {
            if let Some(session) = self.geom_edit.as_mut() {
                if let Err(err) = session.toggle_moving_side(&mut self.structure) {
                    self.status_hint = format!("{err}");
                }
                self.instances_dirty = true;
            }
        } else if let Some(session) = self.geom_edit.as_mut() {
            if (new_val - session.current_value).abs() > 1e-4 {
                session.apply_preview(&mut self.structure, new_val);
                self.instances_dirty = true;
            }
        }
    }

    fn draw_context_menu(&mut self, ctx: &egui::Context) {
        let Some(menu) = self.context_menu.clone() else {
            return;
        };

        let mut close_menu = false;
        let area_resp = egui::Area::new(egui::Id::new("viewport_context_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(menu.screen_pos)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_min_width(170.0);

                    // Target: temporary right-clicked unselected atom, else current selection.
                    if let Some(atom_id) = menu.temp_atom {
                        if let Some((atom_el, atom_pos)) = self
                            .structure
                            .atom(atom_id)
                            .map(|a| (a.element, a.position))
                        {
                            let idx = self.structure.orca_index(atom_id).unwrap_or(0);
                            ui.label(
                                egui::RichText::new(format!("{} #{idx}", atom_el.symbol()))
                                    .strong(),
                            );
                            ui.separator();
                            if ui.button("设为旋转中心").clicked() {
                                self.camera.target = atom_pos;
                                close_menu = true;
                            }
                            ui.menu_button("换元素", |ui| {
                                let mut picked = None;
                                for el in [
                                    Element::H,
                                    Element::C,
                                    Element::N,
                                    Element::O,
                                    Element::F,
                                    Element::S,
                                    Element::P,
                                    Element::CL,
                                ] {
                                    if ui.button(el.symbol()).clicked() {
                                        picked = Some(el);
                                    }
                                }
                                ui.menu_button("周期表…", |ui| {
                                    picked = periodic_table(ui).or(picked);
                                });
                                if let Some(el) = picked {
                                    if let Some(a) = self.structure.atom_mut(atom_id) {
                                        a.element = el;
                                        self.structure.bump_version();
                                        self.undo.push(EditDelta::ChangeElement {
                                            id: atom_id,
                                            before: atom_el,
                                            after: el,
                                        });
                                        self.instances_dirty = true;
                                    }
                                    close_menu = true;
                                }
                            });
                            if ui.button("加入 QM 区").clicked() {
                                self.qmmm.add_qm(atom_id);
                                self.instances_dirty = true;
                                close_menu = true;
                            }
                            if ui.button("冻结该原子 (ORCA)").clicked() {
                                self.add_freeze_atom(atom_id);
                                close_menu = true;
                            }
                        }
                    } else {
                        match self.selection.ordered() {
                            [] => {
                                ui.label(egui::RichText::new("画布").strong());
                                ui.separator();
                                if ui.button("居中并适配窗口").clicked() {
                                    self.camera.frame_structure(&self.structure);
                                    close_menu = true;
                                }
                                if ui.button("打开 QM/MM 面板").clicked() {
                                    self.show_qmmm_panel = true;
                                    close_menu = true;
                                }
                                if ui.button("打开 ORCA Job Setup").clicked() {
                                    self.show_job_setup = true;
                                    close_menu = true;
                                }
                            }
                            &[a] => {
                                if let Some(atom) = self.structure.atom(a) {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} #{}",
                                            atom.element.symbol(),
                                            self.structure.orca_index(a).unwrap_or(0)
                                        ))
                                        .strong(),
                                    );
                                    ui.separator();
                                    if ui.button("设为旋转中心").clicked() {
                                        self.camera.target = atom.position;
                                        close_menu = true;
                                    }
                                    if ui.button("加入 QM 区").clicked() {
                                        self.qmmm.add_qm(a);
                                        self.instances_dirty = true;
                                        close_menu = true;
                                    }
                                    if ui.button("冻结原子 (ORCA)").clicked() {
                                        self.add_constraint_from_selection();
                                        close_menu = true;
                                    }
                                    ui.menu_button("连接/替换片段", |ui| {
                                        for &preset in FragmentPreset::ALL {
                                            if ui.button(preset.label()).clicked() {
                                                self.attach_fragment_undoable(preset);
                                                close_menu = true;
                                            }
                                        }
                                    });
                                    if ui.button("删除原子").clicked() {
                                        self.delete_atoms_undoable(&[a]);
                                        close_menu = true;
                                    }
                                }
                            }
                            &[a, b] => {
                                if let Some(Measurement::DistanceAngstrom(d)) =
                                    self.selection.measure(&self.structure)
                                {
                                    ui.label(egui::RichText::new(format!("距离 {d:.3} Å")).strong());
                                    ui.separator();
                                }
                                if ui.button("调整距离...").clicked() {
                                    self.start_geom_edit(GeomEditKind::Distance { a, b });
                                    close_menu = true;
                                }
                                if ui.button("📌 固定距离标注到画布").clicked() {
                                    self.pin_current_selection_measurement();
                                    close_menu = true;
                                }
                                if ui.button("冻结距离 (ORCA)").clicked() {
                                    self.add_constraint_from_selection();
                                    close_menu = true;
                                }
                                if ui.button("设为 ORCA 扫描坐标...").clicked() {
                                    self.add_scan_from_selection();
                                    close_menu = true;
                                }
                                ui.menu_button("成键 / 改键级", |ui| {
                                    if ui.button("单键").clicked() {
                                        self.edit_bond_between_selected(Some(BondOrder::Single));
                                        close_menu = true;
                                    }
                                    if ui.button("双键").clicked() {
                                        self.edit_bond_between_selected(Some(BondOrder::Double));
                                        close_menu = true;
                                    }
                                    if ui.button("三键").clicked() {
                                        self.edit_bond_between_selected(Some(BondOrder::Triple));
                                        close_menu = true;
                                    }
                                    if ui.button("断键").clicked() {
                                        self.edit_bond_between_selected(None);
                                        close_menu = true;
                                    }
                                });
                            }
                            &[a, b, c] => {
                                if let Some(Measurement::AngleDegrees(ang)) =
                                    self.selection.measure(&self.structure)
                                {
                                    ui.label(
                                        egui::RichText::new(format!("键角 {ang:.2}°")).strong(),
                                    );
                                    ui.separator();
                                }
                                if ui.button("调整键角...").clicked() {
                                    self.start_geom_edit(GeomEditKind::Angle { a, b, c });
                                    close_menu = true;
                                }
                                if ui.button("📌 固定键角标注到画布").clicked() {
                                    self.pin_current_selection_measurement();
                                    close_menu = true;
                                }
                                if ui.button("冻结键角 (ORCA)").clicked() {
                                    self.add_constraint_from_selection();
                                    close_menu = true;
                                }
                                if ui.button("设为 ORCA 扫描坐标...").clicked() {
                                    self.add_scan_from_selection();
                                    close_menu = true;
                                }
                            }
                            &[a, b, c, d] => {
                                if let Some(Measurement::DihedralDegrees(Some(dih))) =
                                    self.selection.measure(&self.structure)
                                {
                                    ui.label(
                                        egui::RichText::new(format!("二面角 {dih:+.2}°")).strong(),
                                    );
                                    ui.separator();
                                }
                                if ui.button("调整二面角...").clicked() {
                                    self.start_geom_edit(GeomEditKind::Dihedral { a, b, c, d });
                                    close_menu = true;
                                }
                                if ui.button("📌 固定二面角标注到画布").clicked() {
                                    self.pin_current_selection_measurement();
                                    close_menu = true;
                                }
                                if ui.button("冻结二面角 (ORCA)").clicked() {
                                    self.add_constraint_from_selection();
                                    close_menu = true;
                                }
                                if ui.button("设为 ORCA 扫描坐标...").clicked() {
                                    self.add_scan_from_selection();
                                    close_menu = true;
                                }
                            }
                            many => {
                                ui.label(
                                    egui::RichText::new(format!("已选 {} 个原子", many.len()))
                                        .strong(),
                                );
                                ui.separator();
                                if ui.button("全部加入 QM 区").clicked() {
                                    for &id in many {
                                        self.qmmm.add_qm(id);
                                    }
                                    self.instances_dirty = true;
                                    close_menu = true;
                                }
                                if ui.button("清空选择").clicked() {
                                    self.selection.clear();
                                    self.instances_dirty = true;
                                    close_menu = true;
                                }
                            }
                        }
                    }
                });
            });

        // Close context menu only when clicking strictly outside the popup rect
        // (using rect.contains avoids child buttons stealing `area_resp.response.hovered()`).
        let clicked_outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_none_or(|p| !area_resp.response.rect.contains(p))
        });
        if close_menu || clicked_outside {
            self.context_menu = None;
        }
    }

    fn recompute_pocket_preview(&mut self) {
        if !self.pocket_preview_active {
            self.pocket_preview_atoms.clear();
            return;
        }
        let base = if !self.selection.is_empty() {
            SelectionQuery::WithinAtoms {
                radius: self.pocket_radius_angstrom,
                center: self.selection.ordered().to_vec(),
            }
        } else {
            SelectionQuery::Around {
                radius: self.pocket_radius_angstrom,
                center: Box::new(SelectionQuery::Ligand),
                include_center: true,
            }
        };
        let expanded = if self.pocket_by_residue {
            SelectionQuery::ByResidue(Box::new(base))
        } else {
            base
        };
        let query = if self.pocket_exclude_solvent {
            SelectionQuery::And(
                Box::new(expanded),
                Box::new(SelectionQuery::Not(Box::new(SelectionQuery::Solvent))),
            )
        } else {
            expanded
        };
        self.pocket_preview_atoms = query.evaluate(&self.structure).into_iter().collect();
        self.instances_dirty = true;
    }

    fn draw_qmmm_panel(&mut self, ctx: &egui::Context) {
        if !self.show_qmmm_panel {
            return;
        }
        let mut open = self.show_qmmm_panel;
        let mut need_recompute_preview = false;

        egui::Window::new("QM/MM")
            .open(&mut open)
            .resizable(true)
            .default_width(320.0)
            .show(ctx, |ui| {
                // Patinae-style selection query bar
                ui.label(egui::RichText::new("选区表达式").strong());
                ui.horizontal(|ui| {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.query_input)
                            .desired_width(220.0)
                            .hint_text("e.g. byres (resn LIG around 5)"),
                    );
                    let run_clicked = ui.button("选中").clicked()
                        || (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if run_clicked {
                        match parse_selection_query(&self.query_input) {
                            Ok(q) => {
                                let hits = q.evaluate(&self.structure);
                                self.selection.clear();
                                for id in &hits {
                                    self.selection.toggle(*id);
                                }
                                self.status_hint = format!("选区匹配 {} 个原子", hits.len());
                                self.instances_dirty = true;
                                need_recompute_preview = true;
                            }
                            Err(err) => {
                                self.status_hint = format!("表达式错误: {err}");
                            }
                        }
                    }
                    if ui.button("选择集…").clicked() {
                        self.selection_panel.show = true;
                    }
                });

                ui.separator();
                ui.label(egui::RichText::new("邻域预览（以当前选择或配体为中心）").strong());
                ui.horizontal(|ui| {
                    ui.label("半径 (Å)");
                    if ui
                        .add(
                            egui::Slider::new(&mut self.pocket_radius_angstrom, 2.0..=12.0)
                                .step_by(0.1),
                        )
                        .changed()
                    {
                        self.pocket_preview_active = true;
                        need_recompute_preview = true;
                    }
                });
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut self.pocket_by_residue, "整残基 (byres)").changed() {
                        need_recompute_preview = true;
                    }
                    if ui
                        .checkbox(&mut self.pocket_exclude_solvent, "排除水")
                        .changed()
                    {
                        need_recompute_preview = true;
                    }
                    if ui
                        .toggle_value(&mut self.pocket_preview_active, "实时高亮")
                        .changed()
                    {
                        need_recompute_preview = true;
                    }
                });

                if self.pocket_preview_active {
                    ui.label(format!(
                        "预览候选: {} 个原子（确认前不改变分区）",
                        self.pocket_preview_atoms.len()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("预览 → 加入 QM").clicked() {
                            let before = self.qmmm.clone();
                            for &id in &self.pocket_preview_atoms {
                                self.qmmm.add_qm(id);
                            }
                            let after = self.qmmm.clone();
                            self.undo.push(EditDelta::UpdateQmmm {
                                label: "邻域加入 QM".into(),
                                before,
                                after,
                            });
                            self.pocket_preview_active = false;
                            self.pocket_preview_atoms.clear();
                            self.instances_dirty = true;
                        }
                        if ui.button("预览 → 活动 MM").clicked() {
                            let before = self.qmmm.clone();
                            for &id in &self.pocket_preview_atoms {
                                self.qmmm.set_active(id, true);
                            }
                            let after = self.qmmm.clone();
                            self.undo.push(EditDelta::UpdateQmmm {
                                label: "邻域设为活动 MM".into(),
                                before,
                                after,
                            });
                            self.pocket_preview_active = false;
                            self.pocket_preview_atoms.clear();
                            self.instances_dirty = true;
                        }
                    });
                }

                ui.separator();
                ui.label(egui::RichText::new("区域归属与活动状态（两组独立控制）").strong());
                ui.horizontal(|ui| {
                    if ui.button("已选 → QM").clicked() {
                        let before = self.qmmm.clone();
                        for &id in self.selection.ordered() {
                            self.qmmm.add_qm(id);
                        }
                        let after = self.qmmm.clone();
                        self.undo.push(EditDelta::UpdateQmmm {
                            label: "已选加入 QM".into(),
                            before,
                            after,
                        });
                        self.instances_dirty = true;
                    }
                    if ui.button("已选 → MM").clicked() {
                        let before = self.qmmm.clone();
                        for &id in self.selection.ordered() {
                            self.qmmm.remove_qm(id);
                        }
                        let after = self.qmmm.clone();
                        self.undo.push(EditDelta::UpdateQmmm {
                            label: "已选移回 MM".into(),
                            before,
                            after,
                        });
                        self.instances_dirty = true;
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("已选 → 允许优化 (Active)").clicked() {
                        let before = self.qmmm.clone();
                        for &id in self.selection.ordered() {
                            self.qmmm.set_active(id, true);
                        }
                        let after = self.qmmm.clone();
                        self.undo.push(EditDelta::UpdateQmmm {
                            label: "已选设为活动".into(),
                            before,
                            after,
                        });
                        self.instances_dirty = true;
                    }
                    if ui.button("已选 → 固定 (Fixed)").clicked() {
                        let before = self.qmmm.clone();
                        for &id in self.selection.ordered() {
                            self.qmmm.set_active(id, false);
                        }
                        let after = self.qmmm.clone();
                        self.undo.push(EditDelta::UpdateQmmm {
                            label: "已选设为固定".into(),
                            before,
                            after,
                        });
                        self.instances_dirty = true;
                    }
                });

                let rc = self.qmmm.region_counts(&self.structure);
                ui.small(format!(
                    "四态统计: 活动QM {} | 固定QM {} | 活动MM {} | 固定MM {}",
                    rc.qm_active, rc.qm_fixed, rc.mm_active, rc.mm_fixed
                ));

                ui.horizontal(|ui| {
                    ui.label("QM Charge");
                    ui.add(egui::DragValue::new(&mut self.qmmm.qm_charge).range(-20..=20));
                    ui.label("Mult");
                    ui.add(egui::DragValue::new(&mut self.qmmm.qm_multiplicity).range(1..=11));
                });

                // Automatic residue-by-residue QM formal charge accounting & interactive overrides
                if !self.qmmm.qm_atoms.is_empty() {
                    let breakdown = self.qmmm.estimate_qm_charge(&self.structure);
                    let mismatch = self.qmmm.qm_charge != breakdown.total_charge;

                    ui.horizontal_wrapped(|ui| {
                        ui.small(format!("电荷核算: {}", breakdown.summary_line()));
                        if mismatch && ui.small_button(format!("采用 {:+}", breakdown.total_charge)).clicked() {
                            self.qmmm.qm_charge = breakdown.total_charge;
                        }
                    });
                    if mismatch {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 110, 90),
                            format!(
                                "⚠ 手填 QM Charge ({:+}) 与残基核算 ({:+}) 不一致！偶差 ±2 无法被奇偶校验发现",
                                self.qmmm.qm_charge, breakdown.total_charge
                            ),
                        );
                    }

                    egui::CollapsingHeader::new(format!(
                        "电荷明细 ({} 组，可逐项调整)",
                        breakdown.items.len()
                    ))
                    .default_open(mismatch || breakdown.items.iter().any(|i| i.needs_confirmation))
                    .show(ui, |ui| {
                        for item in &breakdown.items {
                            ui.horizontal(|ui| {
                                let label_color = if item.needs_confirmation {
                                    egui::Color32::from_rgb(250, 200, 90)
                                } else {
                                    ui.visuals().text_color()
                                };
                                ui.colored_label(label_color, item.key.display_label());

                                // Quick protonation presets for Histidine (HID/HIE = 0, HIP = +1)
                                if item.kind == orcaview_core::ChargeItemKind::Histidine {
                                    if ui
                                        .selectable_label(item.charge == 0 && !item.needs_confirmation, "HID/HIE 0")
                                        .clicked()
                                    {
                                        self.qmmm.set_group_charge_override(item.key.clone(), 0);
                                        self.qmmm.sync_charge_from_estimate(&self.structure);
                                    }
                                    if ui
                                        .selectable_label(item.charge == 1, "HIP +1")
                                        .clicked()
                                    {
                                        self.qmmm.set_group_charge_override(item.key.clone(), 1);
                                        self.qmmm.sync_charge_from_estimate(&self.structure);
                                    }
                                } else {
                                    let mut q = item.charge;
                                    if ui
                                        .add(egui::DragValue::new(&mut q).range(-10..=10))
                                        .changed()
                                    {
                                        self.qmmm.set_group_charge_override(item.key.clone(), q);
                                        self.qmmm.sync_charge_from_estimate(&self.structure);
                                    }
                                }

                                if item.is_overridden && ui.small_button("重置").clicked() {
                                    self.qmmm.clear_group_charge_override(&item.key);
                                    self.qmmm.sync_charge_from_estimate(&self.structure);
                                }
                                ui.small(&item.note);
                            });
                        }
                    });
                }

                // ORCAFF file path & topology verification
                ui.horizontal(|ui| {
                    ui.label("ORCAFF");
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.orcaff_input_buf)
                                .desired_width(170.0)
                                .hint_text("system.ORCAFF.prms"),
                        )
                        .changed()
                    {
                        let t = self.orcaff_input_buf.trim();
                        self.qmmm.orcaff_path = if t.is_empty() {
                            None
                        } else {
                            Some(t.to_string())
                        };
                    }
                    if ui.small_button("核对拓扑").clicked() {
                        let p_str = self.orcaff_input_buf.trim();
                        if p_str.is_empty() {
                            self.orcaff_check_status = Some("请先输入 .ORCAFF.prms 文件路径".into());
                        } else {
                            match QmmmPartition::check_orcaff_file(
                                std::path::Path::new(p_str),
                                &self.structure,
                            ) {
                                Ok(res) if res.is_ok() => {
                                    self.orcaff_check_status = Some(format!(
                                        "✓ ORCAFF 拓扑核对通过 ({} 原子顺序一致)",
                                        res.ff_atom_count
                                    ));
                                }
                                Ok(res) => {
                                    self.orcaff_check_status = Some(format!(
                                        "✖ 拓扑不匹配: {}",
                                        res.first_mismatch.unwrap_or_default()
                                    ));
                                }
                                Err(err) => {
                                    self.orcaff_check_status = Some(format!("读取失败: {err}"));
                                }
                            }
                        }
                    }
                });
                if let Some(msg) = &self.orcaff_check_status {
                    let color = if msg.starts_with('✓') {
                        egui::Color32::from_rgb(100, 220, 130)
                    } else {
                        egui::Color32::from_rgb(255, 110, 110)
                    };
                    ui.colored_label(color, msg);
                }

                // Boundary bonds inspector & shifter
                let boundaries = self.qmmm.boundary_bonds(&self.structure);
                ui.separator();
                ui.label(egui::RichText::new(format!("跨区共价键 ({})", boundaries.len())).strong());
                if boundaries.is_empty() {
                    ui.small("当前无跨区共价键。");
                } else {
                    let links = self.preview_link_atoms();
                    ui.checkbox(&mut self.link_preview.show, "在画布显示连接氢（由 ORCA 生成，不写入输入）");
                    if links.iter().any(|link| !link.exact) {
                        ui.small("“约”表示没有读到力场键长，位置为估计值，通常差 0.02 Å 以内。");
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("qmmm_boundary_scroll")
                        .max_height(110.0)
                        .show(ui, |ui| {
                            for bond in &boundaries {
                                let q_idx = self.structure.orca_index(bond.qm_atom).unwrap_or(0);
                                let m_idx = self.structure.orca_index(bond.mm_atom).unwrap_or(0);
                                let q_name = self
                                    .structure
                                    .atom(bond.qm_atom)
                                    .map(|a| a.name.clone())
                                    .unwrap_or_default();
                                let m_name = self
                                    .structure
                                    .atom(bond.mm_atom)
                                    .map(|a| a.name.clone())
                                    .unwrap_or_default();
                                let suspicious = matches!(
                                    bond.order,
                                    BondOrder::Double | BondOrder::Triple | BondOrder::Aromatic
                                );
                                if let Some(link) = links
                                    .iter()
                                    .find(|l| l.qm_atom == bond.qm_atom && l.mm_atom == bond.mm_atom)
                                {
                                    ui.small(format!(
                                        "连接氢距 {q_name} {}{:.3} Å",
                                        if link.exact { "" } else { "约 " },
                                        link.distance
                                    ));
                                }
                                ui.horizontal(|ui| {
                                    let text = format!(
                                        "QM {q_name}#{q_idx} — MM {m_name}#{m_idx} ({:?})",
                                        bond.order
                                    );
                                    if suspicious {
                                        ui.colored_label(egui::Color32::YELLOW, text);
                                    } else {
                                        ui.monospace(text);
                                    }
                                    if ui.small_button("定位").clicked() {
                                        self.selection.clear();
                                        self.selection.toggle(bond.qm_atom);
                                        self.selection.toggle(bond.mm_atom);
                                        if let (Some(qa), Some(ma)) = (
                                            self.structure.atom(bond.qm_atom),
                                            self.structure.atom(bond.mm_atom),
                                        ) {
                                            self.camera.target = (qa.position + ma.position) * 0.5;
                                        }
                                        self.instances_dirty = true;
                                    }
                                    if ui.small_button("+MM入QM").clicked() {
                                        let before = self.qmmm.clone();
                                        self.qmmm.shift_boundary_into_qm(bond);
                                        let after = self.qmmm.clone();
                                        self.undo.push(EditDelta::UpdateQmmm {
                                            label: "边界外移 (MM→QM)".into(),
                                            before,
                                            after,
                                        });
                                        self.instances_dirty = true;
                                    }
                                    if ui.small_button("整残基入QM").clicked() {
                                        let before = self.qmmm.clone();
                                        self.qmmm
                                            .add_whole_residue_to_qm(&self.structure, bond.mm_atom);
                                        let after = self.qmmm.clone();
                                        self.undo.push(EditDelta::UpdateQmmm {
                                            label: "整残基纳入 QM".into(),
                                            before,
                                            after,
                                        });
                                        self.instances_dirty = true;
                                    }
                                });
                            }
                        });
                }

                let issues = self.qmmm.validate(&self.structure);
                if !issues.is_empty() {
                    for issue in &issues {
                        ui.colored_label(egui::Color32::YELLOW, format!("⚠ {issue:?}"));
                    }
                }

                ui.horizontal(|ui| {
                    ui.toggle_value(&mut self.show_qmmm_input_preview, "检查并预览 %qmmm 输入");
                    if ui.button("打开 QM/MM 任务生成器 →").clicked() {
                        self.show_qmmm_job_generator = true;
                    }
                });
                if self.show_qmmm_input_preview {
                    let block = self.qmmm.render_orca_block(&self.structure);
                    ui.add(
                        egui::TextEdit::multiline(&mut block.clone())
                            .font(egui::TextStyle::Monospace)
                            .desired_rows(6)
                            .desired_width(f32::INFINITY),
                    );
                }
            });

        self.show_qmmm_panel = open;
        if need_recompute_preview {
            self.recompute_pocket_preview();
        }
    }

    fn draw_diagnostics_panel(&mut self, ctx: &egui::Context) {
        if !self.show_diagnostics {
            return;
        }
        let mut open = self.show_diagnostics;
        egui::Window::new("Diagnostics (系统与性能诊断)")
            .open(&mut open)
            .resizable(true)
            .default_width(360.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("图形硬件与后端").strong());
                ui.monospace(format!("GPU: {}", self.gpu_info.adapter_name));
                ui.monospace(format!("Backend: {}", self.gpu_info.backend));
                ui.monospace(format!("Device Type: {}", self.gpu_info.device_type));
                if !self.gpu_info.driver.is_empty() {
                    ui.monospace(format!("Driver: {}", self.gpu_info.driver));
                }
                ui.monospace(format!("DPI Scale: {:.2}x", ctx.pixels_per_point()));
                let fps = if self.last_frame_ms > 0.01 {
                    1000.0 / self.last_frame_ms
                } else {
                    0.0
                };
                ui.monospace(format!(
                    "Frame Time: {:.2} ms  (~{:.0} FPS)",
                    self.last_frame_ms, fps
                ));
                ui.separator();
                ui.label(egui::RichText::new("当前场景规模").strong());
                ui.monospace(format!(
                    "Atoms: {}   Bonds: {}   Version: {}",
                    self.structure.atom_count(),
                    self.structure.bonds.len(),
                    self.structure.version.0
                ));
                let rc = self.qmmm.region_counts(&self.structure);
                ui.monospace(format!(
                    "QM/MM: QM_Act={} QM_Fix={} MM_Act={} MM_Fix={}",
                    rc.qm_active, rc.qm_fixed, rc.mm_active, rc.mm_fixed
                ));
                ui.separator();
                self.draw_tool_diagnostics(ui);
            });
        self.show_diagnostics = open;
    }

    pub(crate) fn project_to_screen(&self, world: Vec3, rect: egui::Rect) -> Option<egui::Pos2> {
        let aspect = rect.width() / rect.height().max(1.0);
        let clip = (self.camera.projection_matrix(aspect) * self.camera.view_matrix())
            .project_point3(world);
        if clip.z < 0.0 || clip.z > 1.0 {
            return None;
        }
        let sx = rect.left() + (clip.x + 1.0) * 0.5 * rect.width();
        let sy = rect.top() + (1.0 - clip.y) * 0.5 * rect.height();
        Some(egui::pos2(sx, sy))
    }

    /// Position of the hovered atom in `structure.atoms()`, for `CameraUniform::hover_index`.
    fn hovered_atom_index(&self) -> i32 {
        self.hovered_atom
            .and_then(|id| self.structure.atoms().iter().position(|atom| atom.id == id))
            .map_or(-1, |index| index as i32)
    }

    /// Nearest atom under `pos` that is actually drawn; hidden atoms cannot be picked.
    fn pick_visible_atom(&self, pos: Vec2, size: Vec2) -> Option<(AtomId, Vec3)> {
        let ray = self.camera.ray_from_screen(pos, size);
        pick_atom_with(&self.structure, ray, 0.65, |atom| self.display.is_shown(atom))
    }

    /// Hide the selected atoms; with `only`, hide everything else instead. Display state only:
    /// hidden atoms stay in the selection, the QM/MM sets and every calculation.
    pub fn hide_selected(&mut self, only: bool) {
        if only {
            self.display.hidden = self
                .structure
                .atoms()
                .iter()
                .map(|atom| atom.id)
                .filter(|id| !self.selection.contains(*id))
                .collect();
        } else {
            self.display
                .hidden
                .extend(self.selection.ordered().iter().copied());
        }
        self.instances_dirty = true;
        self.status_hint = format!(
            "已隐藏 {} 个原子（仅影响显示，不改变选择与计算集合）",
            self.display.hidden.len()
        );
    }

    /// Colour mode, element toggles and hide/show actions; shared by the toolbar and View menu.
    fn draw_display_controls(&mut self, ui: &mut egui::Ui) {
        ui.label("着色方式");
        for mode in [
            ColorMode::Element,
            ColorMode::Chain,
            ColorMode::Residue,
            ColorMode::SecondaryStructure,
        ] {
            if ui
                .selectable_label(self.display.color_mode == mode, mode.label())
                .clicked()
            {
                self.display.color_mode = mode;
                self.instances_dirty = true;
            }
        }
        ui.separator();
        if ui
            .toggle_value(&mut self.display.show_solvent, "显示水")
            .changed()
        {
            self.instances_dirty = true;
        }
        if ui
            .toggle_value(&mut self.display.show_hydrogen, "显示氢")
            .changed()
        {
            self.instances_dirty = true;
        }
        if ui
            .toggle_value(&mut self.display.show_ions, "显示离子")
            .changed()
        {
            self.instances_dirty = true;
        }
        ui.separator();
        let has_selection = !self.selection.is_empty();
        if ui
            .add_enabled(has_selection, egui::Button::new("隐藏所选"))
            .clicked()
        {
            self.hide_selected(false);
        }
        if ui
            .add_enabled(has_selection, egui::Button::new("仅显示所选"))
            .clicked()
        {
            self.hide_selected(true);
        }
        if ui
            .add_enabled(!self.display.hidden.is_empty(), egui::Button::new("显示全部"))
            .clicked()
        {
            self.display.hidden.clear();
            self.instances_dirty = true;
            self.status_hint = "已恢复显示全部原子".into();
        }
    }

    fn draw_viewport(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(egui::Color32::from_rgb(20, 23, 28)))
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
                let size = Vec2::new(rect.width(), rect.height());

                let pointer_screen = ui.input(|i| i.pointer.hover_pos());
                let pointer_pos =
                    pointer_screen.map(|p| Vec2::new(p.x - rect.left(), p.y - rect.top()));

                if response.hovered() && !self.gesture.is_capturing() && self.context_menu.is_none()
                {
                    let new_hover = pointer_pos
                        .and_then(|pos| self.pick_visible_atom(pos, size))
                        .map(|(id, _)| id);
                    // The highlight comes from the hover uniform below, so nothing is rebuilt.
                    if new_hover != self.hovered_atom {
                        self.hovered_atom = new_hover;
                    }
                }

                // Double-click atom => set rotation center; double-click background => center & fit.
                if response.double_clicked() {
                    if let Some(pos) = pointer_pos {
                        if let Some((atom_id, _)) = self.pick_visible_atom(pos, size) {
                            if let Some(atom) = self.structure.atom(atom_id) {
                                self.camera.target = atom.position;
                            }
                        } else {
                            self.camera.frame_structure(&self.structure);
                        }
                    }
                }

                if (response.hovered() || self.gesture.is_capturing()) && self.context_menu.is_none()
                {
                    let shift = ui.input(|i| i.modifiers.shift);
                    if let Some(pos) = pointer_pos {
                        if ui.input(|i| i.pointer.primary_pressed()) && response.hovered() {
                            self.gesture.on_press(ViewportButton::Left, pos);
                        } else if ui
                            .input(|i| i.pointer.button_pressed(egui::PointerButton::Middle))
                            && response.hovered()
                        {
                            self.gesture.on_press(ViewportButton::Middle, pos);
                        } else if ui.input(|i| i.pointer.secondary_pressed()) && response.hovered()
                        {
                            self.gesture.on_press(ViewportButton::Right, pos);
                        }

                        let action = if ui.input(|i| {
                            i.pointer.primary_released()
                                || i.pointer.button_released(egui::PointerButton::Middle)
                                || i.pointer.secondary_released()
                        }) {
                            self.gesture.on_release(pos)
                        } else {
                            self.gesture.on_move(pos)
                        };

                        match action {
                            GestureAction::Rotate(d) => self.camera.rotate_delta(d, size.y),
                            GestureAction::Pan(d) => self.camera.pan_delta(d, size.y),
                            GestureAction::ZoomDelta(dy) => {
                                let factor = (1.0 + dy * 0.005).clamp(0.5, 2.0);
                                self.camera.zoom_toward(factor, None);
                            }
                            GestureAction::LeftClick(click_pos) => {
                                if let Some((atom_id, _)) = self.pick_visible_atom(click_pos, size) {
                                    if shift {
                                        self.selection.toggle(atom_id);
                                    } else {
                                        self.selection.select_single(atom_id);
                                    }
                                    self.instances_dirty = true;
                                } else if !shift && !self.selection.is_empty() {
                                    self.selection.clear();
                                    self.instances_dirty = true;
                                }
                            }
                            GestureAction::RightClick(click_pos) => {
                                // Right-click respects existing selection:
                                // - if clicking an unselected atom, use it as temporary menu target.
                                // - if clicking a selected atom or empty space, act on current selection.
                                let temp_atom = self
                                    .pick_visible_atom(click_pos, size)
                                    .map(|(id, _)| id)
                                    .filter(|id| !self.selection.contains(*id));
                                let screen_pos = pointer_screen
                                    .unwrap_or_else(|| egui::pos2(rect.left() + click_pos.x, rect.top() + click_pos.y));
                                self.context_menu = Some(ContextMenuState {
                                    screen_pos,
                                    temp_atom,
                                });
                            }
                            GestureAction::None => {}
                        }
                    }

                    let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll_y.abs() > 0.0 && response.hovered() {
                        let anchor = pointer_pos
                            .and_then(|pos| self.pick_visible_atom(pos, size))
                            .map(|(_, hit)| hit);
                        let factor = (1.0 - scroll_y * 0.002).clamp(0.5, 1.5);
                        self.camera.zoom_toward(factor, anchor);
                    }
                }

                let ppp = ctx.pixels_per_point();
                let phys_w = (rect.width() * ppp).round().max(1.0) as u32;
                let phys_h = (rect.height() * ppp).round().max(1.0) as u32;
                let aspect = rect.width() / rect.height().max(1.0);

                let (atoms, bonds, ribbon, isosurface) = if self.instances_dirty {
                    self.instances_dirty = false;
                    let preview_set: Option<HashSet<AtomId>> = if let Some(s) = &self.geom_edit {
                        Some(s.movable_atoms.iter().copied().collect())
                    } else if self.pocket_preview_active {
                        Some(self.pocket_preview_atoms.clone())
                    } else {
                        None
                    };
                    let (a, b) = build_styled_scene(
                        &self.structure,
                        &self.selection,
                        &self.qmmm,
                        preview_set.as_ref(),
                        &self.display,
                    );
                    let r = build_cartoon_mesh(&self.structure, &self.display);
                    let iso = match &self.surface_state {
                        Some(surf) => Some((surf.cached_verts.clone(), surf.cached_indices.clone())),
                        None => Some((Vec::new(), Vec::new())),
                    };
                    (Some(a), Some(b), Some(r), iso)
                } else {
                    (None, None, None, None)
                };

                let mut camera_uniform = CameraUniform::from_camera(&self.camera, aspect);
                camera_uniform.hover_index = self.hovered_atom_index();

                let callback = egui_wgpu::Callback::new_paint_callback(
                    rect,
                    ViewportRenderCallback {
                        width: phys_w,
                        height: phys_h,
                        camera: camera_uniform,
                        clear_color: self.render_export.viewport_bg.clear_color(),
                        atoms,
                        bonds,
                        ribbon,
                        isosurface,
                        pending_export: self.pending_png_export.take(),
                    },
                );
                ui.painter().add(callback);

                // Draw live pinned 3D measurement overlays (distances, angles, dihedrals).
                self.draw_pinned_measurement_overlays(ui, rect);
                // Draw non-covalent H-bond / metal coordination lines and partial charge labels.
                self.draw_noncovalent_overlays(ui, rect);
                self.draw_charge_overlays(ui, rect);
                self.draw_clean_overlay(ui, rect);
                self.draw_link_atom_overlay(ui, rect);
                self.draw_dipole_overlay(ui, rect);

                // Draw ordered selection badges (1..N) over selected atoms.
                for (idx, &atom_id) in self.selection.ordered().iter().enumerate() {
                    if let Some(atom) = self.structure.atom(atom_id) {
                        if let Some(pos) = self.project_to_screen(atom.position, rect) {
                            let badge = pos + egui::vec2(12.0, -12.0);
                            ui.painter().circle_filled(
                                badge,
                                9.0,
                                egui::Color32::from_rgba_unmultiplied(245, 200, 40, 230),
                            );
                            ui.painter().text(
                                badge,
                                egui::Align2::CENTER_CENTER,
                                format!("{}", idx + 1),
                                egui::FontId::proportional(11.0),
                                egui::Color32::BLACK,
                            );
                        }
                    }
                }
            });
    }
}

impl eframe::App for OrcaViewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.last_frame_ms = ctx.input(|i| i.stable_dt) * 1000.0;
        self.handle_shortcuts(ctx);
        self.tick_vibration_animation(ctx);
        self.poll_worker();

        // Poll completion of any GPU offscreen PNG export queued on the previous frame.
        if let Ok(mut slot) = self.export_result_slot.lock() {
            if let Some(res) = slot.take() {
                match res {
                    Ok(msg) => self.status_hint = msg,
                    Err(err) => self.status_hint = format!("PNG 导出失败: {err}"),
                }
            }
        }

        let dropped: Vec<String> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            self.request_file_action(PendingFileAction::OpenPath(path));
        }

        self.draw_menu_bar(ctx);
        self.draw_toolbar(ctx);
        self.draw_status_bar(ctx);
        self.draw_sequence_bar(ctx);
        self.draw_viewport(ctx);
        self.draw_qmmm_panel(ctx);
        self.draw_qmmm_job_generator_panel(ctx);
        self.draw_compound_panel(ctx);
        self.draw_builder_panel(ctx);
        self.draw_geometry_panel(ctx);
        self.draw_job_setup_panel(ctx);
        self.draw_results_panel(ctx);
        self.draw_surface_panel(ctx);
        self.draw_render_export_panel(ctx);
        self.draw_geom_edit_panel(ctx);
        self.draw_file_dialogs(ctx);
        self.draw_clean_panel(ctx);
        self.draw_selection_panel(ctx);
        self.draw_diagnostics_panel(ctx);
        self.draw_context_menu(ctx);
    }
}
