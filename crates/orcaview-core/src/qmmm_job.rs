use std::path::{Path, PathBuf};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::io::pdb::write_pdb;
use crate::io::xyz::write_xyz;
use crate::{
    Atom, AtomId, Element, IssueSeverity, OrcaValidationIssue, QmmmCheckIssue,
    QmmmPartition, Structure,
};

/// ORCA multiscale QM/MM layer architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QmmmScheme {
    /// Standard 2-layer QM / MM using an `.ORCAFF.prms` force field (`! QMMM`).
    Qmmm,
    /// ORCA 6 force-field-free 2-layer QM / GFN2-xTB (`! QM/XTB`) — works directly from PDB!
    QmXtb,
    /// 2-layer QM / custom QM2 method (`! QM/QM2`, e.g., r2SCAN-3c or HF-3c as low layer).
    QmQm2,
    /// Standalone QM Cluster cutout with automatic H-link capping along boundary bonds.
    QmCluster,
}

impl QmmmScheme {
    pub const ALL: &'static [Self] = &[Self::Qmmm, Self::QmXtb, Self::QmQm2, Self::QmCluster];

    pub fn label(self) -> &'static str {
        match self {
            Self::Qmmm => "QM/MM (DFT + ORCAFF 力场)",
            Self::QmXtb => "QM/xTB (DFT + GFN2-xTB，免力场)",
            Self::QmQm2 => "QM/QM2 (高水平 DFT + 低层 QM2)",
            Self::QmCluster => "QM Cluster 切块 (自动 H 封端试算)",
        }
    }

    pub fn requires_orcaff(self) -> bool {
        matches!(self, Self::Qmmm)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QmmmTaskKind {
    SinglePoint,
    Opt,
    OptTs,
    Freq,
    OptFreq,
}

impl QmmmTaskKind {
    pub const ALL: &'static [Self] = &[
        Self::SinglePoint,
        Self::Opt,
        Self::OptTs,
        Self::Freq,
        Self::OptFreq,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SinglePoint => "单点能 (SP)",
            Self::Opt => "几何优化 (Opt)",
            Self::OptTs => "过渡态优化 (OptTS)",
            Self::Freq => "频率 (Freq)",
            Self::OptFreq => "优化 + 频率 (Opt Freq)",
        }
    }

    pub fn keyword(self) -> &'static str {
        match self {
            Self::SinglePoint => "SP",
            Self::Opt => "Opt",
            Self::OptTs => "OptTS",
            Self::Freq => "Freq",
            Self::OptFreq => "Opt Freq",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QmmmEmbedding {
    Electrostatic,
    Mechanical,
}

impl QmmmEmbedding {
    pub fn label(self) -> &'static str {
        match self {
            Self::Electrostatic => "静电嵌入 (Electrostatic，推荐)",
            Self::Mechanical => "机械嵌入 (Mechanical)",
        }
    }

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Electrostatic => "Electrostatic",
            Self::Mechanical => "Mechanical",
        }
    }
}

/// MM charge alteration at the QM/MM boundary, ORCA `%qmmm ChargeAlteration` (values as in OPI `BlockQmmm`).
/// ORCA 6.1.1 prints `CS` as "Charge shifting" (its default), `RCD` as "Redistributed charge and dipole".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QmmmChargeScheme {
    /// Charge shifting, ORCA's default. Projects saved before 2026-12-21 stored it as `Shift`.
    #[serde(alias = "Shift")]
    Cs,
    Rcd,
    Z0,
    Z1,
    Z2,
    Z3,
}

