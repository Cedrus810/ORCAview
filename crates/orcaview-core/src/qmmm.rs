use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{Atom, AtomId, BondOrder, Structure};

/// Key identifying a residue or standalone atom for formal-charge accounting & overrides.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ChargeGroupKey {
    pub chain_id: String,
    pub res_seq: i32,
    pub ins_code: Option<char>,
    pub res_name: String,
}

impl ChargeGroupKey {
    pub fn display_label(&self) -> String {
        let mut s = if self.chain_id.is_empty() {
            format!("{}{}", self.res_name, self.res_seq)
        } else {
            format!("{}/{}{}", self.chain_id, self.res_name, self.res_seq)
        };
        if let Some(ic) = self.ins_code {
            s.push(ic);
        }
        s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChargeItemKind {
    StandardResidue,
    Histidine,
    Cysteine,
    MetalIon,
    Ligand,
    Solvent,
    SmallMolecule,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChargeBreakdownItem {
    pub key: ChargeGroupKey,
    pub kind: ChargeItemKind,
    /// Estimated default formal charge (including any N/C-terminus contribution).
    pub default_charge: i32,
    /// Effective formal charge after applying user override (if any).
    pub charge: i32,
    pub is_overridden: bool,
    pub needs_confirmation: bool,
    /// Human-readable note, e.g. "Asp -COO- (-1) · 切开残基，与封端H一致".
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChargeBreakdown {
    pub items: Vec<ChargeBreakdownItem>,
    pub total_charge: i32,
}

impl ChargeBreakdown {
    /// Compact summary like "B/ASP5 -1，A/ZN301 +2，A/LIG401 0 | 合计 +1".
    pub fn summary_line(&self) -> String {
        if self.items.is_empty() {
            return "QM 区为空".into();
        }
        let parts: Vec<String> = self
            .items
            .iter()
            .filter(|it| {
                it.charge != 0
                    || it.needs_confirmation
                    || it.is_overridden
                    || it.kind == ChargeItemKind::Ligand
            })
            .map(|it| format!("{} {:+}", it.key.display_label(), it.charge))
            .collect();
        if parts.is_empty() {
            format!("全中性残基 | 合计 {:+}", self.total_charge)
        } else {
            format!("{} | 合计 {:+}", parts.join("，"), self.total_charge)
        }
    }
}

/// Independent QM/MM calculation partition sets.
/// Display state (hidden water, cartoon mode, camera) MUST NEVER mutate this struct.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QmmmPartition {
    pub qm_atoms: BTreeSet<AtomId>,
    /// Atoms allowed to move during geometry optimization (can include MM atoms and exclude fixed QM atoms).
    pub active_atoms: BTreeSet<AtomId>,
    /// Atoms explicitly pinned/fixed by the user so `add_qm` never overwrites an intentional freeze.
    #[serde(default)]
    pub explicitly_fixed: BTreeSet<AtomId>,
    pub qm_charge: i32,
    pub qm_multiplicity: u32,
    /// Per-residue / per-ligand user-confirmed formal charges (persisted across edits).
    #[serde(default)]
    pub charge_overrides: BTreeMap<ChargeGroupKey, i32>,
    pub orcaff_path: Option<String>,
    /// When an ORCAFF parameter file is bound, topology mutations (add/remove/reorder atoms)
    /// must be locked or explicitly warn that the force-field file will be invalidated.
    pub orcaff_topology_locked: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QmmmRegionCounts {
    pub qm_active: usize,
    pub qm_fixed: usize,
    pub mm_active: usize,
    pub mm_fixed: usize,
}

#[derive(Debug, Clone, Default)]
pub struct QmmmDiff {
    pub added_qm: Vec<AtomId>,
    pub removed_qm: Vec<AtomId>,
    pub added_active: Vec<AtomId>,
    pub removed_active: Vec<AtomId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrcaffCheckResult {
    pub ff_atom_count: usize,
    pub structure_atom_count: usize,
    pub first_mismatch: Option<String>,
}

impl OrcaffCheckResult {
    pub fn is_ok(&self) -> bool {
        self.ff_atom_count == self.structure_atom_count && self.first_mismatch.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundaryBond {
    pub qm_atom: AtomId,
    pub mm_atom: AtomId,
    pub order: BondOrder,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum QmmmCheckIssue {
    EmptyQmRegion,
    MissingOrcaffFile,
    SuspiciousBoundaryOrder {
        bond: BoundaryBond,
    },
    ChargeEstimateMismatch {
        manual_charge: i32,
        estimated_charge: i32,
    },
    UnconfirmedChargeItems {
        labels: Vec<String>,
    },
    ElectronParityMismatch {
        qm_electrons: i32,
        multiplicity: u32,
    },
}

impl QmmmPartition {
    pub fn new() -> Self {
        Self {
            qm_atoms: BTreeSet::new(),
            active_atoms: BTreeSet::new(),
            explicitly_fixed: BTreeSet::new(),
            qm_charge: 0,
            qm_multiplicity: 1,
            charge_overrides: BTreeMap::new(),
            orcaff_path: None,
            orcaff_topology_locked: false,
        }
    }

    pub fn set_group_charge_override(&mut self, key: ChargeGroupKey, charge: i32) {
        self.charge_overrides.insert(key, charge);
    }

    pub fn clear_group_charge_override(&mut self, key: &ChargeGroupKey) {
        self.charge_overrides.remove(key);
    }

    /// Re-sync `self.qm_charge` to match the residue-based auto-accounting total.
    pub fn sync_charge_from_estimate(&mut self, structure: &Structure) {
        self.qm_charge = self.estimate_qm_charge(structure).total_charge;
    }

    /// Assign an atom to the QM region.
    /// Respects any prior explicit freeze (`explicitly_fixed`) so Fixed QM is never clobbered.
    pub fn add_qm(&mut self, id: AtomId) {
        self.qm_atoms.insert(id);
        if !self.explicitly_fixed.contains(&id) {
            self.active_atoms.insert(id);
        }
    }

    /// Move an atom back to the MM region without altering its active/fixed mobility state.
    pub fn remove_qm(&mut self, id: AtomId) {
        self.qm_atoms.remove(&id);
    }

    /// Independently set whether an atom is allowed to move (Active) or fixed during optimization.
    pub fn set_active(&mut self, id: AtomId, active: bool) {
        if active {
            self.active_atoms.insert(id);
            self.explicitly_fixed.remove(&id);
        } else {
            self.active_atoms.remove(&id);
            self.explicitly_fixed.insert(id);
        }
    }

    /// Count all four orthogonal QM/MM × Active/Fixed combinations.
    pub fn region_counts(&self, structure: &Structure) -> QmmmRegionCounts {
        let mut counts = QmmmRegionCounts::default();
        for atom in structure.atoms() {
            let is_qm = self.qm_atoms.contains(&atom.id);
            let is_act = self.active_atoms.contains(&atom.id);
            match (is_qm, is_act) {
                (true, true) => counts.qm_active += 1,
                (true, false) => counts.qm_fixed += 1,
                (false, true) => counts.mm_active += 1,
                (false, false) => counts.mm_fixed += 1,
            }
        }
        counts
    }

    /// Shift a covalent QM/MM boundary outward by moving the MM endpoint into QM.
    pub fn shift_boundary_into_qm(&mut self, bond: &BoundaryBond) {
        self.add_qm(bond.mm_atom);
    }

    /// Shift a covalent QM/MM boundary inward by moving the QM endpoint back to MM.
    pub fn shift_boundary_into_mm(&mut self, bond: &BoundaryBond) {
        self.remove_qm(bond.qm_atom);
    }

    /// Add all atoms belonging to the same residue as `atom_id` into QM.
    pub fn add_whole_residue_to_qm(&mut self, structure: &Structure, atom_id: AtomId) -> usize {
        let Some(target_res) = structure.atom(atom_id).and_then(|a| a.residue.as_ref()) else {
            self.add_qm(atom_id);
            return 1;
        };
        let mut count = 0;
        for atom in structure.atoms() {
            if atom.residue.as_ref() == Some(target_res) {
                self.add_qm(atom.id);
                count += 1;
            }
        }
        count
    }

    /// Compare two QM/MM partitions (A/B diff).
    pub fn diff(&self, other: &Self) -> QmmmDiff {
        QmmmDiff {
            added_qm: other.qm_atoms.difference(&self.qm_atoms).copied().collect(),
            removed_qm: self.qm_atoms.difference(&other.qm_atoms).copied().collect(),
            added_active: other
                .active_atoms
                .difference(&self.active_atoms)
                .copied()
                .collect(),
            removed_active: self
                .active_atoms
                .difference(&other.active_atoms)
                .copied()
                .collect(),
        }
    }

    /// Verify an `.ORCAFF.prms` file against the current `Structure` atom count and order.
    /// Catches swapped coordinates even when atom counts match (TODO.md P1 #7).
    pub fn check_orcaff_file(path: &Path, structure: &Structure) -> std::io::Result<OrcaffCheckResult> {
        let text = std::fs::read_to_string(path)?;
        let lines: Vec<&str> = text.lines().collect();
        let mut ff_atoms: Vec<(usize, String)> = Vec::new();

        let mut i = 0;
        while i < lines.len() {
            let trimmed = lines[i].trim();
            if trimmed.eq_ignore_ascii_case("$atoms") {
                i += 1;
                // Next non-empty line is atom count
                let mut expected_n = 0usize;
                while i < lines.len() {
                    let t = lines[i].trim();
                    if !t.is_empty() && !t.starts_with('#') {
                        expected_n = t.split_whitespace().next().and_then(|s| s.parse().ok()).unwrap_or(0);
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                while i < lines.len() && ff_atoms.len() < expected_n {
                    let t = lines[i].trim();
                    if t.starts_with('$') {
                        break;
                    }
                    let cols: Vec<&str> = t.split_whitespace().collect();
                    if cols.len() >= 2 {
                        if let Ok(idx) = cols[0].parse::<usize>() {
                            ff_atoms.push((idx, cols[1].to_string()));
                        }
                    }
                    i += 1;
                }
                break;
            }
            i += 1;
        }

        let ff_atom_count = ff_atoms.len();
        let structure_atom_count = structure.atom_count();
        let mut first_mismatch = None;

        if ff_atom_count != structure_atom_count {
            first_mismatch = Some(format!(
                "原子数不一致: ORCAFF={ff_atom_count}, 当前结构={structure_atom_count}"
            ));
        } else {
            for (i, (ff_idx, ff_label)) in ff_atoms.iter().enumerate() {
                let atom = &structure.atoms()[i];
                let sym = atom.element.symbol().to_ascii_uppercase();
                let ff_up = ff_label.to_ascii_uppercase();
                // Check prefix match against element symbol or atom name (handles e.g. "CA", "C", "ZN", "N1")
                let matches_name = ff_up == atom.name.to_ascii_uppercase();
                let matches_elem = ff_up.starts_with(&sym);
                if !matches_name && !matches_elem {
                    first_mismatch = Some(format!(
                        "第 {i} 号原子不匹配 (ORCAFF #{ff_idx}='{ff_label}' vs 结构 '{}'/元素 {})",
                        atom.name,
                        atom.element.symbol()
                    ));
                    break;
                }
            }
        }

        Ok(OrcaffCheckResult {
            ff_atom_count,
            structure_atom_count,
            first_mismatch,
        })
    }

    /// Enumerate covalent bonds crossing the QM/MM boundary.
    /// Coordination bonds to metals are intentionally excluded (not treated as covalent link bonds).
    pub fn boundary_bonds(&self, structure: &Structure) -> Vec<BoundaryBond> {
        let mut out = Vec::new();
        for bond in &structure.bonds {
            if bond.order == BondOrder::Coordination {
                continue;
            }
            let a_in = self.qm_atoms.contains(&bond.a);
            let b_in = self.qm_atoms.contains(&bond.b);
            if a_in ^ b_in {
                let (qm_atom, mm_atom) = if a_in {
                    (bond.a, bond.b)
                } else {
                    (bond.b, bond.a)
                };
                out.push(BoundaryBond {
                    qm_atom,
                    mm_atom,
                    order: bond.order,
                });
            }
        }
        out
    }

    /// Export sorted 0-based ORCA indices for `QMAtoms`.
    pub fn qm_orca_indices(&self, structure: &Structure) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .qm_atoms
            .iter()
            .filter_map(|&id| structure.orca_index(id))
            .collect();
        indices.sort_unstable();
        indices
    }

    /// Export sorted 0-based ORCA indices for `ActiveAtoms`.
    pub fn active_orca_indices(&self, structure: &Structure) -> Vec<usize> {
        let mut indices: Vec<usize> = self
            .active_atoms
            .iter()
            .filter_map(|&id| structure.orca_index(id))
            .collect();
        indices.sort_unstable();
        indices
    }

    /// Auto-account formal charge of the QM region by residue / metal / ligand,
    /// handling chain N/C termini and QM/MM cut residues consistently with H link-atom capping.
    pub fn estimate_qm_charge(&self, structure: &Structure) -> ChargeBreakdown {
        if self.qm_atoms.is_empty() {
            return ChargeBreakdown::default();
        }

        let mut total_atoms_per_res: BTreeMap<ChargeGroupKey, usize> = BTreeMap::new();
        let mut chain_min_max: BTreeMap<String, (i32, i32)> = BTreeMap::new();
        for atom in structure.atoms() {
            if let Some(res) = &atom.residue {
                let key = ChargeGroupKey {
                    chain_id: res.chain_id.clone(),
                    res_seq: res.res_seq,
                    ins_code: res.ins_code,
                    res_name: res.res_name.clone(),
                };
                *total_atoms_per_res.entry(key).or_insert(0) += 1;
                if !atom.is_hetatm {
                    chain_min_max
                        .entry(res.chain_id.clone())
                        .and_modify(|(mn, mx)| {
                            *mn = (*mn).min(res.res_seq);
                            *mx = (*mx).max(res.res_seq);
                        })
                        .or_insert((res.res_seq, res.res_seq));
                }
            }
        }

        let boundary_qm_atoms: BTreeSet<AtomId> = self
            .boundary_bonds(structure)
            .into_iter()
            .map(|b| b.qm_atom)
            .collect();

        let mut qm_groups: BTreeMap<ChargeGroupKey, Vec<&Atom>> = BTreeMap::new();
        for &id in &self.qm_atoms {
            let Some(atom) = structure.atom(id) else {
                continue;
            };
            let key = if let Some(res) = &atom.residue {
                ChargeGroupKey {
                    chain_id: res.chain_id.clone(),
                    res_seq: res.res_seq,
                    ins_code: res.ins_code,
                    res_name: res.res_name.clone(),
                }
            } else {
                ChargeGroupKey {
                    chain_id: String::new(),
                    res_seq: 1,
                    ins_code: None,
                    res_name: "MOL".into(),
                }
            };
            qm_groups.entry(key).or_default().push(atom);
        }

        let mut items = Vec::with_capacity(qm_groups.len());
        let mut total_charge = 0;

        for (key, atoms) in qm_groups {
            let res_upper = key.res_name.to_ascii_uppercase();
            let atom_names: BTreeSet<String> = atoms
                .iter()
                .map(|a| a.name.to_ascii_uppercase())
                .collect();
            let is_cut = total_atoms_per_res
                .get(&key)
                .is_some_and(|&tot| atoms.len() < tot);

            let (kind, mut default_charge, mut needs_confirm, mut notes) =
                if atoms.len() == 1 && atoms[0].element.is_metal() {
                    let (q, confirm, desc) = preset_metal_charge(atoms[0].element.0);
                    (
                        ChargeItemKind::MetalIon,
                        q,
                        confirm,
                        vec![desc.to_string()],
                    )
                } else if matches!(res_upper.as_str(), "HOH" | "WAT" | "TIP3" | "SOL" | "DOD") {
                    (ChargeItemKind::Solvent, 0, false, vec!["中性水".into()])
                } else if atoms.iter().all(|a| a.residue.is_none()) {
                    (
                        ChargeItemKind::SmallMolecule,
                        0,
                        false,
                        vec!["小分子默认 0".into()],
                    )
                } else if atoms.iter().any(|a| a.is_hetatm) {
                    (
                        ChargeItemKind::Ligand,
                        0,
                        true,
                        vec!["配体电荷请确认".into()],
                    )
                } else {
                    classify_amino_acid(&res_upper, &atom_names, is_cut)
                };

            // Chain N-terminus (+1) and C-terminus (-1) when un-cut in QM.
            if !atoms.iter().any(|a| a.is_hetatm) && atoms.iter().any(|a| a.residue.is_some()) {
                if let Some(&(min_seq, max_seq)) = chain_min_max.get(&key.chain_id) {
                    if key.res_seq == min_seq {
                        if let Some(n_atom) =
                            atoms.iter().find(|a| a.name.eq_ignore_ascii_case("N"))
                        {
                            if !boundary_qm_atoms.contains(&n_atom.id) {
                                default_charge += 1;
                                notes.push("N端 -NH3+ (+1)".into());
                            }
                        }
                    }
                    if key.res_seq == max_seq {
                        let has_oxt = atom_names.contains("OXT");
                        let c_atom = atoms.iter().find(|a| a.name.eq_ignore_ascii_case("C"));
                        if has_oxt
                            || c_atom.is_some_and(|ca| !boundary_qm_atoms.contains(&ca.id))
                        {
                            default_charge -= 1;
                            notes.push("C端 -COO- (-1)".into());
                        }
                    }
                }
            }

            if is_cut && kind == ChargeItemKind::StandardResidue && default_charge != 0 {
                notes.push("切开残基，与封端H一致".into());
            }

            let (charge, is_overridden) = match self.charge_overrides.get(&key) {
                Some(&ov) => {
                    needs_confirm = false;
                    (ov, true)
                }
                None => (default_charge, false),
            };

            total_charge += charge;
            items.push(ChargeBreakdownItem {
                key,
                kind,
                default_charge,
                charge,
                is_overridden,
                needs_confirmation: needs_confirm,
                note: notes.join(" · "),
            });
        }

        ChargeBreakdown {
            items,
            total_charge,
        }
    }

    /// Pre-export sanity checks: empty QM, missing ORCAFF, charge accounting mismatch,
    /// unconfirmed ligand/His/metal states, aromatic/multiple boundary bonds,
    /// and QM region (including H link atoms) electron-count vs. multiplicity parity.
    pub fn validate(&self, structure: &Structure) -> Vec<QmmmCheckIssue> {
        let mut issues = Vec::new();
        if self.qm_atoms.is_empty() {
            issues.push(QmmmCheckIssue::EmptyQmRegion);
            return issues;
        }
        if self.orcaff_path.is_none() {
            issues.push(QmmmCheckIssue::MissingOrcaffFile);
        }

        let breakdown = self.estimate_qm_charge(structure);
        if self.qm_charge != breakdown.total_charge {
            issues.push(QmmmCheckIssue::ChargeEstimateMismatch {
                manual_charge: self.qm_charge,
                estimated_charge: breakdown.total_charge,
            });
        }
        let unconfirmed: Vec<String> = breakdown
            .items
            .iter()
            .filter(|it| it.needs_confirmation)
            .map(|it| it.key.display_label())
            .collect();
        if !unconfirmed.is_empty() {
            issues.push(QmmmCheckIssue::UnconfirmedChargeItems {
                labels: unconfirmed,
            });
        }

        let boundaries = self.boundary_bonds(structure);
        for bond in &boundaries {
            if matches!(
                bond.order,
                BondOrder::Double | BondOrder::Triple | BondOrder::Aromatic
            ) {
                issues.push(QmmmCheckIssue::SuspiciousBoundaryOrder { bond: bond.clone() });
            }
        }

        // Total electrons in QM region = sum(Z_qm) + N_link_H - qm_charge.
        let nuclear_charge: i32 = self
            .qm_atoms
            .iter()
            .filter_map(|&id| structure.atom(id))
            .map(|a| a.element.0 as i32)
            .sum();
        let link_h_electrons = boundaries.len() as i32;
        let qm_electrons = nuclear_charge + link_h_electrons - self.qm_charge;
        let mult = self.qm_multiplicity.max(1);
        let electrons_even = qm_electrons.rem_euclid(2) == 0;
        let mult_odd = mult % 2 == 1;
        if electrons_even != mult_odd {
            issues.push(QmmmCheckIssue::ElectronParityMismatch {
                qm_electrons,
                multiplicity: mult,
            });
        }

        issues
    }

    /// Render a live ORCA `%qmmm ... end` preview block using 0-based export indices.
    pub fn render_orca_block(&self, structure: &Structure) -> String {
        let qm_idx = self.qm_orca_indices(structure);
        let act_idx = self.active_orca_indices(structure);
        let qm_str = qm_idx
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let act_str = act_idx
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(" ");

        let mut lines = vec!["%qmmm".to_string()];
        if let Some(ff) = &self.orcaff_path {
            lines.push(format!("  ORCAFFFilename \"{ff}\""));
        } else {
            lines.push("  # ORCAFFFilename \"system.ORCAFF.prms\"  (未指定力场文件)".into());
        }
        lines.push(format!("  QMAtoms {{{qm_str}}} end"));
        if !act_idx.is_empty() {
            lines.push(format!("  ActiveAtoms {{{act_str}}} end"));
        }
        lines.push(format!(
            "  Charge_Total {}   # QM Charge = {}, Mult = {}",
            structure.charge, self.qm_charge, self.qm_multiplicity
        ));
        lines.push("end".into());
        lines.join("\n")
    }
}

fn preset_metal_charge(z: u8) -> (i32, bool, &'static str) {
    match z {
        11 => (1, false, "Na+ (+1)"),
        12 => (2, false, "Mg2+ (+2)"),
        19 => (1, false, "K+ (+1)"),
        20 => (2, false, "Ca2+ (+2)"),
        26 => (2, true, "Fe 默认 +2（请确认 Fe2+/Fe3+）"),
        29 => (2, true, "Cu 默认 +2（请确认 Cu+/Cu2+）"),
        30 => (2, false, "Zn2+ (+2)"),
        _ => (2, true, "金属氧化态请确认"),
    }
}

fn classify_amino_acid(
    res_upper: &str,
    atom_names: &BTreeSet<String>,
    is_cut: bool,
) -> (ChargeItemKind, i32, bool, Vec<String>) {
    let has_any = |names: &[&str]| names.iter().any(|&n| atom_names.contains(n));

    match res_upper {
        "ASP" => {
            if !is_cut || has_any(&["CG", "OD1", "OD2"]) {
                (ChargeItemKind::StandardResidue, -1, false, vec!["Asp -COO- (-1)".into()])
            } else {
                (ChargeItemKind::StandardResidue, 0, false, vec!["仅骨架片段 (0)".into()])
            }
        }
        "GLU" => {
            if !is_cut || has_any(&["CD", "OE1", "OE2"]) {
                (ChargeItemKind::StandardResidue, -1, false, vec!["Glu -COO- (-1)".into()])
            } else {
                (ChargeItemKind::StandardResidue, 0, false, vec!["仅骨架片段 (0)".into()])
            }
        }
        "ASH" | "GLH" => (
            ChargeItemKind::StandardResidue,
            0,
            false,
            vec!["质子化中性羧基 (0)".into()],
        ),
        "LYS" => {
            if !is_cut || has_any(&["NZ", "CE"]) {
                (ChargeItemKind::StandardResidue, 1, false, vec!["Lys -NH3+ (+1)".into()])
            } else {
                (ChargeItemKind::StandardResidue, 0, false, vec!["仅骨架片段 (0)".into()])
            }
        }
        "LYN" => (
            ChargeItemKind::StandardResidue,
            0,
            false,
            vec!["去质子化中性 Lys (0)".into()],
        ),
        "ARG" => {
            if !is_cut || has_any(&["CZ", "NH1", "NH2", "NE"]) {
                (ChargeItemKind::StandardResidue, 1, false, vec!["Arg 胍基 (+1)".into()])
            } else {
                (ChargeItemKind::StandardResidue, 0, false, vec!["仅骨架片段 (0)".into()])
            }
        }
        "HIP" => (
            ChargeItemKind::Histidine,
            1,
            false,
            vec!["HIP 双质子化 (+1)".into()],
        ),
        "HID" | "HIE" => (
            ChargeItemKind::Histidine,
            0,
            false,
            vec![format!("{res_upper} 中性 (0)")],
        ),
        "HIS" => {
            if !is_cut || has_any(&["CG", "ND1", "NE2", "CD2", "CE1"]) {
                (
                    ChargeItemKind::Histidine,
                    0,
                    true,
                    vec!["His 默认 HID/HIE(0)，可切 HIP(+1)".into()],
                )
            } else {
                (ChargeItemKind::StandardResidue, 0, false, vec!["仅骨架片段 (0)".into()])
            }
        }
        "CYM" => (
            ChargeItemKind::Cysteine,
            -1,
            false,
            vec!["CYM 硫负离子 (-1)".into()],
        ),
        "CYS" | "CYX" => (
            ChargeItemKind::Cysteine,
            0,
            false,
            vec!["Cys 中性 (0，配位金属时可改 -1)".into()],
        ),
        _ => (ChargeItemKind::StandardResidue, 0, false, vec!["中性残基".into()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, Bond, BondSource, Element};
    use glam::Vec3;

    #[test]
    fn test_boundary_and_parity_check() {
        let mut s = Structure::new("ethane-qmmm");
        let make_atom = |el: Element, pos: Vec3| Atom {
            id: AtomId(0),
            element: el,
            position: pos,
            name: el.symbol().to_string(),
            residue: None,
            alt_loc: None,
            occupancy: 1.0,
            temp_factor: 0.0,
            is_hetatm: false,
        };
        let c1 = s.add_atom(make_atom(Element::C, Vec3::ZERO));
        let c2 = s.add_atom(make_atom(Element::C, Vec3::new(1.54, 0.0, 0.0)));
        let h1 = s.add_atom(make_atom(Element::H, Vec3::new(-0.5, 0.9, 0.0)));
        let h2 = s.add_atom(make_atom(Element::H, Vec3::new(-0.5, -0.9, 0.0)));
        let h3 = s.add_atom(make_atom(Element::H, Vec3::new(-0.5, 0.0, 0.9)));
        s.bonds.push(Bond {
            a: c1,
            b: c2,
            order: BondOrder::Single,
            source: BondSource::ForceFieldTopology,
        });

        let mut part = QmmmPartition::new();
        part.orcaff_path = Some("test.ORCAFF.prms".into());
        part.add_qm(c1);
        part.add_qm(h1);
        part.add_qm(h2);
        part.add_qm(h3);

        // CH3 + 1 link H => CH4 (10 electrons), multiplicity 1 => valid!
        assert_eq!(part.boundary_bonds(&s).len(), 1);
        assert!(part.validate(&s).is_empty());

        // Wrong multiplicity (doublet for 10 electrons) => caught!
        part.qm_multiplicity = 2;
        assert!(part
            .validate(&s)
            .iter()
            .any(|i| matches!(i, QmmmCheckIssue::ElectronParityMismatch { .. })));
    }

    #[test]
    fn test_charge_accounting_catches_even_charge_error_and_termini() {
        let pdb = include_str!("../../../samples/helix_pocket.pdb");
        let s = crate::io::pdb::parse_pdb(pdb, "helix_pocket").unwrap();
        let mut part = QmmmPartition::new();
        part.orcaff_path = Some("helix.ORCAFF.prms".into());

        // Cut ASP B 5 sidechain (CB, CG, OD1, OD2) + ZN A 301 (+2) + LIG A 401 (0)
        for atom in s.atoms() {
            if let Some(res) = &atom.residue {
                let is_asp_sc = res.chain_id == "B" && res.res_seq == 5 && atom.name != "CA";
                let is_zn = res.res_name == "ZN";
                let is_lig = res.res_name == "LIG";
                if is_asp_sc || is_zn || is_lig {
                    part.add_qm(atom.id);
                }
            }
        }

        let bd = part.estimate_qm_charge(&s);
        assert_eq!(bd.total_charge, 1); // ASP(-1) + ZN(+2) + LIG(0) = +1

        // Off by -2 (parity check alone cannot catch this, but charge accounting catches it!)
        part.qm_charge = -1;
        assert!(part.validate(&s).iter().any(|i| matches!(
            i,
            QmmmCheckIssue::ChargeEstimateMismatch {
                manual_charge: -1,
                estimated_charge: 1
            }
        )));

        // Override ligand to -1 (phenolate) => total becomes 0, sync qm_charge -> clean!
        part.set_group_charge_override(
            ChargeGroupKey {
                chain_id: "A".into(),
                res_seq: 401,
                ins_code: None,
                res_name: "LIG".into(),
            },
            -1,
        );
        part.sync_charge_from_estimate(&s);
        assert_eq!(part.qm_charge, 0);
        assert!(!part
            .validate(&s)
            .iter()
            .any(|i| matches!(i, QmmmCheckIssue::ChargeEstimateMismatch { .. })));
    }
}
