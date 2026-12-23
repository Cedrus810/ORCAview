use std::collections::HashMap;

use glam::Vec3;

use crate::{AtomId, Element, QmmmPartition, Structure};

/// Equilibrium bond lengths from the `$bonds` section of an ORCAFF file, by 0-based atom pair.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrcaffBondLengths(HashMap<(usize, usize), f32>);

impl OrcaffBondLengths {
    pub fn parse(text: &str) -> Self {
        let mut lines = text
            .lines()
            .map(str::trim)
            .skip_while(|line| !line.eq_ignore_ascii_case("$bonds"))
            .skip(2); // heading and the count line
        let mut lengths = HashMap::new();
        while let Some(line) = lines.next().filter(|line| !line.starts_with('$')) {
            let columns: Vec<&str> = line.split_whitespace().collect();
            if let [a, b, r0, ..] = columns.as_slice() {
                if let (Ok(a), Ok(b), Ok(r0)) = (a.parse::<usize>(), b.parse::<usize>(), r0.parse()) {
                    if a > 0 && b > 0 {
                        lengths.insert(pair(a - 1, b - 1), r0);
                    }
                }
            }
        }
        Self(lengths)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn get(&self, a: usize, b: usize) -> Option<f32> {
        self.0.get(&pair(a, b)).copied()
    }
}

fn pair(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

/// Where ORCA will put the hydrogen that caps a cut bond.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkAtom {
    pub qm_atom: AtomId,
    pub mm_atom: AtomId,
    pub position: Vec3,
    /// Distance to the QM atom in Å.
    pub distance: f32,
    /// The distance follows ORCA's rule exactly instead of being estimated.
    pub exact: bool,
}

/// ORCA's tabulated X-H lengths in Å (`Dist_C_HLA`, `Dist_N_HLA`, `Dist_O_HLA`).
fn tabulated_hydrogen_distance(element: Element) -> Option<f32> {
    match element {
        Element::C => Some(1.09),
        Element::N => Some(0.99),
        Element::O => Some(0.98),
        _ => None,
    }
}

/// Preview of the link atoms for the current partition. ORCA places each one on the cut bond at
/// `d(QM-MM) * d0(QM-H) / d0(QM-MM)`, with `d0(QM-MM)` from the force field; checked against
/// ORCA 6.1.1 for eight cut bonds. Without a force field the tabulated length itself is used,
/// which was within 0.004 Å of what QM/xTB and QM/QM2 runs did.
pub fn link_atoms(
    structure: &Structure,
    qmmm: &QmmmPartition,
    force_field: Option<&OrcaffBondLengths>,
) -> Vec<LinkAtom> {
    qmmm.boundary_bonds(structure)
        .into_iter()
        .filter_map(|bond| {
            let qm = structure.atom(bond.qm_atom)?;
            let mm = structure.atom(bond.mm_atom)?;
            let axis = mm.position - qm.position;
            let hydrogen = tabulated_hydrogen_distance(qm.element);
            let equilibrium = force_field.and_then(|ff| {
                ff.get(
                    structure.orca_index(bond.qm_atom)?,
                    structure.orca_index(bond.mm_atom)?,
                )
            });
            let (distance, exact) = match (hydrogen, equilibrium) {
                (Some(d0), Some(r0)) => (axis.length() * d0 / r0, true),
                (Some(d0), None) => (d0, false),
                (None, _) => (
                    qm.element.covalent_radius() + Element::H.covalent_radius(),
                    false,
                ),
            };
            Some(LinkAtom {
                qm_atom: bond.qm_atom,
                mm_atom: bond.mm_atom,
                position: qm.position + axis.normalize_or_zero() * distance,
                distance,
                exact,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::xyz::parse_xyz;

    /// Backbone of the alanine dipeptide used in `experiments/2026-12-22_opi_input`:
    /// C4-N6 and C14-N16 are cut, N6 and C14 are QM. ORCA 6.1.1 reported the link atoms at
    /// (3.460452, 2.988324, 0) and (5.640180, 6.706749, 0).
    #[test]
    fn matches_positions_printed_by_orca() {
        let mut s = parse_xyz(
            "4\n\nC 3.427 2.641 0\nN 3.555 3.970 0\nC 4.713 6.129 0\nN 5.846 6.835 0\n",
        )
        .unwrap();
        let ids: Vec<AtomId> = s.atoms().iter().map(|a| a.id).collect();
        s.bonds.clear();
        s.set_or_add_bond(ids[0], ids[1], crate::BondOrder::Single);
        s.set_or_add_bond(ids[2], ids[3], crate::BondOrder::Single);
        let mut part = QmmmPartition::new();
        part.add_qm(ids[1]);
        part.add_qm(ids[2]);

        let ff = OrcaffBondLengths::parse(
            "$atoms\n1\n$bonds\n2 2 2\n     2          1   1.340269 500.000000\n     4          3   1.331963 500.000000\n$angles\n1\n",
        );
        let links = link_atoms(&s, &part, Some(&ff));
        assert_eq!(links.len(), 2);
        for (link, expected) in links.iter().zip([
            Vec3::new(3.460452, 2.988324, 0.0),
            Vec3::new(5.640180, 6.706749, 0.0),
        ]) {
            assert!(link.exact);
            assert!(link.position.distance(expected) < 1e-3, "{link:?}");
        }

        let estimated = link_atoms(&s, &part, None);
        assert!(estimated.iter().all(|l| !l.exact));
        assert_eq!(estimated[0].distance, 0.99);
    }
}
