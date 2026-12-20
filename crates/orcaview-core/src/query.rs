use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};

use crate::{Atom, AtomId, ResidueKey, Structure};

fn default_true() -> bool {
    true
}

/// Composable molecular selection AST (PyMOL / Patinae compatible).
/// Serializable so QM/MM recipes can persist both the filter criteria and final atom set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SelectionQuery {
    All,
    Chain(String),
    ResSeq(i32),
    /// One or more inclusive residue sequence ranges, e.g. `resi 100-120`, `resi 57+81+100-120`.
    ResSeqRanges(Vec<(i32, i32)>),
    ResName(String),
    AtomName(String),
    ElementSymbol(String),
    Ligand,
    Solvent,
    Metal,
    Protein,
    Sidechain,
    /// Proximity search around `center` within `radius` Å.
    /// - `include_center = false`: PyMOL `<expr> around <R>` (neighbors only)
    /// - `include_center = true`:  PyMOL `<expr> expand <R>` (center + neighbors)
    Around {
        radius: f32,
        center: Box<SelectionQuery>,
        #[serde(default = "default_true")]
        include_center: bool,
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

/// Standalone ions by residue name (`NA`, `CL`, `MG`, `ZN`, ...); a metal bound in a ligand
/// keeps the ligand's residue name and is therefore not an ion.
const ION_RESNAMES: &[&str] = &[
    "NA", "CL", "K", "MG", "ZN", "CA", "FE", "FE2", "MN", "CU", "CU1", "NI", "CO", "CD", "HG",
    "LI", "RB", "CS", "F", "BR", "I", "SR", "BA", "CR", "SN", "PB", "AL", "AG", "AU", "PT", "PD",
];

pub fn is_ion(atom: &Atom) -> bool {
    atom.residue
        .as_ref()
        .is_some_and(|r| ION_RESNAMES.contains(&r.res_name.to_ascii_uppercase().as_str()))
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
            Self::ResSeqRanges(ranges) => filter_atoms(structure, |a| {
                a.residue
                    .as_ref()
                    .is_some_and(|r| ranges.iter().any(|&(lo, hi)| r.res_seq >= lo && r.res_seq <= hi))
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
            Self::Around {
                radius,
                center,
                include_center,
            } => {
                let center_set = center.evaluate(structure);
                let centers: Vec<AtomId> = center_set.iter().copied().collect();
                let mut hits = within_radius(structure, &centers, *radius);
                if !include_center {
                    for id in &center_set {
                        hits.remove(id);
                    }
                }
                hits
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    Word(String),
}

fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in input.chars() {
        match ch {
            '(' => {
                if !current.is_empty() {
                    tokens.push(Token::Word(std::mem::take(&mut current)));
                }
                tokens.push(Token::LParen);
            }
            ')' => {
                if !current.is_empty() {
                    tokens.push(Token::Word(std::mem::take(&mut current)));
                }
                tokens.push(Token::RParen);
            }
            c if c.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(Token::Word(std::mem::take(&mut current)));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(Token::Word(current));
    }
    tokens
}

/// Parse PyMOL-compatible residue ranges like `57`, `100-120`, `57+81+100-120`, `-5-10`.
fn parse_resi_spec(spec: &str) -> Result<Vec<(i32, i32)>, String> {
    let mut ranges = Vec::new();
    for part in spec.split('+') {
        if part.is_empty() {
            continue;
        }
        let dash_pos = part
            .char_indices()
            .skip(1)
            .find(|&(_, c)| c == '-')
            .map(|(i, _)| i);
        if let Some(pos) = dash_pos {
            let lo: i32 = part[..pos]
                .parse()
                .map_err(|_| format!("无效残基范围起点: '{part}'"))?;
            let hi: i32 = part[pos + 1..]
                .parse()
                .map_err(|_| format!("无效残基范围终点: '{part}'"))?;
            ranges.push((lo.min(hi), lo.max(hi)));
        } else {
            let n: i32 = part
                .parse()
                .map_err(|_| format!("无效残基编号: '{part}'"))?;
            ranges.push((n, n));
        }
    }
    if ranges.is_empty() {
        return Err(format!("无效残基编号: '{spec}'"));
    }
    Ok(ranges)
}

/// Parse a PyMOL-compatible selection expression, supporting:
/// - Parentheses: `byres (resn LIG around 5)`
/// - PyMOL postfix `around <R>` (neighbors only) and `expand <R>` (inclusive),
///   plus legacy prefix `around <R> <expr>`
/// - Residue ranges & lists: `resi 100-120`, `resi 57+81+100-120`
/// - Boolean algebra: `and`, `or`, `not`, `byres`
pub fn parse_selection_query(input: &str) -> Result<SelectionQuery, String> {
    let tokens = tokenize(input);
    if tokens.is_empty() {
        return Err("空选区表达式".into());
    }
    let (expr, next) = parse_or(&tokens, 0)?;
    if next != tokens.len() {
        return Err(format!("无法识别多余标记: '{:?}'", tokens[next]));
    }
    Ok(expr)
}

fn word_eq(tokens: &[Token], i: usize, kw: &str) -> bool {
    matches!(tokens.get(i), Some(Token::Word(w)) if w.eq_ignore_ascii_case(kw))
}

fn expect_word(tokens: &[Token], i: usize, err: &str) -> Result<String, String> {
    match tokens.get(i) {
        Some(Token::Word(w)) => Ok(w.clone()),
        _ => Err(err.into()),
    }
}

fn parse_or(tokens: &[Token], mut i: usize) -> Result<(SelectionQuery, usize), String> {
    let (mut left, next) = parse_and(tokens, i)?;
    i = next;
    while word_eq(tokens, i, "or") {
        let (right, next) = parse_and(tokens, i + 1)?;
        left = SelectionQuery::Or(Box::new(left), Box::new(right));
        i = next;
    }
    Ok((left, i))
}

fn parse_and(tokens: &[Token], mut i: usize) -> Result<(SelectionQuery, usize), String> {
    let (mut left, next) = parse_unary(tokens, i)?;
    i = next;
    while word_eq(tokens, i, "and") {
        let (right, next) = parse_unary(tokens, i + 1)?;
        left = SelectionQuery::And(Box::new(left), Box::new(right));
        i = next;
    }
    Ok((left, i))
}

fn parse_unary(tokens: &[Token], i: usize) -> Result<(SelectionQuery, usize), String> {
    if i >= tokens.len() {
        return Err("选区表达式不完整".into());
    }
    if word_eq(tokens, i, "not") {
        let (inner, next) = parse_unary(tokens, i + 1)?;
        return Ok((SelectionQuery::Not(Box::new(inner)), next));
    }
    if word_eq(tokens, i, "byres") {
        let (inner, next) = parse_unary(tokens, i + 1)?;
        return Ok((SelectionQuery::ByResidue(Box::new(inner)), next));
    }
    // Backwards-compatible prefix `around <R> <expr>`
    if word_eq(tokens, i, "around") {
        let r_str = expect_word(tokens, i + 1, "around 需要距离参数 (Å)")?;
        let radius: f32 = r_str.parse().map_err(|_| format!("无效半径: '{r_str}'"))?;
        let (center, next) = parse_unary(tokens, i + 2)?;
        return Ok((
            SelectionQuery::Around {
                radius,
                center: Box::new(center),
                include_center: true,
            },
            next,
        ));
    }

    parse_postfix(tokens, i)
}

fn parse_postfix(tokens: &[Token], i: usize) -> Result<(SelectionQuery, usize), String> {
    let (mut expr, mut next) = parse_primary(tokens, i)?;
    loop {
        if word_eq(tokens, next, "around") {
            let r_str = expect_word(tokens, next + 1, "around 需要距离参数 (Å)")?;
            let radius: f32 = r_str.parse().map_err(|_| format!("无效半径: '{r_str}'"))?;
            expr = SelectionQuery::Around {
                radius,
                center: Box::new(expr),
                include_center: false,
            };
            next += 2;
        } else if word_eq(tokens, next, "expand") {
            let r_str = expect_word(tokens, next + 1, "expand 需要距离参数 (Å)")?;
            let radius: f32 = r_str.parse().map_err(|_| format!("无效半径: '{r_str}'"))?;
            expr = SelectionQuery::Around {
                radius,
                center: Box::new(expr),
                include_center: true,
            };
            next += 2;
        } else {
            break;
        }
    }
    Ok((expr, next))
}

fn parse_primary(tokens: &[Token], i: usize) -> Result<(SelectionQuery, usize), String> {
    match tokens.get(i) {
        None => Err("选区表达式不完整".into()),
        Some(Token::LParen) => {
            let (inner, next) = parse_or(tokens, i + 1)?;
            if !matches!(tokens.get(next), Some(Token::RParen)) {
                return Err("缺少右括号 ')'".into());
            }
            Ok((inner, next + 1))
        }
        Some(Token::RParen) => Err("多余的右括号 ')'".into()),
        Some(Token::Word(w)) => {
            let kw = w.to_ascii_lowercase();
            match kw.as_str() {
                "all" => Ok((SelectionQuery::All, i + 1)),
                "ligand" | "organic" => Ok((SelectionQuery::Ligand, i + 1)),
                "solvent" | "water" => Ok((SelectionQuery::Solvent, i + 1)),
                "metal" | "inorganic" => Ok((SelectionQuery::Metal, i + 1)),
                "protein" | "polymer" => Ok((SelectionQuery::Protein, i + 1)),
                "sidechain" => Ok((SelectionQuery::Sidechain, i + 1)),
                "chain" => {
                    let val = expect_word(tokens, i + 1, "chain 需要链名")?;
                    Ok((SelectionQuery::Chain(val), i + 2))
                }
                "resi" | "resseq" | "resid" => {
                    let val = expect_word(tokens, i + 1, "resi 需要残基编号或范围 (如 100-120)")?;
                    let ranges = parse_resi_spec(&val)?;
                    if ranges.len() == 1 && ranges[0].0 == ranges[0].1 {
                        Ok((SelectionQuery::ResSeq(ranges[0].0), i + 2))
                    } else {
                        Ok((SelectionQuery::ResSeqRanges(ranges), i + 2))
                    }
                }
                "resn" | "resname" => {
                    let val = expect_word(tokens, i + 1, "resn 需要残基名")?;
                    Ok((SelectionQuery::ResName(val), i + 2))
                }
                "name" => {
                    let val = expect_word(tokens, i + 1, "name 需要原子名")?;
                    Ok((SelectionQuery::AtomName(val), i + 2))
                }
                "elem" | "element" => {
                    let val = expect_word(tokens, i + 1, "elem 需要元素符号")?;
                    Ok((SelectionQuery::ElementSymbol(val), i + 2))
                }
                other => Err(format!("未知关键字: '{other}'")),
            }
        }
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
        assert_eq!(q.evaluate(&s).len(), 3);

        // Legacy prefix still works
        let q2 = parse_selection_query("byres around 3.0 ligand and not solvent").unwrap();
        assert_eq!(q2.evaluate(&s).len(), 6);

        // PyMOL postfix `around` with parentheses (excludes ligand itself!)
        let q_pymol = parse_selection_query("byres (resn LIG around 3.0) and not solvent").unwrap();
        assert_eq!(q_pymol.evaluate(&s).len(), 4); // ZN(1) + HIS A 57(3)

        // PyMOL `expand` with parentheses (includes ligand!)
        let q_expand =
            parse_selection_query("byres (resn LIG expand 3.0) and not solvent").unwrap();
        assert_eq!(q_expand.evaluate(&s).len(), 6);
    }

    #[test]
    fn test_pymol_resi_ranges_and_parens() {
        let pdb = include_str!("../../../samples/helix_pocket.pdb");
        let s = parse_pdb(pdb, "helix_pocket").unwrap();

        let q_range = parse_selection_query("chain A and resi 1-3").unwrap();
        assert_eq!(q_range.evaluate(&s).len(), 3);

        let q_list = parse_selection_query("(chain A or chain B) and resi 1+9").unwrap();
        assert_eq!(q_list.evaluate(&s).len(), 4);

        // Chain B ends at resi 9, so resi 1+10 matches A1, A10, B1 = 3
        let q_list2 = parse_selection_query("(chain A or chain B) and resi 1+10").unwrap();
        assert_eq!(q_list2.evaluate(&s).len(), 3);
    }
}
