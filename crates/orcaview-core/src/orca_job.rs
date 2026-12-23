use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::io::xyz::write_xyz;
use crate::{AtomId, QmmmCheckIssue, QmmmPartition, Structure};

/// High-level ORCA job workflows (ORCA-native, not Gaussian Route-line clones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrcaTaskType {
    SinglePoint,
    Opt,
    Freq,
    OptFreq,
    OptTs,
    Irc,
    NebTs,
    RelaxedScan,
    Tddft,
    Goat,
    CompoundOptFreqSp,
    QmmmSp,
    QmmmOpt,
}

impl OrcaTaskType {
    pub const ALL: &'static [Self] = &[
        Self::SinglePoint,
        Self::Opt,
        Self::Freq,
        Self::OptFreq,
        Self::OptTs,
        Self::Irc,
        Self::NebTs,
        Self::RelaxedScan,
        Self::Tddft,
        Self::Goat,
        Self::CompoundOptFreqSp,
        Self::QmmmSp,
        Self::QmmmOpt,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SinglePoint => "单点能 (SP)",
            Self::Opt => "几何优化 (Opt)",
            Self::Freq => "频率计算 (Freq)",
            Self::OptFreq => "优化 + 频率 (Opt Freq)",
            Self::OptTs => "过渡态优化 (OptTS)",
            Self::Irc => "反应路径 (IRC)",
            Self::NebTs => "过渡态搜索 (NEB-TS)",
            Self::RelaxedScan => "柔性扫描 (Opt + Scan)",
            Self::Tddft => "激发态 / UV-Vis (TDDFT)",
            Self::Goat => "全局构象搜索 (GOAT)",
            Self::CompoundOptFreqSp => "多步复合 (%compound OptFreq→SP)",
            Self::QmmmSp => "QM/MM 单点 (QMMM)",
            Self::QmmmOpt => "QM/MM 优化 (QMMM Opt)",
        }
    }

    pub fn is_qmmm(self) -> bool {
        matches!(self, Self::QmmmSp | Self::QmmmOpt)
    }

    pub fn uses_geom_block(self) -> bool {
        matches!(
            self,
            Self::Opt | Self::OptFreq | Self::OptTs | Self::RelaxedScan | Self::QmmmOpt
        )
    }

    pub fn simple_keywords(self, numerical_freq: bool) -> &'static str {
        match self {
            Self::SinglePoint => "SP",
            Self::Opt => "Opt",
            Self::Freq => {
                if numerical_freq {
                    "NumFreq"
                } else {
                    "Freq"
                }
            }
            Self::OptFreq => {
                if numerical_freq {
                    "Opt NumFreq"
                } else {
                    "Opt Freq"
                }
            }
            Self::OptTs => "OptTS",
            Self::Irc => "IRC",
            Self::NebTs => "NEB-TS",
            Self::RelaxedScan => "Opt",
            Self::Tddft => "SP",
            Self::Goat => "GOAT",
            Self::CompoundOptFreqSp => "",
            Self::QmmmSp => "QMMM",
            Self::QmmmOpt => "QMMM Opt",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SpinTreatment {
    #[default]
    Auto,
    Rks,
    Uks,
}

impl SpinTreatment {
    pub const ALL: &'static [Self] = &[Self::Auto, Self::Rks, Self::Uks];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动 (ORCA 默认)",
            Self::Rks => "闭壳层 (RKS / RHF)",
            Self::Uks => "开壳层 (UKS / UHF)",
        }
    }

    pub fn keyword(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Rks => Some("RKS"),
            Self::Uks => Some("UKS"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScfConvergence {
    Normal,
    #[default]
    Tight,
    VeryTight,
    SlowConv,
    VerySlowConv,
}

impl ScfConvergence {
    pub const ALL: &'static [Self] = &[
        Self::Normal,
        Self::Tight,
        Self::VeryTight,
        Self::SlowConv,
        Self::VerySlowConv,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "NormalSCF",
            Self::Tight => "TightSCF (推荐)",
            Self::VeryTight => "VeryTightSCF",
            Self::SlowConv => "TightSCF SlowConv (难收敛)",
            Self::VerySlowConv => "TightSCF VerySlowConv",
        }
    }

    pub fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Normal => &["NormalSCF"],
            Self::Tight => &["TightSCF"],
            Self::VeryTight => &["VeryTightSCF"],
            Self::SlowConv => &["TightSCF", "SlowConv"],
            Self::VerySlowConv => &["TightSCF", "VerySlowConv"],
        }
    }
}

/// Per-element basis / ECP override emitted in `%basis ... end` (essential for transition metals).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElementBasisOverride {
    pub element: String,
    pub gto: String,
    pub ecp: String,
}

/// ORCA dispersion correction options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DispersionModel {
    None,
    D3BJ,
    D4,
}

impl DispersionModel {
    pub const ALL: &'static [Self] = &[Self::None, Self::D3BJ, Self::D4];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "无 / 方法内置",
            Self::D3BJ => "D3BJ",
            Self::D4 => "D4",
        }
    }

    pub fn keyword(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::D3BJ => Some("D3BJ"),
            Self::D4 => Some("D4"),
        }
    }
}

/// ORCA integration grid presets (ORCA 6 defaults to DEFGRID2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrcaGrid {
    Default,
    DefGrid1,
    DefGrid2,
    DefGrid3,
}