impl QmmmChargeScheme {
    pub const ALL: &'static [Self] = &[Self::Cs, Self::Rcd, Self::Z0, Self::Z1, Self::Z2, Self::Z3];

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Cs => "CS",
            Self::Rcd => "RCD",
            Self::Z0 => "Z0",
            Self::Z1 => "Z1",
            Self::Z2 => "Z2",
            Self::Z3 => "Z3",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QmmmIndexStyle {
    /// Compact 0-based ORCA ranges: `QMAtoms { 0:15 42 45:51 } end`
    CompactRanges,
    /// Encode QM in PDB occupancy (1.0) and Active in PDB B-factor (1.0),
    /// using `Use_QM_InfoFromPDB true` & `Use_Active_InfoFromPDB true`.
    PdbColumns,
}

impl QmmmIndexStyle {
    pub fn label(self) -> &'static str {
        match self {
            Self::CompactRanges => "显式 0-based 区间 (QMAtoms {a:b})",
            Self::PdbColumns => "写入 PDB 列 (Use_QM/Active_InfoFromPDB)",
        }
    }
}

/// Dedicated ORCA QM/MM task generator specification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrcaQmmmJobSpec {
    pub job_name: String,
    pub scheme: QmmmScheme,
    pub task: QmmmTaskKind,
    pub qm_method: String,
    pub qm_basis: String,
    pub qm2_method: String,
    pub embedding: QmmmEmbedding,
    pub charge_scheme: QmmmChargeScheme,
    pub index_style: QmmmIndexStyle,
    pub total_system_charge: i32,
    pub total_system_mult: u32,
    pub nprocs: u32,
    pub maxcore_mb: u32,
    pub tight_scf: bool,
    pub freeze_cluster_link_h: bool,
    pub link_h_distance_angstrom: f32,
    pub extra_qmmm_lines: String,
}

impl Default for OrcaQmmmJobSpec {
    fn default() -> Self {
        Self {
            job_name: "protein_qmmm".into(),
            scheme: QmmmScheme::Qmmm,
            task: QmmmTaskKind::Opt,
            qm_method: "r2SCAN-3c".into(),
            qm_basis: "def2-TZVP".into(),
            qm2_method: "HF-3c".into(),
            embedding: QmmmEmbedding::Electrostatic,
            charge_scheme: QmmmChargeScheme::Cs,
            index_style: QmmmIndexStyle::CompactRanges,
            total_system_charge: 0,
            total_system_mult: 1,
            nprocs: 8,
            maxcore_mb: 2500,
            tight_scf: true,
            freeze_cluster_link_h: true,
            link_h_distance_angstrom: 1.09,
            extra_qmmm_lines: String::new(),
        }
    }
}

/// Bidirectional atom mapping entry exported alongside a QM/MM bundle so calculation outputs
/// can always be mapped back onto the original protein hierarchy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QmmmAtomMapEntry {
    pub orca_index: usize,
    pub stable_atom_id: u64,
    pub element: String,
    pub atom_name: String,
    pub chain_id: Option<String>,
    pub res_name: Option<String>,
    pub res_seq: Option<i32>,
    pub is_qm: bool,
    pub is_active: bool,
}

/// Everything a multiscale ORCA input consists of, for writers other than `render_orca_input`
/// (the Python worker builds the same input through OPI).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QmmmInputFields {
    pub keywords: Vec<String>,
    pub nprocs: u32,
    pub maxcore_mb: u32,
    pub charge: i32,
    pub multiplicity: u32,
    pub coord_file: String,
    pub orcaff_filename: Option<String>,
    pub qm2_method: Option<String>,
    /// QM / active atoms are read from the PDB columns; the index lists are ignored then.
    pub use_pdb_columns: bool,
    pub qm_indices: Vec<usize>,
    pub active_indices: Vec<usize>,
    pub embedding: Option<String>,
    pub charge_alteration: Option<String>,
    pub charge_total: Option<i32>,
    pub mult_total: Option<u32>,
    pub extra_lines: Vec<String>,
}

/// Overrides for `OrcaQmmmJobSpec::export_bundle_with`.
#[derive(Debug, Clone, Copy, Default)]
pub struct QmmmBundleOptions<'a> {
    /// Write this text as the `.inp` instead of the built-in rendering.
    pub input_text: Option<&'a str>,
    /// Absolute path of ORCA, used as the default in `run_orca.sh`.
    pub orca_path: Option<&'a str>,
}

