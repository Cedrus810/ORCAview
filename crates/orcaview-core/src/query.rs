use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Atom, AtomId, ResidueKey, Structure};

/// Composable molecular selection AST (inspired by Patinae / PyMOL selection algebra).
/// Serializable so QM/MM recipes can persist both the filter criteria and final atom set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SelectionQuery {
    All,
    Chain(String),
    ResSeq(i32),
    ResName(String),
    AtomName(String),
    ElementSymbol(String),
    Ligand,
    Solvent,
    Metal,
    Protein,
    Sidechain,
    /// Heavy-atom (or all-atom) proximity search within `radius` Å of `center`.
    Around {
        radius: f32,
        center: Box<SelectionQuery>,
    },
    /// Proximity search around an explicit set of center atoms (e.g. current selection).
    WithinAtoms {
        radius: f32,
        center: Vec<AtomId>,
    },
    /// Expand any matched atom to its full residue (matching model + chain + resSeq + iCode).
    ByResidue(Box<SelectionQuery>),
    And(Box<SelectionQuery>, Box<SelectionQuery>),
    Or(Box<SelectionQuery>, Box<SelectionQuery>),
    Not(Box<SelectionQuery>),
}

const SOLVENT_RESNAMES: &[&str] = &["HOH", "WAT", "TIP3", "SOL", "DOD"];
const BACKBONE_ATOMS: &[&str] = &["N", "CA", "C", "O", "OXT", "H", "HN", "HA", "HA2", "HA3"];

pub fn is_solvent(atom: &Atom) -> bool {
    atom.residue
        .as_ref()
        .is_some_and(|r| SOLVENT_RESNAMES.contains(&r.res_name.to_ascii_uppercase().as_str()))
}

pub fn is_ligand(atom: &Atom) -> bool {
    atom.is_hetatm && !is_solvent(atom) && !atom.element.is_metal()
}

pub fn is_protein(atom: &Atom) -> bool {
    !atom.is_hetatm && atom.residue.is_some()
}

pub fn is_sidechain(atom: &Atom) -> bool {
    is_protein(atom) && !BACKBONE_ATOMS.contains(&atom.name.to_ascii_uppercase().as_str())
}

impl SelectionQuery {
    pub fn evaluate(&self, structure: &Structure) -> BTreeSet<AtomId> {
        match self {
            Self::All => structure.atoms().iter().map(|a| a.id).collect(),
            Self::Chain(c) => filter_atoms(structure, |a| {
                a.residue
                    .as_ref()
                    .is_some_and(|r| r.chain_id.eq_ignore_ascii_case(c))
            }),
            Self::ResSeq(n) => filter_atoms(structure, |a| {
                a.residue.as_ref().is_some_and(|r| r.res_seq == *n)
            }),
            Self::ResName(name) => filter_atoms(structure, |a| {
                a.residue
                    .as_ref()
                    .is_some_and(|r| r.res_name.eq_ignore_ascii_case(name))
            }),
            Self::AtomName(name) => filter_atoms(structure, |a| a.name.eq_ignore_ascii_case(name)),
            Self::ElementSymbol(sym) => {
                filter_atoms(structure, |a| a.element.symbol().eq_ignore_ascii_case(sym))
            }
            Self::Ligand => filter_atoms(structure, is_ligand),
            Self::Solvent => filter_atoms(structure, is_solvent),
            Self::Metal => filter_atoms(structure, |a| a.element.is_metal()),
            Self::Protein => filter_atoms(structure, is_protein),
            Self::Sidechain => filter_atoms(structure, is_sidechain),
            Self::Around { radius, center } => {
                let centers: Vec<AtomId> = center.evaluate(structure).into_iter().collect();
                within_radius(structure, &centers, *radius)
            }
            Self::WithinAtoms { radius, center } => within_radius(structure, center, *radius),
            Self::ByResidue(inner) => {
                let seed = inner.evaluate(structure);
                let mut res_keys: HashSet<&ResidueKey> = HashSet::new();
                for &id in &seed {
                    if let Some(res) = structure.atom(id).and_then(|a| a.residue.as_ref()) {
                        res_keys.insert(res);
                    }
                }
                let mut out = seed;
                for atom in structure.atoms() {
                    if let Some(res) = atom.residue.as_ref() {
                        if res_keys.contains(res) {
                            out.insert(atom.id);
                        }
                    }
                }
                out
            }
            Self::And(a, b) => {
                let sa = a.evaluate(structure);
                let sb = b.evaluate(structure);
                sa.intersection(&sb).copied().collect()
            }
            Self::Or(a, b) => {
                let sa = a.evaluate(structure);
                let sb = b.evaluate(structure);
                sa.union(&sb).copied().collect()
            }
            Self::Not(inner) => {
                let excluded = inner.evaluate(structure);
                structure
                    .atoms()
                    .iter()
                    .map(|a| a.id)
                    .filter(|id| !excluded.contains(id))
                    .collect()
            }
        }
    }
}

fn filter_atoms<F: Fn(&Atom) -> bool>(structure: &Structure, pred: F) -> BTreeSet<AtomId> {
    structure
        .atoms()
        .iter()
        .filter(|a| pred(a))
        .map(|a| a.id)
        .collect()
}