impl OrcaGrid {
    pub const ALL: &'static [Self] = &[
        Self::Default,
        Self::DefGrid1,
        Self::DefGrid2,
        Self::DefGrid3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "默认 (DEFGRID2)",
            Self::DefGrid1 => "DEFGRID1 (快)",
            Self::DefGrid2 => "DEFGRID2 (标准)",
            Self::DefGrid3 => "DEFGRID3 (精细)",
        }
    }

    pub fn keyword(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::DefGrid1 => Some("DEFGRID1"),
            Self::DefGrid2 => Some("DEFGRID2"),
            Self::DefGrid3 => Some("DEFGRID3"),
        }
    }
}

/// ORCA RI approximation modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RiApprox {
    Auto,
    None,
    RiJCosx,
    RiOnx,
    Ri,
}

impl RiApprox {
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::None,
        Self::RiJCosx,
        Self::RiOnx,
        Self::Ri,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动 (ORCA 推荐)",
            Self::None => "关闭 (NORI)",
            Self::RiJCosx => "RIJCOSX + def2/J",
            Self::RiOnx => "RI-JK",
            Self::Ri => "RI (纯泛函)",
        }
    }
}

/// ORCA implicit solvation models.
/// Unlike Gaussian's SCRF=(SMD,...), ORCA enables SMD via `%cpcm smd true ... end`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrcaSolvation {
    None,
    Cpcm { solvent: String },
    Smd { solvent: String },
}

impl OrcaSolvation {
    pub const COMMON_SOLVENTS: &'static [&'static str] = &[
        "Water",
        "Acetonitrile",
        "DMSO",
        "Methanol",
        "Ethanol",
        "THF",
        "DCM",
        "Chloroform",
        "Toluene",
        "Hexane",
        "DMF",
        "Acetone",
    ];
}

/// How coordinates are referenced inside the `.inp` file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CoordMode {
    /// Inline `* xyz <charge> <mult> ... *`
    InlineXyz,
    /// External `* xyzfile <charge> <mult> <job_name>.xyz`
    ExternalXyzFile,
    /// External `* pdbfile <charge> <mult> <pdb_file>` (common for ORCA QM/MM)
    ExternalPdbFile,
}

impl CoordMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::InlineXyz => "内联坐标 (* xyz)",
            Self::ExternalXyzFile => "外部 XYZ (* xyzfile)",
            Self::ExternalPdbFile => "外部 PDB (* pdbfile)",
        }
    }
}

/// Geometry constraint bound to stable `AtomId`s (mapped to 0-based ORCA indices on export).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeomConstraint {
    FreezeAtom(AtomId),
    FreezeBond(AtomId, AtomId),
    FreezeAngle(AtomId, AtomId, AtomId),
    FreezeDihedral(AtomId, AtomId, AtomId, AtomId),
}

impl GeomConstraint {
    pub fn atom_ids(&self) -> Vec<AtomId> {
        match *self {
            Self::FreezeAtom(a) => vec![a],
            Self::FreezeBond(a, b) => vec![a, b],
            Self::FreezeAngle(a, b, c) => vec![a, b, c],
            Self::FreezeDihedral(a, b, c, d) => vec![a, b, c, d],
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::FreezeAtom(_) => "冻结原子 (C)",
            Self::FreezeBond(_, _) => "冻结键长 (B)",
            Self::FreezeAngle(_, _, _) => "冻结键角 (A)",
            Self::FreezeDihedral(_, _, _, _) => "冻结二面角 (D)",
        }
    }

    pub fn render_orca_line(&self, structure: &Structure) -> Option<String> {
        match *self {
            Self::FreezeAtom(a) => {
                let ia = structure.orca_index(a)?;
                Some(format!("{{ C {ia} C }}"))
            }
            Self::FreezeBond(a, b) => {
                let ia = structure.orca_index(a)?;
                let ib = structure.orca_index(b)?;
                Some(format!("{{ B {ia} {ib} C }}"))
            }
            Self::FreezeAngle(a, b, c) => {
                let ia = structure.orca_index(a)?;
                let ib = structure.orca_index(b)?;
                let ic = structure.orca_index(c)?;
                Some(format!("{{ A {ia} {ib} {ic} C }}"))
            }
            Self::FreezeDihedral(a, b, c, d) => {
                let ia = structure.orca_index(a)?;
                let ib = structure.orca_index(b)?;
                let ic = structure.orca_index(c)?;
                let id = structure.orca_index(d)?;
                Some(format!("{{ D {ia} {ib} {ic} {id} C }}"))
            }
        }
    }
}

/// Target internal coordinate for an ORCA `%geom Scan ... end` relaxed surface scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScanTarget {
    Bond(AtomId, AtomId),
    Angle(AtomId, AtomId, AtomId),
    Dihedral(AtomId, AtomId, AtomId, AtomId),
}

impl ScanTarget {
    pub fn atom_ids(&self) -> Vec<AtomId> {
        match *self {
            Self::Bond(a, b) => vec![a, b],
            Self::Angle(a, b, c) => vec![a, b, c],
            Self::Dihedral(a, b, c, d) => vec![a, b, c, d],
        }
    }

    pub fn unit(&self) -> &'static str {
        match self {
            Self::Bond(_, _) => "Å",
            Self::Angle(_, _, _) | Self::Dihedral(_, _, _, _) => "°",
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Bond(_, _) => "键长 (B)",
            Self::Angle(_, _, _) => "键角 (A)",
            Self::Dihedral(_, _, _, _) => "二面角 (D)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanCoordinate {
    pub target: ScanTarget,
    pub start: f32,
    pub end: f32,
    /// Number of scan points (NOT intervals), matching ORCA `= start, end, num_points`.
    pub num_points: u32,
}

impl ScanCoordinate {
    /// Returns the actual sampled coordinate values so the UI can show start, end, and step
    /// unambiguously (preventing the classic points-vs-steps off-by-one mistake).
    pub fn sample_values(&self) -> Vec<f32> {
        let n = self.num_points;
        if n == 0 {
            return Vec::new();
        }
        if n == 1 {
            return vec![self.start];
        }
        let step = (self.end - self.start) / (n - 1) as f32;
        (0..n).map(|i| self.start + step * i as f32).collect()
    }

