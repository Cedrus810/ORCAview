use std::collections::HashSet;

use orcaview_core::{
    query::{is_ligand, is_protein, is_solvent},
    AtomId, QmmmPartition, Selection, Structure,
};

use crate::instances::{
    AtomInstance, BondInstance, FLAG_ACTIVE_MM, FLAG_HOVERED, FLAG_PREVIEW, FLAG_QM_REGION,
    FLAG_SELECTED,
};

/// Visual representation preset (pure display state; never mutates QM/MM sets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderPreset {
    BallAndStick,
    Sticks,
    ThinSticks,
    /// PyMOL-style QM/MM layered view:
    /// - QM atoms: Ball-and-Stick + cyan rim
    /// - Active MM / Ligand: Sticks / Thin Sticks
    /// - Fixed MM protein: Smooth chain-colored backbone cartoon/ribbon
    /// - Metals: Spheres
    QmmmLayered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QmmmViewScope {
    AllEnvironment,
    QmAndPocket,
    QmOnly,
}

#[derive(Debug, Clone)]
pub struct DisplaySettings {
    pub preset: RenderPreset,
    pub scope: QmmmViewScope,
    pub show_solvent: bool,
    pub show_cartoon: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            preset: RenderPreset::BallAndStick,
            scope: QmmmViewScope::AllEnvironment,
            show_solvent: true,
            show_cartoon: true,
        }
    }
}

/// Choose a sensible default display preset when opening a structure.
pub fn default_display_for(structure: &Structure) -> DisplaySettings {
    let has_protein = structure.atoms().iter().any(is_protein);
    if has_protein {
        DisplaySettings {
            preset: RenderPreset::QmmmLayered,
            scope: QmmmViewScope::AllEnvironment,
            show_solvent: false,
            show_cartoon: true,
        }
    } else {
        DisplaySettings::default()
    }
}

/// Determine whether an atom should be rendered as a sphere/stick in the current view.
fn atom_visible_as_stick(
    atom: &orcaview_core::Atom,
    qmmm: &QmmmPartition,
    selection: &Selection,
    preview: Option<&HashSet<AtomId>>,
    settings: &DisplaySettings,
) -> Option<(f32, f32)> {
    // Returns Some((sphere_radius, bond_radius)) if visible as atom/stick.
    if is_solvent(atom) && !settings.show_solvent && !qmmm.qm_atoms.contains(&atom.id) {
        return None;
    }

    let in_qm = qmmm.qm_atoms.contains(&atom.id);
    let in_active = qmmm.active_atoms.contains(&atom.id);
    let in_sel = selection.contains(atom.id);
    let in_preview = preview.is_some_and(|p| p.contains(&atom.id));

    match settings.scope {
        QmmmViewScope::QmOnly => {
            if !in_qm {
                return None;
            }
        }
        QmmmViewScope::QmAndPocket => {
            if !in_qm && !in_active && !in_sel && !in_preview && !is_ligand(atom) && !atom.element.is_metal() {
                return None;
            }
        }
        QmmmViewScope::AllEnvironment => {}
    }

    match settings.preset {
        RenderPreset::BallAndStick => {
            let r = (atom.element.covalent_radius() * 0.48).max(0.24);
            Some((r, 0.115))
        }
        RenderPreset::Sticks => {
            let r = if atom.element.is_metal() {
                (atom.element.covalent_radius() * 0.55).max(0.45)
            } else {
                0.175
            };
            Some((r, 0.17))
        }
        RenderPreset::ThinSticks => {
            let r = if atom.element.is_metal() {
                (atom.element.covalent_radius() * 0.45).max(0.35)
            } else {
                0.085
            };
            Some((r, 0.08))
        }
        RenderPreset::QmmmLayered => {
            if in_qm {
                // QM region: crisp Ball & Stick
                let r = (atom.element.covalent_radius() * 0.48).max(0.24);
                Some((r, 0.12))
            } else if atom.element.is_metal() {
                // Metals: always sleek sphere
                Some(((atom.element.covalent_radius() * 0.52).max(0.45), 0.10))
            } else if is_ligand(atom) {
                // Ligand: PyMOL thick sticks
                Some((0.17, 0.165))
            } else if in_active || in_sel || in_preview {
                // Active MM / pocket sidechains: slim sticks so they don't clutter QM
                Some((0.095, 0.09))
            } else if is_protein(atom) && settings.show_cartoon {
                // Fixed protein MM: hidden as sticks (shown as smooth backbone cartoon instead!)
                None
            } else {
                // Fallback (e.g., water when show_solvent=true, or non-protein)
                Some((0.16, 0.08))
            }
        }
    }
}

