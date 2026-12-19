use std::collections::{HashMap, HashSet, VecDeque};

use glam::{Quat, Vec3};
use thiserror::Error;

use crate::selection::{angle_deg, signed_dihedral_deg};
use crate::{AtomId, EditDelta, Structure};

#[derive(Debug, Error)]
pub enum GeomEditError {
    #[error("selected atom not found in structure")]
    AtomMissing,
    #[error("中心键位于环中，无法独立旋转一侧")]
    BondInRing,
    #[error("共线原子导致几何参数未定义")]
    DegenerateGeometry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeomEditKind {
    Distance { a: AtomId, b: AtomId },
    Angle { a: AtomId, b: AtomId, c: AtomId },
    Dihedral { a: AtomId, b: AtomId, c: AtomId, d: AtomId },
}

/// Interactive geometry edit session (slider / numeric input preview).
/// Always transforms from `initial_positions` to prevent cumulative drift during dragging,
/// and commits as a single `EditDelta::MoveAtoms` on confirmation.
#[derive(Debug, Clone)]
pub struct GeomEditSession {
    pub kind: GeomEditKind,
    pub initial_value: f32,
    pub current_value: f32,
    pub move_tail_side: bool,
    pub movable_atoms: Vec<AtomId>,
    pub initial_positions: HashMap<AtomId, Vec3>,
}

/// Find all atoms connected to `moving_root` when the edge `(fixed_root, moving_root)` is cut.
/// Returns `Err(BondInRing)` if `fixed_root` is still reachable (i.e., the bond is part of a ring).
pub fn movable_fragment_across_bond(
    structure: &Structure,
    fixed_root: AtomId,
    moving_root: AtomId,
) -> Result<Vec<AtomId>, GeomEditError> {
    let mut adj: HashMap<AtomId, Vec<AtomId>> = HashMap::new();
    for bond in &structure.bonds {
        adj.entry(bond.a).or_default().push(bond.b);
        adj.entry(bond.b).or_default().push(bond.a);
    }

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(moving_root);
    queue.push_back(moving_root);

    while let Some(curr) = queue.pop_front() {
        if let Some(neighbors) = adj.get(&curr) {
            for &next in neighbors {
                // Skip the cut bond itself.
                if (curr == moving_root && next == fixed_root)
                    || (curr == fixed_root && next == moving_root)
                {
                    continue;
                }
                if next == fixed_root {
                    return Err(GeomEditError::BondInRing);
                }
                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }
    }

    let mut out: Vec<AtomId> = visited.into_iter().collect();
    out.sort_unstable();
    Ok(out)
}

impl GeomEditSession {
    pub fn start(
        structure: &Structure,
        kind: GeomEditKind,
        move_tail_side: bool,
    ) -> Result<Self, GeomEditError> {
        let (initial_value, fixed_root, moving_root) = match kind {
            GeomEditKind::Distance { a, b } => {
                let pa = structure.atom(a).ok_or(GeomEditError::AtomMissing)?.position;
                let pb = structure.atom(b).ok_or(GeomEditError::AtomMissing)?.position;
                if pa.distance_squared(pb) < 1e-8 {
                    return Err(GeomEditError::DegenerateGeometry);
                }
                let (f, m) = if move_tail_side { (a, b) } else { (b, a) };
                (pa.distance(pb), f, m)
            }
            GeomEditKind::Angle { a, b, c } => {
                let pa = structure.atom(a).ok_or(GeomEditError::AtomMissing)?.position;
                let pb = structure.atom(b).ok_or(GeomEditError::AtomMissing)?.position;
                let pc = structure.atom(c).ok_or(GeomEditError::AtomMissing)?.position;
                let (f, m) = if move_tail_side { (b, c) } else { (b, a) };
                (angle_deg(pa, pb, pc), f, m)
            }
            GeomEditKind::Dihedral { a, b, c, d } => {
                let pa = structure.atom(a).ok_or(GeomEditError::AtomMissing)?.position;
                let pb = structure.atom(b).ok_or(GeomEditError::AtomMissing)?.position;
                let pc = structure.atom(c).ok_or(GeomEditError::AtomMissing)?.position;
                let pd = structure.atom(d).ok_or(GeomEditError::AtomMissing)?.position;
                let val = signed_dihedral_deg(pa, pb, pc, pd)
                    .ok_or(GeomEditError::DegenerateGeometry)?;
                let (f, m) = if move_tail_side { (b, c) } else { (c, b) };
                (val, f, m)
            }
        };

        let movable_atoms = movable_fragment_across_bond(structure, fixed_root, moving_root)?;
        let initial_positions = structure
            .atoms()
            .iter()
            .map(|atom| (atom.id, atom.position))
            .collect();

        Ok(Self {
            kind,
            initial_value,
            current_value: initial_value,
            move_tail_side,
            movable_atoms,
            initial_positions,
        })
    }

    pub fn label(&self) -> &'static str {
        match self.kind {
            GeomEditKind::Distance { .. } => "调整键长",
            GeomEditKind::Angle { .. } => "调整键角",
            GeomEditKind::Dihedral { .. } => "调整二面角",
        }
    }

    /// Switch which half of the molecule moves, restoring original coordinates first.
    pub fn toggle_moving_side(&mut self, structure: &mut Structure) -> Result<(), GeomEditError> {
        self.restore(structure);
        let next_side = !self.move_tail_side;
        let fresh = Self::start(structure, self.kind, next_side)?;
        let target_val = self.current_value;
        *self = fresh;
        self.apply_preview(structure, target_val);
        Ok(())
    }

    /// Apply a live preview value computed strictly from `initial_positions`.
    pub fn apply_preview(&mut self, structure: &mut Structure, target_value: f32) {
        self.current_value = target_value;
        let delta = target_value - self.initial_value;

        match self.kind {
            GeomEditKind::Distance { a, b } => {
                let pa = self.initial_positions[&a];
                let pb = self.initial_positions[&b];
                let dir = if self.move_tail_side {
                    (pb - pa).normalize_or_zero()
                } else {
                    (pa - pb).normalize_or_zero()
                };
                let shift = dir * delta;
                for &id in &self.movable_atoms {
                    if let Some(&orig) = self.initial_positions.get(&id) {
                        structure.set_position(id, orig + shift);
                    }
                }
            }
            GeomEditKind::Angle { a, b, c } => {
                let pa = self.initial_positions[&a];
                let pb = self.initial_positions[&b];
                let pc = self.initial_positions[&c];
                let v1 = (pa - pb).normalize_or_zero();
                let v2 = (pc - pb).normalize_or_zero();
                let mut axis = v1.cross(v2).normalize_or_zero();
                if axis.length_squared() < 1e-6 {
                    axis = Vec3::Z;
                }
                let signed_rad = if self.move_tail_side {
                    delta.to_radians()
                } else {
                    -delta.to_radians()
                };
                let rot = Quat::from_axis_angle(axis, signed_rad);
                for &id in &self.movable_atoms {
                    if let Some(&orig) = self.initial_positions.get(&id) {
                        structure.set_position(id, pb + rot * (orig - pb));
                    }
                }
            }
            GeomEditKind::Dihedral { b, c, .. } => {
                let pb = self.initial_positions[&b];
                let pc = self.initial_positions[&c];
                let axis = (pc - pb).normalize_or_zero();
                let (origin, signed_rad) = if self.move_tail_side {
                    (pc, delta.to_radians())
                } else {
                    (pb, -delta.to_radians())
                };
                let rot = Quat::from_axis_angle(axis, signed_rad);
                for &id in &self.movable_atoms {
                    if let Some(&orig) = self.initial_positions.get(&id) {
                        structure.set_position(id, origin + rot * (orig - origin));
                    }
                }
            }
        }
    }

    pub fn restore(&self, structure: &mut Structure) {
        for &id in &self.movable_atoms {
            if let Some(&orig) = self.initial_positions.get(&id) {
                structure.set_position(id, orig);
            }
        }
    }

    /// Produce a single `EditDelta::MoveAtoms` covering all moved atoms.
    pub fn into_undo_delta(self, structure: &Structure) -> EditDelta {
        let label = self.label().to_string();
        let mut moves = Vec::with_capacity(self.movable_atoms.len());
        for id in self.movable_atoms {
            if let (Some(&before), Some(atom)) = (self.initial_positions.get(&id), structure.atom(id))
            {
                moves.push((id, before, atom.position));
            }
        }
        EditDelta::MoveAtoms { label, moves }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::xyz::parse_xyz;
    use crate::{QmmmPartition, UndoStack};

    #[test]
    fn test_butane_dihedral_edit_and_single_undo() {
        let xyz = include_str!("../../../samples/butane.xyz");
        let mut s = parse_xyz(xyz).unwrap();
        let mut qmmm = QmmmPartition::new();
        let mut undo = UndoStack::default();

        // First 4 atoms in butane.xyz are C1, C2, C3, C4.
        let c1 = s.atoms()[0].id;
        let c2 = s.atoms()[1].id;
        let c3 = s.atoms()[2].id;
        let c4 = s.atoms()[3].id;
        let orig_c4 = s.atom(c4).unwrap().position;
        let orig_c1 = s.atom(c1).unwrap().position;

        let mut session = GeomEditSession::start(
            &s,
            GeomEditKind::Dihedral {
                a: c1,
                b: c2,
                c: c3,
                d: c4,
            },
            true,
        )
        .unwrap();

        // Rotate to 60 deg (gauche) across multiple intermediate drags.
        session.apply_preview(&mut s, 120.0);
        session.apply_preview(&mut s, 60.0);

        let new_dihedral = signed_dihedral_deg(
            s.atom(c1).unwrap().position,
            s.atom(c2).unwrap().position,
            s.atom(c3).unwrap().position,
            s.atom(c4).unwrap().position,
        )
        .unwrap();
        assert!((new_dihedral - 60.0).abs() < 1e-3, "got {new_dihedral}");
        // Fixed side (C1) must not move.
        assert!(s.atom(c1).unwrap().position.distance(orig_c1) < 1e-5);

        // Commit as ONE undo delta, then undo restores exact original C4.
        undo.push(session.into_undo_delta(&s));
        assert!(undo.undo(&mut s, &mut qmmm));
        assert!(s.atom(c4).unwrap().position.distance(orig_c4) < 1e-5);
        assert!(!undo.can_undo());
    }
}