    pub fn step_size(&self) -> Option<f32> {
        if self.num_points < 2 {
            None
        } else {
            Some((self.end - self.start) / (self.num_points - 1) as f32)
        }
    }

    pub fn render_orca_line(&self, structure: &Structure) -> Option<String> {
        let prefix = match self.target {
            ScanTarget::Bond(a, b) => {
                format!("B {} {}", structure.orca_index(a)?, structure.orca_index(b)?)
            }
            ScanTarget::Angle(a, b, c) => format!(
                "A {} {} {}",
                structure.orca_index(a)?,
                structure.orca_index(b)?,
                structure.orca_index(c)?
            ),
            ScanTarget::Dihedral(a, b, c, d) => format!(
                "D {} {} {} {}",
                structure.orca_index(a)?,
                structure.orca_index(b)?,
                structure.orca_index(c)?,
                structure.orca_index(d)?
            ),
        };
        Some(format!(
            "{prefix} = {:.3}, {:.3}, {}",
            self.start, self.end, self.num_points
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum IssueSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrcaValidationIssue {
    pub severity: IssueSeverity,
    pub message: String,
}

/// Complete ORCA-native job specification.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrcaJobSpec {
    pub job_name: String,
    pub task: OrcaTaskType,
    pub method: String,
    pub basis: String,
    pub dispersion: DispersionModel,
    pub ri_approx: RiApprox,
    pub grid: OrcaGrid,
    pub tight_scf: bool,
    #[serde(default)]
    pub spin_treatment: SpinTreatment,
    #[serde(default)]
    pub scf_convergence: ScfConvergence,
    #[serde(default)]
    pub scf_max_iter: u32,
    #[serde(default)]
    pub mo_read_gbw: String,
    #[serde(default)]
    pub element_basis_overrides: Vec<ElementBasisOverride>,
    #[serde(default)]
    pub tddft_nroots: u32,
    #[serde(default)]
    pub tddft_tda: bool,
    #[serde(default)]
    pub tddft_triplets: bool,
    #[serde(default)]
    pub tddft_iroot: u32,
    #[serde(default)]
    pub irc_max_iter: u32,
    pub numerical_freq: bool,
    pub ts_calc_hess: bool,
    pub ts_recalc_hess: u32,
    pub neb_end_xyz: String,
    pub neb_nimages: u32,
    pub neb_zoom: bool,
    pub compound_sp_method: String,
    pub compound_sp_basis: String,
    pub goat_explore: bool,
    pub solvation: OrcaSolvation,
    pub nprocs: u32,
    /// ORCA `%maxcore` in MB **per core** (total memory ≈ nprocs * maxcore_mb).
    pub maxcore_mb: u32,
    pub coord_mode: CoordMode,
    pub external_pdb_name: String,
    pub extra_keywords: String,
    pub extra_blocks: String,
    pub constraints: Vec<GeomConstraint>,
    pub scans: Vec<ScanCoordinate>,
}

impl Default for OrcaJobSpec {
    fn default() -> Self {
        Self {
            job_name: "orca_job".into(),
            task: OrcaTaskType::Opt,
            method: "r2SCAN-3c".into(),
            basis: "def2-TZVP".into(),
            dispersion: DispersionModel::None,
            ri_approx: RiApprox::Auto,
            grid: OrcaGrid::Default,
            tight_scf: true,
            spin_treatment: SpinTreatment::Auto,
            scf_convergence: ScfConvergence::Tight,
            scf_max_iter: 0,
            mo_read_gbw: String::new(),
            element_basis_overrides: Vec::new(),
            tddft_nroots: 10,
            tddft_tda: true,
            tddft_triplets: false,
            tddft_iroot: 0,
            irc_max_iter: 30,
            numerical_freq: false,
            ts_calc_hess: true,
            ts_recalc_hess: 0,
            neb_end_xyz: "product.xyz".into(),
            neb_nimages: 8,
            neb_zoom: true,
            compound_sp_method: "DLPNO-CCSD(T)".into(),
            compound_sp_basis: "def2-TZVPP".into(),
            goat_explore: false,
            solvation: OrcaSolvation::None,
            nprocs: 4,
            maxcore_mb: 2000,
            coord_mode: CoordMode::InlineXyz,
            external_pdb_name: "system.pdb".into(),
            extra_keywords: String::new(),
            extra_blocks: String::new(),
            constraints: Vec::new(),
            scans: Vec::new(),
        }
    }
}

impl OrcaJobSpec {
    pub const COMPOSITE_METHODS: &'static [&'static str] = &[
        "r2SCAN-3c",
        "B97-3c",
        "wB97X-3c",
        "PBEh-3c",
        "HF-3c",
        "XTB2",
        "XTB1",
        "XTB0",
    ];

    pub const STANDARD_METHODS: &'static [&'static str] = &[
        "B3LYP",
        "PBE0",
        "M062X",
        "wB97X-D3BJ",
        "wB97M-V",
        "TPSSh",
        "r2SCAN",
        "DLPNO-CCSD(T)",
        "MP2",
        "HF",
    ];

    pub const COMMON_BASIS_SETS: &'static [&'static str] = &[
        "def2-SVP",
        "def2-TZVP",
        "def2-TZVPP",
        "def2-QZVP",
        "ma-def2-SVP",
        "ma-def2-TZVP",
        "cc-pVTZ",
        "aug-cc-pVTZ",
    ];

