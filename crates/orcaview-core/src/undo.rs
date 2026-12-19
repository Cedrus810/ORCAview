use glam::Vec3;

use crate::{AtomId, Element, QmmmPartition, Structure};

/// Delta-based undo entry (avoids cloning 50k-atom structures on every edit).
#[derive(Debug, Clone)]
pub enum EditDelta {
    MoveAtoms {
        label: String,
        moves: Vec<(AtomId, Vec3, Vec3)>, // (id, before, after)
    },
    ChangeElement {
        id: AtomId,
        before: Element,
        after: Element,
    },
    UpdateQmmm {
        label: String,
        before: QmmmPartition,
        after: QmmmPartition,
    },
    ReplaceStructure {
        label: String,
        before: Structure,
        after: Structure,
    },
}

#[derive(Debug, Default)]
pub struct UndoStack {
    undo: Vec<EditDelta>,
    redo: Vec<EditDelta>,
}

impl UndoStack {
    pub fn push(&mut self, delta: EditDelta) {
        self.undo.push(delta);
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self, structure: &mut Structure, qmmm: &mut QmmmPartition) -> bool {
        let Some(delta) = self.undo.pop() else {
            return false;
        };
        apply_delta(&delta, true, structure, qmmm);
        self.redo.push(delta);
        true
    }

    pub fn redo(&mut self, structure: &mut Structure, qmmm: &mut QmmmPartition) -> bool {
        let Some(delta) = self.redo.pop() else {
            return false;
        };
        apply_delta(&delta, false, structure, qmmm);
        self.undo.push(delta);
        true
    }
}

fn apply_delta(
    delta: &EditDelta,
    reverse: bool,
    structure: &mut Structure,
    qmmm: &mut QmmmPartition,
) {
    match delta {
        EditDelta::MoveAtoms { moves, .. } => {
            for &(id, before, after) in moves {
                let target = if reverse { before } else { after };
                structure.set_position(id, target);
            }
        }
        EditDelta::ChangeElement { id, before, after } => {
            if let Some(atom) = structure.atom_mut(*id) {
                atom.element = if reverse { *before } else { *after };
                structure.bump_version();
            }
        }
        EditDelta::UpdateQmmm { before, after, .. } => {
            *qmmm = if reverse {
                before.clone()
            } else {
                after.clone()
            };
        }
        EditDelta::ReplaceStructure { before, after, .. } => {
            *structure = if reverse {
                before.clone()
            } else {
                after.clone()
            };
        }
    }
}
