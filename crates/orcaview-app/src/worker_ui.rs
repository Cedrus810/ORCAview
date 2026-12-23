//! Everything the UI does through the Python worker: tool detection, Clean Geometry and OPI input.

use eframe::egui;
use glam::{DVec3, Vec3};
use orcaview_core::{
    align::{rmsd, Superposition},
    AtomId, BondSource, EditDelta, QmmmInputFields, Structure, StructureVersion,
};
use orcaview_worker::{
    decode_coords, encode_coords, find_worker_package_root, CleanBond, EnvInfo, JobId, WorkerClient,
    WorkerEvent, WorkerLaunch, WorkerRequest, WorkerResponse,
};

use crate::app::OrcaViewApp;
use crate::orbital_ui::OrbitalKey;
use crate::results::{PropertyFile, ResultsTab};
use crate::settings::{non_empty, ToolSettings};

const WARN: egui::Color32 = egui::Color32::from_rgb(245, 200, 70);
const FAIL: egui::Color32 = egui::Color32::from_rgb(255, 110, 90);
const GOOD: egui::Color32 = egui::Color32::from_rgb(100, 220, 130);
const CANDIDATE: egui::Color32 = egui::Color32::from_rgb(255, 160, 50);

#[derive(Debug, Clone, Default)]
pub enum EnvState {
    #[default]
    Unknown,
    Detecting(JobId),
    Ready(EnvInfo),
    Failed(String),
}

#[derive(Debug, Clone)]
enum OpiResult {
    Waiting(JobId),
    Ready(String),
    Failed(String),
}

/// What the QM/MM generator shows and exports when OPI writes the input.
#[derive(Debug, Clone)]
pub enum OpiInput {
    Waiting,
    Ready(String),
    Failed(String),
}

/// Lives as long as the program; opening another file does not restart it.
pub struct WorkerHost {
    pub settings: ToolSettings,
    pub env: EnvState,
    pub use_opi_input: bool,
    client: Option<WorkerClient>,
    /// Newest OPI request with its answer.
    opi: Option<(QmmmInputFields, OpiResult)>,
}

impl Default for WorkerHost {
    fn default() -> Self {
        Self {
            settings: ToolSettings::load(),
            env: EnvState::Unknown,
            use_opi_input: false,
            client: None,
            opi: None,
        }
    }
}

impl WorkerHost {
    fn request(
        &mut self,
        ctx: &egui::Context,
        binary: Vec<u8>,
        make: impl FnOnce(JobId) -> WorkerRequest,
    ) -> Result<JobId, String> {
        let launch = WorkerLaunch {
            python: self.settings.python.trim().to_string(),
            package_root: find_worker_package_root()
                .ok_or("找不到 python/orcaview_worker，可用 ORCAVIEW_WORKER_DIR 指定所在目录")?,
        };
        let client = self.client.get_or_insert_with(|| {
            let ctx = ctx.clone();
            WorkerClient::new(launch.clone(), move || ctx.request_repaint())
        });
        client.set_launch(launch);
        client.request(binary, make).map_err(|err| err.to_string())
    }

    pub fn detect_env(&mut self, ctx: &egui::Context) {
        let orca_path = non_empty(&self.settings.orca_path);
        let xtb_path = non_empty(&self.settings.xtb_path);
        let sent = self.request(ctx, Vec::new(), |job_id| WorkerRequest::DetectEnv {
            job_id,
            orca_path,
            xtb_path,
        });
        self.env = match sent {
            Ok(job) => EnvState::Detecting(job),
            Err(err) => EnvState::Failed(err),
        };
    }

    /// Detect once; panels that depend on the tools call this while they are open.
    pub fn ensure_env(&mut self, ctx: &egui::Context) {
        if matches!(self.env, EnvState::Unknown) {
            self.detect_env(ctx);
        }
    }

    pub fn env_info(&self) -> Option<&EnvInfo> {
        match &self.env {
            EnvState::Ready(env) => Some(env),
            _ => None,
        }
    }

    pub fn orca_path(&self) -> Option<&str> {
        Some(self.env_info()?.orca.as_ref()?.path.as_str())
    }

    fn xtb_path(&self) -> Option<String> {
        Some(self.env_info()?.xtb.as_ref()?.path.clone())
    }