    /// Returns true if the selected method bundles its own basis set and dispersion/gCP
    /// (e.g. `r2SCAN-3c`, `B97-3c`, `wB97X-3c`, `XTB2`), so a separate basis set MUST NOT be emitted.
    pub fn method_bundles_basis(&self) -> bool {
        let m = self.method.trim().to_ascii_lowercase();
        m.ends_with("-3c") || m.starts_with("xtb") || m == "gfn2-xtb" || m == "gfn1-xtb"
    }

    /// Returns true if the method already includes a dispersion correction in its name.
    pub fn method_bundles_dispersion(&self) -> bool {
        let m = self.method.trim().to_ascii_lowercase();
        self.method_bundles_basis()
            || m.contains("-d3")
            || m.contains("-d4")
            || m.ends_with("-v")
    }

    /// True for HF and well-known hybrid / double-hybrid functionals, which need RIJCOSX or RI-JK
    /// rather than RI-J alone. Unknown names return false so no warning is raised on a guess.
    pub fn method_has_hf_exchange(&self) -> bool {
        let m = self.method.trim().to_ascii_lowercase();
        const HYBRIDS: &[&str] = &[
            "hf", "b3lyp", "b3pw91", "pbe0", "revpbe0", "m06", "m062x", "m06-2x", "tpssh", "tpss0",
            "r2scanh", "r2scan0", "r2scan50", "cam-b3lyp", "bhandhlyp", "x3lyp", "pw6b95", "b2plyp",
            "pwpb95", "mp2", "ri-mp2",
        ];
        // Families whose names carry suffixes (wB97X-D3BJ, wB97M-V, DSD-PBEP86, B3LYP-D3 ...).
        const PREFIXES: &[&str] = &["wb97", "dsd-", "b3lyp-", "pbe0-", "b2plyp-", "dlpno-"];
        HYBRIDS.contains(&m.as_str()) || PREFIXES.iter().any(|p| m.starts_with(p))
    }

    /// Estimated total nominal memory in GB (`nprocs * maxcore_mb / 1024`).
    pub fn total_memory_gb(&self) -> f32 {
        (self.nprocs.max(1) as f32 * self.maxcore_mb as f32) / 1024.0
    }

