use glam::{Quat, Vec3};

use crate::{Atom, AtomId, BondOrder, Element, Structure};

/// Built-in functional group and ring fragments for rapid molecular building (M2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentPreset {
    Methyl,
    Hydroxyl,
    Amino,
    Carboxyl,
    Nitro,
    Phenyl,
    Cyclohexane,
    Water,
}

impl FragmentPreset {
    pub const ALL: &'static [Self] = &[
        Self::Methyl,
        Self::Hydroxyl,
        Self::Amino,
        Self::Carboxyl,
        Self::Nitro,
        Self::Phenyl,
        Self::Cyclohexane,
        Self::Water,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Methyl => "甲基 (-CH₃)",
            Self::Hydroxyl => "羟基 (-OH)",
            Self::Amino => "氨基 (-NH₂)",
            Self::Carboxyl => "羧基 (-COOH)",
            Self::Nitro => "硝基 (-NO₂)",
            Self::Phenyl => "苯环 (Phenyl)",
            Self::Cyclohexane => "环己烷 (C₆H₁₁)",
            Self::Water => "水分子 (H₂O)",
        }
    }
}

struct FragmentTemplate {
    /// Local coordinates where atom 0 is the attachment atom at (0,0,0),
    /// and the incoming bond arrives from `-X` (so the fragment grows along `+X`).
    atoms: Vec<(Element, Vec3)>,
    bonds: Vec<(usize, usize, BondOrder)>,
}