    /// The input for `fields`, requested when they changed. One request is open at a time, so
    /// dragging a value asks again only after the previous answer arrived.
    pub fn opi_input(&mut self, ctx: &egui::Context, fields: QmmmInputFields) -> OpiInput {
        match &self.opi {
            Some((_, OpiResult::Waiting(_))) => return OpiInput::Waiting,
            Some((known, OpiResult::Ready(text))) if *known == fields => {
                return OpiInput::Ready(text.clone())
            }
            Some((known, OpiResult::Failed(err))) if *known == fields => {
                return OpiInput::Failed(err.clone())
            }
            _ => {}
        }
        let sent = self.request(ctx, Vec::new(), |job_id| WorkerRequest::BuildOrcaInput {
            job_id,
            fields: fields.clone(),
        });
        match sent {
            Ok(job) => {
                self.opi = Some((fields, OpiResult::Waiting(job)));
                OpiInput::Waiting
            }
            Err(err) => {
                self.opi = Some((fields, OpiResult::Failed(err.clone())));
                OpiInput::Failed(err)
            }
        }
    }

    fn finish_opi(&mut self, job: JobId, result: OpiResult) {
        if let Some((_, state)) = &mut self.opi {
            if matches!(state, OpiResult::Waiting(waiting) if *waiting == job) {
                *state = result;
            }
        }
    }

