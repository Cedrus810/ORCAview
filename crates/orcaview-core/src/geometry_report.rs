use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::selection::{angle_deg, signed_dihedral_deg};
use crate::{AtomId, BondOrder, Element, Structure};

/// A persistent geometric measurement pinned onto the 3D viewport overlay.
/// Bound to stable `AtomId`s so it dynamically updates during geometry edits,
/// trajectory scrubbing, and vibrational animations.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PinnedMeasurement {
    Distance(AtomId, AtomId),
    Angle(AtomId, AtomId, AtomId),
    Dihedral(AtomId, AtomId, AtomId, AtomId),
}

impl PinnedMeasurement {
    pub fn atom_ids(&self) -> Vec<AtomId> {
        match *self {
            Self::Distance(a, b) => vec![a, b],
            Self::Angle(a, b, c) => vec![a, b, c],
            Self::Dihedral(a, b, c, d) => vec![a, b, c, d],
        }
    }

    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Distance(_, _) => "距离",
            Self::Angle(_, _, _) => "键角",
            Self::Dihedral(_, _, _, _) => "二面角",
        }
    }

    /// Evaluate the current numeric value (Å for distance, degrees for angle/dihedral).
    pub fn evaluate(&self, structure: &Structure) -> Option<f32> {
        match *self {
            Self::Distance(a, b) => {
                let pa = structure.atom(a)?.position;
                let pb = structure.atom(b)?.position;
                Some(pa.distance(pb))
            }
            Self::Angle(a, b, c) => {
                let pa = structure.atom(a)?.position;
                let pb = structure.atom(b)?.position;
                let pc = structure.atom(c)?.position;
                Some(angle_deg(pa, pb, pc))
            }
            Self::Dihedral(a, b, c, d) => {
                let pa = structure.atom(a)?.position;
                let pb = structure.atom(b)?.position;
                let pc = structure.atom(c)?.position;
                let pd = structure.atom(d)?.position;
                signed_dihedral_deg(pa, pb, pc, pd)
            }
        }
    }

    pub fn format_value(&self, structure: &Structure) -> Option<String> {
        let v = self.evaluate(structure)?;
        Some(match self {
            Self::Distance(_, _) => format!("{v:.3} Å"),
            Self::Angle(_, _, _) => format!("{v:.1}°"),
            Self::Dihedral(_, _, _, _) => format!("{v:+.1}°"),
        })
    }
}

#[derive(Debug, Clone)]
pub struct BondEntry {
    pub a: AtomId,
    pub b: AtomId,
    pub order: BondOrder,
    pub length_angstrom: f32,
}

#[derive(Debug, Clone)]
pub struct AngleEntry {
    pub a: AtomId,
    pub b: AtomId,
    pub c: AtomId,
    pub angle_deg: f32,
}

#[derive(Debug, Clone)]
pub struct DihedralEntry {
    pub a: AtomId,
    pub b: AtomId,
    pub c: AtomId,
    pub d: AtomId,
    pub dihedral_deg: f32,
}

#[derive(Debug, Clone)]
pub struct AtomValenceRow {
    pub id: AtomId,
    pub orca_idx: usize,
    pub symbol: &'static str,
    pub bond_count: usize,
    pub bond_order_sum: f32,
}