fn within_radius(structure: &Structure, center: &[AtomId], radius: f32) -> BTreeSet<AtomId> {
    let r2 = radius.max(0.0) * radius.max(0.0);
    let center_positions: Vec<glam::Vec3> = center
        .iter()
        .filter_map(|&id| structure.atom(id).map(|a| a.position))
        .collect();
    if center_positions.is_empty() {
        return BTreeSet::new();
    }
    structure
        .atoms()
        .iter()
        .filter(|atom| {
            center_positions
                .iter()
                .any(|&cp| atom.position.distance_squared(cp) <= r2)
        })
        .map(|a| a.id)
        .collect()
}

/// Parse a lightweight PyMOL/Patinae-style selection expression, e.g.:
/// - `ligand`
/// - `chain A and resi 57`
/// - `byres around 5.0 ligand and not solvent`
pub fn parse_selection_query(input: &str) -> Result<SelectionQuery, String> {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    if tokens.is_empty() {
        return Err("空选区表达式".into());
    }
    let (expr, next) = parse_or(&tokens, 0)?;
    if next != tokens.len() {
        return Err(format!("无法识别多余标记: '{}'", tokens[next]));
    }
    Ok(expr)
}

fn parse_or(tokens: &[&str], mut i: usize) -> Result<(SelectionQuery, usize), String> {
    let (mut left, next) = parse_and(tokens, i)?;
    i = next;
    while i < tokens.len() && tokens[i].eq_ignore_ascii_case("or") {
        let (right, next) = parse_and(tokens, i + 1)?;
        left = SelectionQuery::Or(Box::new(left), Box::new(right));
        i = next;
    }
    Ok((left, i))
}

fn parse_and(tokens: &[&str], mut i: usize) -> Result<(SelectionQuery, usize), String> {
    let (mut left, next) = parse_unary(tokens, i)?;
    i = next;
    while i < tokens.len() && tokens[i].eq_ignore_ascii_case("and") {
        let (right, next) = parse_unary(tokens, i + 1)?;
        left = SelectionQuery::And(Box::new(left), Box::new(right));
        i = next;
    }
    Ok((left, i))
}

fn parse_unary(tokens: &[&str], i: usize) -> Result<(SelectionQuery, usize), String> {
    if i >= tokens.len() {
        return Err("选区表达式不完整".into());
    }
    let tok = tokens[i].to_ascii_lowercase();
    match tok.as_str() {
        "not" => {
            let (inner, next) = parse_unary(tokens, i + 1)?;
            Ok((SelectionQuery::Not(Box::new(inner)), next))
        }
        "byres" => {
            let (inner, next) = parse_unary(tokens, i + 1)?;
            Ok((SelectionQuery::ByResidue(Box::new(inner)), next))
        }
        "around" => {
            let r_str = tokens.get(i + 1).ok_or("around 需要距离参数 (Å)")?;
            let radius: f32 = r_str.parse().map_err(|_| format!("无效半径: '{r_str}'"))?;
            let (center, next) = parse_unary(tokens, i + 2)?;
            Ok((
                SelectionQuery::Around {
                    radius,
                    center: Box::new(center),
                },
                next,
            ))
        }
        "all" => Ok((SelectionQuery::All, i + 1)),
        "ligand" => Ok((SelectionQuery::Ligand, i + 1)),
        "solvent" | "water" => Ok((SelectionQuery::Solvent, i + 1)),
        "metal" => Ok((SelectionQuery::Metal, i + 1)),
        "protein" | "polymer" => Ok((SelectionQuery::Protein, i + 1)),
        "sidechain" => Ok((SelectionQuery::Sidechain, i + 1)),
        "chain" => {
            let val = tokens.get(i + 1).ok_or("chain 需要链名")?;
            Ok((SelectionQuery::Chain((*val).to_string()), i + 2))
        }
        "resi" | "resseq" => {
            let val = tokens.get(i + 1).ok_or("resi 需要残基编号")?;
            let n: i32 = val.parse().map_err(|_| format!("无效残基编号: '{val}'"))?;
            Ok((SelectionQuery::ResSeq(n), i + 2))
        }
        "resn" | "resname" => {
            let val = tokens.get(i + 1).ok_or("resn 需要残基名")?;
            Ok((SelectionQuery::ResName((*val).to_string()), i + 2))
        }
        "name" => {
            let val = tokens.get(i + 1).ok_or("name 需要原子名")?;
            Ok((SelectionQuery::AtomName((*val).to_string()), i + 2))
        }
        "elem" | "element" => {
            let val = tokens.get(i + 1).ok_or("elem 需要元素符号")?;
            Ok((SelectionQuery::ElementSymbol((*val).to_string()), i + 2))
        }
        other => Err(format!("未知关键字: '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::pdb::parse_pdb;

    #[test]
    fn test_selection_algebra_on_mini_pocket() {
        let pdb = include_str!("../../../samples/mini_pocket.pdb");
        let s = parse_pdb(pdb, "mini_pocket").unwrap();

        let q = parse_selection_query("chain A and resi 57").unwrap();
        assert_eq!(q.evaluate(&s).len(), 3); // HIS A 57 has CA, CB, NE2

        let q2 = parse_selection_query("byres around 3.0 ligand and not solvent").unwrap();
        let hits = q2.evaluate(&s);
        // Includes LIG (2), ZN (1), HIS A 57 (3) = 6; excludes HOH A 508 and ASP B 57 (~3.38 Å).
        assert_eq!(hits.len(), 6);

        let q3 = parse_selection_query("byres around 3.5 ligand and not solvent").unwrap();
        // Also pulls in ASP B 57 (2 atoms) => 8, still excluding HOH A 508.
        assert_eq!(q3.evaluate(&s).len(), 8);
    }
}