    /// Record `reason` for every open request in `jobs`.
    fn fail_jobs(&mut self, jobs: &[JobId], reason: &str) {
        for &job in jobs {
            if matches!(self.env, EnvState::Detecting(waiting) if waiting == job) {
                self.env = EnvState::Failed(reason.to_string());
            }
            self.finish_opi(job, OpiResult::Failed(reason.to_string()));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CleanBackend {
    #[default]
    ForceField,
    Uff,
    Xtb,
}

impl CleanBackend {
    const ALL: [Self; 3] = [Self::ForceField, Self::Uff, Self::Xtb];

    fn label(self) -> &'static str {
        match self {
            Self::ForceField => "RDKit 力场（MMFF94，缺参数时用 UFF）",
            Self::Uff => "RDKit UFF",
            Self::Xtb => "GFN2-xTB",
        }
    }

    fn wire_name(self) -> &'static str {
        match self {
            Self::ForceField => "rdkit",
            Self::Uff => "rdkit_uff",
            Self::Xtb => "xtb",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CleanCandidate {
    /// `(atom, before, after)`; valid only while the structure keeps `version`.
    pub moves: Vec<(AtomId, Vec3, Vec3)>,
    version: StructureVersion,
    method: String,
    energy: String,
    converged: bool,
    rmsd: f64,
    max_shift: f64,
}

#[derive(Debug, Clone, Default)]
pub enum CleanStage {
    #[default]
    Idle,
    Running(JobId),
    Candidate(CleanCandidate),
    Failed(String),
}

/// Belongs to the open structure and is reset with it.
#[derive(Debug, Clone, Default)]
pub struct CleanState {
    pub show: bool,
    pub backend: CleanBackend,
    pub only_selected: bool,
    pub stage: CleanStage,
}

fn to_dvec3(v: Vec3) -> DVec3 {
    v.as_dvec3()
}

/// Turn worker coordinates into moves. A free optimisation may drift or turn as a whole, so it
/// is laid back onto the original unless some atoms were held in place.
fn candidate_moves(
    structure: &Structure,
    coords: &[[f64; 3]],
    superpose: bool,
) -> Option<(Vec<(AtomId, Vec3, Vec3)>, f64, f64)> {
    if coords.len() != structure.atom_count() {
        return None;
    }
    let before: Vec<DVec3> = structure.atoms().iter().map(|a| to_dvec3(a.position)).collect();
    let mut after: Vec<DVec3> = coords.iter().map(|c| DVec3::from_array(*c)).collect();
    if superpose {
        let fit = Superposition::fit(&after, &before)?;
        after.iter_mut().for_each(|p| *p = fit.apply(*p));
    }
    let max_shift = before
        .iter()
        .zip(&after)
        .map(|(a, b)| a.distance(*b))
        .fold(0.0, f64::max);
    let moves = structure
        .atoms()
        .iter()
        .zip(&after)
        .map(|(atom, p)| (atom.id, atom.position, p.as_vec3()))
        .collect();
    Some((moves, rmsd(&before, &after), max_shift))
}

impl OrcaViewApp {
    /// Apply answers that arrived since the last frame.
    pub fn poll_worker(&mut self) {
        let events = match self.worker.client.as_mut() {
            Some(client) => client.poll(),
            None => return,
        };
        for event in events {
            match event {
                WorkerEvent::Stopped { lost, reason } => {
                    log::warn!("{reason}");
                    self.fail_worker_jobs(&lost, &reason);
                }
                WorkerEvent::Response(response, binary) => self.apply_response(response, &binary),
            }
        }
    }

    fn fail_worker_jobs(&mut self, jobs: &[JobId], reason: &str) {
        self.worker.fail_jobs(jobs, reason);
        if let Some(results) = self.orca_results.as_mut() {
            if matches!(results.property_file, PropertyFile::Reading(job) if jobs.contains(&job)) {
                results.property_file = PropertyFile::Failed(reason.to_string());
            }
            if results.orbitals.running.is_some_and(|(job, _)| jobs.contains(&job)) {
                results.orbitals.running = None;
                results.orbitals.error = Some(reason.to_string());
            }
        }
        if matches!(self.clean.stage, CleanStage::Running(job) if jobs.contains(&job)) {
            self.clean.stage = CleanStage::Failed(reason.to_string());
        }
    }

    fn apply_response(&mut self, response: WorkerResponse, binary: &[u8]) {
        match response {
            WorkerResponse::EnvInfo { job_id, env } => {
                if matches!(self.worker.env, EnvState::Detecting(job) if job == job_id) {
                    self.worker.env = EnvState::Ready(env);
                    // Tools may have been missing at the first attempt.
                    if let Some(results) = self.orca_results.as_mut() {
                        if matches!(results.property_file, PropertyFile::Failed(_)) {
                            results.property_file = PropertyFile::NotRead;
                        }
                    }
                }
            }
            WorkerResponse::OrcaInputReady {
                job_id,
                backend,
                input_text,
            } => {
                let result = if backend == "opi" {
                    OpiResult::Ready(input_text)
                } else {
                    OpiResult::Failed("当前 Python 环境没有安装 OPI（orca-pi）".into())
                };
                self.worker.finish_opi(job_id, result);
            }
            WorkerResponse::GeometryCleaned {
                job_id,
                structure_version,
                method,
                energy_before,
                energy_after,
                energy_unit,
                converged,
                binary_coords,
            } => {
                // Results of a file that has been closed belong to no running job.
                if !matches!(self.clean.stage, CleanStage::Running(job) if job == job_id) {
                    return;
                }
                if structure_version != self.structure.version {
                    self.clean.stage =
                        CleanStage::Failed("计算期间结构已修改，结果已过期，请重新运行".into());
                    return;
                }
                let energy = match (energy_before, energy_after) {
                    (Some(a), Some(b)) => format!("{a:.3} → {b:.3} {energy_unit}"),
                    (None, Some(b)) => format!("{b:.6} {energy_unit}"),
                    _ => "未给出".into(),
                };
                let superpose = !self.clean.only_selected;
                let moves = decode_coords(&binary_coords, binary)
                    .and_then(|coords| candidate_moves(&self.structure, &coords, superpose));
                self.clean.stage = match moves {
                    Some((moves, rmsd, max_shift)) => CleanStage::Candidate(CleanCandidate {
                        moves,
                        version: structure_version,
                        method,
                        energy,
                        converged,
                        rmsd,
                        max_shift,
                    }),
                    None => CleanStage::Failed("worker 返回的坐标与当前结构不符".into()),
                };
            }
            WorkerResponse::Error { job_id, message } => self.fail_worker_jobs(&[job_id], &message),
            WorkerResponse::PropertiesRead {
                job_id,
                charge_sets,
            } => {
                let Some(results) = self.orca_results.as_mut() else {
                    return;
                };
                if matches!(results.property_file, PropertyFile::Reading(job) if job == job_id) {
                    let atoms = results.result.last_frame().map(|f| f.structure.atom_count());
                    results.charge_sets.extend(
                        charge_sets
                            .into_iter()
                            .filter(|set| Some(set.charges.len()) == atoms),
                    );
                    results.property_file = PropertyFile::Read;
                }
            }
            WorkerResponse::OrbitalPlotted { job_id } => self.finish_orbital(job_id, binary),
            WorkerResponse::Pong { .. } => {}
        }
    }

    fn start_clean(&mut self, ctx: &egui::Context) {
        let index = |id: AtomId| self.structure.orca_index(id);
        let bonds = self
            .structure
            .bonds
            .iter()
            .filter_map(|bond| {
                Some(CleanBond {
                    a: index(bond.a)?,
                    b: index(bond.b)?,
                    order: bond.order,
                    inferred: bond.source == BondSource::Inferred,
                    a_is_metal: self.structure.atom(bond.a)?.element.is_metal(),
                })
            })
            .collect();
        let atoms = self.structure.atoms();
        let symbols = atoms.iter().map(|a| a.element.symbol().to_string()).collect();
        let fixed = if self.clean.only_selected {
            let free = |a: &orcaview_core::Atom| self.selection.contains(a.id);
            (0..atoms.len()).filter(|&i| !free(&atoms[i])).collect()
        } else {
            Vec::new()
        };
        let coords = encode_coords(atoms.iter().map(|a| to_dvec3(a.position).to_array()));
        let structure_version = self.structure.version;
        let (charge, multiplicity) = (self.structure.charge, self.structure.multiplicity.max(1));
        let backend = self.clean.backend.wire_name().to_string();
        let xtb_path = self.worker.xtb_path();
        let sent = self.worker.request(ctx, coords, |job_id| WorkerRequest::CleanGeometry {
            job_id,
            structure_version,
            backend,
            symbols,
            bonds,
            charge,
            multiplicity,
            fixed,
            xtb_path,
        });
        self.clean.stage = match sent {
            Ok(job) => CleanStage::Running(job),
            Err(err) => CleanStage::Failed(err),
        };
    }

    /// Stops the worker process; other open requests are asked again when still needed.
    fn cancel_clean(&mut self) {
        if let Some(client) = self.worker.client.as_mut() {
            client.cancel_all();
        }
        if matches!(self.worker.env, EnvState::Detecting(_)) {
            self.worker.env = EnvState::Unknown;
        }
        if matches!(self.worker.opi, Some((_, OpiResult::Waiting(_)))) {
            self.worker.opi = None;
        }
        if let Some(results) = self.orca_results.as_mut() {
            results.orbitals.running = None;
            if matches!(results.property_file, PropertyFile::Reading(_)) {
                results.property_file = PropertyFile::NotRead;
            }
        }
        self.clean.stage = CleanStage::Idle;
        self.status_hint = "已取消 Clean Geometry".into();
    }

    fn accept_clean(&mut self, candidate: CleanCandidate) {
        if candidate.version != self.structure.version {
            self.clean.stage = CleanStage::Failed("结构已修改，候选结构已过期，请重新运行".into());
            return;
        }
        for &(id, _, after) in &candidate.moves {
            self.structure.set_position(id, after);
        }
        self.status_hint = format!("已采用 {} 优化结构 (Ctrl+Z 可撤销)", candidate.method);
        self.undo.push(EditDelta::MoveAtoms {
            label: format!("Clean Geometry ({})", candidate.method),
            moves: candidate.moves,
        });
        self.instances_dirty = true;
        self.clean.stage = CleanStage::Idle;
    }

    /// Why orbitals of the open result cannot be drawn, or `None` if they can.
    pub fn why_no_orbitals(&self) -> Option<String> {
        let source = self.orca_results.as_ref()?.source_path.as_ref();
        let Some(source) = source else {
            return Some("轨迹文件不含轨道，请打开 .out".into());
        };
        let gbw = std::path::Path::new(source).with_extension("gbw");
        if !gbw.is_file() {
            return Some(format!("同目录没有 {}", gbw.file_name()?.to_string_lossy()));
        }
        match &self.worker.env {
            EnvState::Ready(env) if env.orca.is_some() => None,
            EnvState::Ready(_) => Some("没有找到 ORCA，请在 Help → Diagnostics 中设置".into()),
            EnvState::Failed(err) => Some(err.clone()),
            EnvState::Unknown | EnvState::Detecting(_) => Some("正在检测 ORCA…".into()),
        }
    }

    /// Draw from the cache or have the worker compute the orbital. A newer click replaces a
    /// running one.
    pub fn request_orbital(&mut self, ctx: &egui::Context, key: OrbitalKey) {
        let Some(results) = self.orca_results.as_mut() else {
            return;
        };
        results.orbitals.error = None;
        if results.orbitals.cubes.contains_key(&key) {
            results.orbitals.running = None;
            self.show_orbital(key);
            return;
        }
        let (Some(output_path), Some(orca_path)) =
            (results.source_path.clone(), self.worker.orca_path())
        else {
            return;
        };
        let orca_path = orca_path.to_string();
        let sent = self.worker.request(ctx, Vec::new(), |job_id| WorkerRequest::PlotOrbital {
            job_id,
            output_path,
            orca_path,
            index: key.index,
            beta: key.beta,
            resolution: key.resolution,
        });
        match sent {
            Ok(job) => results.orbitals.running = Some((job, key)),
            Err(err) => results.orbitals.error = Some(err),
        }
    }

    fn finish_orbital(&mut self, job_id: JobId, cube_text: &[u8]) {
        let Some(results) = self.orca_results.as_mut() else {
            return;
        };
        let Some((_, key)) = results.orbitals.running.filter(|(job, _)| *job == job_id) else {
            return;
        };
        results.orbitals.running = None;
        let text = String::from_utf8_lossy(cube_text);
        match orcaview_core::io::cube::parse_cube(&text, "orbital") {
            Ok(cube) => {
                results.orbitals.cubes.insert(key, cube);
                self.show_orbital(key);
            }
            Err(err) => results.orbitals.error = Some(format!("轨道网格解析失败: {err}")),
        }
    }

    /// Read the property file once, when the charges are first looked at.
    pub fn read_property_file_if_needed(&mut self, ctx: &egui::Context) {
        let Some(results) = self.orca_results.as_mut() else {
            return;
        };
        if results.tab != ResultsTab::Properties
            || !matches!(results.property_file, PropertyFile::NotRead)
        {
            return;
        }
        let Some(output_path) = results.source_path.clone() else {
            return;
        };
        let orca_path = match &self.worker.env {
            EnvState::Unknown | EnvState::Detecting(_) => return,
            EnvState::Failed(err) => {
                results.property_file = PropertyFile::Failed(err.clone());
                return;
            }
            EnvState::Ready(env) => match &env.orca {
                Some(orca) => orca.path.clone(),
                None => {
                    results.property_file = PropertyFile::Failed("没有找到 ORCA".into());
                    return;
                }
            },
        };
        let sent = self.worker.request(ctx, Vec::new(), |job_id| WorkerRequest::ReadProperties {
            job_id,
            output_path,
            orca_path,
        });
        results.property_file = match sent {
            Ok(job) => PropertyFile::Reading(job),
            Err(err) => PropertyFile::Failed(err),
        };
    }

    pub fn draw_clean_panel(&mut self, ctx: &egui::Context) {
        if !self.clean.show {
            return;
        }
        self.worker.ensure_env(ctx);
        let mut open = true;
        let (mut start, mut cancel, mut discard) = (false, false, false);
        let mut accept = None;
        egui::Window::new("Clean Geometry (预优化)")
            .open(&mut open)
            .resizable(false)
            .default_width(380.0)
            .show(ctx, |ui| {
                let running = matches!(self.clean.stage, CleanStage::Running(_));
                ui.add_enabled_ui(!running, |ui| {
                    for backend in CleanBackend::ALL {
                        let available = match (backend, self.worker.env_info()) {
                            (_, None) => backend != CleanBackend::Xtb,
                            (CleanBackend::Xtb, Some(env)) => env.xtb.is_some(),
                            (_, Some(env)) => env.rdkit_version.is_some(),
                        };
                        ui.add_enabled_ui(available, |ui| {
                            ui.radio_value(&mut self.clean.backend, backend, backend.label())
                                .on_disabled_hover_text("没有检测到，请在 Help → Diagnostics 中设置");
                        });
                    }
                    let can_restrict =
                        !self.selection.is_empty() && self.clean.backend != CleanBackend::Xtb;
                    self.clean.only_selected &= can_restrict;
                    ui.add_enabled(
                        can_restrict,
                        egui::Checkbox::new(
                            &mut self.clean.only_selected,
                            format!("只移动选中的 {} 个原子", self.selection.len()),
                        ),
                    )
                    .on_disabled_hover_text("需要先选中原子；xTB 不能严格固定其余原子");
                });
                ui.small(format!(
                    "电荷 {}，多重度 {}",
                    self.structure.charge, self.structure.multiplicity
                ));
                if let EnvState::Failed(err) = &self.worker.env {
                    ui.colored_label(FAIL, err);
                }
                ui.separator();

                match &self.clean.stage {
                    CleanStage::Running(_) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("计算中…");
                            cancel = ui.button("取消").clicked();
                        });
                    }
                    CleanStage::Candidate(candidate) => {
                        ui.colored_label(CANDIDATE, "橙色线为候选结构，画布上的分子尚未改变");
                        ui.monospace(format!("方法    {}", candidate.method));
                        ui.monospace(format!("能量    {}", candidate.energy));
                        ui.monospace(format!("RMSD    {:.3} Å", candidate.rmsd));
                        ui.monospace(format!("最大位移 {:.3} Å", candidate.max_shift));
                        if !candidate.converged {
                            ui.colored_label(WARN, "优化没有收敛");
                        }
                        ui.horizontal(|ui| {
                            if ui.button("采用").clicked() {
                                accept = Some(candidate.clone());
                            }
                            discard = ui.button("放弃").clicked();
                            start = ui.button("重新计算").clicked();
                        });
                    }
                    CleanStage::Idle | CleanStage::Failed(_) => {
                        if let CleanStage::Failed(err) = &self.clean.stage {
                            ui.colored_label(FAIL, err);
                        }
                        let has_atoms = self.structure.atom_count() > 0;
                        start = ui
                            .add_enabled(has_atoms, egui::Button::new("开始"))
                            .clicked();
                    }
                }
            });
        if cancel || (!open && matches!(self.clean.stage, CleanStage::Running(_))) {
            self.cancel_clean();
        }
        if discard || !open {
            self.clean.stage = CleanStage::Idle;
        }
        if start {
            self.start_clean(ctx);
        }
        if let Some(candidate) = accept {
            self.accept_clean(candidate);
        }
        self.clean.show = open;
    }

    /// Draw the candidate geometry over the unchanged molecule.
    pub fn draw_clean_overlay(&self, ui: &egui::Ui, rect: egui::Rect) {
        let CleanStage::Candidate(candidate) = &self.clean.stage else {
            return;
        };
        if candidate.version != self.structure.version {
            return;
        }
        let painter = ui.painter_at(rect);
        let project = |id: AtomId| {
            let (_, _, after) = candidate.moves[self.structure.orca_index(id)?];
            self.project_to_screen(after, rect)
        };
        for bond in &self.structure.bonds {
            if let (Some(a), Some(b)) = (project(bond.a), project(bond.b)) {
                painter.line_segment([a, b], egui::Stroke::new(2.0_f32, CANDIDATE));
            }
        }
    }

    /// "External tools" section of the Diagnostics window.
    pub fn draw_tool_diagnostics(&mut self, ui: &mut egui::Ui) {
        self.worker.ensure_env(ui.ctx());
        ui.label(egui::RichText::new("Python 与计算程序").strong());
        egui::Grid::new("tool_settings").num_columns(2).show(ui, |ui| {
            let settings = &mut self.worker.settings;
            for (label, value, hint) in [
                ("Python", &mut settings.python, "python3"),
                ("ORCA", &mut settings.orca_path, "自动查找"),
                ("xTB", &mut settings.xtb_path, "自动查找"),
            ] {
                ui.label(label);
                ui.add(egui::TextEdit::singleline(value).desired_width(300.0).hint_text(hint));
                ui.end_row();
            }
        });
        let detecting = matches!(self.worker.env, EnvState::Detecting(_));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!detecting, egui::Button::new("保存并检测"))
                .clicked()
            {
                if let Err(err) = self.worker.settings.save() {
                    self.status_hint = format!("设置保存失败: {err}");
                }
                self.worker.opi = None;
                self.worker.detect_env(ui.ctx());
            }
            if detecting {
                ui.spinner();
            }
        });
        match &self.worker.env {
            EnvState::Ready(env) => draw_env_info(ui, env),
            EnvState::Failed(err) => {
                ui.colored_label(FAIL, err);
            }
            EnvState::Unknown | EnvState::Detecting(_) => {}
        }
    }
}