/// Complete molecular topology & internal coordinate summary (bonds, angles, dihedrals, bond counts).
#[derive(Debug, Clone, Default)]
pub struct GeometryReport {
    pub formula: String,
    pub atom_count: usize,
    pub bond_count: usize,
    pub single_bonds: usize,
    pub double_bonds: usize,
    pub triple_bonds: usize,
    pub aromatic_bonds: usize,
    pub coord_bonds: usize,
    pub element_counts: Vec<(&'static str, usize)>,
    pub atom_valences: Vec<AtomValenceRow>,
    pub bonds: Vec<BondEntry>,
    pub angles: Vec<AngleEntry>,
    pub dihedrals: Vec<DihedralEntry>,
    pub truncated: bool,
}

fn bond_order_weight(order: BondOrder) -> f32 {
    match order {
        BondOrder::Single => 1.0,
        BondOrder::Double => 2.0,
        BondOrder::Triple => 3.0,
        BondOrder::Aromatic => 1.5,
        BondOrder::Coordination => 0.0,
    }
}

/// Compute Hill-system molecular formula (C first, then H, then alphabetical).
pub fn hill_formula(structure: &Structure) -> String {
    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for a in structure.atoms() {
        *counts.entry(a.element.symbol()).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return "Empty".into();
    }
    let mut out = String::new();
    let has_c = counts.contains_key("C");
    if has_c {
        if let Some(n) = counts.remove("C") {
            out.push('C');
            if n > 1 {
                out.push_str(&n.to_string());
            }
        }
        if let Some(n) = counts.remove("H") {
            out.push('H');
            if n > 1 {
                out.push_str(&n.to_string());
            }
        }
    }
    for (sym, n) in counts {
        out.push_str(sym);
        if n > 1 {
            out.push_str(&n.to_string());
        }
    }
    out
}

impl GeometryReport {
    /// Analyze topology, bond counts, bond lengths, angles, and dihedrals.
    /// `heavy_dihedrals_only` filters dihedrals to non-hydrogen backbones (much cleaner for analysis).
    pub fn compute(structure: &Structure, heavy_dihedrals_only: bool) -> Self {
        const MAX_TABLE_ENTRIES: usize = 2000;
        let mut report = Self {
            formula: hill_formula(structure),
            atom_count: structure.atom_count(),
            bond_count: structure.bonds.len(),
            ..Default::default()
        };

        let mut el_map: BTreeMap<&'static str, usize> = BTreeMap::new();
        for a in structure.atoms() {
            *el_map.entry(a.element.symbol()).or_insert(0) += 1;
        }
        report.element_counts = el_map.into_iter().collect();

        // Build adjacency list & count bond orders.
        let mut adj: BTreeMap<AtomId, Vec<(AtomId, BondOrder)>> = BTreeMap::new();
        for bond in &structure.bonds {
            match bond.order {
                BondOrder::Single => report.single_bonds += 1,
                BondOrder::Double => report.double_bonds += 1,
                BondOrder::Triple => report.triple_bonds += 1,
                BondOrder::Aromatic => report.aromatic_bonds += 1,
                BondOrder::Coordination => report.coord_bonds += 1,
            }
            adj.entry(bond.a).or_default().push((bond.b, bond.order));
            adj.entry(bond.b).or_default().push((bond.a, bond.order));

            if report.bonds.len() < MAX_TABLE_ENTRIES {
                if let (Some(aa), Some(bb)) = (structure.atom(bond.a), structure.atom(bond.b)) {
                    report.bonds.push(BondEntry {
                        a: bond.a,
                        b: bond.b,
                        order: bond.order,
                        length_angstrom: aa.position.distance(bb.position),
                    });
                }
            } else {
                report.truncated = true;
            }
        }

        // Per-atom bond count / valence summary.
        for (orca_idx, atom) in structure.atoms().iter().enumerate().take(MAX_TABLE_ENTRIES) {
            let nbrs = adj.get(&atom.id);
            let bond_count = nbrs.map(|v| v.len()).unwrap_or(0);
            let bond_order_sum: f32 = nbrs
                .map(|v| v.iter().map(|&(_, o)| bond_order_weight(o)).sum())
                .unwrap_or(0.0);
            report.atom_valences.push(AtomValenceRow {
                id: atom.id,
                orca_idx,
                symbol: atom.element.symbol(),
                bond_count,
                bond_order_sum,
            });
        }

        // Enumerate unique bond angles A-B-C (with A < C).
        'angles: for (&b_id, nbrs) in &adj {
            let Some(pb) = structure.atom(b_id).map(|a| a.position) else {
                continue;
            };
            for i in 0..nbrs.len() {
                for j in (i + 1)..nbrs.len() {
                    let a_id = nbrs[i].0;
                    let c_id = nbrs[j].0;
                    let (a_id, c_id) = if a_id < c_id {
                        (a_id, c_id)
                    } else {
                        (c_id, a_id)
                    };
                    if let (Some(pa), Some(pc)) = (
                        structure.atom(a_id).map(|a| a.position),
                        structure.atom(c_id).map(|a| a.position),
                    ) {
                        report.angles.push(AngleEntry {
                            a: a_id,
                            b: b_id,
                            c: c_id,
                            angle_deg: angle_deg(pa, pb, pc),
                        });
                        if report.angles.len() >= MAX_TABLE_ENTRIES {
                            report.truncated = true;
                            break 'angles;
                        }
                    }
                }
            }
        }

