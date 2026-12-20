use std::collections::{HashMap, HashSet};

use glam::Vec3;
use orcaview_core::{
    query::{is_ion, is_ligand, is_protein, is_solvent},
    Atom, AtomId, BondOrder, Element, QmmmPartition, ResidueKey, SecondaryStructure, Selection,
    Structure,
};

use crate::instances::{
    pack_flags, AtomInstance, BondInstance, FLAG_ACTIVE_MM, FLAG_PREVIEW, FLAG_QM_REGION,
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

/// How atoms and the cartoon are coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorMode {
    /// CPK element colours (cartoon keeps its chain colours).
    #[default]
    Element,
    /// One colour per chain.
    Chain,
    /// Rainbow along each chain, one hue step per residue.
    Residue,
    /// Helix / sheet / coil in fixed colours.
    SecondaryStructure,
}

impl ColorMode {
    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Element => "元素",
            ColorMode::Chain => "链",
            ColorMode::Residue => "残基",
            ColorMode::SecondaryStructure => "二级结构",
        }
    }

    /// Stable name for project files.
    pub fn as_str(self) -> &'static str {
        match self {
            ColorMode::Element => "Element",
            ColorMode::Chain => "Chain",
            ColorMode::Residue => "Residue",
            ColorMode::SecondaryStructure => "SecondaryStructure",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            ColorMode::Element,
            ColorMode::Chain,
            ColorMode::Residue,
            ColorMode::SecondaryStructure,
        ]
        .into_iter()
        .find(|mode| mode.as_str() == name)
    }
}

#[derive(Debug, Clone)]
pub struct DisplaySettings {
    pub preset: RenderPreset,
    pub scope: QmmmViewScope,
    pub show_solvent: bool,
    pub show_cartoon: bool,
    pub color_mode: ColorMode,
    pub show_hydrogen: bool,
    pub show_ions: bool,
    /// Atoms switched off with "hide selected" / "show only selected". Display state only:
    /// hidden atoms stay in every computation set.
    pub hidden: HashSet<AtomId>,
    pub atom_scale: f32,
    pub bond_scale: f32,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            preset: RenderPreset::BallAndStick,
            scope: QmmmViewScope::AllEnvironment,
            show_solvent: true,
            show_cartoon: true,
            color_mode: ColorMode::Element,
            show_hydrogen: true,
            show_ions: true,
            hidden: HashSet::new(),
            atom_scale: 1.0,
            bond_scale: 1.0,
        }
    }
}

impl DisplaySettings {
    /// Whether the atom is shown at all, before preset and scope rules. Picking uses the same
    /// rule, so a hidden atom can neither be seen nor clicked.
    pub fn is_shown(&self, atom: &Atom) -> bool {
        !self.hidden.contains(&atom.id)
            && (self.show_hydrogen || atom.element != Element::H)
            && (self.show_ions || !is_ion(atom))
    }

    /// Colour of `atom` under the active colour mode, without the QM/MM emphasis. Chain, residue
    /// and secondary-structure modes only colour the polymer (PyMOL convention); ligands, ions
    /// and water keep their element colours in every mode.
    pub fn atom_color(&self, atom: &Atom, colors: &SceneColors) -> [f32; 3] {
        let fallback = atom.element.cpk_color();
        if !is_protein(atom) {
            return fallback;
        }
        match self.color_mode {
            ColorMode::Element => fallback,
            ColorMode::Chain => atom
                .residue
                .as_ref()
                .and_then(|res| colors.chain_color(res))
                .unwrap_or(fallback),
            ColorMode::Residue | ColorMode::SecondaryStructure => atom
                .residue
                .as_ref()
                .and_then(|res| colors.residue_color(res))
                .unwrap_or(fallback),
        }
    }
}

/// PyMOL-inspired chain colours (vibrant green for Chain A like PyMOL default, calm contrast
/// for other chains).
pub(crate) fn chain_color(chain_idx: usize) -> [f32; 3] {
    const PALETTE: &[[f32; 3]] = &[
        [0.20, 0.78, 0.28], // Chain A: PyMOL emerald green
        [0.30, 0.72, 0.86], // Chain B: cyan-blue
        [0.88, 0.52, 0.44], // Chain C: coral
        [0.88, 0.76, 0.34], // Chain D: gold
        [0.72, 0.54, 0.88], // Chain E: lavender
        [0.92, 0.62, 0.32], // Chain F: orange
    ];
    PALETTE[chain_idx % PALETTE.len()]
}

const SS_HELIX_COLOR: [f32; 3] = [0.90, 0.36, 0.44];
const SS_SHEET_COLOR: [f32; 3] = [0.98, 0.80, 0.22];
const SS_COIL_COLOR: [f32; 3] = [0.40, 0.76, 0.46];