fn draw_env_info(ui: &mut egui::Ui, env: &EnvInfo) {
    let mut row = |found: bool, text: String| {
        ui.colored_label(if found { GOOD } else { WARN }, egui::RichText::new(text).monospace());
    };
    row(
        true,
        format!("Python {}  {}", env.python_version, env.python_executable),
    );
    for (name, tool) in [("ORCA", &env.orca), ("xTB", &env.xtb)] {
        match tool {
            Some(t) => row(true, format!("{name} {}  {}（{}）", t.version, t.path, t.source)),
            None => row(false, format!("{name} 未找到")),
        }
    }
    match (&env.opi_version, &env.opi_minimum_orca) {
        (Some(v), Some(min)) => row(true, format!("OPI {v}（要求 ORCA ≥ {min}）")),
        (Some(v), None) => row(true, format!("OPI {v}")),
        (None, _) => row(false, "OPI 未安装".into()),
    }
    match &env.rdkit_version {
        Some(v) => row(true, format!("RDKit {v}")),
        None => row(false, "RDKit 未安装".into()),
    }
    for rejected in &env.orca_rejected {
        ui.small(format!("跳过 {}（{}）", rejected.path, rejected.reason));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const ETHENE: &str = "6\nethene\nC 0 0 0\nC 1.5 0 0\nH -0.55 0.93 0\nH -0.55 -0.93 0\nH 2.05 0.93 0\nH 2.05 -0.93 0\n";

    fn app() -> OrcaViewApp {
        let mut app = OrcaViewApp::new(None);
        app.structure = orcaview_core::io::xyz::parse_xyz(ETHENE).unwrap();
        app
    }

    fn cleaned(job_id: JobId, version: StructureVersion, shift: f64) -> (WorkerResponse, Vec<u8>) {
        let s = orcaview_core::io::xyz::parse_xyz(ETHENE).unwrap();
        let mut coords: Vec<[f64; 3]> =
            s.atoms().iter().map(|a| to_dvec3(a.position).to_array()).collect();
        coords[1][0] -= 0.17;
        coords.iter_mut().for_each(|c| c[2] += shift);
        let response = WorkerResponse::GeometryCleaned {
            job_id,
            structure_version: version,
            method: "MMFF94".into(),
            energy_before: Some(2.0),
            energy_after: Some(1.0),
            energy_unit: "kcal/mol".into(),
            converged: true,
            binary_coords: orcaview_worker::BinaryMeta {
                dtype: "f64".into(),
                shape: vec![coords.len(), 3],
                unit: "angstrom".into(),
            },
        };
        (response, encode_coords(coords))
    }

    #[test]
    fn candidate_is_applied_only_on_accept_and_undone_in_one_step() {
        let mut app = app();
        let original: Vec<Vec3> = app.structure.atoms().iter().map(|a| a.position).collect();
        app.clean.stage = CleanStage::Running(JobId(3));
        // The whole molecule drifted by 5 Å; the candidate must lie on the original again.
        let (response, binary) = cleaned(JobId(3), app.structure.version, 5.0);
        app.apply_response(response, &binary);
        let CleanStage::Candidate(candidate) = app.clean.stage.clone() else {
            panic!("{:?}", app.clean.stage)
        };
        assert!(candidate.max_shift < 0.2, "{}", candidate.max_shift);
        assert_eq!(app.structure.atoms()[1].position, original[1]);

        app.accept_clean(candidate);
        assert_ne!(app.structure.atoms()[1].position, original[1]);
        assert!(app.undo.undo(&mut app.structure, &mut app.qmmm));
        let restored: Vec<Vec3> = app.structure.atoms().iter().map(|a| a.position).collect();
        assert_eq!(restored, original);
    }

    #[test]
    fn stale_and_foreign_results_are_dropped() {
        let mut app = app();
        let old = app.structure.version;
        app.clean.stage = CleanStage::Running(JobId(3));
        app.structure.bump_version();
        let (response, binary) = cleaned(JobId(3), old, 0.0);
        app.apply_response(response, &binary);
        assert!(matches!(app.clean.stage, CleanStage::Failed(_)));

        app.clean.stage = CleanStage::Idle;
        let (response, binary) = cleaned(JobId(2), app.structure.version, 0.0);
        app.apply_response(response, &binary);
        assert!(matches!(app.clean.stage, CleanStage::Idle));
    }

    #[test]
    fn panels_draw_in_every_stage_without_python() {
        let mut app = app();
        app.worker.settings.python = "/no/such/python".into();
        app.clean.show = true;
        app.show_qmmm_job_generator = true;
        app.worker.use_opi_input = true;
        app.selection_panel.show = true;
        app.link_preview.show = true;
        let id = app.structure.atoms()[0].id;
        app.qmmm.add_qm(id);
        let version = app.structure.version;
        let (response, binary) = cleaned(JobId(3), version, 0.0);
        app.clean.stage = CleanStage::Running(JobId(3));
        app.apply_response(response, &binary);
        let candidate = app.clean.stage.clone();
        let ctx = egui::Context::default();
        for stage in [CleanStage::Idle, CleanStage::Failed("x".into()), candidate] {
            app.clean.stage = stage;
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                app.draw_clean_panel(ctx);
                app.draw_qmmm_job_generator_panel(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.draw_tool_diagnostics(ui);
                    crate::builder_ui::periodic_table(ui);
                    app.draw_clean_overlay(ui, ui.max_rect());
                    app.draw_link_atom_overlay(ui, ui.max_rect());
                });
            });
        }
        // Without Python the generator falls back to the built-in text.
        assert!(matches!(app.worker.env, EnvState::Failed(_)));
        assert!(matches!(app.worker.opi, Some((_, OpiResult::Failed(_)))));
        assert!(matches!(app.clean.stage, CleanStage::Candidate(_)));
    }

    /// Needs a finished open-shell ORCA job with `.gbw` and `.property.txt` next to it:
    /// `ORCAVIEW_TEST_RESULT=.../oh.out`, plus the variables of `real_worker_end_to_end`.
    #[test]
    #[ignore = "needs ORCAVIEW_TEST_RESULT"]
    fn real_result_orbitals_and_charges() {
        let path = std::env::var("ORCAVIEW_TEST_RESULT").unwrap();
        let ctx = egui::Context::default();
        let mut app = OrcaViewApp::new(Some(path));
        app.worker.settings.python = std::env::var("ORCAVIEW_TEST_PYTHON").unwrap();
        app.worker.settings.orca_path = std::env::var("ORCAVIEW_TEST_ORCA").unwrap();
        fn results(app: &OrcaViewApp) -> &crate::results::ResultsViewState {
            app.orca_results.as_ref().unwrap()
        }
        let step = |app: &mut OrcaViewApp| {
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                app.draw_results_panel(ctx);
                egui::CentralPanel::default().show(ctx, |ui| {
                    app.draw_charge_overlays(ui, ui.max_rect());
                    app.draw_dipole_overlay(ui, ui.max_rect());
                });
            });
            std::thread::sleep(Duration::from_millis(10));
            app.poll_worker();
        };
        let started = Instant::now();
        app.orca_results.as_mut().unwrap().tab = ResultsTab::Properties;
        app.orca_results.as_mut().unwrap().show_dipole = true;
        while !matches!(results(&app).property_file, PropertyFile::Read) {
            assert!(started.elapsed() < Duration::from_secs(60), "{:?}", results(&app).property_file);
            step(&mut app);
        }
        let names: Vec<_> = results(&app).charge_sets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Mulliken", "Löwdin", "Hirshfeld"]);

        app.orca_results.as_mut().unwrap().tab = ResultsTab::Orbitals;
        assert_eq!(app.why_no_orbitals(), None);
        for beta in [false, true] {
            let levels = &results(&app).result.orbitals;
            let homo = levels.channel(beta)[levels.frontier(beta).0.unwrap()].index;
            let key = OrbitalKey { index: homo, beta, resolution: 40 };
            app.request_orbital(&ctx, key);
            while results(&app).orbitals.shown != Some(key) {
                assert!(started.elapsed() < Duration::from_secs(60));
                assert_eq!(results(&app).orbitals.error, None);
                step(&mut app);
            }
            let cube = &results(&app).orbitals.cubes[&key];
            assert_eq!(cube.structure.atom_count(), app.structure.atom_count());
            for (a, b) in cube.structure.atoms().iter().zip(app.structure.atoms()) {
                assert_eq!(a.element, b.element);
                assert!(a.position.distance(b.position) < 1e-3);
            }
            assert!(!app.surface_state.as_ref().unwrap().cached_verts.is_empty());
        }
        app.hide_orbital();
        assert!(app.surface_state.is_none());
    }

    /// Runs the real worker. Needs a Python with RDKit and OPI:
    /// `ORCAVIEW_TEST_PYTHON=... cargo test -p orcaview-app -- --ignored real_worker`
    #[test]
    #[ignore = "needs ORCAVIEW_TEST_PYTHON"]
    fn real_worker_end_to_end() {
        let ctx = egui::Context::default();
        let mut app = app();
        app.worker.settings = ToolSettings {
            python: std::env::var("ORCAVIEW_TEST_PYTHON").unwrap(),
            orca_path: std::env::var("ORCAVIEW_TEST_ORCA").unwrap_or_default(),
            xtb_path: String::new(),
        };
        let wait = |app: &mut OrcaViewApp, done: &dyn Fn(&OrcaViewApp) -> bool| {
            let started = Instant::now();
            while !done(app) {
                assert!(started.elapsed() < Duration::from_secs(60), "worker did not answer");
                std::thread::sleep(Duration::from_millis(10));
                app.poll_worker();
            }
        };

        app.worker.detect_env(&ctx);
        wait(&mut app, &|a| !matches!(a.worker.env, EnvState::Detecting(_)));
        println!("{:#?}", app.worker.env);
        assert!(app.worker.env_info().unwrap().rdkit_version.is_some());

        let mut backends = vec![CleanBackend::ForceField, CleanBackend::Uff];
        if app.worker.xtb_path().is_some() {
            backends.push(CleanBackend::Xtb);
        }
        for backend in backends {
            app.clean.backend = backend;
            app.start_clean(&ctx);
            wait(&mut app, &|a| !matches!(a.clean.stage, CleanStage::Running(_)));
            let CleanStage::Candidate(c) = &app.clean.stage else {
                panic!("{:?}", app.clean.stage)
            };
            let cc = c.moves[0].2.distance(c.moves[1].2);
            println!("{} C=C {cc:.3} Å, E {}, RMSD {:.3}", c.method, c.energy, c.rmsd);
            assert!((1.25..1.40).contains(&cc));
        }

        let id = app.structure.atoms()[0].id;
        app.qmmm.add_qm(id);
        app.qmmm.orcaff_path = Some("a.ORCAFF.prms".into());
        let fields = app.qmmm_job.input_fields(&app.structure, &app.qmmm).unwrap();
        let text = loop {
            match app.worker.opi_input(&ctx, fields.clone()) {
                OpiInput::Ready(text) => break text,
                OpiInput::Failed(err) => panic!("{err}"),
                OpiInput::Waiting => wait(&mut app, &|a| {
                    !matches!(a.worker.opi, Some((_, OpiResult::Waiting(_))))
                }),
            }
        };
        println!("{text}");
        assert!(text.contains("%qmmm") && text.contains("* pdbfile"));
    }
}