fn fragment_template(preset: FragmentPreset) -> FragmentTemplate {
    match preset {
        FragmentPreset::Methyl => {
            // Tetrahedral CH3 growing along +X
            let dx = 1.09 * (1.0_f32 / 3.0);
            let r = 1.09 * (8.0_f32 / 9.0).sqrt();
            let a0 = 0.0_f32;
            let a1 = 120.0_f32.to_radians();
            let a2 = 240.0_f32.to_radians();
            FragmentTemplate {
                atoms: vec![
                    (Element::C, Vec3::ZERO),
                    (Element::H, Vec3::new(dx, r * a0.cos(), r * a0.sin())),
                    (Element::H, Vec3::new(dx, r * a1.cos(), r * a1.sin())),
                    (Element::H, Vec3::new(dx, r * a2.cos(), r * a2.sin())),
                ],
                bonds: vec![
                    (0, 1, BondOrder::Single),
                    (0, 2, BondOrder::Single),
                    (0, 3, BondOrder::Single),
                ],
            }
        }
        FragmentPreset::Hydroxyl => FragmentTemplate {
            atoms: vec![
                (Element::O, Vec3::ZERO),
                (Element::H, Vec3::new(0.32, 0.91, 0.0)),
            ],
            bonds: vec![(0, 1, BondOrder::Single)],
        },
        FragmentPreset::Amino => FragmentTemplate {
            atoms: vec![
                (Element::N, Vec3::ZERO),
                (Element::H, Vec3::new(0.35, 0.82, 0.47)),
                (Element::H, Vec3::new(0.35, 0.82, -0.47)),
            ],
            bonds: vec![(0, 1, BondOrder::Single), (0, 2, BondOrder::Single)],
        },
        FragmentPreset::Carboxyl => FragmentTemplate {
            atoms: vec![
                (Element::C, Vec3::ZERO),
                (Element::O, Vec3::new(0.62, 1.06, 0.0)),
                (Element::O, Vec3::new(0.68, -1.16, 0.0)),
                (Element::H, Vec3::new(1.62, -0.96, 0.0)),
            ],
            bonds: vec![
                (0, 1, BondOrder::Double),
                (0, 2, BondOrder::Single),
                (2, 3, BondOrder::Single),
            ],
        },
        FragmentPreset::Nitro => FragmentTemplate {
            atoms: vec![
                (Element::N, Vec3::ZERO),
                (Element::O, Vec3::new(0.61, 1.06, 0.0)),
                (Element::O, Vec3::new(0.61, -1.06, 0.0)),
            ],
            bonds: vec![(0, 1, BondOrder::Double), (0, 2, BondOrder::Single)],
        },
        FragmentPreset::Phenyl => {
            // Regular planar hexagon with C0 at origin, ring center at (+1.395, 0, 0).
            let r = 1.395_f32;
            let rh = 1.085_f32;
            let center = Vec3::new(r, 0.0, 0.0);
            let mut atoms = Vec::with_capacity(11);
            for k in 0..6 {
                let ang = std::f32::consts::PI + (k as f32) * std::f32::consts::FRAC_PI_3;
                let dir = Vec3::new(ang.cos(), ang.sin(), 0.0);
                atoms.push((Element::C, center + dir * r));
            }
            // Attach H to C1..C5 (C0 is the attachment carbon)
            for k in 1..6 {
                let ang = std::f32::consts::PI + (k as f32) * std::f32::consts::FRAC_PI_3;
                let dir = Vec3::new(ang.cos(), ang.sin(), 0.0);
                atoms.push((Element::H, center + dir * (r + rh)));
            }
            let mut bonds = vec![
                (0, 1, BondOrder::Aromatic),
                (1, 2, BondOrder::Aromatic),
                (2, 3, BondOrder::Aromatic),
                (3, 4, BondOrder::Aromatic),
                (4, 5, BondOrder::Aromatic),
                (5, 0, BondOrder::Aromatic),
            ];
            for k in 1..6 {
                bonds.push((k, 5 + k, BondOrder::Single));
            }
            FragmentTemplate { atoms, bonds }
        }
        FragmentPreset::Cyclohexane => {
            // Chair conformation with C0 at origin, growing along +X
            let r = 1.45_f32;
            let puck = 0.25_f32;
            let center = Vec3::new(r, 0.0, 0.0);
            let mut atoms = Vec::with_capacity(6);
            for k in 0..6 {
                let ang = std::f32::consts::PI + (k as f32) * std::f32::consts::FRAC_PI_3;
                let z = if k % 2 == 0 { -puck } else { puck };
                let p = center + Vec3::new(ang.cos() * r, ang.sin() * r, z);
                atoms.push((Element::C, p - Vec3::new(0.0, 0.0, -puck)));
            }
            let bonds = vec![
                (0, 1, BondOrder::Single),
                (1, 2, BondOrder::Single),
                (2, 3, BondOrder::Single),
                (3, 4, BondOrder::Single),
                (4, 5, BondOrder::Single),
                (5, 0, BondOrder::Single),
            ];
            FragmentTemplate { atoms, bonds }
        }
        FragmentPreset::Water => FragmentTemplate {
            atoms: vec![
                (Element::O, Vec3::ZERO),
                (Element::H, Vec3::new(0.96, 0.0, 0.0)),
                (Element::H, Vec3::new(-0.24, 0.93, 0.0)),
            ],
            bonds: vec![(0, 1, BondOrder::Single), (0, 2, BondOrder::Single)],
        },
    }
}

fn make_plain_atom(el: Element, position: Vec3) -> Atom {
    Atom {
        id: AtomId(0),
        element: el,
        position,
        name: el.symbol().to_string(),
        residue: None,
        alt_loc: None,
        occupancy: 1.0,
        temp_factor: 0.0,
        is_hetatm: false,
    }
}

