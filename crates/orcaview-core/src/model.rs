use std::collections::HashMap;

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::Element;

/// Stable internal atom identifier. Never reused after deletion, independent of
/// PDB serial numbers and 0-based ORCA export indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AtomId(pub u64);

/// Monotonically increasing structure version used to discard stale background results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StructureVersion(pub u64);

/// Protein secondary structure classification per residue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SecondaryStructure {
    #[default]
    Coil,
    Helix,
    Sheet,
}

/// Biomolecular hierarchy identity preserved from PDB/mmCIF.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ResidueKey {
    pub model: u32,
    pub chain_id: String,
    pub res_seq: i32,
    pub ins_code: Option<char>,
    pub res_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Atom {
    pub id: AtomId,
    pub element: Element,
    pub position: Vec3,
    pub name: String,
    pub residue: Option<ResidueKey>,
    pub alt_loc: Option<char>,
    pub occupancy: f32,
    pub temp_factor: f32,
    pub is_hetatm: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BondOrder {
    Single,
    Double,
    Triple,
    Aromatic,
    Coordination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BondSource {
    Inferred,
    UserConfirmed,
    ForceFieldTopology,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bond {
    pub a: AtomId,
    pub b: AtomId,
    pub order: BondOrder,
    pub source: BondSource,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Structure {
    pub title: String,
    pub version: StructureVersion,
    pub charge: i32,
    pub multiplicity: u32,
    next_atom_id: u64,
    /// Ordered storage: export order defines 0-based ORCA indices.
    atoms: Vec<Atom>,
    index_by_id: HashMap<AtomId, usize>,
    pub bonds: Vec<Bond>,
    /// Secondary structure map keyed by `(chain_id, res_seq)`.
    pub secondary_structure: HashMap<(String, i32), SecondaryStructure>,
}

impl Structure {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            version: StructureVersion(1),
            charge: 0,
            multiplicity: 1,
            next_atom_id: 1,
            atoms: Vec::new(),
            index_by_id: HashMap::new(),
            bonds: Vec::new(),
            secondary_structure: HashMap::new(),
        }
    }

    pub fn residue_ss(&self, chain_id: &str, res_seq: i32) -> SecondaryStructure {
        self.secondary_structure
            .get(&(chain_id.to_string(), res_seq))
            .copied()
            .unwrap_or(SecondaryStructure::Coil)
    }

    pub fn bump_version(&mut self) {
        self.version.0 += 1;
    }

    pub fn atoms(&self) -> &[Atom] {
        &self.atoms
    }

    pub fn atom_count(&self) -> usize {
        self.atoms.len()
    }

    pub fn add_atom(&mut self, mut atom: Atom) -> AtomId {
        let id = AtomId(self.next_atom_id);
        self.next_atom_id += 1;
        atom.id = id;
        let idx = self.atoms.len();
        self.atoms.push(atom);
        self.index_by_id.insert(id, idx);
        self.bump_version();
        id
    }

    pub fn atom(&self, id: AtomId) -> Option<&Atom> {
        self.index_by_id.get(&id).and_then(|&i| self.atoms.get(i))
    }

    pub fn atom_mut(&mut self, id: AtomId) -> Option<&mut Atom> {
        let idx = *self.index_by_id.get(&id)?;
        self.atoms.get_mut(idx)
    }

    /// 0-based ORCA coordinate index for a given stable `AtomId`.
    pub fn orca_index(&self, id: AtomId) -> Option<usize> {
        self.index_by_id.get(&id).copied()
    }

    /// Build a stable-ID <-> 0-based ORCA index mapping table.
    pub fn orca_index_map(&self) -> Vec<(usize, AtomId)> {
        self.atoms
            .iter()
            .enumerate()
            .map(|(idx, atom)| (idx, atom.id))
            .collect()
    }

    pub fn set_position(&mut self, id: AtomId, pos: Vec3) -> bool {
        if let Some(atom) = self.atom_mut(id) {
            atom.position = pos;
            self.bump_version();
            true
        } else {
            false
        }
    }

    /// Delete one or more atoms by stable ID, cleaning up incident bonds and rebuilding the index map.
    pub fn remove_atoms(&mut self, ids: &[AtomId]) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let remove_set: std::collections::HashSet<AtomId> = ids.iter().copied().collect();
        let before = self.atoms.len();
        self.atoms.retain(|a| !remove_set.contains(&a.id));
        let removed = before - self.atoms.len();
        if removed > 0 {
            self.bonds
                .retain(|b| !remove_set.contains(&b.a) && !remove_set.contains(&b.b));
            self.index_by_id.clear();
            for (idx, atom) in self.atoms.iter().enumerate() {
                self.index_by_id.insert(atom.id, idx);
            }
            self.bump_version();
        }
        removed
    }

    /// Add a user-confirmed bond or update the order of an existing bond between `a` and `b`.
    pub fn set_or_add_bond(&mut self, a: AtomId, b: AtomId, order: BondOrder) -> bool {
        if a == b || self.atom(a).is_none() || self.atom(b).is_none() {
            return false;
        }
        for bond in &mut self.bonds {
            if (bond.a == a && bond.b == b) || (bond.a == b && bond.b == a) {
                bond.order = order;
                bond.source = BondSource::UserConfirmed;
                self.bump_version();
                return true;
            }
        }
        self.bonds.push(Bond {
            a,
            b,
            order,
            source: BondSource::UserConfirmed,
        });
        self.bump_version();
        true
    }

    /// Remove any bond connecting `a` and `b`.
    pub fn remove_bond(&mut self, a: AtomId, b: AtomId) -> bool {
        let before = self.bonds.len();
        self.bonds
            .retain(|bond| !((bond.a == a && bond.b == b) || (bond.a == b && bond.b == a)));
        if self.bonds.len() != before {
            self.bump_version();
            true
        } else {
            false
        }
    }

    /// Return all bonded neighbor `(AtomId, BondOrder)` pairs for `id`.
    pub fn neighbors_of(&self, id: AtomId) -> Vec<(AtomId, BondOrder)> {
        self.bonds
            .iter()
            .filter_map(|b| {
                if b.a == id {
                    Some((b.b, b.order))
                } else if b.b == id {
                    Some((b.a, b.order))
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn centroid(&self) -> Vec3 {
        if self.atoms.is_empty() {
            return Vec3::ZERO;
        }
        let sum: Vec3 = self.atoms.iter().map(|a| a.position).sum();
        sum / (self.atoms.len() as f32)
    }

    /// O(N) spatial-grid distance-based covalent bond perception (fast even for 50k-atom proteins).
    /// Skips metal coordination lines so metals are never auto-bonded as covalent link atoms.
    pub fn infer_covalent_bonds(&mut self) {
        self.bonds.retain(|b| b.source != BondSource::Inferred);

        const CELL_SIZE: f32 = 2.5;
        let inv_cell = 1.0 / CELL_SIZE;
        let mut grid: HashMap<(i32, i32, i32), Vec<usize>> = HashMap::new();
        for (i, atom) in self.atoms.iter().enumerate() {
            if atom.element.is_metal() {
                continue;
            }
            let cx = (atom.position.x * inv_cell).floor() as i32;
            let cy = (atom.position.y * inv_cell).floor() as i32;
            let cz = (atom.position.z * inv_cell).floor() as i32;
            grid.entry((cx, cy, cz)).or_default().push(i);
        }

        let existing: std::collections::HashSet<(AtomId, AtomId)> = self
            .bonds
            .iter()
            .map(|b| if b.a < b.b { (b.a, b.b) } else { (b.b, b.a) })
            .collect();

        for (i, a) in self.atoms.iter().enumerate() {
            if a.element.is_metal() {
                continue;
            }
            let cx = (a.position.x * inv_cell).floor() as i32;
            let cy = (a.position.y * inv_cell).floor() as i32;
            let cz = (a.position.z * inv_cell).floor() as i32;

            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        let Some(bucket) = grid.get(&(cx + dx, cy + dy, cz + dz)) else {
                            continue;
                        };
                        for &j in bucket {
                            if j <= i {
                                continue;
                            }
                            let b = &self.atoms[j];
                            // Avoid bonding distinct altLoc conformations (e.g. A vs B).
                            if let (Some(la), Some(lb)) = (a.alt_loc, b.alt_loc) {
                                if la != lb {
                                    continue;
                                }
                            }
                            let max_d =
                                a.element.covalent_radius() + b.element.covalent_radius() + 0.40;
                            let dist_sq = a.position.distance_squared(b.position);
                            if dist_sq > 0.16 && dist_sq <= max_d * max_d {
                                let pair = if a.id < b.id {
                                    (a.id, b.id)
                                } else {
                                    (b.id, a.id)
                                };
                                if !existing.contains(&pair) {
                                    self.bonds.push(Bond {
                                        a: a.id,
                                        b: b.id,
                                        order: BondOrder::Single,
                                        source: BondSource::Inferred,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        self.bump_version();
    }
}