    /// Sanitized filesystem-safe job stem.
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
            "orca_job".into()
        } else {
            stem
        }
    }

    /// Run ORCA-specific pre-flight validation before export.
    pub fn validate(&self, structure: &Structure, qmmm: &QmmmPartition) -> Vec<OrcaValidationIssue> {
        let mut issues = Vec::new();

        if structure.atom_count() == 0 {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "当前画布没有原子，无法生成有效计算输入。".into(),
            });
            return issues;
        }

        if self.method.trim().is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "未指定计算方法（如 r2SCAN-3c、B3LYP 等）。".into(),
            });
        }

        if !self.method_bundles_basis() && self.basis.trim().is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: format!("方法 {} 需要指定基组（如 def2-TZVP）。", self.method.trim()),
            });
        }

        if self.method_bundles_dispersion() && self.dispersion != DispersionModel::None {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Warning,
                message: format!(
                    "方法 {} 已内置色散校正，额外叠加 {} 可能导致 ORCA 报错或重复计算。",
                    self.method.trim(),
                    self.dispersion.label()
                ),
            });
        }

        // ORCA 6.1.1 aborts B3LYP + `RI def2/J` with "RI is on but the HF exchange must be handled somehow".
        if self.ri_approx == RiApprox::Ri && !self.method_bundles_basis() && self.method_has_hf_exchange() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Warning,
                message: format!(
                    "{} 含 HF 交换，单独的 RI 只近似库仑项，ORCA 会报错退出；请改用 RIJCOSX 或 RI-JK。",
                    self.method.trim()
                ),
            });
        }

        // Charge / multiplicity parity check.
        if self.task.is_qmmm() {
            for q_issue in qmmm.validate(structure) {
                let (severity, msg) = match q_issue {
                    QmmmCheckIssue::EmptyQmRegion => (
                        IssueSeverity::Error,
                        "QM/MM 任务尚未划定 QM 区原子。".into(),
                    ),
                    QmmmCheckIssue::MissingOrcaffFile => (
                        IssueSeverity::Warning,
                        "未指定 ORCAFF 力场文件（可导出草稿，但 ORCA 运行前需补齐）。".into(),
                    ),
                    QmmmCheckIssue::SuspiciousBoundaryOrder { bond } => (
                        IssueSeverity::Warning,
                        format!(
                            "跨区共价键 ({:?}-{:?}) 为 {:?}，建议把边界移到单键或将整残基纳入 QM。",
                            bond.qm_atom, bond.mm_atom, bond.order
                        ),
                    ),
                    QmmmCheckIssue::ChargeEstimateMismatch {
                        manual_charge,
                        estimated_charge,
                    } => (
                        IssueSeverity::Warning,
                        format!(
                            "QM 区手填电荷 ({manual_charge:+}) 与残基核算合计 ({estimated_charge:+}) 不一致，请核对质子化状态或配体电荷。"
                        ),
                    ),
                    QmmmCheckIssue::UnconfirmedChargeItems { labels } => (
                        IssueSeverity::Warning,
                        format!(
                            "QM 区含待确认电荷/质子化项（{}），请在 QM/MM 面板明细中核对。",
                            labels.join("、")
                        ),
                    ),
                    QmmmCheckIssue::ElectronParityMismatch {
                        qm_electrons,
                        multiplicity,
                    } => (
                        IssueSeverity::Error,
                        format!(
                            "QM 区（含连接氢）电子数 {qm_electrons} 与多重度 {multiplicity} 奇偶不匹配。"
                        ),
                    ),
                };
                issues.push(OrcaValidationIssue {
                    severity,
                    message: msg,
                });
            }
        } else {
            let nuclear_charge: i32 = structure.atoms().iter().map(|a| a.element.0 as i32).sum();
            let total_electrons = nuclear_charge - structure.charge;
            let mult = structure.multiplicity.max(1);
            let electrons_even = total_electrons.rem_euclid(2) == 0;
            let mult_odd = mult % 2 == 1;
            if electrons_even != mult_odd {
                issues.push(OrcaValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!(
                        "体系总电子数 {total_electrons}（Charge {}）与多重度 {mult} 奇偶不匹配。",
                        structure.charge
                    ),
                });
            }
        }

        // Verify all constraint AtomIds still exist in the structure.
        for (idx, c) in self.constraints.iter().enumerate() {
            let missing: Vec<AtomId> = c
                .atom_ids()
                .into_iter()
                .filter(|&id| structure.orca_index(id).is_none())
                .collect();
            if !missing.is_empty() {
                issues.push(OrcaValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!(
                        "约束 #{}（{}）引用了已删除的原子 {:?}，请在导出前移除或重选。",
                        idx + 1,
                        c.kind_label(),
                        missing
                    ),
                });
            }
        }

        // Verify scan coordinates.
        if self.task == OrcaTaskType::RelaxedScan && self.scans.is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "柔性扫描任务尚未定义任何扫描坐标（可在画布选 2/3/4 个原子右键添加）。"
                    .into(),
            });
        }
        if self.task == OrcaTaskType::NebTs && self.neb_end_xyz.trim().is_empty() {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "NEB-TS 需要指定产物构型文件 (NEB_End_XYZFile)。".into(),
            });
        }
        if self.task == OrcaTaskType::CompoundOptFreqSp && self.compound_sp_method.trim().is_empty()
        {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Error,
                message: "%compound 第二步高精度单点方法不能为空。".into(),
            });
        }
        for (idx, s) in self.scans.iter().enumerate() {
            let missing: Vec<AtomId> = s
                .target
                .atom_ids()
                .into_iter()
                .filter(|&id| structure.orca_index(id).is_none())
                .collect();
            if !missing.is_empty() {
                issues.push(OrcaValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!(
                        "扫描 #{}（{}）引用了已删除的原子 {:?}。",
                        idx + 1,
                        s.target.kind_label(),
                        missing
                    ),
                });
            }
            if s.num_points < 2 {
                issues.push(OrcaValidationIssue {
                    severity: IssueSeverity::Error,
                    message: format!("扫描 #{} 的点数必须 ≥ 2。", idx + 1),
                });
            } else if (s.end - s.start).abs() < 1e-4 {
                issues.push(OrcaValidationIssue {
                    severity: IssueSeverity::Warning,
                    message: format!("扫描 #{} 的起点与终点相同。", idx + 1),
                });
            }
        }

        // Resource sanity warnings.
        if self.maxcore_mb < 512 {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Warning,
                message: format!(
                    "%maxcore={} MB/core 偏低，ORCA 常规 DFT 建议 ≥ 1000–2000 MB/core。",
                    self.maxcore_mb
                ),
            });
        }
        if self.total_memory_gb() > 128.0 {
            issues.push(OrcaValidationIssue {
                severity: IssueSeverity::Warning,
                message: format!(
                    "预计总内存 {:.1} GB（{} 核 × {} MB/core），请确认机器物理内存足够（ORCA 实际峰值常为名义值 ~1.25×）。",
                    self.total_memory_gb(),
                    self.nprocs,
                    self.maxcore_mb
                ),
            });
        }

        issues
    }

    pub fn has_errors(&self, structure: &Structure, qmmm: &QmmmPartition) -> bool {
        self.validate(structure, qmmm)
            .iter()
            .any(|i| i.severity == IssueSeverity::Error)
    }

    /// Render the exact ORCA `.inp` text (preview and export share this single source of truth).
    pub fn render_orca_input(&self, structure: &Structure, qmmm: &QmmmPartition) -> String {
        let mut lines: Vec<String> = Vec::new();
        let stem = self.sanitized_job_name();

        lines.push(format!("# ORCA input generated by ORCAview ({stem})"));
        if self.nprocs > 1 {
            lines.push(format!(
                "# Parallel note: {} cores x {} MB/core (~{:.2} GB total); invoke ORCA via its full path.",
                self.nprocs,
                self.maxcore_mb,
                self.total_memory_gb()
            ));
        }

        // 1. Simple input line (`! ...`)
        if self.task == OrcaTaskType::CompoundOptFreqSp {
            lines.push("# Multi-step ORCA %compound workflow: Step 1 Opt+Freq -> Step 2 High-level SP".into());
            lines.push(String::new());
            if self.nprocs > 1 {
                lines.push(format!("%pal nprocs {} end", self.nprocs));
            }
            lines.push(format!("%maxcore {}", self.maxcore_mb.max(128)));
            lines.push(String::new());
            let (charge, mult) = (structure.charge, structure.multiplicity.max(1));
            lines.push(format!("* xyz {charge} {mult}"));
            for atom in structure.atoms() {
                lines.push(format!(
                    "  {:<2} {:>14.8} {:>14.8} {:>14.8}",
                    atom.element.symbol(),
                    atom.position.x,
                    atom.position.y,
                    atom.position.z
                ));
            }
            lines.push("*".into());
            lines.push(String::new());
            lines.push("%compound".into());
            lines.push("  New_Step".into());
            let step1_basis = if self.method_bundles_basis() {
                String::new()
            } else {
                format!(" {}", self.basis.trim())
            };
            let step1_freq = if self.numerical_freq { "NumFreq" } else { "Freq" };
            lines.push(format!(
                "    ! Opt {step1_freq} {}{step1_basis} TightSCF",
                self.method.trim()
            ));
            lines.push("  Step_End".into());
            lines.push(String::new());
            lines.push("  New_Step".into());
            let sp_method = self.compound_sp_method.trim();
            let sp_basis = self.compound_sp_basis.trim();
            let aux = if sp_method.to_ascii_uppercase().starts_with("DLPNO-") {
                " AutoAux"
            } else {
                ""
            };
            lines.push(format!("    ! {sp_method} {sp_basis}{aux} TightSCF"));
            lines.push("  Step_End".into());
            lines.push("end".into());
            lines.push(String::new());
            return lines.join("\n");
        }

        let mut kw: Vec<String> = Vec::new();
        let task_kw = if self.task == OrcaTaskType::Goat && self.goat_explore {
            "GOAT-EXPLORE"
        } else if self.task == OrcaTaskType::NebTs && self.neb_zoom {
            "ZOOM-NEB-TS"
        } else {
            self.task.simple_keywords(self.numerical_freq)
        };
        if !task_kw.is_empty() {
            kw.push(task_kw.to_string());
        }

        let method_trimmed = self.method.trim();
        if !method_trimmed.is_empty() {
            kw.push(method_trimmed.to_string());
        }

        if !self.method_bundles_basis() {
            let basis_trimmed = self.basis.trim();
            if !basis_trimmed.is_empty() {
                kw.push(basis_trimmed.to_string());
            }
        }

        if !self.method_bundles_dispersion() {
            if let Some(disp) = self.dispersion.keyword() {
                kw.push(disp.to_string());
            }
        }

        // RI approximation handling (skip for composite -3c / xTB methods which manage their own RI).
        if !self.method_bundles_basis() {
            match self.ri_approx {
                RiApprox::Auto => {
                    let upper = method_trimmed.to_ascii_uppercase();
                    if upper.starts_with("DLPNO-") {
                        kw.push("RIJCOSX".into());
                        kw.push("AutoAux".into());
                    } else if upper == "PBE" || upper == "BP86" || upper == "TPSS" || upper == "R2SCAN"
                    {
                        kw.push("RI".into());
                        kw.push("def2/J".into());
                    } else if !upper.is_empty() {
                        kw.push("RIJCOSX".into());
                        kw.push("def2/J".into());
                    }
                }
                RiApprox::None => kw.push("NORI".into()),
                RiApprox::RiJCosx => {
                    kw.push("RIJCOSX".into());
                    kw.push("def2/J".into());
                }
                RiApprox::RiOnx => {
                    kw.push("RI-JK".into());
                    kw.push("def2/JK".into());
                }
                RiApprox::Ri => {
                    kw.push("RI".into());
                    kw.push("def2/J".into());
                }
            }
        }

        if let Some(grid_kw) = self.grid.keyword() {
            kw.push(grid_kw.to_string());
        }
        if !method_trimmed.to_ascii_lowercase().starts_with("xtb") {
            if let Some(spin_kw) = self.spin_treatment.keyword() {
                kw.push(spin_kw.to_string());
            }
            if self.tight_scf || self.scf_convergence != ScfConvergence::Normal {
                for &k in self.scf_convergence.keywords() {
                    kw.push(k.to_string());
                }
            }
        }
        if !self.mo_read_gbw.trim().is_empty() {
            kw.push("MORead".into());
        }

        match &self.solvation {
            OrcaSolvation::None => {}
            OrcaSolvation::Cpcm { solvent } | OrcaSolvation::Smd { solvent } => {
                let s = solvent.trim();
                if !s.is_empty() {
                    kw.push(format!("CPCM({s})"));
                }
            }
        }

        if !self.extra_keywords.trim().is_empty() {
            kw.push(self.extra_keywords.trim().to_string());
        }

        lines.push(format!("! {}", kw.join(" ")));
        lines.push(String::new());

        // 2. `%pal` and `%maxcore`
        if self.nprocs > 1 {
            lines.push(format!("%pal nprocs {} end", self.nprocs));
        }
        lines.push(format!("%maxcore {}", self.maxcore_mb.max(128)));

        // 2b. `%moinp` for GBW restart
        if !self.mo_read_gbw.trim().is_empty() {
            lines.push(format!("%moinp \"{}\"", self.mo_read_gbw.trim()));
        }

        // 2c. `%scf` block when custom MaxIter is specified
        if self.scf_max_iter > 0 {
            lines.push(String::new());
            lines.push("%scf".into());
            lines.push(format!("  MaxIter {}", self.scf_max_iter));
            lines.push("end".into());
        }

        // 2d. `%basis` block for per-element basis & ECP (transition metals)
        if !self.element_basis_overrides.is_empty() {
            lines.push(String::new());
            lines.push("%basis".into());
            for ov in &self.element_basis_overrides {
                let el = ov.element.trim();
                if el.is_empty() {
                    continue;
                }
                if !ov.gto.trim().is_empty() {
                    lines.push(format!("  NewGTO {el} \"{}\" end", ov.gto.trim()));
                }
                if !ov.ecp.trim().is_empty() {
                    lines.push(format!("  NewECP {el} \"{}\" end", ov.ecp.trim()));
                }
            }
            lines.push("end".into());
        }

        // 2e. `%tddft` block
        if self.task == OrcaTaskType::Tddft {
            lines.push(String::new());
            lines.push("%tddft".into());
            lines.push(format!("  NRoots {}", self.tddft_nroots.clamp(1, 200)));
            lines.push(format!("  TDA {}", if self.tddft_tda { "true" } else { "false" }));
            if self.tddft_triplets {
                lines.push("  Triplets true".into());
            }
            if self.tddft_iroot > 0 {
                lines.push(format!("  IRoot {}", self.tddft_iroot));
            }
            lines.push("end".into());
        }

        // 2f. `%irc` block
        if self.task == OrcaTaskType::Irc {
            lines.push(String::new());
            lines.push("%irc".into());
            lines.push(format!("  MaxIter {}", self.irc_max_iter.clamp(5, 200)));
            lines.push("end".into());
        }

        // 3. `%cpcm` block for SMD
        if let OrcaSolvation::Smd { solvent } = &self.solvation {
            let s = solvent.trim();
            if !s.is_empty() {
                lines.push(String::new());
                lines.push("%cpcm".into());
                lines.push("  smd true".into());
                lines.push(format!("  SMDsolvent \"{}\"", s.to_ascii_lowercase()));
                lines.push("end".into());
            }
        }

        // 4. `%geom` block (TS Hessian, constraints, scans)
        let valid_constraints: Vec<String> = self
            .constraints
            .iter()
            .filter_map(|c| c.render_orca_line(structure))
            .collect();
        let valid_scans: Vec<String> = self
            .scans
            .iter()
            .filter_map(|s| s.render_orca_line(structure))
            .collect();
        let need_ts_hess = self.task == OrcaTaskType::OptTs
            && (self.ts_calc_hess || self.ts_recalc_hess > 0);
        let need_geom_block =
            need_ts_hess || !valid_constraints.is_empty() || !valid_scans.is_empty();

        if need_geom_block {
            lines.push(String::new());
            lines.push("%geom".into());
            if self.task == OrcaTaskType::OptTs {
                if self.ts_calc_hess {
                    lines.push("  Calc_Hess true".into());
                }
                if self.ts_recalc_hess > 0 {
                    lines.push(format!("  Recalc_Hess {}", self.ts_recalc_hess));
                }
            }
            if !valid_constraints.is_empty() {
                lines.push("  Constraints".into());
                for c_line in &valid_constraints {
                    lines.push(format!("    {c_line}"));
                }
                lines.push("  end".into());
            }
            if !valid_scans.is_empty() {
                lines.push("  Scan".into());
                for s_line in &valid_scans {
                    lines.push(format!("    {s_line}"));
                }
                lines.push("  end".into());
            }
            lines.push("end".into());
        }

        // 4b. `%neb` block for NEB-TS / ZOOM-NEB-TS
        if self.task == OrcaTaskType::NebTs {
            lines.push(String::new());
            lines.push("%neb".into());
            lines.push(format!(
                "  NEB_End_XYZFile \"{}\"",
                self.neb_end_xyz.trim()
            ));
            lines.push(format!("  NImages {}", self.neb_nimages.clamp(3, 40)));
            lines.push("end".into());
        }

        // 5. `%qmmm` block when running QM/MM
        if self.task.is_qmmm() {
            lines.push(String::new());
            lines.push(qmmm.render_orca_block(structure));
        }

        // 6. Optional user raw blocks
        if !self.extra_blocks.trim().is_empty() {
            lines.push(String::new());
            lines.push(self.extra_blocks.trim().to_string());
        }

        // 7. Coordinates block (`* xyz`, `* xyzfile`, or `* pdbfile`)
        lines.push(String::new());
        let (charge, mult) = if self.task.is_qmmm() {
            (qmmm.qm_charge, qmmm.qm_multiplicity.max(1))
        } else {
            (structure.charge, structure.multiplicity.max(1))
        };

        match self.coord_mode {
            CoordMode::InlineXyz => {
                lines.push(format!("* xyz {charge} {mult}"));
                for atom in structure.atoms() {
                    lines.push(format!(
                        "  {:<2} {:>14.8} {:>14.8} {:>14.8}",
                        atom.element.symbol(),
                        atom.position.x,
                        atom.position.y,
                        atom.position.z
                    ));
                }
                lines.push("*".into());
            }
            CoordMode::ExternalXyzFile => {
                lines.push(format!("* xyzfile {charge} {mult} {stem}.xyz"));
            }
            CoordMode::ExternalPdbFile => {
                let pdb = if self.external_pdb_name.trim().is_empty() {
                    format!("{stem}.pdb")
                } else {
                    self.external_pdb_name.trim().to_string()
                };
                lines.push(format!("* pdbfile {charge} {mult} {pdb}"));
            }
        }

        lines.push(String::new());
        lines.join("\n")
    }

    /// Export a self-contained ORCA job directory `<parent_dir>/<job_name>/`
    /// containing `<job_name>.inp` (and `<job_name>.xyz` if `CoordMode::ExternalXyzFile`).
    pub fn export_job_directory(
        &self,
        parent_dir: &Path,
        structure: &Structure,
        qmmm: &QmmmPartition,
    ) -> std::io::Result<Vec<PathBuf>> {
        let stem = self.sanitized_job_name();
        let job_dir = parent_dir.join(&stem);
        std::fs::create_dir_all(&job_dir)?;

        let mut written = Vec::new();
        let inp_path = job_dir.join(format!("{stem}.inp"));
        let inp_text = self.render_orca_input(structure, qmmm);
        std::fs::write(&inp_path, inp_text)?;
        written.push(inp_path);

        if self.coord_mode == CoordMode::ExternalXyzFile {
            let xyz_path = job_dir.join(format!("{stem}.xyz"));
            std::fs::write(&xyz_path, write_xyz(structure))?;
            written.push(xyz_path);
        }

        Ok(written)
    }

    /// Save this ORCA job preset to a JSON file for reuse.
    pub fn save_json(&self, path: &Path) -> std::io::Result<()> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        std::fs::write(path, json)
    }

    /// Load an ORCA job preset from a JSON file.
    pub fn load_json(path: &Path) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        serde_json::from_str(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Helper: collect all AtomIds currently referenced by constraints or scans (for UI feedback).
    pub fn referenced_atom_ids(&self) -> HashSet<AtomId> {
        let mut set = HashSet::new();
        for c in &self.constraints {
            set.extend(c.atom_ids());
        }
        for s in &self.scans {
            set.extend(s.target.atom_ids());
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Element};
    use glam::Vec3;

    fn sample_h2o() -> Structure {
        let mut s = Structure::new("water");
        let o = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::O,
            position: Vec3::new(0.0, 0.0, 0.0),
            name: "O".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let h1 = s.add_atom(Atom {
            id: AtomId(0),
            element: Element::H,
            position: Vec3::new(0.96, 0.0, 0.0),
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
            position: Vec3::new(-0.24, 0.93, 0.0),
            name: "H2".into(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        });
        let _ = (o, h1, h2);
        s
    }

    #[test]
    fn test_composite_method_hides_basis_and_renders_scan() {
        let s = sample_h2o();
        let qmmm = QmmmPartition::new();
        let ids: Vec<AtomId> = s.atoms().iter().map(|a| a.id).collect();

        let mut spec = OrcaJobSpec::default();
        spec.job_name = "h2o_scan".into();
        spec.task = OrcaTaskType::RelaxedScan;
        spec.method = "r2SCAN-3c".into();
        spec.basis = "def2-TZVP".into(); // should NOT appear for -3c method
        spec.nprocs = 8;
        spec.maxcore_mb = 2000;
        spec.solvation = OrcaSolvation::Smd {
            solvent: "Water".into(),
        };
        spec.constraints.push(GeomConstraint::FreezeAtom(ids[0]));
        spec.scans.push(ScanCoordinate {
            target: ScanTarget::Angle(ids[1], ids[0], ids[2]),
            start: 90.0,
            end: 120.0,
            num_points: 7,
        });

        assert!(spec.validate(&s, &qmmm).is_empty());
        let inp = spec.render_orca_input(&s, &qmmm);
        assert!(inp.contains("! Opt r2SCAN-3c TightSCF CPCM(Water)"));
        assert!(!inp.contains("def2-TZVP"));
        assert!(inp.contains("%pal nprocs 8 end"));
        assert!(inp.contains("%maxcore 2000"));
        assert!(inp.contains("smd true"));
        assert!(inp.contains("{ C 0 C }"));
        assert!(inp.contains("A 1 0 2 = 90.000, 120.000, 7"));
        assert!(inp.contains("* xyz 0 1"));

        let samples = spec.scans[0].sample_values();
        assert_eq!(samples.len(), 7);
        assert!((samples[0] - 90.0).abs() < 1e-4);
        assert!((samples[6] - 120.0).abs() < 1e-4);
        assert!((spec.scans[0].step_size().unwrap() - 5.0).abs() < 1e-4);
    }

    #[test]
    fn test_electron_parity_and_missing_atom_caught() {
        let mut s = sample_h2o();
        s.multiplicity = 2; // 10 electrons with doublet -> error
        let qmmm = QmmmPartition::new();

        let mut spec = OrcaJobSpec::default();
        spec.constraints.push(GeomConstraint::FreezeAtom(AtomId(999)));

        let issues = spec.validate(&s, &qmmm);
        assert!(issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Error && i.message.contains("奇偶不匹配")));
        assert!(issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Error && i.message.contains("已删除的原子")));
    }

    /// Element symbols are bare in `%basis` (ORCA 6.1.1 rejects `NewGTO "C"` with
    /// "atomic number of element name expected in AddGTOs").
    #[test]
    fn test_element_basis_override_uses_bare_element_symbol() {
        let s = sample_h2o();
        let mut spec = OrcaJobSpec::default();
        spec.method = "B3LYP".into();
        spec.basis = "def2-SVP".into();
        spec.element_basis_overrides = vec![ElementBasisOverride {
            element: "O".into(),
            gto: "def2-TZVP".into(),
            ecp: "def2-ECP".into(),
        }];
        let inp = spec.render_orca_input(&s, &QmmmPartition::new());
        assert!(inp.contains("  NewGTO O \"def2-TZVP\" end"), "{inp}");
        assert!(inp.contains("  NewECP O \"def2-ECP\" end"), "{inp}");
    }

    #[test]
    fn test_ri_j_with_hybrid_functional_warns() {
        let s = sample_h2o();
        let qmmm = QmmmPartition::new();
        let mut spec = OrcaJobSpec::default();
        spec.method = "B3LYP".into();
        spec.basis = "def2-SVP".into();
        spec.ri_approx = RiApprox::Ri;
        let warns = |spec: &OrcaJobSpec| {
            spec.validate(&s, &qmmm)
                .iter()
                .any(|i| i.severity == IssueSeverity::Warning && i.message.contains("HF 交换"))
        };
        assert!(warns(&spec));
        spec.ri_approx = RiApprox::RiJCosx;
        assert!(!warns(&spec));
        spec.ri_approx = RiApprox::Ri;
        spec.method = "PBE".into();
        assert!(!warns(&spec));
    }
}