/// Attach a fragment to the structure:
/// - `target = None`: place freely at origin (or offset from centroid if non-empty).
/// - `target = Some(h_id)` where `h_id` is H with 1 parent: replace H along parent->H direction.
/// - `target = Some(heavy_id)`: extend along the most open coordination direction.
pub fn attach_fragment(
    structure: &mut Structure,
    target: Option<AtomId>,
    preset: FragmentPreset,
) -> Vec<AtomId> {
    let tmpl = fragment_template(preset);
    if tmpl.atoms.is_empty() {
        return Vec::new();
    }
    let root_el = tmpl.atoms[0].0;

    let (parent_to_bond, anchor_pos, grow_dir) = match target.and_then(|id| {
        structure.atom(id).map(|a| (id, a.element, a.position))
    }) {
        None => {
            let pos = if structure.atom_count() == 0 {
                Vec3::ZERO
            } else {
                structure.centroid() + Vec3::new(3.5, 0.0, 0.0)
            };
            (None, pos, Vec3::X)
        }
        Some((id, el, pos)) if el == Element::H => {
            let neighbors = structure.neighbors_of(id);
            if let Some(&(parent_id, _)) = neighbors.first() {
                if let Some(parent) = structure.atom(parent_id) {
                    let dir = (pos - parent.position).normalize_or_zero();
                    let dir = if dir.length_squared() < 1e-4 {
                        Vec3::X
                    } else {
                        dir
                    };
                    let bond_len = (parent.element.covalent_radius() + root_el.covalent_radius())
                        .clamp(1.0, 2.2);
                    let anchor = parent.position + dir * bond_len;
                    structure.remove_atoms(&[id]);
                    (Some(parent_id), anchor, dir)
                } else {
                    (None, pos, Vec3::X)
                }
            } else {
                (None, pos, Vec3::X)
            }
        }
        Some((id, el, pos)) => {
            let dir = open_coordination_direction(structure, id);
            let bond_len = (el.covalent_radius() + root_el.covalent_radius()).clamp(1.0, 2.2);
            (Some(id), pos + dir * bond_len, dir)
        }
    };

    let rot = Quat::from_rotation_arc(Vec3::X, grow_dir.normalize_or_zero());
    let mut created_ids = Vec::with_capacity(tmpl.atoms.len());
    for &(el, local_pos) in &tmpl.atoms {
        let world_pos = anchor_pos + rot * local_pos;
        created_ids.push(structure.add_atom(make_plain_atom(el, world_pos)));
    }
    for &(i, j, order) in &tmpl.bonds {
        structure.set_or_add_bond(created_ids[i], created_ids[j], order);
    }
    if let Some(parent_id) = parent_to_bond {
        structure.set_or_add_bond(parent_id, created_ids[0], BondOrder::Single);
    }

    // For free-standing Phenyl / Cyclohexane, also fill the open valence on C0 with H
    // when placed on an empty canvas without a parent bond.
    if parent_to_bond.is_none() && matches!(preset, FragmentPreset::Phenyl | FragmentPreset::Cyclohexane) {
        add_missing_hydrogens(structure, Some(&created_ids));
    }

    created_ids
}

/// Add a single atom of `element` either freely or bonded to `target`.
pub fn add_single_atom(
    structure: &mut Structure,
    target: Option<AtomId>,
    element: Element,
) -> AtomId {
    match target.and_then(|id| structure.atom(id).map(|a| (id, a.element, a.position))) {
        Some((parent_id, parent_el, parent_pos)) => {
            let dir = open_coordination_direction(structure, parent_id);
            let bond_len = (parent_el.covalent_radius() + element.covalent_radius()).clamp(0.95, 2.4);
            let new_id = structure.add_atom(make_plain_atom(element, parent_pos + dir * bond_len));
            structure.set_or_add_bond(parent_id, new_id, BondOrder::Single);
            new_id
        }
        None => {
            let pos = if structure.atom_count() == 0 {
                Vec3::ZERO
            } else {
                structure.centroid() + Vec3::new(2.5, 0.0, 0.0)
            };
            structure.add_atom(make_plain_atom(element, pos))
        }
    }
}

fn standard_valence(el: Element) -> Option<f32> {
    match el.0 {
        5 => Some(3.0),  // B
        6 => Some(4.0),  // C
        7 => Some(3.0),  // N
        8 => Some(2.0),  // O
        9 => Some(1.0),  // F
        14 => Some(4.0), // Si
        15 => Some(3.0), // P
        16 => Some(2.0), // S
        17 => Some(1.0), // Cl
        35 => Some(1.0), // Br
        53 => Some(1.0), // I
        _ => None,
    }
}

