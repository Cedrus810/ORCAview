use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::{AtomId, Structure};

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