pub(crate) fn ss_color(ss: SecondaryStructure) -> [f32; 3] {
    match ss {
        SecondaryStructure::Helix => SS_HELIX_COLOR,
        SecondaryStructure::Sheet => SS_SHEET_COLOR,
        SecondaryStructure::Coil => SS_COIL_COLOR,
    }
}

/// Blue → cyan → green → yellow → red over `t` in `[0, 1]`.
pub(crate) fn rainbow(t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0) * 4.0;
    match t as u32 {
        0 => [0.0, t, 1.0],
        1 => [0.0, 1.0, 2.0 - t],
        2 => [t - 2.0, 1.0, 0.0],
        _ => [1.0, 4.0 - t, 0.0],
    }
}

/// Per-chain and per-residue colours shared by atoms and the cartoon, so both agree in every
/// colour mode. Built once per scene rebuild.
#[derive(Debug, Default)]
pub struct SceneColors {
    /// Chain colours keyed by model and chain id, in first-appearance order.
    chains: HashMap<(u32, String), [f32; 3]>,
    /// Filled for `ColorMode::Residue` and `ColorMode::SecondaryStructure`.
    residues: HashMap<(u32, String, i32), [f32; 3]>,
}

impl SceneColors {
    pub fn build(structure: &Structure, mode: ColorMode) -> Self {
        let per_residue = matches!(mode, ColorMode::Residue | ColorMode::SecondaryStructure);
        let mut colors = SceneColors::default();
        // Residues of each chain in first-appearance order.
        let mut residues_per_chain: HashMap<(u32, String), Vec<(u32, String, i32)>> =
            HashMap::new();

        for atom in structure.atoms().iter().filter(|atom| is_protein(atom)) {
            let Some(res) = &atom.residue else {
                continue;
            };
            let chain = (res.model, res.chain_id.clone());
            if !colors.chains.contains_key(&chain) {
                let index = colors.chains.len();
                colors.chains.insert(chain.clone(), chain_color(index));
            }
            if per_residue {
                let residues = residues_per_chain.entry(chain).or_default();
                let key = (res.model, res.chain_id.clone(), res.res_seq);
                // Atoms of one residue are consecutive, so only runs need collapsing.
                if residues.last() != Some(&key) {
                    residues.push(key);
                }
            }
        }

        for (_, residues) in residues_per_chain {
            let last = residues.len().saturating_sub(1).max(1) as f32;
            for (i, (model, chain_id, res_seq)) in residues.into_iter().enumerate() {
                let color = match mode {
                    ColorMode::Residue => rainbow(i as f32 / last),
                    _ => ss_color(structure.residue_ss(&chain_id, res_seq)),
                };
                colors
                    .residues
                    .insert((model, chain_id, res_seq), color);
            }
        }
        colors
    }

    /// Colour of the chain `res` belongs to, if the structure has chains at all.
    pub fn chain_color(&self, res: &ResidueKey) -> Option<[f32; 3]> {
        self.chains.get(&(res.model, res.chain_id.clone())).copied()
    }

    /// Colour of the residue `res`, when the colour mode assigns one.
    pub fn residue_color(&self, res: &ResidueKey) -> Option<[f32; 3]> {
        self.residues
            .get(&(res.model, res.chain_id.clone(), res.res_seq))
            .copied()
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
            ..DisplaySettings::default()
        }
    } else {
        DisplaySettings::default()
    }
}