/// Build atom + two-tone bond instances respecting the active `DisplaySettings`.
pub fn build_styled_scene(
    structure: &Structure,
    selection: &Selection,
    qmmm: &QmmmPartition,
    hovered: Option<AtomId>,
    preview_atoms: Option<&HashSet<AtomId>>,
    settings: &DisplaySettings,
) -> (Vec<AtomInstance>, Vec<BondInstance>) {
    let mut atom_instances = Vec::new();
    let mut visible_radii: std::collections::HashMap<AtomId, f32> = std::collections::HashMap::new();

    for atom in structure.atoms() {
        let Some((sphere_r, bond_r)) =
            atom_visible_as_stick(atom, qmmm, selection, preview_atoms, settings)
        else {
            continue;
        };
        visible_radii.insert(atom.id, bond_r);

        let mut flags = 0u32;
        if selection.contains(atom.id) {
            flags |= FLAG_SELECTED;
        }
        if hovered == Some(atom.id) {
            flags |= FLAG_HOVERED;
        }
        if qmmm.qm_atoms.contains(&atom.id) {
            flags |= FLAG_QM_REGION;
        } else if qmmm.active_atoms.contains(&atom.id) {
            flags |= FLAG_ACTIVE_MM;
        }
        if preview_atoms.is_some_and(|set| set.contains(&atom.id)) {
            flags |= FLAG_PREVIEW;
        }

        // Slightly desaturate non-QM MM atoms in QmmmLayered mode so QM pops immediately.
        let mut color = atom.element.cpk_color();
        if settings.preset == RenderPreset::QmmmLayered
            && !qmmm.qm_atoms.contains(&atom.id)
            && !is_ligand(atom)
            && !atom.element.is_metal()
        {
            color = [
                color[0] * 0.72 + 0.16,
                color[1] * 0.72 + 0.16,
                color[2] * 0.72 + 0.18,
            ];
        }

        atom_instances.push(AtomInstance {
            position: atom.position.to_array(),
            radius: sphere_r,
            color,
            flags,
        });
    }

    let mut bond_instances = Vec::with_capacity(structure.bonds.len() * 2);
    for bond in &structure.bonds {
        let (Some(&ra), Some(&rb)) = (visible_radii.get(&bond.a), visible_radii.get(&bond.b)) else {
            continue;
        };
        let (Some(a), Some(b)) = (structure.atom(bond.a), structure.atom(bond.b)) else {
            continue;
        };
        let mid = (a.position + b.position) * 0.5;
        let radius = ra.min(rb);

        let a_in_qm = qmmm.qm_atoms.contains(&a.id);
        let b_in_qm = qmmm.qm_atoms.contains(&b.id);
        let is_boundary = a_in_qm ^ b_in_qm;

        let color_a = if is_boundary {
            [1.0, 0.35, 0.85] // bright magenta marker for QM/MM boundary bond!
        } else {
            a.element.cpk_color()
        };
        let color_b = if is_boundary {
            [1.0, 0.35, 0.85]
        } else {
            b.element.cpk_color()
        };

        bond_instances.push(BondInstance {
            start: a.position.to_array(),
            radius: if is_boundary { radius * 1.45 } else { radius },
            end: mid.to_array(),
            flags: 0,
            color: color_a,
            _pad: 0.0,
        });
        bond_instances.push(BondInstance {
            start: mid.to_array(),
            radius: if is_boundary { radius * 1.45 } else { radius },
            end: b.position.to_array(),
            flags: 0,
            color: color_b,
            _pad: 0.0,
        });
    }

    (atom_instances, bond_instances)
}
