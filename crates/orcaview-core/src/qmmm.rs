use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{AtomId, BondOrder, Structure};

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
            orcaff_path: None,
            orcaff_topology_locked: false,
        }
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

    /// Pre-export sanity checks: empty QM, missing ORCAFF, aromatic/multiple boundary bonds,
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
}