/// Extracted standalone QM Cluster structure with automatically placed H-link caps.
#[derive(Debug, Clone)]
pub struct QmClusterCutout {
    pub structure: Structure,
    pub real_qm_count: usize,
    pub link_h_indices: Vec<usize>,
}

/// Compress sorted 0-based indices into ORCA range syntax, e.g. `[0,1,2,3,7,10,11]` -> `"0:3 7 10:11"`.
pub fn format_orca_index_ranges(sorted: &[usize]) -> String {
    if sorted.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    let mut start = sorted[0];
    let mut prev = sorted[0];
    for &idx in &sorted[1..] {
        if idx == prev + 1 {
            prev = idx;
        } else {
            if start == prev {
                parts.push(start.to_string());
            } else {
                parts.push(format!("{start}:{prev}"));
            }
            start = idx;
            prev = idx;
        }
    }
    if start == prev {
        parts.push(start.to_string());
    } else {
        parts.push(format!("{start}:{prev}"));
    }
    parts.join(" ")
}

impl OrcaQmmmJobSpec {
    pub fn sanitized_job_name(&self) -> String {
        let stem: String = self
            .job_name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if stem.is_empty() {
            "protein_qmmm".into()
        } else {
            stem
        }
    }

    pub fn qm_method_bundles_basis(&self) -> bool {
        let m = self.qm_method.trim().to_ascii_lowercase();
        m.ends_with("-3c") || m.starts_with("xtb")
    }

    pub fn total_memory_gb(&self) -> f32 {
        (self.nprocs.max(1) as f32 * self.maxcore_mb as f32) / 1024.0
    }

    /// Build a standalone QM Cluster cutout with H-link atoms placed along every covalent QM-MM boundary.
    pub fn build_qm_cluster(&self, structure: &Structure, qmmm: &QmmmPartition) -> QmClusterCutout {
        let mut cluster = Structure::new(format!("{}_cluster", self.sanitized_job_name()));
        cluster.charge = qmmm.qm_charge;
        cluster.multiplicity = qmmm.qm_multiplicity.max(1);

        let qm_indices = qmmm.qm_orca_indices(structure);
        for &idx in &qm_indices {
            if let Some(atom) = structure.atoms().get(idx) {
                cluster.add_atom(Atom {
                    id: AtomId(0),
                    element: atom.element,
                    position: atom.position,
                    name: atom.name.clone(),
                    residue: atom.residue.clone(),
                    alt_loc: atom.alt_loc,
                    occupancy: 1.0,
                    temp_factor: 0.0,
                    is_hetatm: atom.is_hetatm,
                });
            }
        }
        let real_qm_count = cluster.atom_count();

        let mut link_h_indices = Vec::new();
        let d_link = self.link_h_distance_angstrom.clamp(0.95, 1.25);
        for bond in qmmm.boundary_bonds(structure) {
            if let (Some(qm_a), Some(mm_a)) = (
                structure.atom(bond.qm_atom),
                structure.atom(bond.mm_atom),
            ) {
                let dir = (mm_a.position - qm_a.position).normalize_or_zero();
                let dir = if dir.length_squared() < 1e-6 {
                    Vec3::X
                } else {
                    dir
                };
                let link_pos = qm_a.position + dir * d_link;
                let link_idx = cluster.atom_count();
                cluster.add_atom(Atom {
                    id: AtomId(0),
                    element: Element::H,
                    position: link_pos,
                    name: "HLNK".into(),
                    residue: qm_a.residue.clone(),
                    alt_loc: None,
                    occupancy: 0.0,
                    temp_factor: 0.0,
                    is_hetatm: true,
                });
                link_h_indices.push(link_idx);
            }
        }

        cluster.infer_covalent_bonds();
        QmClusterCutout {
            structure: cluster,
            real_qm_count,
            link_h_indices,
        }
    }