/// Determine whether an atom should be rendered as a sphere/stick in the current view.
fn atom_visible_as_stick(
    atom: &Atom,
    qmmm: &QmmmPartition,
    selection: &Selection,
    preview: Option<&HashSet<AtomId>>,
    settings: &DisplaySettings,
) -> Option<(f32, f32)> {
    // Returns Some((sphere_radius, bond_radius)) if visible as atom/stick.
    if !settings.is_shown(atom) {
        return None;
    }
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
/// The hover highlight is not part of the result: it comes from `CameraUniform::hover_index`.
pub fn build_styled_scene(
    structure: &Structure,
    selection: &Selection,
    qmmm: &QmmmPartition,
    preview_atoms: Option<&HashSet<AtomId>>,
    settings: &DisplaySettings,
) -> (Vec<AtomInstance>, Vec<BondInstance>) {
    let mut atom_instances = Vec::new();
    let mut visible_radii: HashMap<AtomId, f32> = HashMap::new();
    let mut atom_colors: HashMap<AtomId, [f32; 3]> = HashMap::new();

    let atom_scale = settings.atom_scale.clamp(0.4, 2.2);
    let bond_scale = settings.bond_scale.clamp(0.4, 2.2);
    let colors = SceneColors::build(structure, settings.color_mode);
    for (index, atom) in structure.atoms().iter().enumerate() {
        let Some((sphere_r, bond_r)) =
            atom_visible_as_stick(atom, qmmm, selection, preview_atoms, settings)
        else {
            continue;
        };
        visible_radii.insert(atom.id, bond_r * bond_scale);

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

        // Slightly desaturate non-QM MM atoms in QmmmLayered mode so QM pops immediately.
        let mut color = settings.atom_color(atom, &colors);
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
        atom_colors.insert(atom.id, color);

        atom_instances.push(AtomInstance {
            position: atom.position.to_array(),
            radius: sphere_r * atom_scale,
            color,
            flags: pack_flags(flags, index),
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

        // Bond halves take the colour of the atom they start from.
        let color_a = atom_colors
            .get(&a.id)
            .copied()
            .unwrap_or_else(|| a.element.cpk_color());
        let color_b = atom_colors
            .get(&b.id)
            .copied()
            .unwrap_or_else(|| b.element.cpk_color());
        let (color_a, color_b) = if is_boundary {
            // bright magenta marker for the QM/MM boundary bond
            ([1.0, 0.35, 0.85], [1.0, 0.35, 0.85])
        } else {
            (color_a, color_b)
        };

        let effective_r = if is_boundary { radius * 1.45 } else { radius };
        let axis = (b.position - a.position).normalize_or_zero();

        // Compute an in-plane perpendicular offset vector for multi-bonds (double/triple/aromatic).
        let perp = multi_bond_offset_dir(structure, bond.a, bond.b, axis);

        match bond.order {
            BondOrder::Double => {
                let r = effective_r * 0.62;
                let off = perp * (effective_r * 0.85);
                for sign in [-1.0_f32, 1.0_f32] {
                    let shift = off * sign;
                    push_half_bond(&mut bond_instances, a.position + shift, mid + shift, r, color_a);
                    push_half_bond(&mut bond_instances, mid + shift, b.position + shift, r, color_b);
                }
            }
            BondOrder::Triple => {
                let r = effective_r * 0.52;
                let off = perp * (effective_r * 1.15);
                for sign in [-1.0_f32, 0.0_f32, 1.0_f32] {
                    let shift = off * sign;
                    push_half_bond(&mut bond_instances, a.position + shift, mid + shift, r, color_a);
                    push_half_bond(&mut bond_instances, mid + shift, b.position + shift, r, color_b);
                }
            }
            BondOrder::Aromatic => {
                let r_main = effective_r * 0.72;
                let r_pi = effective_r * 0.42;
                let off = perp * (effective_r * 0.90);
                push_half_bond(&mut bond_instances, a.position - off * 0.4, mid - off * 0.4, r_main, color_a);
                push_half_bond(&mut bond_instances, mid - off * 0.4, b.position - off * 0.4, r_main, color_b);
                push_half_bond(&mut bond_instances, a.position + off, mid + off, r_pi, color_a);
                push_half_bond(&mut bond_instances, mid + off, b.position + off, r_pi, color_b);
            }
            BondOrder::Single | BondOrder::Coordination => {
                push_half_bond(&mut bond_instances, a.position, mid, effective_r, color_a);
                push_half_bond(&mut bond_instances, mid, b.position, effective_r, color_b);
            }
        }
    }

    (atom_instances, bond_instances)
}

fn push_half_bond(
    out: &mut Vec<BondInstance>,
    start: Vec3,
    end: Vec3,
    radius: f32,
    color: [f32; 3],
) {
    out.push(BondInstance {
        start: start.to_array(),
        radius,
        end: end.to_array(),
        flags: 0,
        color,
        _pad: 0.0,
    });
}

/// Find a unit vector perpendicular to `axis` lying in the local molecular plane
/// (using neighbors of `a` or `b`) so double/aromatic bonds sit cleanly in-plane.
fn multi_bond_offset_dir(structure: &Structure, a: AtomId, b: AtomId, axis: Vec3) -> Vec3 {
    let pa = structure.atom(a).map(|at| at.position).unwrap_or(Vec3::ZERO);
    for (nid, _) in structure.neighbors_of(a) {
        if nid == b {
            continue;
        }
        if let Some(pn) = structure.atom(nid).map(|at| at.position) {
            let v = pn - pa;
            let in_plane = v - axis * v.dot(axis);
            if in_plane.length_squared() > 1e-4 {
                return in_plane.normalize();
            }
        }
    }
    let pb = structure.atom(b).map(|at| at.position).unwrap_or(Vec3::ZERO);
    for (nid, _) in structure.neighbors_of(b) {
        if nid == a {
            continue;
        }
        if let Some(pn) = structure.atom(nid).map(|at| at.position) {
            let v = pn - pb;
            let in_plane = v - axis * v.dot(axis);
            if in_plane.length_squared() > 1e-4 {
                return in_plane.normalize();
            }
        }
    }
    let ref_v = if axis.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    axis.cross(ref_v).normalize_or_zero()
}