fn bond_order_valence(order: BondOrder) -> f32 {
    match order {
        BondOrder::Single => 1.0,
        BondOrder::Double => 2.0,
        BondOrder::Triple => 3.0,
        BondOrder::Aromatic => 1.5,
        BondOrder::Coordination => 0.0,
    }
}

/// Automatically add missing hydrogens to all organic/main-group atoms (or to `subset` if given).
/// Returns the number of hydrogens added.
pub fn add_missing_hydrogens(structure: &mut Structure, subset: Option<&[AtomId]>) -> usize {
    let target_ids: Vec<AtomId> = match subset {
        Some(ids) => ids.to_vec(),
        None => structure.atoms().iter().map(|a| a.id).collect(),
    };

    let mut added = 0usize;
    for id in target_ids {
        let Some((el, pos)) = structure.atom(id).map(|a| (a.element, a.position)) else {
            continue;
        };
        let Some(target_val) = standard_valence(el) else {
            continue;
        };
        let neighbors = structure.neighbors_of(id);
        let used_val: f32 = neighbors.iter().map(|&(_, o)| bond_order_valence(o)).sum();
        let needed = (target_val - used_val).floor().max(0.0) as usize;
        if needed == 0 {
            continue;
        }

        let bond_len = (el.covalent_radius() + Element::H.covalent_radius()).clamp(0.95, 1.55);
        for _ in 0..needed {
            let dir = open_coordination_direction(structure, id);
            let h_id = structure.add_atom(make_plain_atom(Element::H, pos + dir * bond_len));
            structure.set_or_add_bond(id, h_id, BondOrder::Single);
            added += 1;
        }
    }
    added
}

/// Compute a clean 3D direction pointing away from all existing bonded neighbors of `id`.
fn open_coordination_direction(structure: &Structure, id: AtomId) -> Vec3 {
    let Some(center) = structure.atom(id).map(|a| a.position) else {
        return Vec3::X;
    };
    let dirs: Vec<Vec3> = structure
        .neighbors_of(id)
        .into_iter()
        .filter_map(|(nid, _)| structure.atom(nid).map(|a| (a.position - center).normalize_or_zero()))
        .filter(|v| v.length_squared() > 1e-4)
        .collect();

    match dirs.as_slice() {
        [] => Vec3::X,
        [d0] => {
            // Place at ~109.5 deg from d0
            let perp = any_perpendicular(*d0);
            (-*d0 * 0.333 + perp * 0.943).normalize_or_zero()
        }
        [d0, d1] => {
            let bisector = (*d0 + *d1).normalize_or_zero();
            let normal = d0.cross(*d1).normalize_or_zero();
            if bisector.length_squared() < 1e-4 {
                any_perpendicular(*d0)
            } else if normal.length_squared() < 1e-4 {
                (-bisector).normalize_or_zero()
            } else {
                // Tetrahedral out-of-plane direction
                (-bisector * 0.577 + normal * 0.816).normalize_or_zero()
            }
        }
        many => {
            let sum: Vec3 = many.iter().copied().sum();
            let opp = (-sum).normalize_or_zero();
            if opp.length_squared() > 1e-4 {
                opp
            } else {
                any_perpendicular(many[0])
            }
        }
    }
}

fn any_perpendicular(v: Vec3) -> Vec3 {
    let ref_v = if v.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    v.cross(ref_v).normalize_or_zero()
}

/// Translate the given atoms (or all atoms if `ids` is empty) by `delta` in Angstroms.
pub fn translate_atoms(structure: &mut Structure, ids: &[AtomId], delta: Vec3) -> Vec<(AtomId, Vec3, Vec3)> {
    let targets: Vec<AtomId> = if ids.is_empty() {
        structure.atoms().iter().map(|a| a.id).collect()
    } else {
        ids.to_vec()
    };
    let mut moves = Vec::with_capacity(targets.len());
    for id in targets {
        if let Some(old_pos) = structure.atom(id).map(|a| a.position) {
            let new_pos = old_pos + delta;
            structure.set_position(id, new_pos);
            moves.push((id, old_pos, new_pos));
        }
    }
    moves
}

