use std::collections::HashSet;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::query::is_sidechain;
use crate::{AtomId, ResidueKey, Structure};

/// A selection stored under a name. Atoms deleted later are simply no longer found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamedSelection {
    pub name: String,
    pub atoms: Vec<AtomId>,
}

impl NamedSelection {
    /// Members that still exist in `structure`.
    pub fn existing(&self, structure: &Structure) -> Vec<AtomId> {
        let exists = |id: &AtomId| structure.atom(*id).is_some();
        self.atoms.iter().copied().filter(exists).collect()
    }
}

/// Ordered selection of atoms (preserves click order 1..N for internal coordinates).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Selection {
    ordered: Vec<AtomId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measurement {
    DistanceAngstrom(f32),
    AngleDegrees(f32),
    /// Signed dihedral in (-180, 180], or `None` if three consecutive points are collinear.
    DihedralDegrees(Option<f32>),
}

impl Selection {
    pub fn ordered(&self) -> &[AtomId] {
        &self.ordered
    }

    pub fn len(&self) -> usize {
        self.ordered.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ordered.is_empty()
    }

    pub fn contains(&self, id: AtomId) -> bool {
        self.ordered.contains(&id)
    }

    pub fn clear(&mut self) {
        self.ordered.clear();
    }

    pub fn select_single(&mut self, id: AtomId) {
        self.ordered.clear();
        self.ordered.push(id);
    }

    /// Shift+click behavior: append if absent, remove if present, keeping remaining order contiguous.
    pub fn toggle(&mut self, id: AtomId) {
        if let Some(pos) = self.ordered.iter().position(|&x| x == id) {
            self.ordered.remove(pos);
        } else {
            self.ordered.push(id);
        }
    }

    /// Replace the selection, keeping the given order and dropping repeats.
    pub fn set(&mut self, ids: impl IntoIterator<Item = AtomId>) {
        self.ordered.clear();
        self.extend(ids);
    }

    /// Append the atoms that are not selected yet (union).
    pub fn extend(&mut self, ids: impl IntoIterator<Item = AtomId>) {
        let mut known: HashSet<AtomId> = self.ordered.iter().copied().collect();
        self.ordered.extend(ids.into_iter().filter(|id| known.insert(*id)));
    }

    /// Keep only atoms that are also in `ids` (intersection).
    pub fn retain_in(&mut self, ids: &HashSet<AtomId>) {
        self.ordered.retain(|id| ids.contains(id));
    }

    /// Drop the atoms in `ids` (difference).
    pub fn remove_all(&mut self, ids: &HashSet<AtomId>) {
        self.ordered.retain(|id| !ids.contains(id));
    }

    /// Grow to the complete residues of all selected atoms, in structure order.
    pub fn expand_to_residues(&mut self, structure: &Structure) {
        let atom = |id: &AtomId| structure.atom(*id);
        let residues: HashSet<&ResidueKey> = self
            .ordered
            .iter()
            .filter_map(|id| atom(id)?.residue.as_ref())
            .collect();
        let members = structure
            .atoms()
            .iter()
            .filter(|a| a.residue.as_ref().is_some_and(|r| residues.contains(r)))
            .map(|a| a.id);
        self.extend(members);
    }

    /// Keep only side-chain atoms.
    pub fn restrict_to_sidechains(&mut self, structure: &Structure) {
        self.ordered
            .retain(|id| structure.atom(*id).is_some_and(is_sidechain));
    }

    pub fn measure(&self, structure: &Structure) -> Option<Measurement> {
        match self.ordered.as_slice() {
            [a, b] => {
                let pa = structure.atom(*a)?.position;
                let pb = structure.atom(*b)?.position;
                Some(Measurement::DistanceAngstrom(pa.distance(pb)))
            }
            [a, b, c] => {
                let pa = structure.atom(*a)?.position;
                let pb = structure.atom(*b)?.position;
                let pc = structure.atom(*c)?.position;
                Some(Measurement::AngleDegrees(angle_deg(pa, pb, pc)))
            }
            [a, b, c, d] => {
                let pa = structure.atom(*a)?.position;
                let pb = structure.atom(*b)?.position;
                let pc = structure.atom(*c)?.position;
                let pd = structure.atom(*d)?.position;
                Some(Measurement::DihedralDegrees(signed_dihedral_deg(
                    pa, pb, pc, pd,
                )))
            }
            _ => None,
        }
    }
}

pub fn angle_deg(a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let ba = (a - b).normalize_or_zero();
    let bc = (c - b).normalize_or_zero();
    ba.dot(bc).clamp(-1.0, 1.0).acos().to_degrees()
}

/// IUPAC signed dihedral angle for A-B-C-D in degrees (-180, 180].
pub fn signed_dihedral_deg(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> Option<f32> {
    let b0 = a - b;
    let b1 = c - b;
    let b2 = d - c;

    let b1_len = b1.length();
    if b1_len < 1e-6 {
        return None;
    }
    let b1_unit = b1 / b1_len;

    let v = b0 - b0.dot(b1_unit) * b1_unit;
    let w = b2 - b2.dot(b1_unit) * b1_unit;
    if v.length_squared() < 1e-10 || w.length_squared() < 1e-10 {
        return None;
    }

    let x = v.dot(w);
    let y = b1_unit.cross(v).dot(w);
    Some(y.atan2(x).to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_operations_keep_click_order() {
        let ids = |v: &[u64]| v.iter().map(|&i| AtomId(i)).collect::<Vec<_>>();
        let set = |v: &[u64]| v.iter().map(|&i| AtomId(i)).collect::<HashSet<_>>();
        let mut sel = Selection::default();
        sel.set(ids(&[5, 2, 5, 9]));
        assert_eq!(sel.ordered(), ids(&[5, 2, 9]));
        sel.extend(ids(&[2, 1]));
        assert_eq!(sel.ordered(), ids(&[5, 2, 9, 1]));
        sel.retain_in(&set(&[1, 5, 2]));
        assert_eq!(sel.ordered(), ids(&[5, 2, 1]));
        sel.remove_all(&set(&[2]));
        assert_eq!(sel.ordered(), ids(&[5, 1]));
    }

    #[test]
    fn residues_with_the_same_number_in_other_chains_stay_out() {
        let pdb = include_str!("../../../samples/mini_pocket.pdb");
        let s = crate::io::pdb::parse_pdb(pdb, "mini_pocket").unwrap();
        let mut sel = Selection::default();
        sel.set([s.atoms()[0].id]);
        sel.expand_to_residues(&s);
        assert!(sel.len() > 1);
        for id in sel.ordered() {
            let residue = s.atom(*id).unwrap().residue.as_ref().unwrap();
            assert_eq!((residue.chain_id.as_str(), residue.res_seq), ("A", 57));
        }
        sel.restrict_to_sidechains(&s);
        assert!(sel.ordered().iter().all(|id| s.atom(*id).unwrap().name != "CA"));
    }

    #[test]
    fn test_signed_dihedral_trans_and_gauche() {
        let a = Vec3::new(0.0, 1.0, 0.0);
        let b = Vec3::new(0.0, 0.0, 0.0);
        let c = Vec3::new(1.0, 0.0, 0.0);
        let d_trans = Vec3::new(1.0, -1.0, 0.0);
        let d_cis = Vec3::new(1.0, 1.0, 0.0);

        let trans = signed_dihedral_deg(a, b, c, d_trans).unwrap();
        let cis = signed_dihedral_deg(a, b, c, d_cis).unwrap();
        assert!((trans.abs() - 180.0).abs() < 1e-4);
        assert!(cis.abs() < 1e-4);
    }
}
