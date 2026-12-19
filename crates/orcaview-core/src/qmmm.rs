use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{AtomId, BondOrder, Structure};

/// Independent QM/MM calculation partition sets.
/// Display state (hidden water, cartoon mode, camera) MUST NEVER mutate this struct.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QmmmPartition {
    pub qm_atoms: BTreeSet<AtomId>,
    /// Atoms allowed to move during geometry optimization (can include MM atoms and exclude fixed QM atoms).
    pub active_atoms: BTreeSet<AtomId>,
    pub qm_charge: i32,
    pub qm_multiplicity: u32,
    pub orcaff_path: Option<String>,
    /// When an ORCAFF parameter file is bound, topology mutations (add/remove/reorder atoms)
    /// must be locked or explicitly warn that the force-field file will be invalidated.
    pub orcaff_topology_locked: bool,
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
            qm_charge: 0,
            qm_multiplicity: 1,
            orcaff_path: None,
            orcaff_topology_locked: false,
        }
    }

    pub fn add_qm(&mut self, id: AtomId) {
        self.qm_atoms.insert(id);
        self.active_atoms.insert(id);
    }

    pub fn remove_qm(&mut self, id: AtomId) {
        self.qm_atoms.remove(&id);
    }

    pub fn set_active(&mut self, id: AtomId, active: bool) {
        if active {
            self.active_atoms.insert(id);
        } else {
            self.active_atoms.remove(&id);
        }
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
