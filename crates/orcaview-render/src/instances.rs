use std::collections::HashSet;

use bytemuck::{Pod, Zeroable};
use orcaview_core::{AtomId, QmmmPartition, Selection, Structure, TrackballCamera};

/// Bitflags packed into the low 5 bits of `AtomInstance::flags`.
pub const FLAG_SELECTED: u32 = 1 << 0;
pub const FLAG_QM_REGION: u32 = 1 << 2;
pub const FLAG_ACTIVE_MM: u32 = 1 << 3;
pub const FLAG_PREVIEW: u32 = 1 << 4;

/// Number of low `flags` bits reserved for the bitflags above.
const FLAG_BITS: u32 = 5;

/// Pack `flags` together with the atom's position in `Structure::atoms()`. The shader reads
/// the index back to apply the hover highlight from a uniform, so moving the pointer over
/// the molecule never rebuilds the instance buffer.
pub fn pack_flags(flags: u32, index: usize) -> u32 {
    debug_assert!(flags < (1 << FLAG_BITS));
    flags | ((index as u32) << FLAG_BITS)
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct CameraUniform {
    pub view: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub view_proj: [[f32; 4]; 4],
    pub eye_pos: [f32; 4],
    /// Index (in `Structure::atoms()`) of the hovered atom, or -1 for none.
    pub hover_index: i32,
    pub _pad: [u32; 3],
}

impl CameraUniform {
    pub fn from_camera(cam: &TrackballCamera, aspect: f32) -> Self {
        let view = cam.view_matrix();
        let proj = cam.projection_matrix(aspect);
        let vp = proj * view;
        let eye = cam.eye_position();
        Self {
            view: view.to_cols_array_2d(),
            proj: proj.to_cols_array_2d(),
            view_proj: vp.to_cols_array_2d(),
            eye_pos: [eye.x, eye.y, eye.z, 1.0],
            hover_index: -1,
            _pad: [0; 3],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct AtomInstance {
    pub position: [f32; 3],
    pub radius: f32,
    pub color: [f32; 3],
    pub flags: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct BondInstance {
    pub start: [f32; 3],
    pub radius: f32,
    pub end: [f32; 3],
    pub flags: u32,
    pub color: [f32; 3],
    pub _pad: f32,
}

/// Build GPU instance buffers from the current molecule, selection, and QM/MM partition.
pub fn build_atom_instances(
    structure: &Structure,
    selection: &Selection,
    qmmm: &QmmmPartition,
    preview_atoms: Option<&HashSet<AtomId>>,
) -> Vec<AtomInstance> {
    structure
        .atoms()
        .iter()
        .enumerate()
        .map(|(index, atom)| {
            let mut flags = 0u32;
            if selection.contains(atom.id) {
                flags |= FLAG_SELECTED;
            }
            if qmmm.qm_atoms.contains(&atom.id) {
                flags |= FLAG_QM_REGION;
            } else if qmmm.active_atoms.contains(&atom.id) {
                flags |= FLAG_ACTIVE_MM;
            }
            if preview_atoms.is_some_and(|set| set.contains(&atom.id)) {
                flags |= FLAG_PREVIEW;
            }
            AtomInstance {
                position: atom.position.to_array(),
                radius: (atom.element.covalent_radius() * 0.48).max(0.24),
                color: atom.element.cpk_color(),
                flags: pack_flags(flags, index),
            }
        })
        .collect()
}

/// Build two-tone CPK half-bond cylinder instances.
pub fn build_bond_instances(structure: &Structure) -> Vec<BondInstance> {
    let mut out = Vec::with_capacity(structure.bonds.len() * 2);
    for bond in &structure.bonds {
        let (Some(a), Some(b)) = (structure.atom(bond.a), structure.atom(bond.b)) else {
            continue;
        };
        let mid = (a.position + b.position) * 0.5;
        let radius = 0.115;
        out.push(BondInstance {
            start: a.position.to_array(),
            radius,
            end: mid.to_array(),
            flags: 0,
            color: a.element.cpk_color(),
            _pad: 0.0,
        });
        out.push(BondInstance {
            start: mid.to_array(),
            radius,
            end: b.position.to_array(),
            flags: 0,
            color: b.element.cpk_color(),
            _pad: 0.0,
        });
    }
    out
}