    /// Pre-flight validation tailored to the chosen ORCA multiscale scheme.
    pub fn validate(&self, structure: &Structure, qmmm: &QmmmPartition) -> Vec<OrcaValidationIssue> {
        let mut issues = Vec::new();

        if structure.atom_count() == 0 {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "当前画布为空，请先加载蛋白或分子结构。".into(),
            });
            return issues;
        }

        for q_issue in qmmm.validate(structure) {
            match q_issue {
                QmmmCheckIssue::EmptyQmRegion => issues.push(OrcaValidationIssue {
                    severity: IssueSeverity::Error,
                    message: "尚未划定 QM 区原子（请在 QM/MM 面板或右键将配体/活性位点加入 QM）。".into(),
                }),
                QmmmCheckIssue::MissingOrcaffFile => {
                    if self.scheme.requires_orcaff() {
                        issues.push(OrcaValidationIssue {
                            severity: IssueSeverity::Warning,
                            message: "QM/MM 模式未指定 ORCAFF 力场文件（如无力场，可改用 QM/xTB 或 QM Cluster 模式）。".into(),
                        });
                    }
                }
                QmmmCheckIssue::SuspiciousBoundaryOrder { bond } => {
                    issues.push(OrcaValidationIssue {
                        severity: IssueSeverity::Warning,
                        message: format!(
                            "跨区键 ({:?}-{:?}) 为 {:?}，建议把边界移到 C-C 单键或整残基入 QM。",
                            bond.qm_atom, bond.mm_atom, bond.order
                        ),
                    });
                }
                QmmmCheckIssue::ChargeEstimateMismatch {
                    manual_charge,
                    estimated_charge,
                } => {
                    issues.push(OrcaValidationIssue {
                        severity: IssueSeverity::Warning,
                        message: format!(
                            "QM 区手填电荷 ({manual_charge:+}) 与残基核算合计 ({estimated_charge:+}) 不一致（偶差 ±2 无法被奇偶校验发现，请重点核对）。"
                        ),
                    });
                }
                QmmmCheckIssue::UnconfirmedChargeItems { labels } => {
                    issues.push(OrcaValidationIssue {
                        severity: IssueSeverity::Warning,
                        message: format!(
                            "QM 区含待确认质子化/配体电荷项：{}。",
                            labels.join("、")
                        ),
                    });
                }
                QmmmCheckIssue::ElectronParityMismatch {
                    qm_electrons,
                    multiplicity,
                } => {
                    issues.push(OrcaValidationIssue {
                        severity: IssueSeverity::Error,
                        message: format!(
                            "QM 区（含连接氢）电子数 {qm_electrons} 与多重度 {multiplicity} 奇偶不匹配。"
                        ),
                    });
                }
            }
        }

        if self.qm_method.trim().is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "QM 高层方法不能为空。".into(),
            });
        }
        if !self.qm_method_bundles_basis() && self.qm_basis.trim().is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: format!("QM 方法 {} 需要指定基组。", self.qm_method.trim()),
            });
        }
        if self.scheme == QmmmScheme::QmQm2 && self.qm2_method.trim().is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "QM/QM2 模式需要指定低层 QM2 方法（如 HF-3c 或 B97-3c）。".into(),
            });
        }

        let rc = qmmm.region_counts(structure);
        if self.task != QmmmTaskKind::SinglePoint && rc.qm_active + rc.mm_active == 0 {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Warning,
                message: "优化任务的活动原子数为 0（所有原子均被固定）。".into(),
            });
        }

        issues
    }

    /// Keywords of the simple input line, in order.
    pub fn simple_keywords(&self) -> Vec<String> {
        let mut kw: Vec<String> = Vec::new();
        match self.scheme {
            QmmmScheme::Qmmm => kw.push("QMMM".into()),
            QmmmScheme::QmXtb => kw.push("QM/XTB".into()),
            QmmmScheme::QmQm2 => kw.push("QM/QM2".into()),
            QmmmScheme::QmCluster => {}
        }
        kw.extend(self.task.keyword().split_whitespace().map(str::to_string));
        kw.push(self.qm_method.trim().to_string());
        if !self.qm_method_bundles_basis() && !self.qm_basis.trim().is_empty() {
            kw.push(self.qm_basis.trim().to_string());
            kw.push("RIJCOSX".into());
            kw.push("def2/J".into());
        }
        if self.tight_scf {
            kw.push("TightSCF".into());
        }
        kw
    }

    /// The same input as `render_orca_input`, as separate fields. `None` for a QM cluster,
    /// which is an ordinary calculation without a `%qmmm` block.
    pub fn input_fields(
        &self,
        structure: &Structure,
        qmmm: &QmmmPartition,
    ) -> Option<QmmmInputFields> {
        if self.scheme == QmmmScheme::QmCluster {
            return None;
        }
        let force_field = self.scheme == QmmmScheme::Qmmm;
        Some(QmmmInputFields {
            keywords: self.simple_keywords(),
            nprocs: self.nprocs,
            maxcore_mb: self.maxcore_mb.max(256),
            charge: qmmm.qm_charge,
            multiplicity: qmmm.qm_multiplicity.max(1),
            coord_file: format!("{}.pdb", self.sanitized_job_name()),
            orcaff_filename: qmmm.orcaff_path.clone().filter(|_| force_field),
            qm2_method: (self.scheme == QmmmScheme::QmQm2)
                .then(|| self.qm2_method.trim().to_string()),
            use_pdb_columns: self.index_style == QmmmIndexStyle::PdbColumns,
            qm_indices: qmmm.qm_orca_indices(structure),
            active_indices: qmmm.active_orca_indices(structure),
            embedding: force_field.then(|| self.embedding.keyword().to_string()),
            charge_alteration: force_field.then(|| self.charge_scheme.keyword().to_string()),
            charge_total: (!force_field).then_some(self.total_system_charge),
            mult_total: (!force_field).then(|| self.total_system_mult.max(1)),
            extra_lines: self
                .extra_qmmm_lines
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect(),
        })
    }

    /// Render the exact ORCA `.inp` file for this QM/MM or QM Cluster workflow.
    pub fn render_orca_input(&self, structure: &Structure, qmmm: &QmmmPartition) -> String {
        let stem = self.sanitized_job_name();
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!(
            "# ORCA {} input generated by ORCAview ({stem})",
            self.scheme.label()
        ));
        if self.nprocs > 1 {
            lines.push(format!(
                "# Parallel: {} cores x {} MB/core (~{:.2} GB nominal); invoke ORCA via absolute path.",
                self.nprocs,
                self.maxcore_mb,
                self.total_memory_gb()
            ));
        }

        // 1. Simple input line (`! ...`)
        let kw = self.simple_keywords();
        lines.push(format!("! {}", kw.join(" ")));
        lines.push(String::new());

        // 2. Parallel & memory
        if self.nprocs > 1 {
            lines.push(format!("%pal nprocs {} end", self.nprocs));
        }
        lines.push(format!("%maxcore {}", self.maxcore_mb.max(256)));

        // 3. Standalone QM Cluster mode
        if self.scheme == QmmmScheme::QmCluster {
            let cutout = self.build_qm_cluster(structure, qmmm);
            if self.freeze_cluster_link_h && !cutout.link_h_indices.is_empty() {
                lines.push(String::new());
                lines.push("%geom".into());
                lines.push("  Constraints".into());
                for &idx in &cutout.link_h_indices {
                    lines.push(format!("    {{ C {idx} C }}   # link H cap"));
                }
                lines.push("  end".into());
                lines.push("end".into());
            }
            lines.push(String::new());
            lines.push(format!(
                "# QM Cluster: {} real QM atoms + {} link H caps",
                cutout.real_qm_count,
                cutout.link_h_indices.len()
            ));
            lines.push(format!(
                "* xyzfile {} {} {stem}_cluster.xyz",
                qmmm.qm_charge,
                qmmm.qm_multiplicity.max(1)
            ));
            lines.push(String::new());
            return lines.join("\n");
        }

        // 4. `%qmmm ... end` block for QMMM / QM/XTB / QM/QM2
        lines.push(String::new());
        lines.push("%qmmm".into());

        if self.scheme == QmmmScheme::Qmmm {
            if let Some(ff) = &qmmm.orcaff_path {
                lines.push(format!("  ORCAFFFilename \"{ff}\""));
            } else {
                lines.push("  # ORCAFFFilename \"system.ORCAFF.prms\"   (请补齐力场文件)".into());
            }
        } else if self.scheme == QmmmScheme::QmQm2 {
            lines.push(format!("  QM2CustomMethod \"{}\"", self.qm2_method.trim()));
        }

        match self.index_style {
            QmmmIndexStyle::CompactRanges => {
                let qm_idx = qmmm.qm_orca_indices(structure);
                let act_idx = qmmm.active_orca_indices(structure);
                lines.push(format!(
                    "  QMAtoms {{{}}} end",
                    format_orca_index_ranges(&qm_idx)
                ));
                if !act_idx.is_empty() {
                    lines.push(format!(
                        "  ActiveAtoms {{{}}} end",
                        format_orca_index_ranges(&act_idx)
                    ));
                }
            }
            QmmmIndexStyle::PdbColumns => {
                lines.push("  Use_QM_InfoFromPDB true".into());
                lines.push("  Use_Active_InfoFromPDB true".into());
            }
        }

        if self.scheme == QmmmScheme::Qmmm {
            lines.push(format!("  Embedding {}", self.embedding.keyword()));
            lines.push(format!("  ChargeAlteration {}", self.charge_scheme.keyword()));
        }
        if self.scheme != QmmmScheme::Qmmm {
            lines.push(format!("  Charge_Total {}", self.total_system_charge));
            lines.push(format!("  Mult_Total {}", self.total_system_mult.max(1)));
        }

        if !self.extra_qmmm_lines.trim().is_empty() {
            for extra in self.extra_qmmm_lines.lines() {
                if !extra.trim().is_empty() {
                    lines.push(format!("  {}", extra.trim()));
                }
            }
        }
        lines.push("end".into());

        // 5. Coordinate block (`* pdbfile <qm_charge> <qm_mult> <stem>.pdb`)
        lines.push(String::new());
        lines.push(format!(
            "* pdbfile {} {} {stem}.pdb",
            qmmm.qm_charge,
            qmmm.qm_multiplicity.max(1)
        ));
        lines.push(String::new());
        lines.join("\n")
    }

    /// Export a complete, self-contained ORCA QM/MM job directory `<parent_dir>/<job_name>/`
    /// containing `.inp`, aligned `.pdb` (or `_cluster.xyz`), `_atom_map.json`, and `run_orca.sh`.
    pub fn export_qmmm_bundle(
        &self,
        parent_dir: &Path,
        structure: &Structure,
        qmmm: &QmmmPartition,
    ) -> std::io::Result<Vec<PathBuf>> {
        self.export_bundle_with(parent_dir, structure, qmmm, QmmmBundleOptions::default())
    }

    pub fn export_bundle_with(
        &self,
        parent_dir: &Path,
        structure: &Structure,
        qmmm: &QmmmPartition,
        options: QmmmBundleOptions<'_>,
    ) -> std::io::Result<Vec<PathBuf>> {
        let stem = self.sanitized_job_name();
        let job_dir = parent_dir.join(&stem);
        std::fs::create_dir_all(&job_dir)?;

        let mut written = Vec::new();

        // 1. Write `.inp`
        let inp_path = job_dir.join(format!("{stem}.inp"));
        let inp_text = match options.input_text {
            Some(text) => text.to_string(),
            None => self.render_orca_input(structure, qmmm),
        };
        std::fs::write(&inp_path, inp_text)?;
        written.push(inp_path);

        // 2. Write coordinate file (`.pdb` with optional QM/Active PDB columns, or `_cluster.xyz`)
        if self.scheme == QmmmScheme::QmCluster {
            let cutout = self.build_qm_cluster(structure, qmmm);
            let xyz_path = job_dir.join(format!("{stem}_cluster.xyz"));
            std::fs::write(&xyz_path, write_xyz(&cutout.structure))?;
            written.push(xyz_path);
        } else {
            let mut export_struct = structure.clone();
            if self.index_style == QmmmIndexStyle::PdbColumns {
                for atom in export_struct.atoms().iter().map(|a| a.id).collect::<Vec<_>>() {
                    let is_qm = qmmm.qm_atoms.contains(&atom);
                    let is_act = qmmm.active_atoms.contains(&atom);
                    if let Some(a) = export_struct.atom_mut(atom) {
                        a.occupancy = if is_qm { 1.0 } else { 0.0 };
                        a.temp_factor = if is_act { 1.0 } else { 0.0 };
                    }
                }
            }
            let pdb_path = job_dir.join(format!("{stem}.pdb"));
            std::fs::write(&pdb_path, write_pdb(&export_struct))?;
            written.push(pdb_path);
        }

        // 3. Write bidirectional atom mapping JSON for lossless result reload
        let atom_map: Vec<QmmmAtomMapEntry> = structure
            .atoms()
            .iter()
            .enumerate()
            .map(|(idx, a)| QmmmAtomMapEntry {
                orca_index: idx,
                stable_atom_id: a.id.0,
                element: a.element.symbol().to_string(),
                atom_name: a.name.clone(),
                chain_id: a.residue.as_ref().map(|r| r.chain_id.clone()),
                res_name: a.residue.as_ref().map(|r| r.res_name.clone()),
                res_seq: a.residue.as_ref().map(|r| r.res_seq),
                is_qm: qmmm.qm_atoms.contains(&a.id),
                is_active: qmmm.active_atoms.contains(&a.id),
            })
            .collect();
        let map_path = job_dir.join(format!("{stem}_atom_map.json"));
        let map_json = serde_json::to_string_pretty(&atom_map)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(&map_path, map_json)?;
        written.push(map_path);

        // 4. Write helper launcher script `run_orca.sh`
        let sh_path = job_dir.join("run_orca.sh");
        let default_orca = options.orca_path.unwrap_or("$(which orca)");
        let sh_content = format!(
            "#!/usr/bin/env bash\n# Generated by ORCAview ({stem})\n# Note: ORCA parallel jobs require invoking the full path to the `orca` binary.\nORCA_BIN=\"${{ORCA_BIN:-{default_orca}}}\"\n\"$ORCA_BIN\" \"{stem}.inp\" > \"{stem}.out\" 2>&1\n"
        );
        std::fs::write(&sh_path, sh_content)?;
        written.push(sh_path);

        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Bond, BondOrder, BondSource};

    #[test]
    fn test_orca_index_range_compression() {
        assert_eq!(format_orca_index_ranges(&[0, 1, 2, 3, 7, 10, 11]), "0:3 7 10:11");
        assert_eq!(format_orca_index_ranges(&[5]), "5");
        assert_eq!(format_orca_index_ranges(&[]), "");
    }

    #[test]
    fn test_qm_cluster_caps_boundary_and_qm_xtb_needs_no_orcaff() {
        let mut s = Structure::new("ethane");
        let c1 = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::C,
            position: Vec3::ZERO,
            name: "C1".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let c2 = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::C,
            position: Vec3::new(1.54, 0.0, 0.0),
            name: "C2".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let h1 = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::H,
            position: Vec3::new(-0.5, 0.9, 0.0),
            name: "H1".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let h2 = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::H,
            position: Vec3::new(-0.5, -0.9, 0.0),
            name: "H2".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let h3 = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::H,
            position: Vec3::new(-0.5, 0.0, 0.9),
            name: "H3".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        s.bonds.push(Bond {
            a: c1,
            b: c2,
            order: BondOrder::Single,
            source: BondSource::ForceFieldTopology,
        });

        let mut part = QmmmPartition::new();
        for id in [c1, h1, h2, h3] {
            part.add_qm(id);
        }

        // QM/xTB without ORCAFF should have zero issues!
        let mut spec = OrcaQmmmJobSpec::default();
        spec.scheme = QmmmScheme::QmXtb;
        assert!(spec.validate(&s, &part).is_empty());
        let inp = spec.render_orca_input(&s, &part);
        assert!(inp.contains("! QM/XTB Opt r2SCAN-3c TightSCF"));
        assert!(inp.contains("QMAtoms {0 2:4} end"));

        // QM Cluster should add 1 link H at x = 1.09
        spec.scheme = QmmmScheme::QmCluster;
        let cutout = spec.build_qm_cluster(&s, &part);
        assert_eq!(cutout.real_qm_count, 4);
        assert_eq!(cutout.link_h_indices, vec![4]);
        assert!((cutout.structure.atoms()[4].position.x - 1.09).abs() < 1e-4);
    }

    #[test]
    fn test_bundle_uses_given_input_text_and_orca_path() {
        let s = crate::io::xyz::parse_xyz("2\nH2\nH 0 0 0\nH 0 0 0.74\n").unwrap();
        let mut part = QmmmPartition::new();
        part.add_qm(s.atoms()[0].id);
        let spec = OrcaQmmmJobSpec::default();
        let fields = spec.input_fields(&s, &part).unwrap();
        assert_eq!(fields.keywords, ["QMMM", "Opt", "r2SCAN-3c", "TightSCF"]);
        assert_eq!(fields.qm_indices, [0]);

        let dir = std::env::temp_dir().join(format!("orcaview_bundle_{}", std::process::id()));
        let options = QmmmBundleOptions {
            input_text: Some("! from opi\n"),
            orca_path: Some("/opt/orca/orca"),
        };
        spec.export_bundle_with(&dir, &s, &part, options).unwrap();
        let job = dir.join("protein_qmmm");
        let inp = std::fs::read_to_string(job.join("protein_qmmm.inp")).unwrap();
        let script = std::fs::read_to_string(job.join("run_orca.sh")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(inp, "! from opi\n");
        assert!(script.contains("ORCA_BIN=\"${ORCA_BIN:-/opt/orca/orca}\""), "{script}");
    }

    /// ORCA 6.1.1 only knows `ChargeAlteration` (Z0/Z1/Z2/Z3/RCD/CS); `Charge_Scheme Shift` aborts the run.
    #[test]
    fn test_charge_alteration_keyword_and_legacy_shift() {
        let legacy: QmmmChargeScheme = serde_json::from_str("\"Shift\"").unwrap();
        assert_eq!(legacy, QmmmChargeScheme::Cs);
        assert_eq!(OrcaQmmmJobSpec::default().charge_scheme, QmmmChargeScheme::Cs);

        let mut s = Structure::new("one");
        let a = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::C,
            position: Vec3::ZERO,
            name: "C1".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let mut part = QmmmPartition::new();
        part.add_qm(a);
        let inp = OrcaQmmmJobSpec::default().render_orca_input(&s, &part);
        assert!(inp.contains("  ChargeAlteration CS"), "{inp}");
        assert!(!inp.contains("Charge_Scheme"), "{inp}");
    }
}