/// Rotate the given atoms (or all atoms if `ids` is empty) around their centroid by `angle_deg`
/// around `axis` (normalized).
pub fn rotate_atoms_around_centroid(
    structure: &mut Structure,
    ids: &[AtomId],
    axis: Vec3,
    angle_deg: f32,
) -> Vec<(AtomId, Vec3, Vec3)> {
    let targets: Vec<AtomId> = if ids.is_empty() {
        structure.atoms().iter().map(|a| a.id).collect()
    } else {
        ids.to_vec()
    };
    if targets.is_empty() || axis.length_squared() < 1e-8 {
        return Vec::new();
    }
    let mut sum = Vec3::ZERO;
    let mut count = 0.0_f32;
    for &id in &targets {
        if let Some(a) = structure.atom(id) {
            sum += a.position;
            count += 1.0;
        }
    }
    if count < 1.0 {
        return Vec::new();
    }
    let center = sum / count;
    let q = Quat::from_axis_angle(axis.normalize(), angle_deg.to_radians());

    let mut moves = Vec::with_capacity(targets.len());
    for id in targets {
        if let Some(old_pos) = structure.atom(id).map(|a| a.position) {
            let new_pos = center + q * (old_pos - center);
            structure.set_position(id, new_pos);
            moves.push((id, old_pos, new_pos));
        }
    }
    moves
}

/// Mirror (invert chirality of) the given atoms across a plane passing through their centroid
/// with normal `plane_normal` (e.g. `Vec3::X`, `Vec3::Y`, or `Vec3::Z`).
pub fn mirror_atoms(
    structure: &mut Structure,
    ids: &[AtomId],
    plane_normal: Vec3,
) -> Vec<(AtomId, Vec3, Vec3)> {
    let targets: Vec<AtomId> = if ids.is_empty() {
        structure.atoms().iter().map(|a| a.id).collect()
    } else {
        ids.to_vec()
    };
    if targets.is_empty() || plane_normal.length_squared() < 1e-8 {
        return Vec::new();
    }
    let n = plane_normal.normalize();
    let mut sum = Vec3::ZERO;
    let mut count = 0.0_f32;
    for &id in &targets {
        if let Some(a) = structure.atom(id) {
            sum += a.position;
            count += 1.0;
        }
    }
    if count < 1.0 {
        return Vec::new();
    }
    let center = sum / count;

    let mut moves = Vec::with_capacity(targets.len());
    for id in targets {
        if let Some(old_pos) = structure.atom(id).map(|a| a.position) {
            let rel = old_pos - center;
            let reflected = rel - 2.0 * rel.dot(n) * n;
            let new_pos = center + reflected;
            structure.set_position(id, new_pos);
            moves.push((id, old_pos, new_pos));
        }
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_add_benzene_and_replace_h_with_methyl() {
        let mut s = Structure::new("toluene_build");
        let ring = attach_fragment(&mut s, None, FragmentPreset::Phenyl);
        // Phenyl on empty canvas auto-fills C0-H => 6 C + 6 H = 12 atoms
        assert_eq!(s.atom_count(), 12);
        let h_atom = s
            .atoms()
            .iter()
            .find(|a| a.element == Element::H)
            .unwrap()
            .id;
        let _ = ring;
        attach_fragment(&mut s, Some(h_atom), FragmentPreset::Methyl);
        // Replaced 1 H with CH3 (4 atoms) => 15 atoms (toluene C7H8)
        assert_eq!(s.atom_count(), 15);
    }

    #[test]
    fn test_auto_hydrogenate_methane() {
        let mut s = Structure::new("ch4");
        add_single_atom(&mut s, None, Element::C);
        let added = add_missing_hydrogens(&mut s, None);
        assert_eq!(added, 4);
        assert_eq!(s.atom_count(), 5);
    }
}