        // Enumerate unique dihedrals A-B-C-D along every central bond B-C (with B < C).
        'dihedrals: for bond in &structure.bonds {
            let (b_id, c_id) = if bond.a < bond.b {
                (bond.a, bond.b)
            } else {
                (bond.b, bond.a)
            };
            let (Some(ab), Some(ac)) = (structure.atom(b_id), structure.atom(c_id)) else {
                continue;
            };
            if heavy_dihedrals_only && (ab.element == Element::H || ac.element == Element::H) {
                continue;
            }
            let Some(nbrs_b) = adj.get(&b_id) else {
                continue;
            };
            let Some(nbrs_c) = adj.get(&c_id) else {
                continue;
            };

            for &(a_id, _) in nbrs_b {
                if a_id == c_id {
                    continue;
                }
                let Some(aa) = structure.atom(a_id) else {
                    continue;
                };
                if heavy_dihedrals_only && aa.element == Element::H {
                    continue;
                }
                for &(d_id, _) in nbrs_c {
                    if d_id == b_id || d_id == a_id {
                        continue;
                    }
                    let Some(ad) = structure.atom(d_id) else {
                        continue;
                    };
                    if heavy_dihedrals_only && ad.element == Element::H {
                        continue;
                    }
                    if let Some(dih) =
                        signed_dihedral_deg(aa.position, ab.position, ac.position, ad.position)
                    {
                        report.dihedrals.push(DihedralEntry {
                            a: a_id,
                            b: b_id,
                            c: c_id,
                            d: d_id,
                            dihedral_deg: dih,
                        });
                        if report.dihedrals.len() >= MAX_TABLE_ENTRIES {
                            report.truncated = true;
                            break 'dihedrals;
                        }
                    }
                }
            }
        }

        report
    }

    /// Format bond lengths, angles, and dihedrals as a CSV table (ready for Excel / SI tables).
    pub fn to_csv(&self, structure: &Structure) -> String {
        let label = |id: AtomId| -> String {
            let idx = structure.orca_index(id).unwrap_or(0);
            let sym = structure
                .atom(id)
                .map(|a| a.element.symbol())
                .unwrap_or("?");
            format!("{sym}{idx}")
        };

        let mut out = String::new();
        out.push_str("# Bonds\nType,Atoms,Order,Value,Unit\n");
        for b in &self.bonds {
            out.push_str(&format!(
                "Bond,{}-{},{:?},{:.4},Angstrom\n",
                label(b.a),
                label(b.b),
                b.order,
                b.length_angstrom
            ));
        }
        out.push_str("\n# Angles\nType,Atoms,Value,Unit\n");
        for a in &self.angles {
            out.push_str(&format!(
                "Angle,{}-{}-{},{:.2},deg\n",
                label(a.a),
                label(a.b),
                label(a.c),
                a.angle_deg
            ));
        }
        out.push_str("\n# Dihedrals\nType,Atoms,Value,Unit\n");
        for d in &self.dihedrals {
            out.push_str(&format!(
                "Dihedral,{}-{}-{}-{},{:+.2},deg\n",
                label(d.a),
                label(d.b),
                label(d.c),
                label(d.d),
                d.dihedral_deg
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::xyz::parse_xyz;

    #[test]
    fn test_butane_geometry_report_counts_and_dihedral() {
        let xyz = "\
4
C4
C -1.93  0.38 0.0
C -0.64 -0.44 0.0
C  0.64  0.44 0.0
C  1.93 -0.38 0.0
";
        let s = parse_xyz(xyz).unwrap();
        let rep = GeometryReport::compute(&s, true);
        assert_eq!(rep.formula, "C4");
        assert_eq!(rep.bond_count, 3);
        assert_eq!(rep.single_bonds, 3);
        assert_eq!(rep.angles.len(), 2);
        assert_eq!(rep.dihedrals.len(), 1);
        assert!((rep.dihedrals[0].dihedral_deg.abs() - 180.0).abs() < 1.0);
    }
}
